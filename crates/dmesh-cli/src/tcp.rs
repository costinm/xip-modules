//! Direct module streams over TCP, without a QUIC or console module.
use std::{
    fs::File,
    io::{Read, Write},
    net::{TcpStream, ToSocketAddrs, UdpSocket},
    time::Duration,
};
fn flash_method(name: &str) -> Result<mesh::tagged::MethodSchema, String> {
    let resolved = crate::schema::resolve_service_catalog("xip-flash").map_err(|e| e.to_string())?;
    let entry = resolved
        .catalog
        .method(name)
        .or_else(|| {
            let norm = name
                .split_once('.')
                .filter(|(_, rest)| rest.contains('.'))
                .map(|(svc, rest)| format!("{svc}.{}", rest.replace('.', "_")))?;
            resolved.catalog.method(&norm)
        })
        .cloned()
        .ok_or_else(|| format!("unknown flash stream method {name}"))?;
    match entry.method {
        mesh::tagged::NameOrTag::Tag(m) if m >= 2 => Ok(entry),
        _ => Err(format!("unknown flash stream method {name}")),
    }
}
fn recovery_announcement(data: &[u8]) -> Option<serde_json::Value> {
    let mut d = fval::wire::Decoder::new(data);
    match d.next().ok()? {
        fval::wire::Token::BeginMap
        | fval::wire::Token::BeginTagged => {}
        _ => return None,
    }
    let (mut component, mut format, mut mac) = (None, None, None);
    let mut value = serde_json::Map::new();
    while !d.consume_break() {
        match d.u64().ok()? {
            0 => component = Some(d.u64().ok()?),
            1 => format = Some(d.u64().ok()?),
            2 => {
                value.insert("version".into(), u32::try_from(d.u64().ok()?).ok()?.into());
            }
            3 => {
                let b = d.bytes().ok()?;
                if b.len() != 6 {
                    return None;
                }
                mac = Some(
                    b.iter()
                        .map(|x| format!("{x:02x}"))
                        .collect::<Vec<_>>()
                        .join(":"),
                );
            }
            4 => {
                value.insert("port".into(), u16::try_from(d.u64().ok()?).ok()?.into());
            }
            5 => {
                let chip = match d.u64().ok()? {
                    1 => "esp32",
                    2 => "esp32s3",
                    3 => "esp32c6",
                    _ => return None,
                };
                value.insert("chip".into(), chip.into());
            }
            6 => {
                value.insert("role".into(), if d.bool().ok()? { "sta" } else { "ap" }.into());
            }
            7 => {
                value.insert("up".into(), d.u64().ok()?.into());
            }
            _ => d.skip().ok()?,
        }
    }
    if component != Some(44) || format != Some(1) || !d.is_finished() {
        return None;
    }
    value.insert("mac".into(),mac?.into());
    value.insert("mode".into(),"main".into());
    Some(value.into())
}
pub(crate) fn discover(target: &str) -> Result<(), String> {
    if target.starts_with("/dev/") {
        use uart_codec::host::UartPort;
        use uart_codec::{PortEvent as Event, PortFrameReader as Reader, encode_port_record as encode_record};
        let mut port = UartPort::open(target, None).map_err(|e| e.to_string())?;
        port.wake_blocking().map_err(|e| e.to_string())?;
        let mut next = std::time::Instant::now();
        let until = std::time::Instant::now() + Duration::from_secs(6);
        let mut reader = Reader::default();
        while std::time::Instant::now() < until {
            if std::time::Instant::now() >= next {
                port.write_all_blocking(&encode_record(250, b"discover"))
                    .map_err(|e| e.to_string())?;
                next = std::time::Instant::now() + Duration::from_millis(250);
            }
            let bytes = port.read_raw_nonblocking().map_err(|e| e.to_string())?;
            for event in reader.feed(&bytes) {
                if let Event::Record(250, data) = event {
                    if let Some(record) = recovery_announcement(&data) {
                        crate::inventory::Inventory::from_env()?.observe_recovery(&record, target)?;
                        println!("PPP port=250 {record}");
                        return Ok(());
                    }
                }
            }
            let text = reader.take_text();
            if !text.is_empty() {
                eprint!("{}", String::from_utf8_lossy(&text));
            }
            if bytes.is_empty() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        return Err("no recovery announcement over PPP port 250".into());
    }

    // An interface name actively discovers peers; a HOST:PORT probes one peer.
    let multicast = if target.contains(':') {
        None
    } else {
        Some(multicast_target(target)?)
    };
    let socket = UdpSocket::bind(if multicast.is_some() || target.starts_with('[') {
        "[::]:0"
    } else {
        "0.0.0.0:0"
    })
    .map_err(|e| e.to_string())?;
    socket
        .set_read_timeout(Some(Duration::from_millis(250)))
        .map_err(|e| e.to_string())?;
    let until = std::time::Instant::now() + Duration::from_secs(5);
    let mut buf = [0; 1024];
    while std::time::Instant::now() < until {
        if let Some(peer) = multicast {
            socket
                .send_to(b"discover", peer)
                .map_err(|e| e.to_string())?;
        } else {
            socket
                .send_to(b"discover", target)
                .map_err(|e| e.to_string())?;
        }
        let (n, src) = match socket.recv_from(&mut buf) {
            Ok(reply) => reply,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue
            }
            Err(e) => return Err(e.to_string()),
        };
        let Some(record) = recovery_announcement(&buf[..n]) else { continue; };
        crate::inventory::Inventory::from_env()?.observe_recovery(&record, &src.to_string())?;
        println!("source={src} {record}");
        return Ok(());
    }
    Err("no flash discovery reply within 5 seconds".into())
}

pub(crate) enum FlashStream {
    Tcp(TcpStream),
    Quic(crate::node_client::QuicFlashStream),
}
impl FlashStream {
    pub(crate) fn connect(endpoint: &str, wait: Duration) -> Result<Self, String> {
        if endpoint.starts_with("/dev/")
            || endpoint.starts_with("udp://")
            || endpoint.starts_with("via://")
        {
            return Ok(Self::Quic(crate::node_client::open_flash_stream(endpoint)?));
        }
        let address = endpoint
            .strip_prefix("tcp://")
            .ok_or("expected tcp://HOST:PORT or /dev/...")?;
        let mut last = None;
        let mut connected = None;
        let peers = address
            .to_socket_addrs()
            .map_err(|e| e.to_string())?
            .collect::<Vec<_>>();
        let deadline = std::time::Instant::now() + wait;
        loop {
            for peer in &peers {
                match TcpStream::connect_timeout(peer, Duration::from_secs(5)) {
                    Ok(stream) => {
                        connected = Some(stream);
                        break;
                    }
                    Err(error) => last = Some(error),
                }
            }
            if connected.is_some() || peers.is_empty() || std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        let stream = connected.ok_or_else(|| {
            format!(
                "TCP {address}: {}",
                last.map_or_else(|| "no resolved address".into(), |e| e.to_string())
            )
        })?;
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .map_err(|e| e.to_string())?;
        stream
            .set_write_timeout(Some(Duration::from_secs(60)))
            .map_err(|e| e.to_string())?;
        stream.set_nodelay(true).map_err(|e| e.to_string())?;
        Ok(Self::Tcp(stream))
    }
    pub(crate) fn write_header_fin(&mut self, data: &[u8]) -> Result<(), String> {
        match self {
            Self::Tcp(stream) => {
                stream.write_all(data).map_err(|e| e.to_string())?;
                self.shutdown_write()
            }
            Self::Quic(stream) => stream.write_all_and_finish(data),
        }
    }

    pub(crate) fn shutdown_write(&mut self) -> Result<(), String> {
        match self {
            Self::Tcp(stream) => stream
                .shutdown(std::net::Shutdown::Write)
                .map_err(|e| e.to_string()),
            Self::Quic(stream) => stream.shutdown_write(),
        }
    }
}
impl Read for FlashStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self {
            Self::Tcp(s) => s.read(buf),
            Self::Quic(s) => s.read(buf),
        }
    }
}
impl Write for FlashStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        match self {
            Self::Tcp(s) => s.write(buf),
            Self::Quic(s) => s.write(buf),
        }
    }
    fn flush(&mut self) -> std::io::Result<()> {
        match self {
            Self::Tcp(s) => s.flush(),
            Self::Quic(s) => s.flush(),
        }
    }
}

pub(crate) fn run(args: &[String]) -> Result<(), String> { run_mode(args,true) }
pub(crate) fn run_quiet(args: &[String]) -> Result<(), String> { run_mode(args,false) }
fn run_mode(args: &[String], report: bool) -> Result<(), String> {
    if args
        .get(1)
        .is_some_and(|m| matches!(m.as_str(), "flash.module.write" | "flash.runtime.write"))
    {
        run_image(args, Duration::ZERO, report)
    } else {
        run_wait(args, Duration::ZERO, report)
    }
}
fn run_image(args: &[String], wait: Duration, report: bool) -> Result<(), String> {
    // Image identity/version and operation id make a complete retransmission safe,
    // including when the commit succeeded but the response was lost.
    for attempt in 1..=3 {
        match run_wait(args, wait, report) {
            Ok(()) => return Ok(()),
            Err(error) => {
                let transport = error.starts_with("TCP ")
                    || error.starts_with("response header:")
                    || error.contains("Broken pipe")
                    || error.contains("Connection reset")
                    || error.contains("peer reset stream")
                    || error.contains("peer stopped reading stream")
                    || error.contains("open QUIC flash stream")
                    || error.contains("timed out");
                if !transport || attempt == 3 {
                    return Err(error);
                }
                if let Some(target) = args.first() {
                    crate::node_client::clear_cached_flash_session(target);
                }
                for (i, a) in args.iter().enumerate() {
                    if let Some(v) = a.strip_prefix("--via=") {
                        crate::node_client::clear_cached_flash_session(&format!("via://{v}"));
                    } else if a == "--via" {
                        if let Some(v) = args.get(i + 1) {
                            crate::node_client::clear_cached_flash_session(&format!("via://{v}"));
                        }
                    }
                }
                eprintln!(
                    "image transfer interrupted; retrying the same image operation ({attempt}/3)"
                );
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }
    unreachable!()
}
fn run_wait(args: &[String], wait: Duration, report: bool) -> Result<(), String> {
    let [target, operation, rest @ ..] = args else {
        return Err("usage: dmesh-cli tcp://HOST:5227 flash.METHOD [--name=NAME] [--input=PATH] [--output=PATH] [--size=N] [--operation_id=N] [--version=N]".into());
    };
    let entry = flash_method(operation)?;
    let method = match entry.method {
        mesh::tagged::NameOrTag::Tag(m) => m,
        _ => return Err("invalid method catalog".into()),
    };
    let properties = &entry.fields;
    let mut input = None;
    let mut output = None;
    let mut via = None;
    let mut chunk = 8192usize;
    let mut chunk_delay_ms=0u64;
    let mut fields = Vec::new();
    let mut idx = 0usize;
    while idx < rest.len() {
        let arg = &rest[idx];
        if arg == "--via" {
            idx += 1;
            via = Some(rest.get(idx).ok_or("missing --via value")?.as_str());
            idx += 1;
            continue;
        }
        let (k, v) = arg
            .strip_prefix("--")
            .and_then(|s| s.split_once('='))
            .ok_or("expected --field=value")?;
        match k {
            "input" => input = Some(v),
            "output" => output = Some(v),
            "via" => via = Some(v),
            "chunk" => chunk = v.parse().map_err(|_| "invalid chunk")?,
            "chunk-delay-ms" => chunk_delay_ms=v.parse().map_err(|_| "invalid chunk-delay-ms")?,
            _ => fields.push((k, v)),
        }
        idx += 1;
    }
    if chunk_delay_ms>1000 { return Err("chunk-delay-ms must be 0..1000".into()); }
    if chunk == 0 || chunk > 65536 {
        return Err("chunk must be 1..65536".into());
    }
    let mut file = input
        .map(File::open)
        .transpose()
        .map_err(|e| e.to_string())?;
    let auto_size = file
        .as_ref()
        .map(|f| f.metadata().map(|m| m.len()))
        .transpose()
        .map_err(|e| e.to_string())?;
    if let (Some(size), Some(actual)) = (
        fields.iter().find(|(k, _)| *k == "size").map(|(_, v)| *v),
        auto_size,
    ) {
        if size.parse::<u64>().map_err(|_| "invalid size")? != actual {
            return Err("size must equal the input file length".into());
        }
    }
    let add_size = auto_size.is_some() && !fields.iter().any(|(k, _)| *k == "size");
    if add_size && !properties.contains_key("size") {
        return Err(format!("{operation} has no stream body"));
    }
    enum EncVal {
        Bytes(Vec<u8>),
        Bool(bool),
        U64(u64),
    }
    let mut encoded_fields: Vec<(u64, EncVal)> = Vec::with_capacity(fields.len() + usize::from(add_size));
    for (k, v) in fields {
        let field = properties
            .get(k)
            .ok_or_else(|| format!("unknown field {k} for {operation}"))?;
        let tag = u64::from(field.tag);
        let val = match field.kind.as_deref() {
            Some("bytes" | "hex" | "mac") => {
                let bytes = if let Some(hex) = v.strip_prefix("hex:") {
                    if hex.len() % 2 != 0 {
                        return Err("odd hex byte string".into());
                    }
                    (0..hex.len())
                        .step_by(2)
                        .map(|i| {
                            hex.get(i..i + 2)
                                .and_then(|s| u8::from_str_radix(s, 16).ok())
                                .ok_or("invalid hex byte string")
                        })
                        .collect::<Result<Vec<_>, _>>()?
                } else {
                    v.as_bytes().to_vec()
                };
                EncVal::Bytes(bytes)
            }
            Some("text" | "string") => EncVal::Bytes(v.as_bytes().to_vec()),
            Some("bool") => EncVal::Bool(match v {
                "true" => true,
                "false" => false,
                _ => return Err(format!("{k} needs true or false")),
            }),
            Some("u32" | "u64" | "u16" | "u8" | "uint32" | "uint64" | "fixed32" | "fixed64" | "i32" | "i64" | "int32" | "int64") => EncVal::U64(
                v.parse()
                    .map_err(|_| format!("{k} needs an unsigned integer"))?,
            ),
            _ => return Err(format!("unsupported field type for {k}")),
        };
        encoded_fields.push((tag, val));
    }
    if add_size {
        let size_tag = properties
            .get("size")
            .map(|f| u64::from(f.tag))
            .unwrap_or(2);
        encoded_fields.push((size_tag, EncVal::U64(auto_size.unwrap())));
    }
    encoded_fields.sort_by_key(|(tag, _)| *tag);
    let mut e = fval::wire::Encoder::to_vec();
    e.begin_tagged().unwrap();
    e.u64(2).unwrap();
    e.u64(u64::from(method)).unwrap();
    e.u64(3).unwrap();
    e.u64(1).unwrap();
    e.u64(5).unwrap();
    e.begin_tagged().unwrap();
    for (tag, val) in encoded_fields {
        e.u64(tag).unwrap();
        match val {
            EncVal::Bytes(b) => e.bytes(&b).unwrap(),
            EncVal::Bool(b) => e.bool(b).unwrap(),
            EncVal::U64(n) => e.u64(n).unwrap(),
        }
    }
    e.end().unwrap();
    e.u64(13).unwrap();
    e.u64(44).unwrap();
    e.end().unwrap();
    let endpoint = via
        .map(|v| format!("via://{v}"))
        .unwrap_or_else(|| target.clone());
    let mut stream = FlashStream::connect(&endpoint, wait)?;
    let header_bytes = e.finish_vec();
    if file.is_none() {
        stream.write_header_fin(&header_bytes)?;
    } else {
        for b in header_bytes.chunks(chunk) {
            stream.write_all(b).map_err(|e| e.to_string())?;
        }
    }
    if matches!(stream, FlashStream::Quic(_)) && matches!(method, 13 | 14) && file.is_some() {
        stream.flush().map_err(|e| e.to_string())?;
        let pages = auto_size.unwrap_or(65536).div_ceil(65536).max(1);
        let erase_wait_ms = (pages * 550 + 250).min(15_000);
        std::thread::sleep(Duration::from_millis(erase_wait_ms));
    }
    let mut buf = vec![0; chunk];
    let mut sent = 0u64;
    if let Some(file) = file.as_mut() {
        loop {
            let n = file.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            stream.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            sent += n as u64;
            if chunk_delay_ms!=0 {std::thread::sleep(Duration::from_millis(chunk_delay_ms));}
        }
    }
    let header = mesh::wire::read_cbor_header_bytes_sync(&mut stream)
        .map_err(|e| format!("response header: {e}"))?
        .ok_or_else(|| "response header: unexpected eof".to_owned())?;
    if header.len() > 4096 {
        return Err("response metadata exceeds 4096 bytes".into());
    }
    let meta = crate::console::decode(&header)?;
    if let Some(error) = meta.get("7").and_then(|v| v.as_i64()).filter(|e| *e < 0) {
        return Err(format!("flash error {error}"));
    }
    let mut out = output
        .map(File::create)
        .transpose()
        .map_err(|e| e.to_string())?;
    let received = if let Some(out) = out.as_mut() {
        std::io::copy(&mut stream, out)
    } else {
        std::io::copy(&mut stream, &mut std::io::sink())
    }
    .map_err(|e| e.to_string())?;
    if method == 14 {
        crate::node_client::clear_cached_flash_session(&endpoint);
    }
    if method == 3 && meta.get("5").and_then(|v| v.as_u64()) != Some(received) {
        return Err(format!("truncated read: received {received}"));
    }
    let hex = header
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    if report {
    println!(
        "{}",
        serde_json::json!({"method":operation,"metadata":meta,"metadata_hex":hex,"sent":sent,"received":received})
    );
    }
    Ok(())
}

/// Passive recovery announcements prove the periodic multicast path.
pub(crate) fn listen(interface: &str, mac: Option<&str>) -> Result<(), String> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let name = std::ffi::CString::new(interface).map_err(|e| e.to_string())?;
    let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
    if index == 0 {
        return Err(format!("unknown interface {interface}"));
    }
    let raw = unsafe { libc::socket(libc::AF_INET6, libc::SOCK_DGRAM | libc::SOCK_CLOEXEC, 0) };
    if raw < 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    let yes = 1i32;
    if unsafe {
        libc::setsockopt(
            fd.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_REUSEADDR,
            (&yes as *const i32).cast(),
            4,
        )
    } < 0
    {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let mut address: libc::sockaddr_in6 = unsafe { std::mem::zeroed() };
    address.sin6_family = libc::AF_INET6 as u16;
    address.sin6_port = 5227u16.to_be();
    if unsafe {
        libc::bind(
            fd.as_raw_fd(),
            (&address as *const libc::sockaddr_in6).cast(),
            std::mem::size_of_val(&address) as _,
        )
    } < 0
    {
        return Err(std::io::Error::last_os_error().to_string());
    }
    let socket = UdpSocket::from(fd);
    socket
        .join_multicast_v6(&"ff02::5227".parse::<std::net::Ipv6Addr>().unwrap(), index)
        .map_err(|e| e.to_string())?;
    socket
        .set_read_timeout(Some(Duration::from_secs(12)))
        .map_err(|e| e.to_string())?;
    let mut buf = [0; 2048];
    let until = std::time::Instant::now() + Duration::from_secs(12);
    while std::time::Instant::now() < until {
        let (n, src) = socket.recv_from(&mut buf).map_err(|e| e.to_string())?;
        if let Some(record) = recovery_announcement(&buf[..n]) {
            if mac.is_none_or(|mac| record["mac"].as_str().is_some_and(|actual| actual.eq_ignore_ascii_case(mac))) {
                crate::inventory::Inventory::from_env()?.observe_recovery(&record, &src.to_string())?;
                println!("multicast source={src} {record}");
                return Ok(());
            }
        }
    }
    Err("no periodic recovery multicast announcement".into())
}

fn multicast_target(interface: &str) -> Result<std::net::SocketAddrV6, String> {
    let name = std::ffi::CString::new(interface).map_err(|e| e.to_string())?;
    let index = unsafe { libc::if_nametoindex(name.as_ptr()) };
    if index == 0 {
        return Err(format!("unknown network interface {interface}"));
    }
    Ok(std::net::SocketAddrV6::new(
        "ff02::5227".parse().unwrap(),
        5227,
        0,
        index,
    ))
}
#[cfg(test)]
mod discovery_tests {
    #[test]
    fn cbor_recovery_record_decodes_and_rejects_trailing_bytes() {
        let mut e = fval::wire::Encoder::to_vec();
        e.begin_map().unwrap();
        e.u64(0).unwrap(); e.u64(44).unwrap();
        e.u64(1).unwrap(); e.u64(1).unwrap();
        e.u64(2).unwrap(); e.u64(123).unwrap();
        e.u64(3).unwrap(); e.bytes(&[2, 0, 0, 0, 0, 1]).unwrap();
        e.u64(4).unwrap(); e.u64(5227).unwrap();
        e.u64(5).unwrap(); e.u64(3).unwrap();
        e.u64(6).unwrap(); e.bool(true).unwrap();
        e.u64(7).unwrap(); e.u64(99).unwrap();
        e.end().unwrap();
        let mut bytes = e.finish_vec();
        let value = super::recovery_announcement(&bytes).unwrap();
        assert_eq!(value["mac"], "02:00:00:00:00:01");
        assert_eq!(value["chip"], "esp32c6");
        assert_eq!(value["version"], 123);
        assert_eq!(value["role"], "sta");
        bytes.push(0);
        assert!(super::recovery_announcement(&bytes).is_none());
        assert!(super::recovery_announcement(&[0xf3, 0, 44, 0xff]).is_none());
    }
    #[test]
    fn active_probe_retries_while_the_device_is_starting() {
        let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        socket
            .set_read_timeout(Some(std::time::Duration::from_secs(2)))
            .unwrap();
        let address = socket.local_addr().unwrap();
        let peer = std::thread::spawn(move || {
            let mut buf = [0; 64];
            for attempt in 0..3 {
                let (n, source) = socket.recv_from(&mut buf).unwrap();
                assert_eq!(&buf[..n], b"discover");
                if attempt == 2 {
                    let mut e = fval::wire::Encoder::to_vec();
                    e.begin_map().unwrap();
                    e.u64(0).unwrap(); e.u64(44).unwrap();
                    e.u64(1).unwrap(); e.u64(1).unwrap();
                    e.u64(3).unwrap(); e.bytes(&[2, 0, 0, 0, 0, 1]).unwrap();
                    e.end().unwrap();
                    socket.send_to(&e.finish_vec(), source).unwrap();
                }
            }
        });
        super::discover(&address.to_string()).unwrap();
        peer.join().unwrap();
    }
    #[test]
    fn interface_probe_uses_scoped_loader_group() {
        let peer = super::multicast_target("lo").unwrap();
        assert_eq!(peer.ip().to_string(), "ff02::5227");
        assert_eq!(peer.port(), 5227);
        assert!(peer.scope_id() > 0);
        assert!(super::multicast_target("no-such-flash-interface").is_err());
    }
}

/// One serial owner watches logs, waits for the recovery response, then optionally
/// uploads over TCP while continuing to drain the same console.
pub(crate) fn wifi(args: &[String]) -> Result<(), String> {
    use uart_codec::host::UartPort;
    use uart_codec::{PortEvent as Event, PortFrameReader as Reader, encode_port_record as encode_record};
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let [target, operation, rest @ ..] = args else {
        return Err("expected SERIAL flash.wifi.join|info".into());
    };
    let split = rest.iter().position(|a| a == "--").unwrap_or(rest.len());
    let tail = rest.get(split + 1..).unwrap_or(&[]);
    if !tail.is_empty()
        && !matches!(
            tail[0].as_str(),
            "flash.module.write" | "flash.runtime.write"
        )
    {
        return Err("after -- use flash.module.write or flash.runtime.write".into());
    }
    let id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_micros() as u64;
    let request = wifi_request(operation, &rest[..split], id)?;
    let (serial, baud) = if target.starts_with('/') {
        (target.clone(), None)
    } else {
        let profile = crate::device::load_device(target)?;
        (
            profile
                .serial_path()?
                .ok_or("device has no serial path")?
                .display()
                .to_string(),
            profile.uart_baud,
        )
    };
    let mut port = UartPort::open_ensuring_baud(&serial, baud).map_err(|e| e.to_string())?;
    port.wake_blocking().map_err(|e| e.to_string())?;
    let mut reader = Reader::default();
    let deadline = std::time::Instant::now() + Duration::from_secs(75);
    let mut next = std::time::Instant::now();
    let method = if operation == "flash.wifi.join" {
        21
    } else {
        22
    };
    let result = loop {
        if std::time::Instant::now() >= deadline {
            return Err("no recovery Wi-Fi reply within 75 seconds".into());
        }
        if std::time::Instant::now() >= next {
            port.write_all_blocking(&encode_record(248, &[]))
                .map_err(|e| e.to_string())?;
            port.write_all_blocking(&encode_record(250, &request))
                .map_err(|e| e.to_string())?;
            next = std::time::Instant::now() + Duration::from_secs(1);
        }
        let bytes = port.read_raw_nonblocking().map_err(|e| e.to_string())?;
        let mut answer = None;
        for event in reader.feed(&bytes) {
            if let Event::Record(250, data) = event {
                if let Ok(v) = crate::console::decode(&data) {
                    if v["1"] == 44 && v["2"] == method && v["3"].as_u64() == Some(id) {
                        if let Some(error) = v.get("7") {
                            return Err(format!("recovery Wi-Fi error {error}"));
                        }
                        answer = v.get("6").cloned();
                    }
                }
            }
        }
        let text = reader.take_text();
        if !text.is_empty() {
            eprint!("{}", String::from_utf8_lossy(&text));
        }
        if let Some(result) = answer {
            break result;
        }
        if bytes.is_empty() {
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let info = wifi_result(&result)?;
    println!("{info}");
    if tail.is_empty() {
        return Ok(());
    }
    let tcp = info["tcp"]
        .as_str()
        .ok_or("station has no IP; join a network before uploading")?;
    let mut upload = vec![tcp.to_owned()];
    upload.extend_from_slice(tail);
    let done = Arc::new(AtomicBool::new(false));
    let stop = done.clone();
    let logs = std::thread::spawn(move || {
        let mut next = std::time::Instant::now();
        while !stop.load(Ordering::Relaxed) {
            if std::time::Instant::now() >= next {
                if port.write_all_blocking(&encode_record(248, &[])).is_err() {
                    break;
                }
                next = std::time::Instant::now() + Duration::from_secs(1);
            }
            match port.read_raw_nonblocking() {
                Ok(bytes) => {
                    reader.feed(&bytes);
                    let text = reader.take_text();
                    if !text.is_empty() {
                        eprint!("{}", String::from_utf8_lossy(&text));
                    }
                    if bytes.is_empty() {
                        std::thread::sleep(Duration::from_millis(5));
                    }
                }
                Err(_) => break,
            }
        }
    });
    // IP readiness can precede the runtime reopening its declarative TCP listener.
    let result = run_image(&upload, Duration::from_secs(30), true);
    done.store(true, Ordering::Relaxed);
    let _ = logs.join();
    result
}
fn wifi_request(operation: &str, args: &[String], id: u64) -> Result<Vec<u8>, String> {
    let method = match operation {
        "flash.wifi.join" => 21,
        "flash.wifi.info" => 22,
        _ => return Err("unknown recovery Wi-Fi method".into()),
    };
    let mut ssid = None;
    let mut psk = None;
    for arg in args {
        let (k, v) = arg
            .strip_prefix("--")
            .and_then(|a| a.split_once('='))
            .ok_or("expected --ssid=NAME --psk=PASSPHRASE")?;
        match k {
            "ssid" if ssid.is_none() && method == 21 => ssid = Some(v),
            "psk" if psk.is_none() && method == 21 => psk = Some(v),
            _ => return Err(format!("unexpected recovery Wi-Fi option {k}")),
        }
    }
    if method == 21 {
        let ssid = ssid.ok_or("--ssid is required")?;
        if ssid.is_empty() || ssid.len() > 32 || ssid.contains('\0') {
            return Err("SSID must be 1..32 bytes without NUL".into());
        }
        let psk = psk.unwrap_or("");
        if (!psk.is_empty() && !(8..=63).contains(&psk.len())) || psk.contains('\0') {
            return Err("PSK must be empty or 8..63 bytes without NUL".into());
        }
    }
    let mut e = fval::wire::Encoder::to_vec();
    e.begin_tagged().unwrap();
    e.u64(2).unwrap();
    e.u64(method as u64).unwrap();
    e.u64(3).unwrap();
    e.u64(id).unwrap();
    e.u64(5).unwrap();
    e.begin_tagged().unwrap();
    if method == 21 {
        e.u64(1).unwrap();
        e.bytes(ssid.unwrap().as_bytes()).unwrap();
        e.u64(2).unwrap();
        e.bytes(psk.unwrap_or("").as_bytes()).unwrap();
    }
    e.end().unwrap();
    e.u64(13).unwrap();
    e.u64(44).unwrap();
    e.end().unwrap();
    Ok(e.finish_vec())
}
fn wifi_result(result: &serde_json::Value) -> Result<serde_json::Value, String> {
    let ready = result["1"]
        .as_bool()
        .ok_or("invalid recovery Wi-Fi response")?;
    let ip_bytes = crate::console::decode_bytes_field(&result["3"]).map_err(|_| "invalid recovery IP")?;
    let octets: [u8; 4] = ip_bytes.try_into().map_err(|_| "invalid recovery IP")?;
    let ip = std::net::Ipv4Addr::from(octets);
    let mac_bytes = crate::console::decode_bytes_field(&result["6"]).map_err(|_| "invalid recovery MAC")?;
    let mac_arr: [u8; 6] = mac_bytes.try_into().map_err(|_| "invalid recovery MAC")?;
    let mac = mac_arr
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(":");
    let port = result["4"]
        .as_u64()
        .filter(|p| *p == 5227)
        .ok_or("invalid recovery TCP port")?;
    Ok(
        serde_json::json!({"ready":ready,"ssid":result["2"],"ip":ip.to_string(),"port":port,
        "station":result["5"],"mac":mac,"channel":result["7"],
        "tcp":if ready && !ip.is_unspecified() {Some(format!("tcp://{ip}:{port}"))} else {None}}),
    )
}

#[cfg(test)]
mod wifi_tests {
    use super::*;
    #[test]
    fn credentials_are_text_and_validated_without_echoing_secrets() {
        crate::console::set_test_schema_dir();
        let args = ["--ssid=00123".into(), "--psk=0123456789".into()];
        let v =
            crate::console::decode(&wifi_request("flash.wifi.join", &args, 77).unwrap()).unwrap();
        assert_eq!(v["5"]["1"], "00123");
        assert_eq!(v["5"]["2"], "0123456789");
        assert_eq!(v["3"], 77);
        assert!(wifi_request(
            "flash.wifi.join",
            &["--ssid=test".into(), "--psk=short".into()],
            1
        )
        .is_err());
        assert!(wifi_request("flash.wifi.info", &args, 1).is_err());
    }
    #[test]
    fn info_only_provides_upload_endpoint_when_station_has_an_address() {
        let v = serde_json::json!({"1":true,"2":"lab","3":"hex:c0a80102","4":5227,"6":"hex:10bda3ac5a20"});
        assert_eq!(wifi_result(&v).unwrap()["tcp"], "tcp://192.168.1.2:5227");
        let mut v = v;
        v["1"] = false.into();
        assert!(wifi_result(&v).unwrap()["tcp"].is_null());
    }
}

#[cfg(test)]
mod image_retry_tests {
    use super::*;
    #[test]
    fn lost_commit_reply_retransmits_the_identical_image_operation() {
        crate::console::set_test_schema_dir();
        use std::net::TcpListener;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let data = vec![0x5a; 256];
        let expected = data.clone();
        let receiver = std::thread::spawn(move || {
            let mut requests = Vec::new();
            for attempt in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut request = mesh::wire::read_cbor_header_bytes_sync(&mut stream)
                    .unwrap()
                    .unwrap();
                let fields = crate::console::decode(&request).unwrap();
                assert_eq!(fields["5"]["8"], 7);
                let mut body = vec![0; expected.len()];
                stream.read_exact(&mut body).unwrap();
                assert_eq!(body, expected);
                request.extend_from_slice(&body);
                requests.push(request);
                if attempt == 1 {
                    let mut e = fval::wire::Encoder::to_vec();
                    e.begin_tagged().unwrap();
                    e.u64(1).unwrap();
                    e.u64(5).unwrap();
                    e.u64(2).unwrap();
                    e.u64(256).unwrap();
                    e.u64(6).unwrap();
                    e.u64(0x190000).unwrap();
                    e.end().unwrap();
                    stream.write_all(&e.finish_vec()).unwrap();
                }
                // First request commits its payload, then loses its reply.
            }
            assert_eq!(requests[0], requests[1]);
        });
        let directory =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/cli-retry-tests");
        std::fs::create_dir_all(&directory).unwrap();
        let file = directory.join(format!("image-{}.bin", std::process::id()));
        std::fs::write(&file, data).unwrap();
        let result = run(&[
            format!("tcp://{address}"),
            "flash.module.write".into(),
            "--name=flash".into(),
            "--version=5".into(),
            "--operation_id=7".into(),
            format!("--input={}", file.display()),
        ]);
        std::fs::remove_file(file).unwrap();
        result.unwrap();
        receiver.join().unwrap();
    }
}
