//! Binary PPP echo and burst admission through the CLI library's only UART owner.
//! Selected by tests/e2e/run.py; see tests/e2e/scenarios/async-io.md.
use uart_codec::host::UartPort;
use uart_codec::{
    PORT_QUIC, PortEvent as Event, PortFrameReader as Reader,
    encode_port_record as encode_record, unwrap_cbor_answer as unwrap_answer,
    wrap_cbor_request as wrap_request,
};
use std::{
    collections::BTreeSet,
    process::Command,
    time::{Duration, Instant},
};

fn cli(device: &str, words: &[&str]) {
    let bin =
        std::env::var("DMESH_CLI").unwrap_or_else(|_| env!("CARGO_BIN_EXE_dmesh-cli").to_owned());
    let output = Command::new(bin).arg(device).args(words).output().unwrap();
    assert!(
        output.status.success(),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}
fn start(device: &str, mode: &str) {
    let request = format!(
        "--request=hex:{}",
        mode.bytes().map(|b| format!("{b:02x}")).collect::<String>()
    );
    cli(device, &["console.start", "--name=test", &request]);
}
struct Stop(String);
impl Drop for Stop {
    fn drop(&mut self) {
        let bin = std::env::var("DMESH_CLI")
            .unwrap_or_else(|_| env!("CARGO_BIN_EXE_dmesh-cli").to_owned());
        let _ = Command::new(bin)
            .args([&self.0, "console.stop", "--name=test"])
            .output();
    }
}
fn echo_request(id: u64) -> Vec<u8> {
    let mut e = fval::wire::Encoder::to_vec();
    e.begin_tagged().unwrap();
    e.u64(1).unwrap();
    e.u64(2).unwrap();
    e.u64(2).unwrap();
    e.u64(1).unwrap();
    e.u64(3).unwrap();
    e.u64(id).unwrap();
    e.u64(5).unwrap();
    e.begin_tagged().unwrap();
    e.u64(1).unwrap();
    e.bytes(format!("burst-{id}").as_bytes()).unwrap();
    e.end().unwrap();
    e.end().unwrap();
    encode_record(PORT_QUIC, &wrap_request(&e.finish_vec()))
}
fn answer(bytes: &[u8]) -> Option<(u64, Result<String, i32>)> {
    use fval::wire::{Decoder, Token};
    let bytes = unwrap_answer(bytes)?;
    let mut d = Decoder::new(bytes);
    if !matches!(d.next().ok()?, Token::BeginMap | Token::BeginTagged) {
        return None;
    }
    let (mut component, mut method, mut id, mut result) = (None, None, None, None);
    while !d.consume_break() {
        match d.u64().ok()? {
            1 => component = Some(d.u64().ok()?),
            2 => method = Some(d.u64().ok()?),
            3 => id = Some(d.u64().ok()?),
            6 => {
                if !matches!(d.next().ok()?, Token::BeginMap | Token::BeginTagged) || d.u64().ok()? != 1 {
                    return None;
                }
                let s = std::str::from_utf8(d.bytes().ok()?).ok()?.to_owned();
                if !d.consume_break() {
                    return None;
                }
                result = Some(Ok(s));
            }
            7 => result = Some(Err(i32::try_from(d.i64().ok()?).ok()?)),
            _ => {
                d.skip().ok()?;
            }
        }
    }
    if component != Some(2) || method != Some(1) || !d.is_finished() {
        return None;
    }
    Some((id?, result?))
}
#[test]
#[ignore = "use the discovery-based E2E runner; needs stopped test module and exclusive UART"]
fn binary_echo_and_burst_busy_recover_without_losing_requests() {
    let device = std::env::var("XIP_ASYNC_DEVICE")
        .expect("select a discovered UART through tests/e2e/run.py");
    let stop = Stop(device.clone());
    start(&device, "async-pause");
    {
        // Uses the existing CLI port/framing library, no second UART codec.
        let mut owner = UartPort::open(&device, None).unwrap();
        owner.wake_blocking().unwrap();
        let burst: Vec<u8> = (1..=12).flat_map(echo_request).collect();
        owner.write_all_blocking(&burst).unwrap();
        let mut reader = Reader::default();
        let mut seen = BTreeSet::new();
        let (mut busy, mut admitted) = (0, 0);
        let deadline = Instant::now() + Duration::from_secs(8);
        while seen.len() < 12 && Instant::now() < deadline {
            for event in reader.feed(&owner.read_raw_nonblocking().unwrap()) {
                if let Event::Record(PORT_QUIC, bytes) = event {
                    if let Some((id, result)) = answer(&bytes) {
                        assert!(
                            (1..=12).contains(&id) && seen.insert(id),
                            "unexpected/duplicate request id {id}"
                        );
                        match result {
                            Ok(value) => {
                                assert_eq!(value, format!("burst-{id}"));
                                admitted += 1;
                            }
                            Err(-5) => busy += 1,
                            Err(error) => panic!("unexpected admission error {error}"),
                        }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert_eq!(
            seen.len(),
            12,
            "every request must complete or explicitly return BUSY"
        );
        assert!(
            busy > 0 && admitted > 0,
            "need both refusal and admitted payload evidence"
        );
        owner.write_all_blocking(&echo_request(100)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut recovered = false;
        while !recovered && Instant::now() < deadline {
            for event in reader.feed(&owner.read_raw_nonblocking().unwrap()) {
                if let Event::Record(PORT_QUIC, bytes) = event {
                    if let Some((100, result)) = answer(&bytes) {
                        assert_eq!(result.unwrap(), "burst-100");
                        recovered = true;
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(recovered, "async owner did not recover after BUSY");
        let payload: Vec<u8> = [0, 0x7e, 0x7d, 0xff]
            .into_iter()
            .chain((0..=255).cycle().take(512))
            .collect();
        owner.write_all_blocking(&encode_record(3, &payload)).unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        let mut echoed = false;
        while !echoed && Instant::now() < deadline {
            for event in reader.feed(&owner.read_raw_nonblocking().unwrap()) {
                if let Event::Record(3, bytes) = event {
                    assert_eq!(bytes, payload);
                    echoed = true;
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(echoed, "binary PPP datagram echo missing");
        println!(
            "async_io admitted={admitted} busy={busy} completed=12 recovered=true binary_bytes={}",
            payload.len()
        );
    }
    drop(stop);
}
