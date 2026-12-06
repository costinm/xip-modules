use core::sync::atomic::Ordering;
use std::env;
use std::path::PathBuf;
use std::time::Instant;

use xip_abi::bus::{
    ring_events_mut, EventCtx, EventRingHeader, RouteEntry, METHOD_ANY, PKT_HEADROOM, ROUTE_ACTIVE,
    ST_OK,
};
use xip_abi::{Event, ADDR_MAIN, EV_REQUEST};
use xip_runtime_gpu::runtime::{GpuRuntime, GpuRuntimeConfig, ModuleSpec, DEFAULT_SCRATCH_STRIDE};
use xip_runtime_gpu::vk::{
    dev_type_str, fmt_vk_version, MemMode, VkEnv, VkInst, VK_PHYSICAL_DEVICE_TYPE_CPU,
};

const MOD_ID_ECHO: u32 = 5;
const COMP_ECHO: u32 = 64;
const COMP_CRC: u32 = 65;
const M_ECHO: u32 = 1;
const M_CRC_CHECK: u32 = 1;

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320u32 & mask);
        }
    }
    !crc
}

struct Opts {
    lib_path: Option<String>,
    spv_dir: Option<PathBuf>,
    probe_only: bool,
    smoke_echo: usize,
    wg: u32,
    mem_mode: MemMode,
    parallel_router: bool,
}

fn parse_args() -> Opts {
    let mut opts = Opts {
        lib_path: None,
        spv_dir: None,
        probe_only: false,
        smoke_echo: 64,
        wg: 1,
        mem_mode: MemMode::Auto,
        parallel_router: true,
    };
    let args: Vec<String> = env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--lib" => {
                i += 1;
                opts.lib_path = Some(args[i].clone());
            }
            "--spv-dir" => {
                i += 1;
                opts.spv_dir = Some(PathBuf::from(&args[i]));
            }
            "--probe-only" => opts.probe_only = true,
            "--smoke-echo" => {
                i += 1;
                opts.smoke_echo = args[i].parse().expect("invalid --smoke-echo");
            }
            "--wg" => {
                i += 1;
                opts.wg = args[i].parse().expect("invalid --wg");
            }
            "--mem-mode" => {
                i += 1;
                opts.mem_mode = match args[i].as_str() {
                    "auto" => MemMode::Auto,
                    "vram" => MemMode::Vram,
                    "cached" => MemMode::Cached,
                    other => panic!("invalid --mem-mode: {other}"),
                };
            }
            "--router-mode" => {
                i += 1;
                opts.parallel_router = match args[i].as_str() {
                    "parallel" => true,
                    "serial" => false,
                    other => panic!("invalid --router-mode: {other}"),
                };
            }
            "--help" | "-h" => {
                println!(
                    "Usage: xip-gpu-probe [--probe-only] [--lib PATH] [--spv-dir DIR] \
                     [--smoke-echo N] [--wg W] [--mem-mode auto|vram|cached] \
                     [--router-mode parallel|serial]"
                );
                std::process::exit(0);
            }
            other => panic!("unknown arg: {other}"),
        }
        i += 1;
    }
    opts
}

fn main() {
    let opts = parse_args();
    let inst = VkInst::load(opts.lib_path.as_deref());
    let caps = inst.probe_all();
    println!("FOUND_GPUS={}", caps.len());
    for (idx, c) in caps.iter().enumerate() {
        println!(
            "GPU[{idx}] name=\"{}\" type={} vendor=0x{:04x} dev=0x{:04x} api={} bda={} int64={} int8={} sb8={} ubo_sb8={} max_wg_inv={} atom_sz={} compute_qf={:?}",
            c.name,
            dev_type_str(c.device_type),
            c.vendor_id,
            c.device_id,
            fmt_vk_version(c.api_version),
            c.bda,
            c.shader_int64,
            c.shader_int8,
            c.ssbo_8bit,
            c.ubo_ssbo_8bit,
            c.max_wg_invoc,
            c.non_coherent_atom_size,
            c.compute_qf,
        );
    }

    let hw_idx = caps
        .iter()
        .position(|c| {
            c.device_type != VK_PHYSICAL_DEVICE_TYPE_CPU
                && c.bda
                && c.shader_int64
                && c.compute_qf.is_some()
        })
        .unwrap_or_else(|| {
            eprintln!("ERROR: no hardware Vulkan 1.2 GPU with BDA+int64 found");
            std::process::exit(1);
        });
    let sel = &caps[hw_idx];
    println!(
        "SELECTED GPU[{hw_idx}] name=\"{}\" type={} resolved_mem={}",
        sel.name,
        dev_type_str(sel.device_type),
        opts.mem_mode.resolve(sel.device_type).label()
    );

    if opts.probe_only || opts.spv_dir.is_none() {
        println!("XIP_GPU_PROBE=PASS");
        return;
    }

    let spv_dir = opts.spv_dir.as_ref().unwrap();
    let env = VkEnv::new(&inst, sel, true);
    let specs = [ModuleSpec::new(
        "mod_echo",
        MOD_ID_ECHO,
        4096,
        opts.smoke_echo.max(64) * DEFAULT_SCRATCH_STRIDE,
    )];
    let cfg = GpuRuntimeConfig {
        default_wg: opts.wg,
        mem_mode: opts.mem_mode,
        parallel_router: opts.parallel_router,
        ..Default::default()
    };
    let mut rt = GpuRuntime::from_spv_dir(env, spv_dir, &specs, cfg)
        .expect("failed to initialize GpuRuntime");
    println!(
        "ALLOC mem_mode={} router={} dev_flags=0x{:x} stg_flags=0x{:x} total_mib={:.2}",
        rt.stats.mem_mode.label(),
        if rt.stats.parallel_router { "parallel" } else { "serial" },
        rt.stats.dev_mem_flags,
        rt.stats.stg_mem_flags,
        rt.stats.total_bytes as f64 / 1_048_576.0
    );

    rt.install_routes(&[
        RouteEntry {
            dst_component: COMP_ECHO,
            method: METHOD_ANY,
            target_mod: MOD_ID_ECHO,
            target_comp: COMP_ECHO,
            target_method: METHOD_ANY,
            flags: ROUTE_ACTIVE,
            _pad: [0; 2],
        },
        RouteEntry {
            dst_component: COMP_CRC,
            method: METHOD_ANY,
            target_mod: MOD_ID_ECHO,
            target_comp: COMP_CRC,
            target_method: METHOD_ANY,
            flags: ROUTE_ACTIVE,
            _pad: [0; 2],
        },
    ]);

    let n = opts.smoke_echo;
    let payload_len = 1200usize;
    unsafe {
        rt.with_host_bus(|bus| {
            let ectx = EventCtx::new(bus, 0);
            for i in 0..n {
                let pkt = ectx.pkt_alloc();
                let buf = ectx.pkt_slice_mut(pkt).expect("pkt alloc failed");
                for b in 0..payload_len {
                    buf[PKT_HEADROOM + b] = ((i.wrapping_mul(13) + b) & 0xff) as u8;
                }
                ectx.emit(Event {
                    correlation_id: (i as u64) + 1,
                    src_component: ADDR_MAIN,
                    dst_component: COMP_ECHO,
                    method: M_ECHO,
                    flags: EV_REQUEST,
                    context_id: i as u32,
                    generation: 1,
                    pkt_id: pkt,
                    data_off: PKT_HEADROOM as u16,
                    data_len: payload_len as u16,
                    ..Default::default()
                });
            }
        });
    }

    let t0 = Instant::now();
    let submits = rt
        .drain_gpu_indirect(opts.wg, 2)
        .expect("drain_gpu_indirect failed");
    let elapsed_us = t0.elapsed().as_secs_f64() * 1e6;

    let mut verified = 0usize;
    unsafe {
        rt.with_host_bus(|bus| {
            let ectx = EventCtx::new(bus, 0);
            let eg = (*bus).egress_ring as *mut EventRingHeader;
            let count = (*eg).count.load(Ordering::Acquire) as usize;
            assert_eq!(count, n, "expected {n} echo replies, got {count}");
            for idx in 0..count {
                let ev = ring_events_mut(eg).add(idx).read();
                assert_eq!(ev.status, ST_OK);
                let orig = (ev.correlation_id - 1) as usize;
                let buf = ectx.pkt_slice(ev.pkt_id).expect("missing reply pkt");
                for b in 0..payload_len {
                    assert_eq!(
                        buf[ev.data_off as usize + b],
                        ((orig.wrapping_mul(13) + b) & 0xff) as u8
                    );
                }
                ectx.pkt_free(ev.pkt_id);
                verified += 1;
            }
            (*eg).count.store(0, Ordering::Relaxed);
        });
    }
    let live = rt.pkt_live();
    assert_eq!(live, 0, "packet leak after echo: pkt_live={live}");
    let echo_gbps = (verified * payload_len * 8) as f64 / (elapsed_us * 1e3);
    println!(
        "SMOKE_ECHO n={verified} len={payload_len} submits={submits} us={elapsed_us:.1} gbps={echo_gbps:.3} pkt_live={live} STATUS=PASS"
    );

    // Component 65 (CRC-32) hosted in the exact same converged xip-abi module
    let mut expected_crcs = Vec::with_capacity(n);
    unsafe {
        rt.with_host_bus(|bus| {
            let ectx = EventCtx::new(bus, 0);
            for i in 0..n {
                let pkt = ectx.pkt_alloc();
                let buf = ectx.pkt_slice_mut(pkt).expect("pkt alloc failed");
                for b in 0..payload_len {
                    buf[PKT_HEADROOM + b] = ((i.wrapping_mul(31) + b.wrapping_mul(7)) & 0xff) as u8;
                }
                expected_crcs.push(crc32_ieee(&buf[PKT_HEADROOM..PKT_HEADROOM + payload_len]));
                ectx.emit(Event {
                    correlation_id: (i as u64) + 1,
                    src_component: ADDR_MAIN,
                    dst_component: COMP_CRC,
                    method: M_CRC_CHECK,
                    flags: EV_REQUEST,
                    context_id: i as u32,
                    generation: 2,
                    pkt_id: pkt,
                    data_off: PKT_HEADROOM as u16,
                    data_len: payload_len as u16,
                    ..Default::default()
                });
            }
        });
    }
    let t1 = Instant::now();
    let crc_submits = rt
        .drain_gpu_indirect(opts.wg, 2)
        .expect("drain_gpu_indirect crc failed");
    let crc_us = t1.elapsed().as_secs_f64() * 1e6;

    let mut crc_verified = 0usize;
    unsafe {
        rt.with_host_bus(|bus| {
            let ectx = EventCtx::new(bus, 0);
            let eg = (*bus).egress_ring as *mut EventRingHeader;
            let count = (*eg).count.load(Ordering::Acquire) as usize;
            assert_eq!(count, n, "expected {n} crc replies, got {count}");
            for idx in 0..count {
                let ev = ring_events_mut(eg).add(idx).read();
                assert_eq!(ev.status, ST_OK);
                assert_eq!(ev.data_len, 4, "expected 4-byte CRC digest");
                let orig = (ev.correlation_id - 1) as usize;
                let buf = ectx.pkt_slice(ev.pkt_id).expect("missing crc reply pkt");
                let off = ev.data_off as usize;
                let got = u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]);
                assert_eq!(
                    got, expected_crcs[orig],
                    "CRC mismatch for idx={orig}: got=0x{got:08x} expected=0x{:08x}",
                    expected_crcs[orig]
                );
                ectx.pkt_free(ev.pkt_id);
                crc_verified += 1;
            }
            (*eg).count.store(0, Ordering::Relaxed);
        });
    }
    let live2 = rt.pkt_live();
    assert_eq!(live2, 0, "packet leak after crc: pkt_live={live2}");
    let crc_gbps = (crc_verified * payload_len * 8) as f64 / (crc_us * 1e3);
    println!(
        "SMOKE_CRC n={crc_verified} len={payload_len} submits={crc_submits} us={crc_us:.1} gbps={crc_gbps:.3} pkt_live={live2} STATUS=PASS"
    );

    rt.destroy();
    println!("XIP_GPU_PROBE=PASS");
}
