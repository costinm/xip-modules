use std::env;
use std::time::Instant;

use xip_runtime_pic::{Config, LoadedPic, MappedXip, PicRuntime};

fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn parse_mod_spec(spec: &str) -> Result<(Vec<i32>, &str), String> {
    let (comps_s, path) = spec
        .split_once(':')
        .ok_or_else(|| format!("expected COMP[,COMP...]:PATH, got {spec:?}"))?;
    let comps: Result<Vec<i32>, _> = comps_s
        .split(',')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse::<i32>().map_err(|e| format!("bad component {s:?}: {e}")))
        .collect();
    let comps = comps?;
    if comps.is_empty() {
        return Err(format!("missing component IDs in {spec:?}"));
    }
    Ok((comps, path))
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut mod_specs: Vec<String> = Vec::new();
    let mut smoke_n: usize = 0;
    let mut pool_slots: usize = 128;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--mod" => {
                i += 1;
                mod_specs.push(args[i].clone());
            }
            "--smoke-echo" => {
                i += 1;
                smoke_n = args[i].parse().expect("invalid --smoke-echo");
            }
            "--pool" => {
                i += 1;
                pool_slots = args[i].parse().expect("invalid --pool");
            }
            "--help" | "-h" => {
                println!(
                    "Usage: xip-pic --mod COMP[,COMP]:PATH [--mod ...] [--smoke-echo N] [--pool SLOTS]"
                );
                return;
            }
            other => {
                eprintln!("unknown arg: {other}");
                std::process::exit(2);
            }
        }
        i += 1;
    }

    let mut rt = PicRuntime::new(Config {
        pool_slots: pool_slots.max(smoke_n + 8),
        ..Default::default()
    });

    for (idx, spec) in mod_specs.iter().enumerate() {
        let (comps, path) = parse_mod_spec(spec).unwrap_or_else(|e| {
            eprintln!("error: {e}");
            std::process::exit(2);
        });
        let mapped = MappedXip::open(path).unwrap_or_else(|e| {
            eprintln!("load error: {e}");
            std::process::exit(1);
        });
        let info = mapped.info();
        println!(
            "LOADED[{idx}] path={path} bytes={} dmod={} entry=+0x{:x} state={} comps={comps:?}",
            mapped.mapped_len(),
            info.has_dmod_header,
            info.entry_offset,
            info.state_bytes
        );
        rt.add_module(format!("mod{idx}"), LoadedPic::Mapped(mapped), &comps, 0)
            .unwrap();
    }

    if smoke_n > 0 {
        let payload_len = 1200usize;
        let payload: Vec<u8> = (0..payload_len).map(|b| ((b * 13 + 7) & 0xff) as u8).collect();
        let expected_crc = crc32_ieee(&payload);

        let t0 = Instant::now();
        for k in 0..smoke_n {
            rt.send_request(64, 1, &payload, (k + 1) as u64, k as u32, 1)
                .unwrap();
        }
        rt.drain().unwrap();
        let echo_us = t0.elapsed().as_secs_f64() * 1e6;
        for k in 0..smoke_n {
            let msg = rt.pop_main().expect("missing echo reply");
            assert_eq!(msg.component, 64);
            assert_eq!(msg.id, (k + 1) as u64);
            assert_eq!(msg.payload, payload);
        }
        let echo_gbps = (smoke_n * payload_len * 8) as f64 / (echo_us * 1e3);
        println!(
            "PIC_ECHO n={smoke_n} len={payload_len} us={echo_us:.1} gbps={echo_gbps:.3} pkt_live={} STATUS=PASS",
            rt.pkt_live()
        );

        let t1 = Instant::now();
        for k in 0..smoke_n {
            rt.send_request(65, 1, &payload, (k + 1) as u64, k as u32, 2)
                .unwrap();
        }
        rt.drain().unwrap();
        let crc_us = t1.elapsed().as_secs_f64() * 1e6;
        for k in 0..smoke_n {
            let msg = rt.pop_main().expect("missing crc reply");
            assert_eq!(msg.component, 65);
            assert_eq!(msg.id, (k + 1) as u64);
            assert_eq!(msg.payload.len(), 4);
            let got = u32::from_le_bytes([
                msg.payload[0],
                msg.payload[1],
                msg.payload[2],
                msg.payload[3],
            ]);
            assert_eq!(got, expected_crc);
        }
        let crc_gbps = (smoke_n * payload_len * 8) as f64 / (crc_us * 1e3);
        println!(
            "PIC_CRC n={smoke_n} len={payload_len} us={crc_us:.1} gbps={crc_gbps:.3} crc32=0x{expected_crc:08x} pkt_live={} STATUS=PASS",
            rt.pkt_live()
        );
    }

    rt.stop_all().expect("runtime stop leak check failed");
    println!("XIP_PIC=PASS");
}
