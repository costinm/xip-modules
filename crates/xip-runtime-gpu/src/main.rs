use core::sync::atomic::Ordering;
use std::env;
use std::path::PathBuf;
use std::time::Instant;

use xip_gpu_abi::{
    ring_events_mut, EventCtx, EventRingHeader, GpuEvent, RouteEntry, ADDR_MAIN, COMP_ECHO,
    EV_REQUEST, METHOD_ANY, MOD_ID_ECHO, M_ECHO, PKT_HEADROOM, ROUTE_ACTIVE, ST_OK,
};
use xip_runtime_gpu::runtime::{GpuRuntime, GpuRuntimeConfig, ModuleSpec, DEFAULT_SCRATCH_STRIDE};
use xip_runtime_gpu::vk::{
    dev_type_str, fmt_vk_version, MemMode, VkEnv, VkInst, VK_PHYSICAL_DEVICE_TYPE_CPU,
};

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
        wg: 32,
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
                    "legacy" => MemMode::Legacy,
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
                     [--smoke-echo N] [--wg W] [--mem-mode auto|vram|cached|legacy] \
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
            "GPU[{idx}] name=\"{}\" type={} vendor=0x{:04x} dev=0x{:04x} api={} bda={} int64={} int8={} sb8={} max_wg_inv={} atom_sz={} compute_qf={:?}",
            c.name,
            dev_type_str(c.device_type),
            c.vendor_id,
            c.device_id,
            fmt_vk_version(c.api_version),
            c.bda,
            c.shader_int64,
            c.shader_int8,
            c.ssbo_8bit,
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
                && c.shader_int8
                && c.ssbo_8bit
                && c.compute_qf.is_some()
        })
        .unwrap_or_else(|| {
            eprintln!("ERROR: no hardware Vulkan 1.2 GPU with BDA+int64+int8+8bitStorage found");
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

    rt.install_routes(&[RouteEntry {
        dst_component: COMP_ECHO,
        method: METHOD_ANY,
        target_mod: MOD_ID_ECHO,
        target_comp: COMP_ECHO,
        target_method: METHOD_ANY,
        flags: ROUTE_ACTIVE,
        _pad: [0; 2],
    }]);

    let n = opts.smoke_echo;
    let payload_len = 64usize;
    unsafe {
        rt.with_host_bus(|bus| {
            let ectx = EventCtx::new(bus, 0);
            for i in 0..n {
                let pkt = ectx.pkt_alloc();
                let buf = ectx.pkt_slice_mut(pkt).expect("pkt alloc failed");
                for b in 0..payload_len {
                    buf[PKT_HEADROOM + b] = ((i + b) & 0xff) as u8;
                }
                ectx.emit(GpuEvent {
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
                    assert_eq!(buf[ev.data_off as usize + b], ((orig + b) & 0xff) as u8);
                }
                ectx.pkt_free(ev.pkt_id);
                verified += 1;
            }
            (*eg).count.store(0, Ordering::Relaxed);
        });
    }
    let live = rt.pkt_live();
    assert_eq!(live, 0, "packet leak detected: pkt_live={live}");
    println!(
        "SMOKE_ECHO n={verified} submits={submits} us={elapsed_us:.1} pkt_live={live} STATUS=PASS"
    );

    rt.destroy();
    println!("XIP_GPU_PROBE=PASS");
}
