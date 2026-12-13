//! Standalone out-of-band ESP32 serial utility and UDS `.sock.cbor` bridge
//! for `mesh`.

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use mesh::seqpacket::UnixSeqpacketListener;
use mesh_uart::{UartService, serve_seqpacket_listener, serve_stream_listener};
use uart_codec::host::{UartPort, is_fatal_diagnostic, list_ports};
use uart_codec::{
    PORT_BAUD, PORT_CONSOLE, PORT_MUX, PORT_NAN_REPORT, PORT_QUIC, PORT_QUIC2, PORT_RECOVERY,
    PORT_WAKE, PortEvent, PortFrameReader, is_supported_baud,
};

#[derive(Debug, Parser)]
#[command(
    name = "xip-serial",
    about = "Standalone hardware serial tool and UDS bridge for `mesh`"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Enumerate candidate USB serial ports without claiming any device.
    List,
    /// Passively watch ESP sideband logs and PPP frames without changing state.
    Watch {
        /// Serial device path (e.g. `/dev/ttyACM0` or `/dev/serial/by-id/...`).
        port: String,
        /// Optional physical UART baud rate (defaults to 115200).
        #[arg(long)]
        baud: Option<u32>,
        /// Maximum watch duration in seconds before exiting (`0` waits forever).
        #[arg(long, default_value_t = 30)]
        timeout_secs: u64,
        /// Explicitly pulse RTS reset once after claiming the serial port.
        #[arg(long)]
        reset: bool,
    },
    /// Pulse the RTS hardware reset line (120 ms) on a serial device.
    Reset {
        /// Serial device path to reset.
        port: String,
    },
    /// Send the `PORT_WAKE` (`0xf8`) train and wait for firmware acknowledgement.
    Wake {
        /// Serial device path to wake.
        port: String,
        /// Optional physical UART baud rate.
        #[arg(long)]
        baud: Option<u32>,
    },
    /// Probe active baud rate and negotiate volatile `0xf9` line speed change.
    Baud {
        /// Serial device path.
        port: String,
        /// Target supported baud rate (e.g. 921600, 2000000).
        rate: u32,
        /// Explicit current baud rate instead of scanning defaults.
        #[arg(long)]
        from: Option<u32>,
    },
    /// Serve a `.sock.cbor` UDS bridge so `mesh <SOCKET> <METHOD>` can talk to the serial port.
    Serve {
        /// Serial device path to bridge.
        port: String,
        /// Unix socket path to bind (`.sock.cbor` for SEQPACKET, or `.sock` for STREAM).
        #[arg(long, default_value = "/run/mesh/xip-serial/mesh.sock.cbor")]
        socket: PathBuf,
        /// Optional physical UART baud rate.
        #[arg(long)]
        baud: Option<u32>,
    },
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> ExitCode {
    match run().await {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("error: {err:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::List => {
            let ports = list_ports().context("enumerate serial ports")?;
            let items: Vec<_> = ports
                .into_iter()
                .map(|p| {
                    serde_json::json!({
                        "path": p.path.display().to_string(),
                        "device": p.device.display().to_string(),
                    })
                })
                .collect();
            println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ports": items }))?);
            Ok(())
        }
        Command::Reset { port } => {
            let session = UartPort::open(&port, None)
                .with_context(|| format!("open serial port {port}"))?;
            session
                .reset_blocking()
                .with_context(|| format!("pulse reset on {port}"))?;
            println!(
                "{}",
                serde_json::json!({
                    "port": port,
                    "reset": true,
                    "line": "RTS",
                    "pulse_ms": 120,
                })
            );
            Ok(())
        }
        Command::Wake { port, baud } => {
            let mut session = UartPort::open_ensuring_baud(&port, baud)
                .with_context(|| format!("open serial port {port}"))?;
            session
                .wake_blocking()
                .with_context(|| format!("wake serial device {port}"))?;
            println!(
                "{}",
                serde_json::json!({
                    "port": port,
                    "awake": true,
                    "baud": baud.unwrap_or(uart_codec::host::DEFAULT_BAUD),
                })
            );
            Ok(())
        }
        Command::Baud { port, rate, from } => {
            if !is_supported_baud(rate) {
                bail!(
                    "unsupported target baud {rate}; supported: {:?}",
                    uart_codec::SUPPORTED_BAUDS
                );
            }
            let candidates = match from {
                Some(old) => {
                    if !is_supported_baud(old) {
                        bail!("unsupported --from baud {old}");
                    }
                    vec![old]
                }
                None => Vec::new(),
            };
            let (_session, previous_baud) =
                UartPort::probe_and_set_baud(&port, rate, &candidates, from.is_some())
                    .with_context(|| format!("negotiate baud {rate} on {port}"))?;
            println!(
                "{}",
                serde_json::json!({
                    "serial": port,
                    "previous_baud": previous_baud,
                    "baud": rate,
                })
            );
            Ok(())
        }
        Command::Watch {
            port,
            baud,
            timeout_secs,
            reset,
        } => watch_serial(&port, baud, timeout_secs, reset),
        Command::Serve { port, socket, baud } => serve_bridge(port, socket, baud).await,
    }
}

fn port_label(port: u32) -> &'static str {
    match port {
        PORT_CONSOLE => "console",
        PORT_QUIC2 => "quic2",
        PORT_MUX => "mux",
        PORT_QUIC => "quic",
        PORT_WAKE => "wake",
        PORT_BAUD => "baud",
        PORT_RECOVERY => "recovery",
        PORT_NAN_REPORT => "nan",
        _ => "ppp",
    }
}

fn watch_serial(port_path: &str, baud: Option<u32>, timeout_secs: u64, reset: bool) -> Result<()> {
    let mut port = UartPort::open_ensuring_baud(port_path, baud)
        .with_context(|| format!("open serial port {port_path}"))?;
    if reset {
        port.reset_blocking()
            .with_context(|| format!("reset {port_path}"))?;
    }
    let deadline = (timeout_secs > 0).then(|| Instant::now() + Duration::from_secs(timeout_secs));
    let mut reader = PortFrameReader::default();
    let mut fatal: Option<String> = None;
    let mut pending_line = String::new();

    loop {
        if let Some(dl) = deadline
            && Instant::now() >= dl
        {
            break;
        }
        let wait_slice = deadline
            .map(|dl| dl.saturating_duration_since(Instant::now()))
            .unwrap_or(Duration::from_millis(50))
            .min(Duration::from_millis(50));
        let _ = port.wait_readable_blocking(wait_slice);
        let bytes = port.read_raw_nonblocking()?;
        let events = reader.feed(&bytes);
        let text = reader.take_text();
        if !text.is_empty() {
            pending_line.push_str(&String::from_utf8_lossy(&text));
            while let Some(pos) = pending_line.find('\n') {
                let line = pending_line[..pos].trim_end_matches('\r').to_owned();
                pending_line.drain(..=pos);
                println!("{line}");
                if fatal.is_none() && is_fatal_diagnostic(&line) {
                    fatal = Some(line);
                }
            }
        }
        for event in events {
            if let PortEvent::Record(p, payload) = event {
                eprintln!("[ppp:{}({}) {} bytes]", port_label(p), p, payload.len());
            }
        }
    }
    if !pending_line.trim().is_empty() {
        let line = pending_line.trim_end_matches('\r');
        println!("{line}");
        if fatal.is_none() && is_fatal_diagnostic(line) {
            fatal = Some(line.to_owned());
        }
    }
    if let Some(marker) = fatal {
        bail!("fatal device diagnostic observed on {port_path}: {marker}");
    }
    Ok(())
}

async fn serve_bridge(port: String, socket: PathBuf, baud: Option<u32>) -> Result<()> {
    if let Some(parent) = socket.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create socket parent directory {}", parent.display()))?;
    }
    if socket.exists() {
        let _ = std::fs::remove_file(&socket);
    }
    let service = Arc::new(UartService::new(Some(port.clone()), baud));
    let is_cbor = socket
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.ends_with(".fval") || n.ends_with(".cbor"));
    if is_cbor {
        let listener = UnixSeqpacketListener::bind(&socket)?;
        eprintln!("xip-serial bridging {port} on {} (SOCK_SEQPACKET)", socket.display());
        serve_seqpacket_listener(listener, service).await
    } else {
        let listener = tokio::net::UnixListener::bind(&socket)
            .with_context(|| format!("bind Unix stream socket {}", socket.display()))?;
        eprintln!("xip-serial bridging {port} on {} (SOCK_STREAM)", socket.display());
        serve_stream_listener(listener, service).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::{self, File};
    use std::io::{Read, Write};
    use std::os::fd::{AsRawFd, FromRawFd};

    #[tokio::test]
    async fn serve_bridge_forwards_mesh_seqpacket_request_to_pty() {
        let (mut master, mut slave) = (0, 0);
        assert_eq!(
            unsafe {
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null(),
                )
            },
            0
        );
        let mut master = unsafe { File::from_raw_fd(master) };
        let slave = unsafe { File::from_raw_fd(slave) };
        let tty_path = fs::read_link(format!("/proc/self/fd/{}", slave.as_raw_fd()))
            .unwrap()
            .to_string_lossy()
            .into_owned();

        let peer = std::thread::spawn(move || {
            let mut reader = PortFrameReader::default();
            let mut buf = [0u8; 512];
            loop {
                let n = master.read(&mut buf).unwrap();
                assert!(n > 0);
                for ev in reader.feed(&buf[..n]) {
                    if let PortEvent::Record(PORT_QUIC, payload) = ev {
                        let req_bytes = uart_codec::unwrap_cbor_answer(&payload).unwrap();
                        let req = mesh::cbor::decode_record(req_bytes).unwrap();
                        let resp = mesh::wire::response_ok(
                            req.id.unwrap(),
                            serde_json::json!({"ok": true, "via": "xip-serial"}),
                        );
                        let ans = uart_codec::wrap_cbor_request(
                            &mesh::cbor::encode_record(&resp).unwrap(),
                        );
                        master
                            .write_all(&uart_codec::encode_port_record(PORT_QUIC, &ans))
                            .unwrap();
                        return (master, slave);
                    }
                }
            }
        });

        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("bridge.sock.fval");
        let server = tokio::spawn(serve_bridge(tty_path, sock.clone(), None));
        while !sock.exists() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }

        let endpoint = mesh::rpc::RpcEndpoint::detect_unix(&sock);
        let reply = mesh::rpc::call_endpoint(
            &endpoint,
            &mesh::tagged::TaggedRecord {
                component: mesh::tagged::NameOrTag::Tag(49),
                method: mesh::tagged::NameOrTag::Tag(1),
                id: Some(serde_json::json!(7)),
                ..Default::default()
            },
            None,
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(
            reply.result,
            Some(serde_json::json!({"ok": true, "via": "xip-serial"}))
        );

        server.abort();
        let (_m, _s) = peer.join().unwrap();
    }

    #[test]
    fn wake_and_baud_negotiation_work_over_pty() {
        let (mut master, mut slave) = (0, 0);
        assert_eq!(
            unsafe {
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null(),
                    std::ptr::null(),
                )
            },
            0
        );
        let mut master = unsafe { File::from_raw_fd(master) };
        let slave = unsafe { File::from_raw_fd(slave) };
        let tty_path = fs::read_link(format!("/proc/self/fd/{}", slave.as_raw_fd()))
            .unwrap()
            .to_string_lossy()
            .into_owned();

        let peer = std::thread::spawn(move || {
            let mut reader = PortFrameReader::default();
            let mut buf = [0u8; 256];
            loop {
                let n = master.read(&mut buf).unwrap();
                assert!(n > 0);
                for ev in reader.feed(&buf[..n]) {
                    match ev {
                        PortEvent::Record(PORT_WAKE, data) if data.is_empty() => {
                            master
                                .write_all(&uart_codec::encode_port_record(PORT_WAKE, &[1]))
                                .unwrap();
                        }
                        PortEvent::Record(PORT_BAUD, payload) => {
                            assert_eq!(payload, [0, 0, 0x0e, 0x10, 0x00]); // 921_600
                            master
                                .write_all(&uart_codec::encode_port_record(
                                    PORT_BAUD,
                                    &[1, 0, 0x0e, 0x10, 0x00],
                                ))
                                .unwrap();
                            // Reply to the verification wake after switching baud.
                            let mut wakes = 0;
                            while wakes < 1 {
                                let n = master.read(&mut buf).unwrap();
                                for post in reader.feed(&buf[..n]) {
                                    if matches!(post, PortEvent::Record(PORT_WAKE, ref d) if d.is_empty()) {
                                        master
                                            .write_all(&uart_codec::encode_port_record(PORT_WAKE, &[1]))
                                            .unwrap();
                                        wakes += 1;
                                    }
                                }
                            }
                            return (master, slave);
                        }
                        _ => {}
                    }
                }
            }
        });

        let mut port = UartPort::open(&tty_path, Some(115_200)).unwrap();
        port.wake_blocking().unwrap();
        drop(port);

        let (_port, prev) =
            UartPort::probe_and_set_baud(&tty_path, 921_600, &[115_200], true).unwrap();
        assert_eq!(prev, 115_200);
        let (_m, _s) = peer.join().unwrap();
    }
}
