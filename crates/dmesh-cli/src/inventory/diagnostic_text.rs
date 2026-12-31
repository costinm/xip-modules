//! Schema projection for durable, host-side structured text records.
use super::*;
use fval::schema::{FieldType, SchemaView, TypeDefView};

pub(super) struct Record<'a> {
    pub raw: &'a [u8],
    pub kind: String,
    pub fields: serde_json::Value,
}

const HOST_SCHEMA_BYTES: &[u8] = include_bytes!("../../schemas/host/host.schema.fval");

fn host_schema() -> SchemaView<'static> {
    SchemaView::from_bytes_validated(HOST_SCHEMA_BYTES).expect("embedded host.schema.fval")
}

fn find_type<'a>(schema: SchemaView<'a>, name: &str) -> Option<TypeDefView<'a>> {
    schema.type_by_name(name.as_bytes()).ok()?.map(|(_, t)| t)
}

fn project_type(
    value: &serde_json::Value,
    ty: TypeDefView<'_>,
    schema: SchemaView<'_>,
    gaps: &mut Vec<String>,
    path: &str,
) -> serde_json::Value {
    let Some(object) = value.as_object() else {
        return value.clone();
    };
    let mut out = serde_json::Map::new();
    let count = ty.field_count().unwrap_or(0);
    for (tag, value) in object {
        let mut matched = None;
        for idx in 0..count {
            let Ok(f) = ty.field_at(idx) else { continue };
            let fname = f.name_str().unwrap_or("");
            let ftag = f.tag().unwrap_or(0);
            if fname == tag.as_str() || ftag.to_string() == *tag {
                matched = Some(f);
                break;
            }
        }
        let Some(field) = matched else {
            gaps.push(format!("{path}.@{tag}"));
            out.insert(format!("@{tag}"), value.clone());
            continue;
        };
        let name = field.name_str().unwrap_or(tag);
        let nested = if field.ftype().ok() == Some(FieldType::Tagged) {
            field
                .target()
                .ok()
                .flatten()
                .and_then(|idx| schema.type_at(idx as usize).ok())
        } else {
            None
        };
        let value = if let Some(nested) = nested {
            if let Some(array) = value.as_array() {
                serde_json::Value::Array(
                    array
                        .iter()
                        .map(|v| project_type(v, nested, schema, gaps, &format!("{path}.{name}")))
                        .collect(),
                )
            } else {
                project_type(value, nested, schema, gaps, &format!("{path}.{name}"))
            }
        } else {
            value.clone()
        };
        out.insert(name.into(), value);
    }
    serde_json::Value::Object(out)
}

fn project_fields(
    value: &serde_json::Value,
    fields: &[serde_json::Value],
    gaps: &mut Vec<String>,
    path: &str,
) -> serde_json::Value {
    let Some(object) = value.as_object() else {
        return value.clone();
    };
    let mut out = serde_json::Map::new();
    for (tag, value) in object {
        let field = fields.iter().find(|f| {
            f["name"] == tag.as_str()
                || f["tag"].as_u64().map(|n| n.to_string()).as_deref() == Some(tag)
        });
        let Some(field) = field else {
            gaps.push(format!("{path}.@{tag}"));
            out.insert(format!("@{tag}"), value.clone());
            continue;
        };
        let name = field["name"].as_str().unwrap_or(tag);
        out.insert(name.into(), value.clone());
    }
    serde_json::Value::Object(out)
}

fn components(value: &serde_json::Value, gaps: &mut Vec<String>) -> serde_json::Value {
    let Some(records) = value["5"].as_object() else {
        return value["5"].clone();
    };
    let modules = value["4"].as_array();
    let mut output = serde_json::Map::new();
    for (tag, methods) in records {
        let name = modules
            .and_then(|a| {
                a.iter()
                    .find(|m| m["2"].as_u64().map(|n| n.to_string()).as_deref() == Some(tag))
            })
            .and_then(|m| m["1"].as_str());
        let catalog = name
            .and_then(|n| mesh::catalog::service_catalog_resolver().resolve(&format!("xip-{n}")))
            .and_then(Result::ok);
        let mut result = serde_json::Map::new();
        if let Some(methods) = methods.as_object() {
            for (method, snapshot) in methods {
                let tool = catalog
                    .as_ref()
                    .and_then(|c| c.tools.as_array().or_else(|| c.tools["tools"].as_array()))
                    .and_then(|a| {
                        a.iter().find(|t| {
                            t["x-method-index"]
                                .as_u64()
                                .map(|n| n.to_string())
                                .as_deref()
                                == Some(method)
                        })
                    });
                let (method_name, fields) = if let Some(tool) = tool {
                    let fields = tool["outputSchema"]["properties"]
                        .as_object()
                        .map(|p| {
                            p.iter()
                                .map(|(name, s)| {
                                    let idx = s
                                        .get("x-fval-tag")
                                        .or_else(|| s.get("x-protobuf-index"))
                                        .cloned()
                                        .unwrap_or(serde_json::Value::Null);
                                    serde_json::json!({"name":name,"tag":idx,"type":s["x-protobuf-type"]})
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                    (tool["name"].as_str().unwrap_or(method).to_owned(), fields)
                } else {
                    gaps.push(format!("component @{tag} method @{method}"));
                    (format!("@{method}"), Vec::new())
                };
                let status = project_fields(&snapshot["2"], &fields, gaps, &method_name);
                result.insert(
                    method_name,
                    serde_json::json!({"updated_ms":snapshot["1"],"status":status}),
                );
            }
        }
        output.insert(
            name.map(str::to_owned).unwrap_or_else(|| format!("@{tag}")),
            result.into(),
        );
    }
    output.into()
}

fn telemetry(
    bytes: &[u8],
    images: &[ImageStatus],
    gaps: &mut Vec<String>,
) -> Option<(String, serde_json::Value)> {
    let record = mesh::cbor::decode_record(bytes).ok()?;
    for image in images.iter().filter(|i| i.kind == "module") {
        let Some(Ok(catalog)) =
            mesh::catalog::service_catalog_resolver().resolve(&format!("xip-{}", image.name))
        else {
            continue;
        };
        let Some(name) = catalog.catalog.method_name(&record) else {
            continue;
        };
        let tools = catalog
            .tools
            .as_array()
            .or_else(|| catalog.tools["tools"].as_array())?;
        let tool = tools.iter().find(|t| t["name"] == name)?;
        let shape = if record.result.is_some() {
            "outputSchema"
        } else {
            "inputSchema"
        };
        let fields = tool[shape]["properties"]
            .as_object()
            .map(|p| {
                p.iter()
                    .map(|(name, s)| {
                        let idx = s
                            .get("x-fval-tag")
                            .or_else(|| s.get("x-protobuf-index"))
                            .cloned()
                            .unwrap_or(serde_json::Value::Null);
                        serde_json::json!({"name":name,"tag":idx,"type":s["x-protobuf-type"]})
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let mut value = if let Some(result) = record.result {
            serde_json::json!({"result":project_fields(&result,&fields,gaps,name)})
        } else {
            let env = record
                .env
                .iter()
                .map(|(key, value)| {
                    (
                        match key {
                            mesh::tagged::NameOrTag::Tag(n) => n.to_string(),
                            mesh::tagged::NameOrTag::Name(s) => s.clone(),
                        },
                        value.clone(),
                    )
                })
                .collect::<serde_json::Map<_, _>>();
            project_fields(&env.into(), &fields, gaps, name)
        };
        if let Some(id) = record.id {
            value["request_id"] = id;
        }
        if let Some(error) = record.error {
            value["error"] = error;
        }
        if let Some(data) = record.data {
            value["data"] = format!("hex:{}", hex(&data)).into();
        }
        return Some((name.to_owned(), value));
    }
    None
}

pub(super) fn records<'a>(
    source: &str,
    body: &'a [u8],
    observed_at: u64,
    images: &[ImageStatus],
) -> Result<(Vec<Record<'a>>, Vec<String>), String> {
    if source == "partial-panic" {
        return Ok((
            vec![Record {
                raw: body,
                kind: "diagnostic.partial_panic".into(),
                fields: serde_json::json!({"observed_at":observed_at,"bytes":format!("hex:{}",hex(body))}),
            }],
            vec!["partial panic capture".into()],
        ));
    }
    let schema = host_schema();
    let mut gaps = Vec::new();
    let mut records = Vec::new();
    // A telemetry batch is a sequence of complete FVal values.
    let mut decoder = fval::wire::Decoder::new(body);
    while decoder.position() < body.len() {
        let start = decoder.position();
        decoder.skip().map_err(|e| e.to_string())?;
        let bytes = &body[start..decoder.position()];
        let mut value = crate::console::decode(bytes)?;
        let method: String;
        if source == "stats" {
            method = "host.device_info".into();
            let ty = find_type(schema, "HostDeviceInfo")
                .ok_or("missing HostDeviceInfo schema")?;
            let cached = components(&value, &mut gaps);
            value = project_type(&value, ty, schema, &mut gaps, "host.device_info");
            if !cached.is_null() {
                value["components"] = cached;
            }
        } else if source == "power" {
            method = "host.power_info".into();
            let ty = find_type(schema, "PowerInfo").ok_or("missing power schema")?;
            value = project_type(&value, ty, schema, &mut gaps, "host.power_info");
        } else if super::diagnostics::is_panic_record(bytes) {
            method = "host.panic".into();
            let ty = find_type(schema, "Panic").ok_or("missing Panic schema")?;
            value.as_object_mut().unwrap().remove("0");
            value = project_type(&value, ty, schema, &mut gaps, "host.panic");
            value["kind"] = 3.into();
            if let Some(hex) = value["message"]
                .as_str()
                .and_then(|s| s.strip_prefix("hex:"))
            {
                if let Ok(bytes) = unhex(hex) {
                    if let Ok(message) = String::from_utf8(bytes) {
                        value["message"] = message.into();
                    }
                }
            }
        } else if let Some((name, projected)) = telemetry(bytes, images, &mut gaps) {
            method = name;
            value = projected;
        } else {
            // Preserve arbitrary telemetry losslessly; its missing schema is explicit.
            method = "diagnostic.record".into();
            gaps.push("unknown telemetry schema".into());
            value = serde_json::json!({"record":value});
        }
        value
            .as_object_mut()
            .ok_or("diagnostic is not a map")?
            .insert("observed_at".into(), observed_at.into());
        records.push(Record {
            raw: bytes,
            kind: method,
            fields: value,
        });
    }
    gaps.sort();
    gaps.dedup();
    Ok((records, gaps))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stats_project_nested_fields_and_preserve_unknown_tags() {
        let mut e = fval::wire::Encoder::to_vec();
        e.begin_tagged().unwrap();
        e.u64(3).unwrap();
        e.begin_tagged().unwrap();
        e.u64(1).unwrap();
        e.u64(0x20).unwrap();
        e.u64(99).unwrap();
        e.u64(7).unwrap();
        e.end().unwrap();
        e.u64(4).unwrap();
        e.begin_list().unwrap();
        e.begin_tagged().unwrap();
        e.u64(1).unwrap();
        e.bytes(b"nan").unwrap();
        e.u64(15).unwrap();
        e.u64(0x50).unwrap();
        e.end().unwrap();
        e.end().unwrap();
        e.end().unwrap();
        let bytes = e.finish_vec();
        let (batch, gaps) = records("stats", &bytes, 123, &[]).unwrap();
        assert_eq!(batch[0].raw, bytes);
        assert_eq!(batch[0].kind, "host.device_info");
        assert_eq!(batch[0].fields["heap"]["free"], 32);
        assert_eq!(batch[0].fields["modules"][0]["heap_used"], 80);
        assert_eq!(gaps, vec!["host.device_info.heap.@99"]);
        assert_eq!(batch[0].fields["heap"]["@99"], 7);
    }
}

#[cfg(test)]
mod pressure_tests {
    use super::*;
    #[test]
    fn pressure_panic_uses_schema_names() {
        let mut e = fval::wire::Encoder::to_vec();
        e.begin_map().unwrap();
        e.u64(0).unwrap();
        e.u64(3).unwrap();
        e.u64(1).unwrap();
        e.bytes(b"panic").unwrap();
        e.u64(2).unwrap();
        e.bytes(b"nan").unwrap();
        e.u64(3).unwrap();
        e.bytes(b"allocation failed\nat \"test\"").unwrap();
        for tag in 4..=18u64 {
            e.u64(tag).unwrap();
            e.u64(42).unwrap();
        }
        e.end().unwrap();
        let bytes = e.finish_vec();
        let (batch, gaps) = records("rtc-panic", &bytes, 123, &[]).unwrap();
        assert!(gaps.is_empty(), "{gaps:?}");
        assert_eq!(batch[0].fields["pool_cached"], 42);
        assert_eq!(batch[0].fields["reclaimed_bytes"], 42);
        assert_eq!(batch[0].kind, "host.panic");
        assert_eq!(batch[0].fields["message"], "allocation failed\nat \"test\"");
    }
}
