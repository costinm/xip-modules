//! Host test helpers for driving `quic-mux` and `quic-tools` probes over TCP or UDS.
#![allow(dead_code, unused_imports)]

use std::net::SocketAddr;
use std::path::PathBuf;

pub use quic_mux::{TokioMux, TokioMuxAcceptor, TokioMuxConfig};
pub use quic_tools::{
    PROBE_REQUEST_MAX, ProbeDirection, ProbeServiceRequest, StreamProbeResult,
    encode_probe_handler_request, stream_client,
};

pub const PPP_MUX_MTU: usize = 1500;

#[derive(Clone, Debug, Default)]
pub struct MuxClientTarget {
    pub tcp: Option<SocketAddr>,
    pub uds: Option<PathBuf>,
    pub serial: Option<String>,
    pub baud: Option<u32>,
}

pub async fn connect_mux_client(
    target: &MuxClientTarget,
    cfg: TokioMuxConfig,
) -> Result<(TokioMux, TokioMuxAcceptor, Option<()>), String> {
    if let Some(addr) = target.tcp {
        let stream = tokio::net::TcpStream::connect(addr)
            .await
            .map_err(|e| format!("connect mux TCP {addr}: {e}"))?;
        let _ = stream.set_nodelay(true);
        let (mux, acc) = TokioMux::client(stream, cfg);
        return Ok((mux, acc, None));
    }
    if let Some(path) = &target.uds {
        let stream = tokio::net::UnixStream::connect(path)
            .await
            .map_err(|e| format!("connect mux UDS {}: {e}", path.display()))?;
        let (mux, acc) = TokioMux::client(stream, cfg);
        return Ok((mux, acc, None));
    }
    Err("common::mux_test::connect_mux_client supports `tcp` or `uds` targets".into())
}

pub async fn mux_exchange(mux: &TokioMux, payload: &[u8]) -> Result<Vec<u8>, String> {
    let mut stream = mux.open_bidi().await.map_err(|e| e.to_string())?;
    stream_client::exchange(&mut stream, &[payload])
        .await
        .map_err(|e| e.to_string())
}

pub async fn mux_probe(
    mux: &TokioMux,
    request: ProbeServiceRequest,
    request_id: u64,
) -> Result<StreamProbeResult, String> {
    let mut header = [0_u8; PROBE_REQUEST_MAX];
    let len = encode_probe_handler_request(request, request_id, &mut header)
        .ok_or_else(|| "probe request header does not fit".to_owned())?;
    stream_client::probe_mux(mux, &header[..len], request)
        .await
        .map_err(|e| e.to_string())
}
