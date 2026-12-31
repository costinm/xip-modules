//! Native module PPP control. Names are parsed on the host; only FVal2 crosses UART.
use uart_codec::host::UartPort;
use uart_codec::{
    PORT_NAN_REPORT, PORT_QUIC, PortEvent as Event, PortFrameReader as Reader,
    encode_port_record as encode_record, unwrap_cbor_answer as unwrap_answer,
    wrap_cbor_request as wrap_request,
};
use mesh::tagged::TaggedSchema;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

fn schema_for_method(method: &str) -> Result<std::sync::Arc<TaggedSchema>, String> {
    crate::schema::resolve_method_catalog(method)
        .map(|resolved| resolved.catalog.clone())
        .map_err(|e| e.to_string())
}

struct Request {
    bytes: Vec<u8>,
    component: u64,
    method: u64,
    id: u64,
}

fn filename_args(method: &str, args: &[String]) -> Vec<String> {
    let mut args = args.to_vec();
    if !method.starts_with("files.") && !matches!(method,"berry.eval_file"|"wasm3.run_file") {
        return args;
    }
    for arg in &mut args {
        let prefix = if arg.starts_with("--name=") { Some("--name=") }
            else if arg.starts_with("--after=") { Some("--after=") }
            else { None };
        if let Some(prefix) = prefix {
            let value = &arg[prefix.len()..];
            if !value.starts_with("hex:") {
                let hex: String = value.as_bytes().iter().map(|b| format!("{b:02x}")).collect();
                *arg = format!("{prefix}hex:{hex}");
            }
        }
    }
    args
}

fn request(words: &[String], id: u64) -> Result<Request, String> {
    let method = words.first().map_or("sys.status", String::as_str);
    let alias=method.strip_prefix("rtest.").map(|name|format!("test.{name}"));
    let method=alias.as_deref().unwrap_or(method);
    let method = if method.contains('.') {
        method.to_owned()
    } else {
        format!("sys.{method}")
    };
    let (method, schema) = match schema_for_method(&method) {
        Ok(schema) => (method, schema),
        Err(err) => {
            let normalized = method
                .split_once('.')
                .filter(|(_, rest)| rest.contains('.'))
                .map(|(svc, rest)| format!("{svc}.{}", rest.replace('.', "_")));
            if let Some(norm) = normalized {
                let schema = schema_for_method(&norm)?;
                (norm, schema)
            } else {
                return Err(err);
            }
        }
    };
    if method.starts_with("disc.relay_") {
        validate_relay_args(&method, words.get(1..).unwrap_or_default(), &schema)?;
    }
    if method == "transport.set" {
        // The shared argv parser tolerates unknown fields. For transport
        // patches, dropping an old selector would acknowledge the wrong intent.
        let m = schema
            .method("transport.set")
            .ok_or("invalid transport catalog")?;
        if words.len() < 2 {
            return Err("transport.set needs at least one setting".into());
        }
        for word in &words[1..] {
            if let Some(option) = word.strip_prefix("--") {
                let key = option.split('=').next().unwrap_or(option);
                if !m.fields.contains_key(key) {
                    return Err(format!("unsupported transport.set option --{key}"));
                }
            }
        }
    }
    let args = filename_args(&method, words.get(1..).unwrap_or_default());
    let mut record = schema
        .parse_argv(&method, &args)
        .map_err(|e| e.to_string())?;
    record.id = Some(Value::from(id));
    let bytes = schema.encode_request(&record).map_err(|e| e.to_string())?;
    let decoded = decode(&bytes)?;
    Ok(Request {
        component: decoded["13"].as_u64().ok_or("missing component")?,
        method: decoded["2"].as_u64().ok_or("missing method")?,
        bytes,
        id,
    })
}

fn validate_relay_args(
    method: &str,
    words: &[String],
    schema: &TaggedSchema,
) -> Result<(), String> {
    let required: &[&str] = match method {
        "disc.relay_create" => &["transport", "dest", "rewritten_dcid"],
        "disc.relay_add" | "disc.relay_remove_hop" => {
            &["dcid", "transport", "dest", "rewritten_dcid"]
        }
        "disc.relay_get" | "disc.relay_remove" => &["dcid"],
        "disc.relay_list" => &[],
        "disc.relay_set_idle" => &["dcid", "idle_ms"],
        _ => return Err(format!("unknown relay command {method}")),
    };
    let m = schema
        .method(method)
        .ok_or_else(|| format!("missing xip-disc schema for {method}"))?;
    let mut seen = std::collections::BTreeSet::new();
    let mut i = 0;
    while i < words.len() {
        let word = &words[i];
        let (key, val) = if let Some(opt) = word.strip_prefix("--") {
            if let Some(pair) = opt.split_once('=') {
                pair
            } else {
                i += 1;
                let next = words
                    .get(i)
                    .ok_or_else(|| format!("missing value for --{opt}"))?;
                (opt, next.as_str())
            }
        } else if let Some(pair) = word.split_once('=') {
            pair
        } else {
            return Err(format!("invalid relay argument {word:?}"));
        };
        if !m.fields.contains_key(key) || !seen.insert(key.to_owned()) {
            return Err(format!("unknown or duplicate relay field {key}"));
        }
        if key == "transport" && (val.is_empty() || val.len() > 15 || val.contains('\0') || val == "relay") {
            return Err("invalid transport name".into());
        }
        if matches!(key, "dcid" | "rewritten_dcid") {
            let clean = val.strip_prefix("hex:").unwrap_or(val);
            if clean.is_empty() || clean.len() % 2 != 0 || clean.len() / 2 > 20 || !clean.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err("DCID must contain 1..20 hex bytes".into());
            }
        }
        i += 1;
    }
    for req in required {
        if !seen.contains(*req) {
            return Err(format!("{method} requires --{req}"));
        }
    }
    Ok(())
}

/// Render raw FVal2 bytes as UTF-8 text when printable, or `"hex:..."` otherwise.
fn bytes_to_json(b: &[u8]) -> Value {
    let is_printable = !b
        .iter()
        .any(|&c| (c < 0x20 && !matches!(c, b'\t' | b'\n' | b'\r')) || c == 0x7f);
    if is_printable {
        if let Ok(s) = std::str::from_utf8(b) {
            return Value::from(s);
        }
    }
    Value::from(format!(
        "hex:{}",
        b.iter().map(|b| format!("{b:02x}")).collect::<String>()
    ))
}

/// Extract raw wire bytes from a decoded JSON string value (`"hex:..."` or printable UTF-8).
pub(crate) fn decode_bytes_field(v: &Value) -> Result<Vec<u8>, String> {
    let s = v.as_str().ok_or("expected bytes or text string")?;
    if let Some(hex) = s.strip_prefix("hex:") {
        if hex.len() % 2 != 0 {
            return Err("odd hex byte length".into());
        }
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).map_err(|_| "invalid hex".into()))
            .collect()
    } else {
        Ok(s.as_bytes().to_vec())
    }
}

/// Keep unknown/nested response fields structured, without guessing names from request fields.
fn value(d: &mut fval::wire::Decoder<'_>, depth: usize) -> Result<Value, String> {
    use fval::wire::Token;
    if depth > 32 {
        return Err("FVal response nesting exceeds 32".into());
    }
    let err = |e: fval::Error| e.to_string();
    Ok(match d.next().map_err(err)? {
        Token::Uint(v) => Value::from(v),
        Token::Neg(v) => Value::from(v),
        Token::F32(v) => serde_json::Number::from_f64(f64::from(v))
            .map(Value::Number)
            .ok_or("non-finite float")?,
        Token::F64(v) => serde_json::Number::from_f64(v)
            .map(Value::Number)
            .ok_or("non-finite float")?,
        Token::Bool(b) => Value::from(b),
        Token::None => Value::Null,
        Token::Bytes(b) => bytes_to_json(b),
        Token::BeginChunkedBytes => {
            let mut raw = Vec::new();
            while let Some(chunk) = d.next_chunk().map_err(err)? {
                raw.extend_from_slice(chunk);
            }
            bytes_to_json(&raw)
        }
        Token::BeginList | Token::BeginSet => {
            let mut out = Vec::new();
            while !d.consume_break() {
                out.push(value(d, depth + 1)?);
            }
            Value::Array(out)
        }
        Token::BeginMap | Token::BeginTagged => {
            let mut out = serde_json::Map::new();
            while !d.consume_break() {
                let key = match d.next().map_err(err)? {
                    Token::Uint(k) => k.to_string(),
                    Token::Bytes(b) => std::str::from_utf8(b)
                        .map_err(|_| "non-UTF-8 map key")?
                        .to_owned(),
                    other => return Err(format!("unsupported map key {other:?}")),
                };
                if out.insert(key, value(d, depth + 1)?).is_some() {
                    return Err("duplicate map key".into());
                }
            }
            Value::Object(out)
        }
        kind => return Err(format!("unsupported response token {kind:?}")),
    })
}
pub(crate) fn decode(bytes: &[u8]) -> Result<Value, String> {
    let mut d = fval::wire::Decoder::new(bytes);
    let v = value(&mut d, 0)?;
    if !d.is_finished() {
        return Err("trailing bytes in wire record".into());
    }
    Ok(v)
}

fn diagnostic(bytes: &[u8]) -> Result<Value,String> {
    let mut record=decode(bytes)?;
    if record["0"].as_u64()==Some(3) {
        if let Ok(data)=decode_bytes_field(&record["3"]) {
            if let Ok(text)=String::from_utf8(data) {
                if let Some(object)=record.as_object_mut(){object.insert("message".into(),text.into());}
            }
        }
    }
    Ok(record)
}

fn response(
    reader: &mut Reader,
    bytes: &[u8],
    port: u32,
    request: &Request,
) -> Result<Option<Value>, String> {
    for event in reader.feed(bytes) {
        let Event::Record(from, bytes) = event else {
            continue;
        };
        if from != port {
            continue;
        }
        // the device answers with a 0x444d0002 long packet around the envelope
        let Some(envelope) = unwrap_answer(&bytes) else { continue };
        let Ok(v) = decode(envelope) else { continue };
        // FVal 1.0 replies omit component/cid/method; match correlation id and reject request-shaped frames.
        if v["3"].as_u64() != Some(request.id)
            || v.get("2").is_some()
            || v.get("13").is_some()
            || (v.get("6").is_none() && v.get("7").is_none())
        {
            continue;
        }
        if let Some(error) = v.get("7") {
            return Err(format!(
                "native method {}.{} failed: {error}",
                request.component, request.method
            ));
        }
        let result = v
            .get("6")
            .ok_or("correlated response has no result or error")?;
        return Ok(Some(
            json!({"component":request.component,"method":request.method,"id":request.id,"result":result}),
        ));
    }
    // Native platform boot/log text is not a console response. Discard it here;
    // --watch remains the explicit way to inspect those diagnostics.
    reader.take_text();
    Ok(None)
}

/// Native C Main operations use the same target/method form as other CLI calls.
pub(crate) fn is_native(method: &str) -> bool {
    matches!(method,"wake"|"sleep"|"nv"|"watch"|"transport.set") || ["files.","berry.","wasm3.","sys.","nan.","wifi.","ble.","disc.","quic.","mux.","qlink.","quic2.","lora.","hw.","rtest.","test."].iter().any(|p|method.starts_with(p))
}
fn native_words(words: &[String]) -> Result<Vec<String>,String> {
    match words.first().map(String::as_str) {
        Some("wake") if words.len()==2=>{
            let peer=crate::device::load_device(&words[1])?;
            let mac=peer.mac.ok_or("peer record has no radio MAC")?;
            Ok(vec!["nan.wake".into(),format!("--target=hex:{}",mac.iter().map(|b|format!("{b:02x}")).collect::<String>()),"--kind=6".into(),"--now=true".into()])
        },
        Some("sleep")=>{let mut out=vec!["nan.sleepy".into(),"--enabled=true".into(),"--immediate=true".into()];out.extend_from_slice(&words[1..]);Ok(out)},
        Some("nv")=>{
            if words.len()!=2 {return Err("usage: dmesh-cli DEVICE nv KEY[=VALUE]".into());}
            let (key,value)=words[1].split_once('=').map_or((words[1].as_str(),None),|(k,v)|(k,Some(v)));
            if key.is_empty() {return Err("NV key is empty".into());}
            let mut out=vec!["sys.nv".into(),format!("--key={key}")];
            if let Some(value)=value {out.push(format!("--value=hex:{}",value.as_bytes().iter().map(|b|format!("{b:02x}")).collect::<String>()));}
            Ok(out)
        },
        _=>Ok(words.to_vec()),
    }
}
pub(crate) fn report(bytes: &[u8]) -> Result<Value, String> {
    let resolved = crate::schema::resolve_service_catalog("xip-nan").map_err(|e| e.to_string())?;
    let m = resolved
        .catalog
        .method("nan.report")
        .ok_or("generated nan.report schema is missing")?;
    let raw = decode(bytes)?;
    let kind = raw["1"].as_u64().ok_or("report has no kind")?;
    let event = match kind {
        0 => "nan.dw0",
        1 => "nan.pub",
        2 => "nan.sub",
        3 => "nan.followup",
        4 => "nan.now",
        _ => return Err("unknown NAN report".into()),
    };
    let mut out = serde_json::Map::new();
    out.insert("event".into(), json!(event));
    for (name, field) in &m.response_fields {
        if name == "kind" {
            continue;
        }
        if let Some(value) = raw.get(field.tag.to_string()) {
            out.insert(name.clone(), value.clone());
        }
    }
    Ok(Value::Object(out))
}
fn watch(owner: &mut UartPort, duration: Option<Duration>) -> Result<(),String> {
    let mut reader=Reader::default();
    let until=duration.map(|d|Instant::now()+d);
    while until.is_none_or(|deadline|Instant::now()<deadline) {
        let bytes=owner.read_raw_nonblocking().map_err(|e|e.to_string())?;
        for event in reader.feed(&bytes) {
            match event {
                Event::Record(1,data)=>{if let Ok(value)=diagnostic(&data){println!("{value}");}},
                Event::Record(PORT_NAN_REPORT,data)=>{if let Ok(report)=report(&data){println!("{report}");}},
                _=>{}
            }
        }
        let text=reader.take_text();
        if !text.is_empty() {eprint!("{}",String::from_utf8_lossy(&text));}
        if bytes.is_empty() {std::thread::sleep(Duration::from_millis(5));}
    }
    Ok(())
}
pub(crate) fn run_native(arguments: &[String]) -> Result<(),String> {
    if arguments.iter().any(|a|a=="--via" || a.starts_with("--via=")) {
        let mut words=Vec::new();let mut via=None;let mut baud=None;let mut i=1;
        while i<arguments.len() {
            let a=&arguments[i];
            if a=="--via" {i+=1;via=Some(crate::via::Via::parse(arguments.get(i).ok_or("missing --via")?)?);}
            else if let Some(v)=a.strip_prefix("--via=") {via=Some(crate::via::Via::parse(v)?);}
            else if a=="--baud" {i+=1;baud=Some(arguments.get(i).ok_or("missing baud")?.parse::<u32>().map_err(|e|e.to_string())?);}
            else {words.push(a.clone());} i+=1;
        }
        let req=request(&native_words(&words)?,crate::client::fresh_request_id()&i64::MAX as u64)?;
        let bytes=via.unwrap().exchange(baud,&wrap_request(&req.bytes))?;
        let framed=encode_record(PORT_QUIC,&bytes);
        let result=response(&mut Reader::default(),&framed,PORT_QUIC,&req)?.ok_or("uncorrelated circuit response")?;
        crate::inventory::Inventory::from_env()?.observe_native(&result,"")?;
        println!("{}",serde_json::to_string(&result).map_err(|e|e.to_string())?);return Ok(());
    }
    let target=arguments.first().ok_or("missing device")?;
    if target.starts_with("udp://") {
        let words=native_words(&arguments[1..])?;
        let req=request(&words,crate::client::fresh_request_id()&i64::MAX as u64)?;
        return run_udp(target,&req);
    }
    let (path,default_baud)=if target.starts_with('/') {(target.clone(),None)} else {
        let profile=crate::device::load_device(target)?;
        (profile.serial_path()?.ok_or_else(||format!("device {target:?} has no UART companion path"))?.display().to_string(),profile.uart_baud)
    };
    let mut words=Vec::new();let mut baud=default_baud;let mut i=1;
    while i<arguments.len() {
        if arguments[i]=="--baud" {i+=1;baud=Some(arguments.get(i).ok_or("missing --baud")?.parse::<u32>().map_err(|e|e.to_string())?);}
        else {words.push(arguments[i].clone());}
        i+=1;
    }
    let waking=words.as_slice()==["wake"];
    let watching=words.as_slice()==["watch"];
    let words=native_words(&words)?;
    // Encode/validate before touching the physical port.
    let req=if waking || watching {None} else {Some(request(&words,crate::client::fresh_request_id())?)};
    let mut owner = if watching {
        UartPort::open(&path, baud).map_err(|e| e.to_string())?
    } else {
        UartPort::open_ensuring_baud(&path, baud).map_err(|e| e.to_string())?
    };
    if watching {return watch(&mut owner,None);}
    owner.wake_blocking().map_err(|e| e.to_string())?;
    let Some(req)=req else {println!("{}",json!({"awake":true}));return Ok(());};
    run_request(&mut owner,PORT_QUIC,&req,Duration::from_secs(6),&path)
}
fn run_udp(target:&str,request:&Request)->Result<(),String>{
    let peer=crate::client::parse_udp_peer(target)?;
    let socket=std::net::UdpSocket::bind(quic_link::wildcard_bind(peer,0)).map_err(|e|e.to_string())?;
    socket.connect(peer).map_err(|e|e.to_string())?;
    socket.set_read_timeout(Some(Duration::from_secs(6))).map_err(|e|e.to_string())?;
    let packet=wrap_request(&request.bytes);let mut reader=Reader::default();let mut buf=[0u8;1704];
    for _ in 0..3 {
        socket.send(&packet).map_err(|e|e.to_string())?;
        loop {match socket.recv(&mut buf){
            Ok(n)=>if let Some(answer)=response(&mut reader,&encode_record(PORT_QUIC,&buf[..n]),PORT_QUIC,request)? {crate::inventory::Inventory::from_env()?.observe_native(&answer,&peer.to_string())?;println!("{answer}");return Ok(())},
            Err(e) if matches!(e.kind(),std::io::ErrorKind::WouldBlock|std::io::ErrorKind::TimedOut)=>break,
            Err(e)=>return Err(e.to_string()),
        }}
    }
    Err(format!("native method {}.{} did not reply",request.component,request.method))
}
fn run_request(owner:&mut UartPort,port:u32,request:&Request,timeout:Duration,endpoint:&str)->Result<(),String>{
    let answer=request_reply(owner,port,request,timeout,endpoint)?;println!("{answer}");Ok(())
}
pub(crate) fn query_serial(path:&str,method:&str)->Result<Value,String>{query_serial_args(path,&[method.into()])}
pub(crate) fn query_serial_args(path:&str,words:&[String])->Result<Value,String>{
    let req=request(words,crate::client::fresh_request_id())?;
    let mut owner=UartPort::open(path,None).map_err(|e|e.to_string())?;
    owner.wake_blocking().map_err(|e|e.to_string())?;
    request_reply(&mut owner,PORT_QUIC,&req,Duration::from_secs(6),path)
}
fn request_reply(owner: &mut UartPort, port: u32, request: &Request, timeout: Duration, endpoint:&str) -> Result<Value,String> {
    owner.write_all_blocking(&encode_record(port,&wrap_request(&request.bytes))).map_err(|e|e.to_string())?;
    let mut reader=Reader::default();let end=Instant::now()+timeout;
    while Instant::now()<end {
        let chunk=owner.read_raw_nonblocking().map_err(|e|e.to_string())?;
        if let Some(answer)=response(&mut reader,&chunk,port,request)? {crate::inventory::Inventory::from_env()?.observe_native(&answer,endpoint)?;return Ok(answer);}
        if chunk.is_empty() {std::thread::sleep(Duration::from_millis(5));}
    }
    Err(format!("native method {}.{} did not reply",request.component,request.method))
}

pub(crate) fn run(arguments: &[String]) -> Result<(), String> {
    let path=arguments.get(1).ok_or("usage: dmesh-cli console SERIAL [sys.status|METHOD] [--field=value ...] [--port PPP_PORT (default 247, the QUIC port)] [--seconds N]")?;
    let (mut words, mut port, mut seconds) = (Vec::new(), PORT_QUIC, 6.0f64);
    let mut i = 2;
    while i < arguments.len() {
        match arguments[i].as_str() {
            "--port" => {
                i += 1;
                port = arguments
                    .get(i)
                    .ok_or("--port needs a value")?
                    .parse::<u32>()
                    .map_err(|e| e.to_string())?;
            }
            "--seconds" => {
                i += 1;
                seconds = arguments
                    .get(i)
                    .ok_or("--seconds needs a value")?
                    .parse::<f64>()
                    .map_err(|e| e.to_string())?;
            }
            word => words.push(word.to_owned()),
        }
        i += 1;
    }
    if port > 255 {
        return Err("--port must be 0..255".into());
    }
    if !seconds.is_finite() || seconds <= 0.0 || seconds > 300.0 {
        return Err("--seconds must be greater than zero and at most 300".into());
    }
    if words.as_slice()==["watch"] {
        let mut owner=UartPort::open(path,None).map_err(|e|e.to_string())?;
        return watch(&mut owner,Some(Duration::from_secs_f64(seconds)));
    }
    let request = request(&words, crate::client::fresh_request_id())?;
    if path.starts_with("udp://") {return run_udp(path,&request);}
    let mut owner = UartPort::open(path,None).map_err(|e| e.to_string())?;
    owner.wake_blocking().map_err(|e| e.to_string())?;
    run_request(&mut owner,port,&request,Duration::from_secs_f64(seconds),path)
}

#[cfg(test)]
pub(crate) fn set_test_schema_dir() {
    unsafe {
        std::env::set_var("MESH_SCHEMA_DIR", concat!(env!("CARGO_MANIFEST_DIR"), "/../../target/schemas"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn structured_panic_is_rendered_on_host() {
        let mut e = fval::wire::Encoder::to_vec();
        e.begin_map().unwrap();
        e.u64(0).unwrap(); e.u64(3).unwrap();
        e.u64(1).unwrap(); e.bytes(b"panic").unwrap();
        e.u64(2).unwrap(); e.bytes(b"ptest").unwrap();
        e.u64(3).unwrap(); e.bytes(b"intentional failure").unwrap();
        e.end().unwrap();
        let value=diagnostic(&e.finish_vec()).unwrap();
        assert_eq!(value["2"],"ptest");assert_eq!(value["message"],"intentional failure");
    }
    #[test]
    fn set_tuning_encodes_power_as_a_number() {
        let req=request(&["wifi.set_tuning".into(),"--power=2".into()],7).unwrap();
        let v=decode(&req.bytes).unwrap();
        println!("set_tuning wire: {}", serde_json::to_string(&v).unwrap());
        assert_eq!(v["5"]["12"], 2, "power must arrive as numeric tag 12");
        let req=request(&["wifi.set_tuning".into(),"--power=1".into(),"--rx_ba=9".into(),"--lr=1".into()],8).unwrap();
        let v=decode(&req.bytes).unwrap();
        println!("combined wire: {}", serde_json::to_string(&v).unwrap());
        let req=request(&["nan.tune".into(),"--power=2".into()],9).unwrap();
        let v=decode(&req.bytes).unwrap();
        println!("nan.tune wire: {}", serde_json::to_string(&v).unwrap());
        assert_eq!(v["13"], 46);
        assert_eq!(v["2"], 16);
    }
    #[test]
    fn native_wifi_preserves_numeric_strings_and_boolean_intent() {
        let req=request(&["wifi.set".into(),"--radio=true".into(),
            "--sta=true".into(),"--now=false".into(),"--sta_ssid=00123".into(),
            "--sta_psk=0123456789".into()],1).unwrap();
        let v=decode(&req.bytes).unwrap();
        assert_eq!(v["5"]["6"],"00123");
        assert_eq!(v["5"]["7"],"0123456789");
        assert_eq!(v["5"]["2"],true);
        assert_eq!(v["5"]["10"],false);
    }
    #[test]
    fn direct_files_and_stored_programs_use_runtime_component_ids() {
        let req=request(&["files.file.put".into(),"--name=hex:636667".into(),"--data=hex:0001".into()],11).unwrap();
        let v=decode(&req.bytes).unwrap();assert_eq!(v["13"],15);assert_eq!(v["2"],18);assert_eq!(v["5"]["13"],"hex:0001");
        for (name,component) in [("berry.eval_file",50),("wasm3.run_file",51)] {
            assert!(is_native(name));let req=request(&[name.into(),"--name=hex:70726f67".into()],12).unwrap();
            let v=decode(&req.bytes).unwrap();assert_eq!(v["13"],component);assert_eq!(v["2"],2);
        }
    }
    #[test]
    fn filenames_accept_plain_text_and_explicit_binary_names() {
        for (method,name,hex) in [("files.file.get","cfg","636667"),("berry.eval_file","berry","6265727279"),("wasm3.run_file","wasm","7761736d"),("files.file.get","deadbeef","6465616462656566"),("files.file.get","é","c3a9")] {
            let plain=request(&[method.into(),format!("--name={name}")],13).unwrap();
            let binary=request(&[method.into(),format!("--name=hex:{hex}")],13).unwrap();
            assert_eq!(plain.bytes,binary.bytes);
        }
        let a=request(&["files.file.list".into(),"--after=cfg".into()],14).unwrap();
        assert_eq!(decode_bytes_field(&decode(&a.bytes).unwrap()["5"]["1"]).unwrap(), b"cfg");
    }
    #[test]
    fn native_transport_uses_current_runtime_wire_tags() {
        let req=request(&["transport.set".into(),"--sta=0".into(),"--uart=1".into(),"--nan_dw_interval=8".into()],1).unwrap();
        let v=decode(&req.bytes).unwrap();
        assert_eq!((req.component,req.method),(1,4));
        assert_eq!(v["5"]["18"],1);assert_eq!(v["5"]["14"],8);assert_eq!(v["5"]["1"],0);
        assert!(request(&["transport.set".into(),"--mode=6".into()],2).is_err());
        assert!(request(&["transport.set".into(),"--wake_target=hex:001122334455".into()],3).is_err());
    }
    #[test]
    fn power_methods_belong_to_nan_in_the_public_catalog() {
        for (name,method) in [("nan.powerinfo",13),("nan.powersleep",14),("nan.dump_locks",15)] {
            let req=request(&[name.into()],1).unwrap();
            assert_eq!((req.component,req.method),(46,method));
        }
        assert!(!is_native("power.info"));assert!(!is_native("power.sleep"));
    }
    #[test]
    fn system_diagnostics_have_one_owner_and_retired_names_are_absent() {
        for (name,method) in [("sys.heap",1),("sys.heap_dump",2),("sys.dump_tasks",3)] {
            let req=request(&[name.into()],1).unwrap();assert_eq!((req.component,req.method),(49,method));
        }
        assert!(request(&["nan.dump_tasks".into()],1).is_err());
        assert!(request(&["console.heap".into()],1).is_err());
        assert!(request(&["console.status".into()],1).is_err());
    }
    #[test]
    fn periodic_reports_decode_to_user_facing_fields() {
        let bytes=[0xf4,1,0,2,0x83,1,2,3,3,9,4,18,5,0xfa,0xff];
        let value=report(&bytes).unwrap();
        assert_eq!(value["event"],"nan.dw0");assert_eq!(value["cluster"],"hex:010203");
        assert_eq!(value["first_rx_ms"],9);assert_eq!(value["sync_ms"],18);assert_eq!(value["now_cluster"],true);
    }
    #[test]
    fn shortcuts_need_no_console_port_or_timing_arguments() {
        let req=request(&native_words(&["sleep".into()]).unwrap(),1).unwrap();
        let v=decode(&req.bytes).unwrap();assert_eq!(v["5"]["1"],true);assert_eq!(v["5"]["4"],true);
        assert!(v["5"].get("3").is_none());
        let req=request(&native_words(&["nv".into(),"cadence=8".into()]).unwrap(),2).unwrap();
        let v=decode(&req.bytes).unwrap();assert_eq!(v["5"]["1"],"cadence");assert_eq!(decode_bytes_field(&v["5"]["2"]).unwrap(),b"8");
        assert!(is_native("nan.status"));assert!(is_native("wake"));assert!(!is_native("probe.handler"));
    }
    #[test]
    fn native_commands_encode_bytes_and_numeric_envelopes() {
        let req = request(
            &[
                "sys.start".into(),
                "--name=flash".into(),
                "--request=hex:756e7369676e6564".into(),
            ],
            0x1_0000_0042,
        )
        .unwrap();
        let v = decode(&req.bytes).unwrap();
        assert_eq!(
            (v["13"].as_u64(), v["2"].as_u64(), v["3"].as_u64()),
            (Some(49), Some(6), Some(0x1_0000_0042))
        );
        assert_eq!(v["5"]["1"], "flash");
        assert_eq!(decode_bytes_field(&v["5"]["2"]).unwrap(), b"unsigned");
        let v = decode(&request(&["nan.set_announce".into(), "--record=hex:007e7d".into()], 9).unwrap().bytes).unwrap();
        assert_eq!((v["13"].as_u64(), v["2"].as_u64()), (Some(46),Some(11)));
        assert_eq!(v["5"]["1"], "hex:007e7d");
        let v = decode(&request(&["disc.publish".into(), "--refresh=true".into()], 10).unwrap().bytes).unwrap();
        assert_eq!((v["13"].as_u64(), v["2"].as_u64()), (Some(47),Some(2)));
        assert_eq!(v["5"]["1"], true);
        assert_eq!(request(&[], 1).unwrap().method, 5);
        assert!(request(&["parse".into()], 1).is_err());
        assert!(request(&["render".into()], 1).is_err());
        let pos = decode(&request(&["start".into(), "flash".into()], 1).unwrap().bytes).unwrap();
        assert_eq!(
            (pos["13"].as_u64(), pos["2"].as_u64(), pos["5"]["1"].as_str()),
            (Some(49), Some(6), Some("flash"))
        );
        assert!(request(&["start".into(), "flash".into(), "extra".into()], 1).is_err());
    }
    fn reply(id: u64, error: bool) -> Vec<u8> {
        let mut e = fval::wire::Encoder::to_vec();
        e.begin_tagged().unwrap();
        e.u64(3).unwrap(); e.u64(id).unwrap();
        if error {
            e.u64(7).unwrap(); e.i64(-2).unwrap();
        } else {
            e.u64(6).unwrap();
            e.begin_tagged().unwrap();
            e.u64(4).unwrap();
            e.begin_list().unwrap();
            e.begin_tagged().unwrap();
            e.u64(1).unwrap(); e.bytes(b"nan").unwrap();
            e.u64(5).unwrap(); e.u64(3).unwrap();
            e.u64(6).unwrap(); e.i64(-43).unwrap();
            e.u64(8).unwrap(); e.bytes(&[2, 0, 0x7e, 0x7d, 0, 1]).unwrap();
            e.end().unwrap();
            e.end().unwrap();
            e.end().unwrap();
        }
        e.end().unwrap();
        e.finish_vec()
    }
    /// What the device sends back for a request: the reply envelope in a 0x444d0002 long packet, our CIDs swapped.
    fn answer(envelope: Vec<u8>) -> Vec<u8> {
        uart_codec::long_packet(uart_codec::VERSION_CBOR, &[2], &[1], &envelope)
    }
    #[test]
    fn native_response_matches_port_component_method_and_full_id() {
        let req = request(&[], 0x1_0000_0042).unwrap();
        let mut r = Reader::default();
        // Wrong port and wrong correlation id are ignored.
        for (port, id) in [(2, req.id), (1, 0x42)] {
            assert!(
                response(
                    &mut r,
                    &encode_record(port, &answer(reply(id, false))),
                    1,
                    &req
                )
                .unwrap()
                .is_none()
            );
        }
        // A request-shaped packet carrying method/cid is never accepted as a reply.
        let mut req_shaped = fval::wire::Encoder::to_vec();
        req_shaped.begin_tagged().unwrap();
        req_shaped.u64(2).unwrap(); req_shaped.u64(req.method).unwrap();
        req_shaped.u64(3).unwrap(); req_shaped.u64(req.id).unwrap();
        req_shaped.u64(6).unwrap(); req_shaped.begin_tagged().unwrap(); req_shaped.end().unwrap();
        req_shaped.u64(13).unwrap(); req_shaped.u64(req.component).unwrap();
        req_shaped.end().unwrap();
        assert!(
            response(&mut r, &encode_record(1, &answer(req_shaped.finish_vec())), 1, &req)
                .unwrap()
                .is_none()
        );
        assert!(response(&mut r, b"status\n", 1, &req).unwrap().is_none());
        let wire = encode_record(1, &answer(reply(req.id, false)));
        let middle = wire.len() / 2;
        assert!(
            response(&mut r, &wire[..middle], 1, &req)
                .unwrap()
                .is_none()
        );
        let v = response(&mut r, &wire[middle..], 1, &req).unwrap().unwrap();
        assert_eq!(v["result"]["4"][0]["1"], "nan");
        assert_eq!(v["result"]["4"][0]["5"], 3);
        assert_eq!(v["result"]["4"][0]["6"], -43);
        assert_eq!(v["result"]["4"][0]["8"], "hex:02007e7d0001");
        assert!(
            response(
                &mut r,
                &encode_record(1, &answer(reply(req.id, true))),
                1,
                &req
            )
            .unwrap_err()
            .contains("-2")
        );
    }

    #[test]
    fn relay_commands_encode_typed_cbor_through_shared_xip_disc_schema() {
        let req = request(
            &[
                "disc.relay_create".into(),
                "--transport=espnow".into(),
                "--dest=84:0d:8e:07:41:70".into(),
                "--rewritten_dcid=03".into(),
                "--idle_ms=1000".into(),
            ],
            9,
        )
        .unwrap();
        assert_eq!(req.component, 47);
        assert_eq!(req.method, 3);
        let v = decode(&req.bytes).unwrap();
        assert_eq!(v["13"], 47);
        assert_eq!(v["2"], 3);
        assert_eq!(v["5"]["2"], "espnow");
        assert_eq!(v["5"]["3"], "hex:840d8e074170");
        assert_eq!(v["5"]["4"], "hex:03");
        assert_eq!(v["5"]["7"], 1000);

        // Two-token flags and UDP compact 22-byte address also work via shared schema.
        let udp_req = request(
            &[
                "disc.relay_create".into(),
                "--transport".into(),
                "udp".into(),
                "--dest".into(),
                "udp://127.0.0.1:5228".into(),
                "--rewritten_dcid".into(),
                "0a".into(),
            ],
            10,
        )
        .unwrap();
        let uv = decode(&udp_req.bytes).unwrap();
        assert_eq!(uv["5"]["3"].as_str().unwrap().len(), 4 + 44);

        // Unknown fields and missing required fields are rejected.
        assert!(request(&["disc.relay_create".into(), "--dcid=21".into()], 1).is_err());
        assert!(
            request(
                &[
                    "disc.relay_add".into(),
                    "--dcid=21".into(),
                    "--hops=[]".into(),
                ],
                1,
            )
            .is_err()
        );
    }
}
