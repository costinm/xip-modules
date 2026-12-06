//! Host client adapter over `quic-link` (`TokioAssocDriver`) and `quic-mux` (`TokioMux`).

use std::{
    future::Future,
    io::{Read, Write},
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use quic_base::DEFAULT_HEADROOM;
use quic_link::{
    AssocConfig, ConnectionId, LinkId, LinkName, LinkProfile, PeerL2Address, TokioAssocDriver,
    TokioUdpLink, wildcard_bind,
};
use quic_mux::{MuxStream, TokioMux, TokioMuxConfig};

/// Maximum QUIC packet size accepted by `xip_runtime` (`XIP_QUIC_MAX_PACKET = 1448`).
const XIP_QUIC_LINK_MTU: usize = 1448;
/// Maximum inner `quic-mux` frame size leaving headroom for `ShortHeader` and piggybacked `ACK`s.
const XIP_QUIC_MUX_MTU: usize = 1380;

pub(crate) struct Response {
    pub bytes: Vec<u8>,
}

fn new_driver() -> TokioAssocDriver {
    let mut cfg = AssocConfig::default();
    cfg.ack_eliciting_threshold = 1;
    cfg.max_ack_delay_us = 10_000;
    TokioAssocDriver::new(cfg, 64)
}

async fn run_driver<T, F, Fut>(driver: TokioAssocDriver, operation: F) -> Result<T, String>
where
    F: FnOnce(TokioMux) -> Fut,
    Fut: Future<Output = Result<T, String>>,
{
    let (tx, rx, driver_task) = driver.spawn();
    let (mux, _acceptor) = TokioMux::spawn(true, TokioMuxConfig::default());
    mux.add_packet_link(tx, rx, XIP_QUIC_MUX_MTU, 10);
    let op_mux = mux.clone();
    let operation = async move {
        let result = operation(op_mux).await;
        drop(mux);
        result
    };
    tokio::select! {
        res = driver_task => match res {
            Ok(()) => Err("QUIC link driver stopped unexpectedly".to_owned()),
            Err(e) => Err(format!("QUIC link driver panicked: {e}")),
        },
        res = operation => res,
    }
}

fn attach_uart(
    driver: &mut TokioAssocDriver,
    id: LinkId,
    peer_cid: ConnectionId,
    path: &str,
    baud: Option<u32>,
) -> Result<(), String> {
    crate::xip_wire::XipPort::ensure_baud(path, baud)?;
    let mut port = uart_codec::host::UartPort::open(path, baud).map_err(|error| error.to_string())?;
    port.wake_blocking().map_err(|error| error.to_string())?;
    let _ = port.discard_input_blocking(Duration::ZERO);
    let mut bearer = port
        .into_tokio(LinkName::new("uart").unwrap())
        .map_err(|error| error.to_string())?;
    bearer.set_sideband_handler(|received| {
        for line in received.logs {
            eprintln!("dmesh_uart_console {line:?}");
        }
        for bytes in received.log_records {
            // Native NAN reports are a separate PPP channel, consumed by an
            // explicit watch. They are not malformed CBOR or stream diagnostics.
            if bytes.first() == Some(&(crate::xip_wire::PORT_NAN_REPORT as u8)) {
                continue;
            }
            eprintln!("{}", uart_codec::host::render_sideband_record(&bytes));
        }
        if received.pool_drops != 0 {
            eprintln!("dmesh_uart_log_drop pool={}", received.pool_drops);
        }
    });
    let mut profile =
        LinkProfile::udp_datagram(1, XIP_QUIC_LINK_MTU, peer_cid).with_encryption(false);
    profile.congestion_mode = quic_link::CongestionMode::FlowControlled {
        max_inflight_bytes: 6 * 1024,
        max_inflight_packets: 4,
    };
    profile.initial_rtt_us = 150_000;
    driver
        .add_link_with(
            id,
            PeerL2Address::new(1).unwrap(),
            profile,
            |pool, ingress| {
                bearer.attach(pool, DEFAULT_HEADROOM, ingress)?;
                Ok::<_, std::io::Error>(bearer)
            },
        )
        .map_err(|error| format!("attach UART link: {error}"))
}

fn attach_udp(
    driver: &mut TokioAssocDriver,
    id: LinkId,
    peer_cid: ConnectionId,
    bind: SocketAddr,
    peer: SocketAddr,
) -> Result<(), String> {
    // The fixed client port can be busy (a second CLI running): then any free port will do.
    let socket = match std::net::UdpSocket::bind(bind) {
        Ok(socket) => socket,
        Err(error) if error.kind() == std::io::ErrorKind::AddrInUse && bind.port() != 0 => {
            let mut any = bind;
            any.set_port(0);
            std::net::UdpSocket::bind(any).map_err(|error| error.to_string())?
        }
        Err(error) => return Err(error.to_string()),
    };
    let udp_link = TokioUdpLink::from_std(socket).map_err(|error| error.to_string())?;
    driver.add_udp_link(
        id,
        udp_link,
        peer,
        LinkProfile::udp_datagram(1, XIP_QUIC_LINK_MTU, peer_cid),
    );
    Ok(())
}

async fn exchange(mux: &TokioMux, payload: &[u8]) -> Result<Response, String> {
    let mut request = mux
        .open_bidi()
        .await
        .map_err(|error| format!("open request stream: {error}"))?;
    let bytes = quic_tools::stream_client::exchange(&mut request, &[payload])
        .await
        .map_err(|error| format!("request stream exchange: {error}"))?;
    Ok(Response { bytes })
}

pub(crate) async fn request_udp(
    _bind: SocketAddr,
    peer: SocketAddr,
    payload: &[u8],
    timeout: Duration,
) -> Result<Response, String> {
    let future = async {
        let (client, _acceptor) = quic_link::mux::QuicUdpClient::connect(&peer.to_string())
            .await
            .map_err(|e| e.to_string())?;
        exchange(client.mux(), payload).await
    };
    tokio::time::timeout(timeout, future)
        .await
        .map_err(|_| format!("UDP stream request timed out after {timeout:?}"))?
}

pub(crate) async fn request_udp_with_uart(
    bind: SocketAddr,
    peer: SocketAddr,
    uart_path: Option<&str>,
    uart_baud: Option<u32>,
    payload: &[u8],
    timeout: Duration,
) -> Result<Response, String> {
    let future = async {
        let mut driver = new_driver();
        let peer_cid = ConnectionId::new(1).unwrap();
        attach_udp(&mut driver, LinkId(1), peer_cid, bind, peer)?;
        if let Some(path) = uart_path {
            attach_uart(&mut driver, LinkId(2), peer_cid, path, uart_baud)?;
        }
        run_driver(driver, |mux| async move { exchange(&mux, payload).await }).await
    };
    tokio::time::timeout(timeout, future)
        .await
        .map_err(|_| format!("UDP stream request timed out after {timeout:?}"))?
}

pub(crate) async fn request_uart(
    path: &str,
    baud: Option<u32>,
    payload: &[u8],
    timeout: Duration,
) -> Result<Response, String> {
    request_uart_monitor(
        path,
        baud,
        || Ok(payload.to_vec()),
        timeout,
        None,
        Duration::ZERO,
        |_| {},
    )
    .await
}

pub(crate) async fn request_uart_monitor<F, G>(
    path: &str,
    baud: Option<u32>,
    mut payload: F,
    timeout: Duration,
    repeat_interval: Option<Duration>,
    linger: Duration,
    mut on_response: G,
) -> Result<Response, String>
where
    F: FnMut() -> Result<Vec<u8>, String>,
    G: FnMut(&Response),
{
    let mut driver = new_driver();
    let peer_cid = ConnectionId::new(1).unwrap();
    attach_uart(&mut driver, LinkId(1), peer_cid, path, baud)?;
    run_driver(driver, |mux| async move {
        loop {
            let request = payload()?;
            let response = match tokio::time::timeout(timeout, exchange(&mux, &request)).await {
                Ok(Ok(response)) => response,
                Ok(Err(error)) => {
                    tokio::time::sleep(linger).await;
                    return Err(error);
                }
                Err(_) => {
                    tokio::time::sleep(linger).await;
                    return Err(format!("UART stream request timed out after {timeout:?}"));
                }
            };
            on_response(&response);
            if let Some(interval) = repeat_interval {
                tokio::time::sleep(interval).await;
            } else {
                tokio::time::sleep(linger).await;
                return Ok(response);
            }
        }
    })
    .await
}

/// Upload on one native module stream, optionally through an explicit circuit.
pub(crate) async fn upload(
    target: &str,
    baud: Option<u32>,
    package: &[u8],
    via: Option<crate::via::Via>,
    timeout: Duration,
) -> Result<Vec<u8>, String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let operation = async {
        let mut driver = new_driver();
        let peer_cid = ConnectionId::new(1).unwrap();
        if let Some(via) = &via {
            via.attach(&mut driver, LinkId(1), peer_cid, baud)?;
        } else if target.starts_with("udp://") {
            let peer = crate::client::parse_udp_peer(target)?;
            attach_udp(&mut driver, LinkId(1), peer_cid, wildcard_bind(peer, 0), peer)?;
        } else {
            attach_uart(&mut driver, LinkId(1), peer_cid, target, baud)?;
        }
        run_driver(driver, |mux| async move {
            let stream = mux
                .open_bidi()
                .await
                .map_err(|e| format!("upload stream: {e}"))?;
            let (mut rx, mut tx) = tokio::io::split(stream);
            // One self-delimiting envelope followed by the unchanged WLU1 body.
            let mut e = minicbor::Encoder::new(Vec::new());
            e.map(4)
                .unwrap()
                .u8(1)
                .unwrap()
                .u8(44)
                .unwrap()
                .u8(2)
                .unwrap()
                .u8(1)
                .unwrap()
                .u8(3)
                .unwrap()
                .u64(crate::client::fresh_request_id() & i64::MAX as u64)
                .unwrap()
                .u8(5)
                .unwrap()
                .map(0)
                .unwrap();
            let sending = async {
                tx.write_all(e.writer()).await?;
                tx.write_all(package).await?;
                tx.shutdown().await
            };
            let receiving = async {
                let mut bytes = Vec::new();
                (&mut rx)
                    .take(513)
                    .read_to_end(&mut bytes)
                    .await
                    .map_err(|e| e.to_string())?;
                if bytes.len() > 512 {
                    return Err("upload response exceeds 512 bytes".to_string());
                }
                Ok(bytes)
            };
            tokio::pin!(sending, receiving);
            let response = tokio::select! {
                reply = &mut receiving => reply?,
                sent = &mut sending => {
                    let reply = receiving.await?;
                    if reply.is_empty() {
                        sent.map_err(|e| e.to_string())?;
                    }
                    reply
                }
            };
            Ok(response)
        })
        .await
    };
    tokio::time::timeout(timeout, operation)
        .await
        .map_err(|_| format!("QUIC upload timed out after {timeout:?}"))?
}

struct CachedQuicSession {
    endpoint: String,
    rt: Arc<tokio::runtime::Runtime>,
    mux: TokioMux,
    driver_task: tokio::task::JoinHandle<()>,
}

static CACHED_QUIC_SESSION: Mutex<Option<CachedQuicSession>> = Mutex::new(None);

pub(crate) fn clear_cached_flash_session(endpoint: &str) {
    if let Ok(mut guard) = CACHED_QUIC_SESSION.lock() {
        if guard.as_ref().is_some_and(|s| s.endpoint == endpoint) {
            if let Some(session) = guard.take() {
                session.mux.close();
                session.driver_task.abort();
                let _ = session.rt.block_on(session.driver_task);
            }
        }
    }
}

fn get_flash_session(endpoint: &str) -> Result<(Arc<tokio::runtime::Runtime>, TokioMux), String> {
    let mut guard = CACHED_QUIC_SESSION
        .lock()
        .map_err(|_| "QUIC session mutex poisoned".to_owned())?;
    if let Some(session) = guard.as_ref() {
        if session.endpoint == endpoint && !session.driver_task.is_finished() {
            return Ok((session.rt.clone(), session.mux.clone()));
        }
    }
    *guard = None;

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?,
    );
    let target = endpoint.to_owned();
    let (mux, driver_task) = rt.block_on(async move {
        let mut driver = new_driver();
        let peer_cid = ConnectionId::new(1).unwrap();
        let mux_mtu = if let Some(via_spec) = target.strip_prefix("via://") {
            let via = crate::via::Via::parse(via_spec)?;
            via.attach(&mut driver, LinkId(1), peer_cid, None)?;
            1040
        } else if target.starts_with("udp://") {
            let peer = crate::client::parse_udp_peer(&target)?;
            attach_udp(&mut driver, LinkId(1), peer_cid, wildcard_bind(peer, 0), peer)?;
            XIP_QUIC_MUX_MTU
        } else {
            attach_uart(&mut driver, LinkId(1), peer_cid, &target, None)?;
            XIP_QUIC_MUX_MTU
        };
        let (tx, rx, driver_task) = driver.spawn();
        let mut mux_cfg = TokioMuxConfig::default();
        mux_cfg.limits.gap_timeout_us = 15_000_000;
        let (mux, _acceptor) = TokioMux::spawn(true, mux_cfg);
        mux.add_packet_link(tx, rx, mux_mtu, 10);
        Ok::<_, String>((mux, driver_task))
    })?;
    *guard = Some(CachedQuicSession {
        endpoint: endpoint.to_owned(),
        rt: rt.clone(),
        mux: mux.clone(),
        driver_task,
    });
    Ok((rt, mux))
}

pub(crate) struct QuicFlashStream {
    endpoint: String,
    rt: Arc<tokio::runtime::Runtime>,
    stream: Option<MuxStream>,
    write_shutdown: bool,
    errored: bool,
}

impl QuicFlashStream {
    pub(crate) fn write_all_and_finish(&mut self, data: &[u8]) -> Result<(), String> {
        if self.write_shutdown {
            return Err("QUIC flash stream write half already closed".to_owned());
        }
        if data.len() <= 900 {
            let Some(stream) = self.stream.as_mut() else {
                return Err("QUIC flash stream is closed".to_owned());
            };
            let res = self.rt.block_on(async {
                tokio::time::timeout(
                    Duration::from_secs(60),
                    stream.send_in_place(true, |dst| {
                        let n = data.len().min(dst.len());
                        dst[..n].copy_from_slice(&data[..n]);
                        n
                    }),
                )
                .await
            });
            match res {
                Ok(Ok(n)) if n == data.len() => {
                    self.write_shutdown = true;
                    return Ok(());
                }
                Ok(Ok(n)) => {
                    self.errored = true;
                    return Err(format!(
                        "short coalesced QUIC write: wrote {n} of {} bytes",
                        data.len()
                    ));
                }
                Ok(Err(e)) => {
                    self.errored = true;
                    return Err(format!("QUIC stream write+fin: {e}"));
                }
                Err(_) => {
                    self.errored = true;
                    return Err("QUIC stream write+fin timed out".to_owned());
                }
            }
        }
        std::io::Write::write_all(self, data).map_err(|e| e.to_string())?;
        self.shutdown_write()
    }

    pub(crate) fn shutdown_write(&mut self) -> Result<(), String> {
        use tokio::io::AsyncWriteExt;
        if self.write_shutdown {
            return Ok(());
        }
        let Some(stream) = self.stream.as_mut() else {
            return Err("QUIC flash stream is closed".to_owned());
        };
        let res = self
            .rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(60), stream.shutdown()).await });
        match res {
            Ok(Ok(())) => {
                self.write_shutdown = true;
                Ok(())
            }
            Ok(Err(e)) => {
                self.errored = true;
                Err(format!("QUIC stream shutdown: {e}"))
            }
            Err(_) => {
                self.errored = true;
                Err("QUIC stream shutdown timed out".to_owned())
            }
        }
    }
}

impl Read for QuicFlashStream {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use tokio::io::AsyncReadExt;
        if let Err(err) = self.shutdown_write() {
            return Err(std::io::Error::other(err));
        }
        let Some(stream) = self.stream.as_mut() else {
            return Ok(0);
        };
        let res = self
            .rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(60), stream.read(buf)).await });
        match res {
            Ok(Ok(n)) => Ok(n),
            Ok(Err(e)) => {
                self.errored = true;
                Err(e)
            }
            Err(_) => {
                self.errored = true;
                Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "QUIC stream read timed out",
                ))
            }
        }
    }
}

impl Write for QuicFlashStream {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        use tokio::io::AsyncWriteExt;
        let Some(stream) = self.stream.as_mut() else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "QUIC flash stream is closed",
            ));
        };
        let res = self
            .rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(60), stream.write(buf)).await });
        match res {
            Ok(Ok(n)) => Ok(n),
            Ok(Err(e)) => {
                self.errored = true;
                Err(e)
            }
            Err(_) => {
                self.errored = true;
                Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "QUIC stream write timed out",
                ))
            }
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        use tokio::io::AsyncWriteExt;
        let Some(stream) = self.stream.as_mut() else {
            return Ok(());
        };
        let res = self
            .rt
            .block_on(async { tokio::time::timeout(Duration::from_secs(60), stream.flush()).await });
        match res {
            Ok(Ok(())) => Ok(()),
            Ok(Err(e)) => {
                self.errored = true;
                Err(e)
            }
            Err(_) => {
                self.errored = true;
                Err(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "QUIC stream flush timed out",
                ))
            }
        }
    }
}

impl Drop for QuicFlashStream {
    fn drop(&mut self) {
        drop(self.stream.take());
        self.rt
            .block_on(async { tokio::time::sleep(Duration::from_millis(20)).await });
        if self.errored {
            clear_cached_flash_session(&self.endpoint);
        }
    }
}

pub(crate) fn open_flash_stream(endpoint: &str) -> Result<QuicFlashStream, String> {
    let (rt, mux) = get_flash_session(endpoint)?;
    let stream = match rt.block_on(async {
        tokio::time::timeout(Duration::from_secs(15), mux.open_bidi()).await
    }) {
        Ok(Ok(stream)) => stream,
        Ok(Err(e)) => {
            clear_cached_flash_session(endpoint);
            return Err(format!("open QUIC flash stream: {e}"));
        }
        Err(_) => {
            clear_cached_flash_session(endpoint);
            return Err("open QUIC flash stream timed out".to_owned());
        }
    };
    Ok(QuicFlashStream {
        endpoint: endpoint.to_owned(),
        rt,
        stream: Some(stream),
        write_shutdown: false,
        errored: false,
    })
}

#[cfg(test)]
mod tests {
    use super::request_udp;
    use std::{
        net::{SocketAddr, UdpSocket},
        thread,
        time::Duration,
    };

    use quic_base::DEFAULT_MAX_PAYLOAD;
    use quic_link::{AssocConfig, LinkProfile, TokioUdpLink, spawn_udp_assoc_packet_link};
    use quic_mux::{TokioMux, TokioMuxConfig};

    async fn accept_server_mux(server_socket: UdpSocket) -> (TokioMux, quic_mux::TokioMuxAcceptor) {
        server_socket.set_nonblocking(true).unwrap();
        let tokio_sock = tokio::net::UdpSocket::from_std(server_socket).unwrap();
        let mut buf = [0u8; 1];
        let client_addr = loop {
            match tokio_sock.peek_from(&mut buf).await {
                Ok((_, addr)) => break addr,
                Err(_) => tokio::time::sleep(Duration::from_millis(1)).await,
            }
        };
        let udp_link = TokioUdpLink::from_std(tokio_sock.into_std().unwrap()).unwrap();
        let cfg = AssocConfig::default();
        let profile = LinkProfile::udp_datagram(1, DEFAULT_MAX_PAYLOAD, cfg.default_peer_cid);
        let (tx, rx, _task) = spawn_udp_assoc_packet_link(udp_link, client_addr, cfg, profile, 64);
        let (mux, acceptor) = TokioMux::spawn(false, TokioMuxConfig::default());
        mux.add_packet_link(tx, rx, DEFAULT_MAX_PAYLOAD, 10);
        (mux, acceptor)
    }

    #[test]
    fn udp_quic_probe_request_returns_error_for_unsupported_stream() {
        let server_socket = UdpSocket::bind("127.0.0.1:0").unwrap();
        let server_address = server_socket.local_addr().unwrap();
        let server = thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async move {
                let (_mux, mut acceptor) = accept_server_mux(server_socket).await;
                let stream =
                    tokio::time::timeout(Duration::from_secs(3), acceptor.accept())
                        .await
                        .expect("server did not accept the UDP QUIC probe")
                        .expect("server stream acceptance failed");
                let (env, mut framed) = mesh::read_envelope_prefix(stream).await.unwrap();
                assert_eq!(env.id, Some(0x1234));
                let err_resp = [
                    0xa4, 0x01, 0x08, 0x02, 0x01, 0x03, 0x19, 0x12, 0x34, 0x07, 0x6b,
                    b'u', b'n', b's', b'u', b'p', b'p', b'o', b'r', b't', b'e', b'd',
                ];
                tokio::io::AsyncWriteExt::write_all(&mut framed, &err_resp)
                    .await
                    .unwrap();
                tokio::io::AsyncWriteExt::shutdown(&mut framed).await.unwrap();
                tokio::time::sleep(Duration::from_millis(20)).await;
            });
        });

        let mut request_wire = [0u8; quic_tools::PROBE_REQUEST_MAX];
        let request_len = quic_tools::encode_probe_start_request(
            quic_tools::ProbeServiceRequest::new(4096, 512),
            0x1234,
            &mut request_wire,
        )
        .unwrap();

        let response = tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(request_udp(
                "127.0.0.1:0".parse::<SocketAddr>().unwrap(),
                server_address,
                &request_wire[..request_len],
                Duration::from_secs(3),
            ))
            .expect("UDP QUIC probe request did not complete");
        server.join().unwrap();

        let record = mesh::mesh_api::envelope::decode(&response.bytes).unwrap();
        assert_eq!(record.component, Some(mesh::mesh_api::envelope::Name::Tag(8)));
        assert_eq!(record.method, Some(mesh::mesh_api::envelope::Name::Tag(1)));
        assert_eq!(record.id, Some(0x1234));
        assert!(record.error.is_some());
    }
}
