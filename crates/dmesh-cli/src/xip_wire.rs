//! Compatibility facade over `uart_codec` and `uart_codec::host`.
//!
//! All physical PPP port constants, `0x444d_0002` CBOR datagram wrappers,
//! incremental PPP framing (`Reader`), and exclusive termios/flock `XipPort`
//! lifecycle live in `uart-codec`. This module re-exports the historical
//! `dmesh_cli::xip_wire` API so existing callers and integration tests keep
//! working without duplicating codec or TTY logic.

use std::time::Duration;

pub use uart_codec::{
    BAUD_MARKER, PORT_BAUD, PORT_CONSOLE, PORT_MUX, PORT_NAN_REPORT, PORT_QUIC, PORT_WAKE,
    PortEvent as Event, VERSION_CBOR, encode_port_record as encode_record, long_packet,
    unwrap_cbor_answer as unwrap_answer, wrap_cbor_request as wrap_request,
};

/// Streaming PPP frame and sideband-text splitter backed by [`uart_codec::PortFrameReader`].
#[derive(Default)]
pub struct Reader(uart_codec::PortFrameReader);

impl Reader {
    /// Feed a chunk of serial bytes and emit complete records. Text between
    /// records is retained and drained via [`take_text`](Self::take_text).
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Event> {
        self.0.feed(bytes)
    }

    /// Take sideband diagnostic text accumulated since the last call.
    pub fn take_text(&mut self) -> Vec<u8> {
        self.0.take_text()
    }
}

/// Exclusive serial session backed by [`uart_codec::host::UartPort`].
pub struct XipPort {
    path: String,
    inner: uart_codec::host::UartPort,
}

impl XipPort {
    pub fn open(path: impl Into<String>) -> std::io::Result<Self> {
        Self::open_baud(path, None)
    }

    pub fn open_baud(path: impl Into<String>, baud: Option<u32>) -> std::io::Result<Self> {
        let path = path.into();
        let inner = uart_codec::host::UartPort::open(&path, baud)?;
        Ok(Self { path, inner })
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    /// Non-blocking drain of all immediately readable bytes.
    pub fn read(&mut self) -> std::io::Result<Vec<u8>> {
        self.inner.read_raw_nonblocking()
    }

    pub fn write_all(&mut self, data: &[u8]) -> std::io::Result<()> {
        self.inner.write_all_blocking(data)
    }

    /// Update host line speed on an already-open port.
    pub fn set_baud(&self, baud: u32) -> std::io::Result<()> {
        self.inner.set_baud(baud)
    }

    /// Probe whether the peer responds to an idempotent `PORT_WAKE` within `timeout`.
    pub fn try_wake(&mut self, timeout: Duration) -> Result<bool, String> {
        self.inner
            .try_wake_blocking(timeout)
            .map_err(|err| err.to_string())
    }

    /// Exchange the volatile `0xf9` baud control frame, wait for ACK, then switch host speed.
    pub fn negotiate_baud(&mut self, baud: u32) -> Result<(), String> {
        self.inner
            .negotiate_baud_blocking(baud)
            .map_err(|err| err.to_string())
    }

    /// Wake the peer by polling `PORT_WAKE` until acknowledged or 12s elapses.
    pub fn wake(&mut self) -> Result<(), String> {
        self.inner
            .wake_blocking()
            .map_err(|err| err.to_string())
    }

    /// Open `path` ensuring physical UART speed matches `baud` when `baud` differs from 115200.
    pub fn open_ensuring_baud(path: impl Into<String>, baud: Option<u32>) -> Result<Self, String> {
        let path = path.into();
        let inner = uart_codec::host::UartPort::open_ensuring_baud(&path, baud)
            .map_err(|err| err.to_string())?;
        Ok(Self { path, inner })
    }

    /// Ensure the peer on `path` is switched to `baud` when `baud` differs from 115200.
    pub fn ensure_baud(path: &str, baud: Option<u32>) -> Result<(), String> {
        uart_codec::host::UartPort::ensure_baud(path, baud).map_err(|err| err.to_string())
    }

    /// Discard pending kernel RX bytes accumulated before the first operation.
    pub fn flush_input(&mut self) -> std::io::Result<()> {
        self.inner.flush_input()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(bytes: &[u8]) -> (Vec<Event>, Vec<u8>) {
        let mut r = Reader::default();
        let events = r.feed(bytes);
        (events, r.take_text())
    }

    #[test]
    fn a_record_carries_its_port_and_escapes_the_flag() {
        let wire = encode_record(3, &[1, uart_codec::codec::UART_FLAG, uart_codec::codec::UART_ESCAPE, 9]);
        let (events, text) = decode(&wire);
        assert_eq!(text, Vec::<u8>::new());
        assert_eq!(
            events,
            vec![Event::Record(
                3,
                vec![
                    1,
                    uart_codec::codec::UART_FLAG,
                    uart_codec::codec::UART_ESCAPE,
                    9
                ]
            )]
        );
    }

    #[test]
    fn xip_port_negotiates_high_baud_and_wakes_over_pty() {
        use std::{
            fs::File,
            io::{Read, Write},
            os::fd::{AsRawFd, FromRawFd},
        };
        let (mut master, mut slave) = (0, 0);
        assert_eq!(
            unsafe {
                libc::openpty(
                    &mut master,
                    &mut slave,
                    core::ptr::null_mut(),
                    core::ptr::null(),
                    core::ptr::null(),
                )
            },
            0
        );
        let mut master = unsafe { File::from_raw_fd(master) };
        let slave = unsafe { File::from_raw_fd(slave) };
        let path = std::fs::read_link(format!("/proc/self/fd/{}", slave.as_raw_fd())).unwrap();
        let peer = std::thread::spawn(move || {
            let mut r = Reader::default();
            let mut buf = [0u8; 64];
            loop {
                let n = master.read(&mut buf).unwrap();
                assert!(n > 0);
                for ev in r.feed(&buf[..n]) {
                    if let Event::Record(PORT_BAUD, payload) = ev {
                        assert_eq!(payload, [0, 0, 0x1e, 0x84, 0x80]); // 2_000_000
                        let ack = encode_record(PORT_BAUD, &[1, 0, 0x1e, 0x84, 0x80]);
                        master.write_all(&ack).unwrap();
                        return (master, slave);
                    }
                }
            }
        });
        let mut port = XipPort::open_baud(path.to_string_lossy().into_owned(), Some(115200)).unwrap();
        port.negotiate_baud(2_000_000).unwrap();
        let (_m, _s) = peer.join().unwrap();
        let mut tio: libc::termios = unsafe { core::mem::zeroed() };
        assert_eq!(unsafe { libc::tcgetattr(port.inner.raw_fd(), &mut tio) }, 0);
        assert_eq!(unsafe { libc::cfgetispeed(&tio) }, libc::B2000000);
    }

    #[test]
    fn requests_are_long_packets_and_answers_are_unwrapped() {
        let envelope = [0xa2, 1, 20, 2, 5];
        let packet = wrap_request(&envelope);
        assert_eq!(&packet[..9], &[0xc0, 0x44, 0x4d, 0, 2, 1, 1, 1, 2]);
        assert_eq!(unwrap_answer(&packet), Some(&envelope[..]));
    }
}
