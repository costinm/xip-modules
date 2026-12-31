use anyhow::{Context, Result};
use mesh::tagged::{NameOrTag, TaggedSchema};
use serde_json::{Map, Value};
use std::sync::Arc;

const CATALOG_SERVICE: &str = "lmesh";

#[cfg(test)]
fn test_schema_roots() -> Vec<std::path::PathBuf> {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    vec![
        manifest_dir.join("../../target/schemas"),
        manifest_dir.join("schemas"),
    ]
}

/// Resolve a named service catalog dynamically from disk via `CatalogResolver`,
/// falling back during standalone Cargo tests to this checkout's generated
/// `target/schemas` directory when `MESH_SCHEMA_DIR` is unset.
pub(crate) fn resolve_service_catalog(
    service: &str,
) -> Result<Arc<mesh::catalog::ResolvedCatalog>> {
    if let Some(resolved) = mesh::catalog::service_catalog_resolver().resolve(service) {
        return resolved;
    }
    #[cfg(test)]
    {
        if let Some(resolved) = mesh::catalog::service_catalog_resolver()
            .resolve_in(&test_schema_roots(), service, None)
        {
            return resolved;
        }
    }
    mesh::catalog::service_catalog_resolver().require(service)
}

/// Resolve whichever installed catalog defines a dotted method name.
pub(crate) fn resolve_method_catalog(
    method: &str,
) -> Result<Arc<mesh::catalog::ResolvedCatalog>> {
    if let Some(resolved) = mesh::catalog::service_catalog_resolver().resolve_method(method) {
        return resolved;
    }
    #[cfg(test)]
    {
        if let Some(resolved) = mesh::catalog::service_catalog_resolver()
            .resolve_method_in(&test_schema_roots(), method)
        {
            return resolved;
        }
    }
    anyhow::bail!("unknown method or missing schema for {method}")
}

/// The installed service catalog is the source for named and tagged requests.
pub fn load_tagged_schema() -> Arc<TaggedSchema> {
    resolve_service_catalog(CATALOG_SERVICE)
        .unwrap_or_else(|error| panic!("load {CATALOG_SERVICE} catalog: {error}"))
        .catalog
        .clone()
}

/// Only device-advertised methods are sent across the device bearer.
pub fn is_stream_command_name(name: &str) -> bool {
    let resolved = resolve_service_catalog(CATALOG_SERVICE)
        .unwrap_or_else(|error| panic!("load {CATALOG_SERVICE} catalog: {error}"));
    resolved.catalog.method(name).is_some()
        && resolved
            .tools
            .get("tools")
            .and_then(Value::as_array)
            .or_else(|| resolved.tools.as_array())
            .is_some_and(|tools| {
                tools.iter().any(|tool| {
                    tool["name"] == name
                        && (tool["x-dmesh-device"] == true
                            || tool["x-tags"]
                                .as_array()
                                .is_some_and(|tags| tags.iter().any(|t| t == "dmesh-device")))
                })
            })
}

fn decode_tagged_reply(
    schema: &TaggedSchema,
    request: Option<&[u8]>,
    payload: &[u8],
) -> Result<Value> {
    let wire = frpc::envelope::decode_any(payload).context("not a tagged record")?;
    let mut record = mesh::cbor::decode_record(payload)?;
    if let Some(cid) = wire.cid {
        record.component = NameOrTag::Tag(cid);
    } else if let Some(component) = wire.component {
        record.component = NameOrTag::Name(component.to_owned());
    }
    if let Some(method) = wire.method {
        record.method = NameOrTag::Tag(method);
    }
    // FVal 1.0 replies omit component/cid/method; inherit them from the matching request when available.
    if let Some(req_bytes) = request {
        if let Some(req) = frpc::envelope::decode(req_bytes) {
            if matches!(record.component, NameOrTag::Tag(0)) || matches!(&record.component, NameOrTag::Name(s) if s.is_empty()) {
                if let Some(cid) = req.cid {
                    record.component = NameOrTag::Tag(cid);
                } else if let Some(comp) = req.component {
                    record.component = NameOrTag::Name(comp.to_owned());
                }
            }
            if matches!(record.method, NameOrTag::Tag(0)) || matches!(&record.method, NameOrTag::Name(s) if s.is_empty()) {
                if let Some(method) = req.method {
                    record.method = NameOrTag::Tag(method);
                }
            }
        }
    }
    Ok(schema.to_jsonl(&record))
}

/// Render text diagnostics and tagged service records from a device bearer.
/// Unknown packet formats remain visible as hex.
#[allow(dead_code)]
pub fn render_device_record(schema: &TaggedSchema, payload: &[u8]) -> String {
    render_device_record_for(schema, None, payload)
}

/// Like [`render_device_record`], using the originating request envelope to
/// restore component/method names omitted by FVal 1.0 replies.
pub fn render_device_record_for(
    schema: &TaggedSchema,
    request: Option<&[u8]>,
    payload: &[u8],
) -> String {
    if payload.is_empty() {
        return "kind=empty".to_owned();
    }
    match decode_tagged_reply(schema, request, payload) {
        Ok(decoded) if decoded.get("error").is_none() => cbor_log_fields(&decoded),
        Ok(decoded) => format!("kind=cbor_error value={decoded}"),
        Err(_) if bytes_are_text(payload) => format!(
            "kind=text text={}",
            serde_json::to_string(&text_preview(payload)).expect("string JSON")
        ),
        Err(_) => format!(
            "kind=raw bytes={} hex={}",
            payload.len(),
            hex_encode(payload)
        ),
    }
}

/// Encode a schema command for a normal tagged QUIC stream: every catalog method is a stream
/// handler, there is no separate connectionless "direct" form.
pub fn encode_stream_command_with_id(command: &str, id: u64) -> Result<Vec<u8>> {
    let schema = load_tagged_schema();
    let record = schema.parse_text(command)?;
    let method = schema
        .method_name(&record)
        .context("command method")?
        .to_owned();
    finish_record(&schema, &method, record, id)
}

/// Encode a shell-split service invocation without splitting quoted field values.
pub fn encode_stream_argv_with_id(arguments: &[String], id: u64) -> Result<Vec<u8>> {
    let schema = load_tagged_schema();
    let method = arguments.first().context("missing device method")?;
    let record = schema.parse_argv(method, &arguments[1..])?;
    finish_record(&schema, method, record, id)
}

/// Turn a parsed request into its wire record. The field rules (kinds, `timeout`, `to`) are
/// `mesh::tagged`'s and are the same for `key=value` and JSON input; what is left here is DMesh's:
/// nothing else: every handler decodes the common encoding.
fn finish_record(
    schema: &TaggedSchema,
    method: &str,
    mut record: mesh::tagged::TaggedRecord,
    id: u64,
) -> Result<Vec<u8>> {
    let entry = schema
        .method(method)
        .with_context(|| format!("unknown device method {method}"))?;
    let named = schema.to_jsonl(&record);
    let fields: Map<String, Value> = named
        .as_object()
        .context("command fields")?
        .iter()
        .filter(|(key, _)| !matches!(key.as_str(), "method" | "to" | "timeout"))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    schema.validate_fields(method, &fields)?;
    // Devices dispatch by number: a method without numeric identities cannot be sent.
    if !matches!(entry.component, NameOrTag::Tag(_)) || !matches!(entry.method, NameOrTag::Tag(_)) {
        anyhow::bail!("device command {method} has no numeric component and method");
    }
    // A destination has one canonical spelling (`mesh://` for a bare node): `mesh::resolve`'s.
    if let Some(Value::String(raw)) = record.to.clone() {
        record.to = Some(Value::String(mesh::resolve::canonical_target(&raw).unwrap_or(raw)));
    }
    record.id = Some(Value::from(id));
    schema.encode_request(&record)
}

/// Render diagnostic fields, hiding the routine successful status marker.
pub fn cbor_log_fields(value: &Value) -> String {
    let mut value = value.clone();
    if let Some(object) = value.as_object_mut() {
        if object.get("status").and_then(Value::as_str) == Some("ok") {
            object.remove("status");
        }
    }
    mesh::logfmt::flatten_json(&value)
}

fn bytes_are_text(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .filter(|byte| matches!(**byte, b'\t' | b'\r' | b'\n' | 0x20..=0x7e))
        .count()
        * 100
        >= bytes.len().saturating_mul(90)
}

fn text_preview(bytes: &[u8]) -> String {
    bytes
        .iter()
        .filter_map(|byte| match *byte {
            b'\r' | b'\n' => None,
            b'\t' | 0x20..=0x7e => Some((*byte as char).to_string()),
            value => Some(format!("\\x{value:02x}")),
        })
        .collect()
}

fn hex_encode(value: &[u8]) -> String {
    value.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn diagnostic_rendering_hides_only_top_level_success() {
        assert_eq!(
            super::cbor_log_fields(
                &serde_json::json!({"status":"ok", "radio":{"status":"ok", "count":2}})
            ),
            "radio.count=2 radio.status=ok"
        );
    }

    #[test]
    fn mostly_ascii_diagnostic_cbor_is_decoded_before_text_fallback() {
        let schema = load_tagged_schema();
        let mut result = [0u8; 320];
        let mut encoder = fval::wire::Encoder::from_slice(&mut result);
        encoder.begin_map().unwrap();
        encoder.bytes(b"cursor").unwrap();
        encoder.uint(8).unwrap();
        encoder.bytes(b"records").unwrap();
        encoder.begin_list().unwrap();
        encoder.begin_map().unwrap();
        encoder.bytes(b"sequence").unwrap();
        encoder.uint(8).unwrap();
        encoder.bytes(b"line").unwrap();
        encoder
            .bytes(b"wifi: remote diagnostic line with mostly printable ASCII")
            .unwrap();
        encoder.end().unwrap();
        encoder.end().unwrap();
        encoder.end().unwrap();
        let result_len = encoder.len();
        drop(encoder);

        let mut wire = [0u8; 400];
        let used = frpc::envelope::encode_numeric_response(
            8,
            &result[..result_len],
            &mut wire,
        )
        .unwrap();
        let req = encode_stream_command_with_id("telemetry.device", 8).unwrap();
        let rendered = render_device_record_for(&schema, Some(&req), &wire[..used]);
        assert!(!rendered.contains("kind=text"), "{rendered}");
        assert!(rendered.contains("telemetry.device"), "{rendered}");
        assert!(rendered.contains("remote diagnostic line"), "{rendered}");
    }
    use super::{
        encode_stream_argv_with_id,
        encode_stream_command_with_id, load_tagged_schema, render_device_record,
        render_device_record_for,
    };
    use mesh::tagged::NameOrTag;
    use serde_json::Value;

    #[test]
    fn session_renderer_keeps_text_and_schema_labels() {
        let schema = load_tagged_schema();
        assert_eq!(
            render_device_record(&schema, b"boot ready\n"),
            "kind=text text=\"boot ready\""
        );
    }

    #[test]
    fn direct_transport_control_uses_the_common_tagged_envelope() {
        let mut command = [0u8; 96];
        let config = dmesh_discovery::control::TransportConfig {
            ssid: Some(b"Direct-test"),
            raw_tx_rate: Some(24),
            sta_driver_tx: Some(true),
            ..dmesh_discovery::control::TransportConfig::default()
        };
        let used = dmesh_discovery::control::encode_request(
            dmesh_discovery::control::Request::TransportSet {
                kind: dmesh_discovery::control::TransportKind::Sta,
                config,
            },
            Some(9),
            &mut command,
        )
        .unwrap();
        assert_eq!(
            dmesh_discovery::control::decode_request(&command[..used]),
            Some(dmesh_discovery::control::Request::TransportSet {
                kind: dmesh_discovery::control::TransportKind::Sta,
                config,
            })
        );
    }

    #[test]
    fn discovery_nodes_uses_the_correlated_empty_stream_request() {
        let wire = encode_stream_command_with_id("discovery.nodes", 22).unwrap();
        assert!(dmesh_discovery::announce::is_devices_observed_request(&wire));
        let record = frpc::envelope::decode(&wire).unwrap();
        assert_eq!(record.id, Some(22));
        assert!(record.fields.is_none());
        // The generic encoder produces exactly the bytes of the dedicated constructor it replaced.
        let mut dedicated = [0u8; 32];
        let used = frpc::envelope::encode_numeric_empty_request(
            dmesh_discovery::announce::ANNOUNCE_COMPONENT as u32,
            dmesh_discovery::announce::ANNOUNCE_DEVICES_OBSERVED as u32,
            22,
            &mut dedicated,
        )
        .unwrap();
        assert_eq!(wire, dedicated[..used]);
    }

    #[test]
    fn discovery_active_uses_the_common_correlated_action() {
        let wire = encode_stream_command_with_id("discovery.active", 23).unwrap();
        let record = frpc::envelope::decode(&wire).unwrap();
        assert_eq!(record.cid, Some(6));
        assert_eq!(record.method, Some(10));
        assert_eq!(record.id, Some(23));
        assert!(record.fields.is_none());
    }

    #[test]
    fn nan_wakeup_encodes_the_targeted_controller_action() {
        let wire = encode_stream_command_with_id("nan.wakeup to=84:0d:8e:07:41:70", 9).unwrap();
        let record = frpc::envelope::decode(&wire).unwrap();
        assert_eq!(record.id, Some(9));
        assert_eq!(
            dmesh_discovery::announce::decode_nan_wakeup_request(record),
            Some([0x84, 0x0d, 0x8e, 0x07, 0x41, 0x70])
        );
    }

    #[test]
    fn the_catalog_encodes_log_watch_and_the_firmware_telemetry_snapshots() {
        let command =
            encode_stream_command_with_id("settings.set key=foo value=bar", 3).unwrap();
        let decoded = mesh::cbor::decode_record(&command).unwrap();
        assert_eq!(decoded.component, NameOrTag::Tag(1));
        assert_eq!(decoded.method, NameOrTag::Tag(2));
        assert_eq!(decoded.env.get(&NameOrTag::Tag(1)), Some(&Value::from("foo")));
        assert_eq!(decoded.env.get(&NameOrTag::Tag(2)), Some(&Value::from("bar")));
        for (name, method) in [
            ("telemetry.memory", 10),
            ("telemetry.power", 11),
            ("telemetry.runtime", 12),
            ("telemetry.bearers", 9),
        ] {
            let command = encode_stream_command_with_id(name, 4).unwrap();
            let envelope = frpc::envelope::decode(&command).unwrap();
            assert_eq!(envelope.cid, Some(7), "{name}");
            assert_eq!(envelope.method, Some(method), "{name}");
        }
    }

    #[test]
    fn timeout_is_the_envelope_allowance_not_a_method_field() {
        let command = encode_stream_command_with_id("probe.start bytes=4096 timeout=2500", 5).unwrap();
        let envelope = frpc::envelope::decode(&command).expect("envelope");
        assert_eq!(envelope.timeout, Some(2500));
        assert_eq!(envelope.id, Some(5));
        let without = encode_stream_command_with_id("probe.start bytes=4096", 5).unwrap();
        assert_eq!(frpc::envelope::decode(&without).unwrap().timeout, None);
    }

    #[test]
    fn settings_set_is_stream_only() {
        let command = encode_stream_command_with_id("settings.set key=sta_ssid value=costin", 41)
            .expect("stream settings command");
        let record = frpc::envelope::decode(&command).expect("tagged stream command");
        assert_eq!(record.cid, Some(1));
        assert_eq!(record.method, Some(2));
        assert_eq!(record.id, Some(41));
    }

    #[test]
    fn numeric_looking_settings_values_remain_cbor_text() {
        let wire = encode_stream_command_with_id("settings.set key=nan_dw_interval value=1", 42).unwrap();
        assert_eq!(dmesh_discovery::control::decode_request(&wire),
            Some(dmesh_discovery::control::Request::SettingsSet { key: b"nan_dw_interval", value: b"1" }));
    }

    #[test]
    fn probe_is_a_schema_driven_bearer_neutral_stream() {
        let named = encode_stream_command_with_id("settings.set key=name value=demo", 77)
            .expect("named fields");
        let numeric = encode_stream_command_with_id("settings.set 1=name 2=demo", 77)
            .expect("numeric field tags");
        let options = encode_stream_command_with_id("settings.set --key=name --value=demo", 77)
            .expect("mesh-style field options");
        let numeric_options = encode_stream_command_with_id("settings.set --1=name --2=demo", 77)
            .expect("numeric mesh-style field options");
        assert_eq!(numeric, named);
        assert_eq!(options, named);
        assert_eq!(numeric_options, named);
        let spaced = encode_stream_argv_with_id(
            &[
                "settings.set".to_owned(),
                "--key=name".to_owned(),
                "--value=two words".to_owned(),
            ],
            78,
        )
        .expect("quoted field value remains one argument");
        let spaced_record = mesh::cbor::decode_record(&spaced).unwrap();
        assert_eq!(
            spaced_record.env.get(&NameOrTag::Tag(2)),
            Some(&Value::String("two words".to_owned()))
        );
        assert!(encode_stream_command_with_id("settings.set 99=demo", 77).is_err());
    }

        #[test]
    fn module_stop_is_a_schema_driven_empty_stream_request() {
        let command =
            encode_stream_command_with_id("module.stop", 48).expect("module stop stream request");
        let record = frpc::envelope::decode(&command).expect("tagged module stop");
        assert_eq!(record.cid, Some(1000));
        assert_eq!(record.method, Some(3));
        assert_eq!(record.id, Some(48));
    }

    #[test]
    fn module_inventory_and_init_are_advertised_device_stream_methods() {
        for (name, method) in [("module.status", 1), ("module.init", 2)] {
            assert!(super::is_stream_command_name(name));
            let command = encode_stream_command_with_id(name, 48).unwrap();
            let record = frpc::envelope::decode(&command).unwrap();
            assert_eq!(record.cid, Some(1000));
            assert_eq!(record.method, Some(method));
            assert_eq!(record.id, Some(48));
        }
    }

    #[test]
    fn boot_recovery_is_an_empty_tagged_stream_request() {
        let command =
            encode_stream_command_with_id("boot.recovery", 46).expect("stream boot request");
        let record = frpc::envelope::decode(&command).expect("tagged boot request");
        assert_eq!(record.cid, Some(11));
        assert_eq!(record.method, Some(1));
        assert_eq!(record.id, Some(46));
        assert!(record.to.is_none());
        assert!(record.params.is_none());
        assert!(record.data.is_none());
        assert!(record.fields.is_none());
        assert!(record.result.is_none());
        assert!(record.error.is_none());
    }

    #[test]
    fn device_telemetry_is_a_read_only_tagged_stream_request() {
        let command = encode_stream_command_with_id("telemetry.device", 47)
            .expect("stream device telemetry request");
        let record = frpc::envelope::decode(&command).expect("tagged identity request");
        assert_eq!(record.cid, Some(7));
        assert_eq!(record.method, Some(13));
        assert_eq!(record.id, Some(47));
        assert!(record.fields.is_none());
    }

    #[test]
    fn ble_control_is_a_schema_driven_tagged_stream() {
        let command =
            encode_stream_command_with_id("ble.start", 48).expect("stream BLE start request");
        let record = frpc::envelope::decode(&command).expect("tagged BLE start request");
        assert_eq!(record.cid, Some(104));
        assert_eq!(record.method, Some(80));
        assert_eq!(record.id, Some(48));
        assert!(record.fields.is_none());

        let command = encode_stream_command_with_id("ble.scan duration_ms=2500", 49)
            .expect("stream BLE scan request");
        let record = frpc::envelope::decode(&command).expect("tagged BLE scan request");
        assert_eq!(record.cid, Some(104));
        assert_eq!(record.method, Some(82));
        let mut decoder =
            fval::wire::Decoder::new(record.fields.expect("scan duration field"));
        assert!(decoder.begin_tagged().is_ok());
        assert_eq!(decoder.uint().ok(), Some(2));
        assert_eq!(decoder.uint().ok(), Some(2500));
        assert!(decoder.consume_break());

        let command =
            encode_stream_command_with_id("ble.connect addr=88664b020b6d addr_type=1 psm=129", 51)
                .expect("stream BLE connect request");
        let record = frpc::envelope::decode(&command).expect("tagged BLE connect request");
        assert_eq!(record.cid, Some(104));
        assert_eq!(record.method, Some(85));
        let mut decoder =
            fval::wire::Decoder::new(record.fields.expect("BLE connect field"));
        assert!(decoder.begin_tagged().is_ok());
        let mut seen = [false; 5];
        while !decoder.at_container_end() {
            let key = decoder.uint().expect("BLE connect key");
            seen[key as usize] = true;
            match key {
                2 => {
                    assert_eq!(
                        decoder.bytes().ok(),
                        Some([0x88, 0x66, 0x4b, 0x02, 0x0b, 0x6d].as_slice())
                    );
                }
                3 => assert_eq!(decoder.uint().ok(), Some(1)),
                4 => assert_eq!(decoder.uint().ok(), Some(129)),
                _ => unreachable!(),
            }
        }
        assert!(seen[2] && seen[3] && seen[4]);

        let command = encode_stream_command_with_id(
            "ble.connect addr=88:66:4b:02:0b:6d addr_type=1 psm=129",
            53,
        )
        .expect("stream BLE colon address connect request");
        let record = frpc::envelope::decode(&command)
            .expect("tagged BLE colon address connect request");
        assert_eq!(record.cid, Some(104));
        assert_eq!(record.method, Some(85));
        let mut decoder =
            fval::wire::Decoder::new(record.fields.expect("BLE colon connect field"));
        assert!(decoder.begin_tagged().is_ok());
        let mut seen = [false; 5];
        while !decoder.at_container_end() {
            let key = decoder.uint().expect("BLE colon connect key");
            seen[key as usize] = true;
            match key {
                2 => {
                    assert_eq!(
                        decoder.bytes().ok(),
                        Some([0x88, 0x66, 0x4b, 0x02, 0x0b, 0x6d].as_slice())
                    );
                }
                3 => assert_eq!(decoder.uint().ok(), Some(1)),
                4 => assert_eq!(decoder.uint().ok(), Some(129)),
                _ => unreachable!(),
            }
        }
        assert!(seen[2] && seen[3] && seen[4]);

        let command = encode_stream_command_with_id("ble.coc_send data=deadbeef", 52)
            .expect("stream BLE CoC send request");
        let record = frpc::envelope::decode(&command).expect("tagged BLE CoC send request");
        assert_eq!(record.cid, Some(104));
        assert_eq!(record.method, Some(86));
        let mut decoder =
            fval::wire::Decoder::new(record.fields.expect("BLE CoC send field"));
        assert!(decoder.begin_tagged().is_ok());
        assert_eq!(decoder.uint().ok(), Some(2));
        assert_eq!(
            decoder.bytes().ok(),
            Some([0xde, 0xad, 0xbe, 0xef].as_slice())
        );
        assert!(decoder.consume_break());
    }

    #[test]
    fn ble_status_response_uses_the_schema_field_names() {
        let schema = load_tagged_schema();
        let mut result = [0u8; 16];
        let mut encoder = fval::wire::Encoder::from_slice(&mut result);
        encoder.begin_tagged().unwrap();
        encoder.uint(1).unwrap();
        encoder.bool(true).unwrap();
        encoder.uint(9).unwrap();
        encoder.bool(false).unwrap();
        encoder.end().unwrap();
        let result_len = encoder.len();
        let mut wire = [0u8; 64];
        let used = frpc::envelope::encode_numeric_response(
            50,
            &result[..result_len],
            &mut wire,
        )
        .expect("bounded BLE status response");
        let mut req = [0u8; 32];
        let req_len = frpc::envelope::encode_numeric_empty_request(104, 83, 50, &mut req).unwrap();
        let rendered = render_device_record_for(&schema, Some(&req[..req_len]), &wire[..used]);
        assert!(rendered.contains("method=ble.status"), "{rendered}");
        assert!(rendered.contains("result.ready=true"), "{rendered}");
        assert!(rendered.contains("result.scanning=false"), "{rendered}");
    }

    #[test]
    fn connection_diagnostics_are_schema_driven_tagged_streams() {
        for (name, method) in [
            ("diagnostic.status", 1),
            ("diagnostic.services", 2),
        ] {
            let wire = encode_stream_command_with_id(name, 91).unwrap();
            let record = frpc::envelope::decode(&wire).unwrap();
            assert_eq!(record.cid, Some(9));
            assert_eq!(record.method, Some(method));
            assert_eq!(record.id, Some(91));
        }
    }

    #[test]
    fn radio_control_is_stream_only() {
        let telemetry = encode_stream_command_with_id("telemetry.nan", 43)
            .expect("stream telemetry command");
        let record = frpc::envelope::decode(&telemetry).unwrap();
        assert_eq!(record.cid, Some(7));
        assert_eq!(record.method, Some(3));
        assert_eq!(record.id, Some(43));
    }

    #[test]
    fn radio_snapshot_has_a_stream_handler_but_no_direct_encoding() {
        let stream =
            encode_stream_command_with_id("radio.snapshot", 42).expect("stream radio snapshot");
        assert!(dmesh_rawnan::raw_wifi::decode_raw_wifi_handler(&stream).is_ok());
        let mut expected = [0u8; 16];
        let used = dmesh_rawnan::raw_wifi::encode_raw_wifi_snapshot_request_with_id(
            dmesh_rawnan::raw_wifi::RAW_WIFI_METHOD_SNAPSHOT,
            0,
            &mut expected,
        )
        .unwrap();
        assert_eq!(
            dmesh_rawnan::raw_wifi::decode_raw_wifi_handler(&expected[..used]),
            Ok(dmesh_rawnan::raw_wifi::RawWifiLabRequest::Snapshot)
        );
    }

    #[test]
    fn radio_tx_hex_is_a_correlated_stream_byte_request() {
        let stream = encode_stream_command_with_id(
            "radio.tx frame=d000ffffffff00112233445566778899aabbccddeeff00112233445566 channel=6 interface=sta rate=6",
            43,
        )
        .expect("stream radio TX");
        let record = frpc::envelope::decode(&stream).expect("tagged radio TX");
        assert_eq!(record.id, Some(43));
        let request =
            dmesh_rawnan::raw_wifi::decode_raw_wifi_tx_record(record).expect("raw TX bytes");
        assert_eq!(request.channel, 6);
        assert_eq!(
            request.interface,
            dmesh_rawnan::raw_wifi::RawWifiInterface::Sta
        );
        assert_eq!(request.rate, dmesh_rawnan::raw_wifi::RawWifiRate::Mbps6);
        assert_eq!(request.frame[0], 0xd0);
    }

    #[test]
    fn tagged_wifi_scan_result_uses_the_common_control_renderer() {
        let schema = load_tagged_schema();
        let result = [0xf4, 1, 0xf1, 0xff, 2, 4, 3, 0, 4, 0, 5, 0xfa, 0xff];
        let mut wire = [0u8; 64];
        let used = frpc::envelope::encode_numeric_response(91, &result, &mut wire)
            .expect("bounded scan response");
        let mut req = [0u8; 32];
        let req_len = frpc::envelope::encode_numeric_empty_request(4, 77, 91, &mut req).unwrap();
        let rendered = render_device_record_for(&schema, Some(&req[..req_len]), &wire[..used]);
        assert!(rendered.contains("method=device_wifi.scan"), "{rendered}");
        assert!(rendered.contains("id=91"), "{rendered}");
        assert!(rendered.contains("result.total_aps=4"), "{rendered}");
    }

    #[test]
    fn tagged_transport_error_keeps_its_method_and_request_id() {
        let schema = load_tagged_schema();
        let mut wire = [0u8; 64];
        let used =
            frpc::envelope::encode_numeric_error(92, b"invalid_setting", &mut wire)
                .expect("bounded transport error");
        let mut req = [0u8; 32];
        let req_len = frpc::envelope::encode_numeric_empty_request(1, 4, 92, &mut req).unwrap();
        let rendered = render_device_record_for(&schema, Some(&req[..req_len]), &wire[..used]);
        assert!(
            rendered.contains("\"method\":\"transport.set\""),
            "{rendered}"
        );
        assert!(rendered.contains("\"id\":92"), "{rendered}");
        assert!(rendered.contains("invalid_setting"), "{rendered}");
    }
}
