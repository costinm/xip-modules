use core::sync::atomic::Ordering;
use std::env;
use std::path::PathBuf;
use std::time::Instant;

use xip_abi::bus::{
    ring_events_mut, EventCtx, EventRingHeader, RouteEntry, METHOD_ANY, PKT_HEADROOM, ROUTE_ACTIVE,
    ST_OK,
};
use xip_abi::{Event, ADDR_MAIN, EV_REQUEST};
use xip_runtime_gpu::runtime::{GpuRuntime, GpuRuntimeConfig, ModuleSpec};
use xip_runtime_gpu::vk::{
    dev_type_str, fmt_vk_version, MemMode, VkEnv, VkInst, VK_PHYSICAL_DEVICE_TYPE_CPU,
};

const MOD_ID_ECHO: u32 = 5;
const MOD_ID_CEL: u32 = 6;
const COMP_ECHO: u32 = 64;
const COMP_CRC: u32 = 65;
const COMP_CEL: u32 = 60;
const M_ECHO: u32 = 1;
const M_CRC_CHECK: u32 = 1;
const M_CEL_EVAL: u32 = 1;
const CEL_SCRATCH_STRIDE: usize = 24576;

fn fval2_push_uint(out: &mut Vec<u8>, v: u64) {
    if v <= 0x7F {
        out.push(v as u8);
    } else if v <= 0xFF {
        out.extend_from_slice(&[0xE0, v as u8]);
    } else if v <= 0xFFFF {
        out.push(0xE1);
        out.extend_from_slice(&(v as u16).to_le_bytes());
    } else if v <= 0xFFFF_FFFF {
        out.push(0xE2);
        out.extend_from_slice(&(v as u32).to_le_bytes());
    } else {
        out.push(0xE3);
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn fval2_push_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    if bytes.len() <= 79 {
        out.push(0x80 | (bytes.len() as u8));
    } else if bytes.len() <= 255 {
        out.extend_from_slice(&[0xE8, bytes.len() as u8]);
    } else {
        out.push(0xE9);
        out.extend_from_slice(&(bytes.len() as u16).to_le_bytes());
    }
    out.extend_from_slice(bytes);
}

fn encode_cel_ast_rule() -> Vec<u8> {
    // AST: (vars[1] + 5 == 47) && (vars[2] == "c6")
    fn node_var(out: &mut Vec<u8>, tag: u64) {
        out.push(0xF4);
        fval2_push_uint(out, 2);
        out.push(0xF4);
        fval2_push_uint(out, 1);
        fval2_push_uint(out, tag);
        out.extend_from_slice(&[0xFF, 0xFF]);
    }
    fn node_int(out: &mut Vec<u8>, val: u64) {
        out.push(0xF4);
        fval2_push_uint(out, 1);
        out.push(0xF4);
        fval2_push_uint(out, 1);
        fval2_push_uint(out, val);
        out.extend_from_slice(&[0xFF, 0xFF]);
    }
    fn node_text(out: &mut Vec<u8>, s: &[u8]) {
        out.push(0xF4);
        fval2_push_uint(out, 1);
        out.push(0xF4);
        fval2_push_uint(out, 5);
        fval2_push_bytes(out, s);
        out.extend_from_slice(&[0xFF, 0xFF]);
    }

    let mut add = Vec::new();
    add.extend_from_slice(&[0xF4, 4, 0xF4, 1, 12, 2, 0xF1]);
    node_var(&mut add, 1);
    node_int(&mut add, 5);
    add.extend_from_slice(&[0xFF, 0xFF, 0xFF]);

    let mut eq_lhs = Vec::new();
    eq_lhs.extend_from_slice(&[0xF4, 4, 0xF4, 1, 5, 2, 0xF1]);
    eq_lhs.extend_from_slice(&add);
    node_int(&mut eq_lhs, 47);
    eq_lhs.extend_from_slice(&[0xFF, 0xFF, 0xFF]);

    let mut eq_rhs = Vec::new();
    eq_rhs.extend_from_slice(&[0xF4, 4, 0xF4, 1, 5, 2, 0xF1]);
    node_var(&mut eq_rhs, 2);
    node_text(&mut eq_rhs, b"c6");
    eq_rhs.extend_from_slice(&[0xFF, 0xFF, 0xFF]);

    let mut root = Vec::new();
    root.extend_from_slice(&[0xF4, 4, 0xF4, 1, 2, 2, 0xF1]);
    root.extend_from_slice(&eq_lhs);
    root.extend_from_slice(&eq_rhs);
    root.extend_from_slice(&[0xFF, 0xFF, 0xFF]);
    root
}

fn encode_cel_request(ast: &[u8], tag1: u64, tag2_txt: &[u8]) -> Vec<u8> {
    let mut vars = Vec::new();
    vars.push(0xF4);
    fval2_push_uint(&mut vars, 1);
    fval2_push_uint(&mut vars, tag1);
    fval2_push_uint(&mut vars, 2);
    fval2_push_bytes(&mut vars, tag2_txt);
    vars.push(0xFF);

    let mut req = Vec::with_capacity(ast.len() + vars.len() + 16);
    req.push(0xF4);
    fval2_push_uint(&mut req, 1);
    fval2_push_bytes(&mut req, ast);
    fval2_push_uint(&mut req, 2);
    fval2_push_bytes(&mut req, &vars);
    req.push(0xFF);
    req
}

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
    smoke_cel: usize,
    cel_mod: String,
    wg: u32,
    mem_mode: MemMode,
    parallel_router: bool,
    allow_software_oracle: bool,
    validation: bool,
}

fn parse_args() -> Opts {
    let mut opts = Opts {
        lib_path: None,
        spv_dir: None,
        probe_only: false,
        smoke_echo: 64,
        smoke_cel: 0,
        cel_mod: "mod_cel".to_string(),
        wg: 1,
        mem_mode: MemMode::Auto,
        parallel_router: true,
        allow_software_oracle: false,
        validation: false,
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
            "--smoke-cel" => {
                i += 1;
                opts.smoke_cel = args[i].parse().expect("invalid --smoke-cel");
            }
            "--cel-mod" => {
                i += 1;
                opts.cel_mod = args[i].clone();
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
            "--allow-software-oracle" | "--allow-cpu" => opts.allow_software_oracle = true,
            "--validation" => opts.validation = true,
            "--help" | "-h" => {
                println!(
                    "Usage: xip-gpu-probe [--probe-only] [--lib PATH] [--spv-dir DIR] \
                     [--smoke-echo N] [--smoke-cel N] [--wg W] [--mem-mode auto|vram|cached] \
                     [--router-mode parallel|serial] [--allow-software-oracle] [--validation]"
                );
                std::process::exit(0);
            }
            other => panic!("unknown arg: {other}"),
        }
        i += 1;
    }
    opts
}

fn finish_validation(inst: &VkInst) {
    if inst.validation_enabled() {
        let (errors, warnings) = inst.validation_counts();
        let ok = errors == 0 && warnings == 0;
        println!(
            "VK_VALIDATION errors={errors} warnings={warnings} STATUS={}",
            if ok { "PASS" } else { "FAIL" }
        );
        assert!(ok, "Vulkan validation reported errors={errors} warnings={warnings}");
    }
}

fn main() {
    let opts = parse_args();
    let inst = VkInst::load_with_validation(opts.lib_path.as_deref(), opts.validation);
    if opts.validation {
        println!("VK_VALIDATION_LAYER=VK_LAYER_KHRONOS_validation");
    }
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
        .or_else(|| {
            if opts.allow_software_oracle {
                caps.iter()
                    .position(|c| c.bda && c.shader_int64 && c.compute_qf.is_some())
            } else {
                None
            }
        })
        .unwrap_or_else(|| {
            if opts.allow_software_oracle {
                eprintln!("ERROR: no Vulkan 1.2 device (HW or CPU oracle) with BDA+int64 found");
            } else {
                eprintln!("ERROR: no hardware Vulkan 1.2 GPU with BDA+int64 found");
            }
            std::process::exit(1);
        });
    let sel = &caps[hw_idx];
    println!(
        "SELECTED GPU[{hw_idx}] name=\"{}\" type={} resolved_mem={}",
        sel.name,
        dev_type_str(sel.device_type),
        opts.mem_mode.resolve(sel.device_type).label()
    );
    if sel.device_type == VK_PHYSICAL_DEVICE_TYPE_CPU {
        println!(
            "ORACLE_MODE=software_vulkan_lavapipe (software functional oracle ONLY; NEVER a hardware GPU pass)"
        );
    }

    if opts.probe_only || opts.spv_dir.is_none() {
        finish_validation(&inst);
        println!("XIP_GPU_PROBE=PASS");
        return;
    }

    let spv_dir = opts.spv_dir.as_ref().unwrap();
    let env = VkEnv::new(&inst, sel, true);
    let lane_cap = opts.smoke_echo.max(opts.smoke_cel).max(64);
    let mut specs = vec![ModuleSpec::new(
        "mod_echo",
        MOD_ID_ECHO,
        4096,
        lane_cap * CEL_SCRATCH_STRIDE,
    )];
    if opts.smoke_cel > 0 {
        specs.push(ModuleSpec::new(
            &opts.cel_mod,
            MOD_ID_CEL,
            4096,
            lane_cap * CEL_SCRATCH_STRIDE,
        ));
    }
    let cfg = GpuRuntimeConfig {
        default_wg: opts.wg,
        mem_mode: opts.mem_mode,
        parallel_router: opts.parallel_router,
        scratch_stride: CEL_SCRATCH_STRIDE,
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

    let mut routes = vec![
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
    ];
    if opts.smoke_cel > 0 {
        routes.push(RouteEntry {
            dst_component: COMP_CEL,
            method: METHOD_ANY,
            target_mod: MOD_ID_CEL,
            target_comp: COMP_CEL,
            target_method: METHOD_ANY,
            flags: ROUTE_ACTIVE,
            _pad: [0; 2],
        });
    }
    rt.install_routes(&routes);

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

    if opts.smoke_cel > 0 {
        let ast = encode_cel_ast_rule();
        let cn = opts.smoke_cel;
        unsafe {
            rt.with_host_bus(|bus| {
                let ectx = EventCtx::new(bus, 0);
                for i in 0..cn {
                    let pkt = ectx.pkt_alloc();
                    let buf = ectx.pkt_slice_mut(pkt).expect("pkt alloc failed");
                    let tag1 = if i % 2 == 0 { 42 } else { 1 };
                    let req = encode_cel_request(&ast, tag1, b"c6");
                    buf[PKT_HEADROOM..PKT_HEADROOM + req.len()].copy_from_slice(&req);
                    ectx.emit(Event {
                        correlation_id: (i as u64) + 1,
                        src_component: ADDR_MAIN,
                        dst_component: COMP_CEL,
                        method: M_CEL_EVAL,
                        flags: EV_REQUEST,
                        context_id: i as u32,
                        generation: 3,
                        pkt_id: pkt,
                        data_off: PKT_HEADROOM as u16,
                        data_len: req.len() as u16,
                        ..Default::default()
                    });
                }
            });
        }
        let t2 = Instant::now();
        let cel_submits = rt
            .drain_gpu_indirect(opts.wg, 2)
            .expect("drain_gpu_indirect cel failed");
        let cel_us = t2.elapsed().as_secs_f64() * 1e6;

        let mut cel_verified = 0usize;
        unsafe {
            rt.with_host_bus(|bus| {
                let ectx = EventCtx::new(bus, 0);
                let eg = (*bus).egress_ring as *mut EventRingHeader;
                let count = (*eg).count.load(Ordering::Acquire) as usize;
                assert_eq!(count, cn, "expected {cn} cel replies, got {count}");
                for idx in 0..count {
                    let ev = ring_events_mut(eg).add(idx).read();
                    assert_eq!(ev.status, ST_OK, "CEL event {} failed status={}", idx, ev.status);
                    assert_eq!(ev.data_len, 1, "expected 1-byte fval2 bool CEL reply");
                    let orig = (ev.correlation_id - 1) as usize;
                    let expected_bool = if orig % 2 == 0 { 0xFAu8 } else { 0xF9u8 };
                    let buf = ectx.pkt_slice(ev.pkt_id).expect("missing cel reply pkt");
                    let got = buf[ev.data_off as usize];
                    assert_eq!(
                        got, expected_bool,
                        "CEL mismatch for idx={orig}: got=0x{got:02x} expected=0x{expected_bool:02x}"
                    );
                    ectx.pkt_free(ev.pkt_id);
                    cel_verified += 1;
                }
                (*eg).count.store(0, Ordering::Relaxed);
            });
        }
        let live3 = rt.pkt_live();
        assert_eq!(live3, 0, "packet leak after cel: pkt_live={live3}");
        println!(
            "SMOKE_CEL n={cel_verified} submits={cel_submits} us={cel_us:.1} pkt_live={live3} STATUS=PASS"
        );
    }

    rt.destroy();
    finish_validation(&inst);
    println!("XIP_GPU_PROBE=PASS");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cel_request_wires_ast_and_vars_canonically() {
        let ast = encode_cel_ast_rule();
        assert_eq!(ast.first().copied(), Some(0xF4));
        assert_eq!(ast.last().copied(), Some(0xFF));

        let req_t = encode_cel_request(&ast, 42, b"c6");
        let req_f = encode_cel_request(&ast, 1, b"c6");
        assert_eq!(req_t[0], 0xF4);
        assert_eq!(req_t[1], 1);
        assert_eq!(*req_t.last().unwrap(), 0xFF);
        assert_ne!(req_t, req_f);
    }
}
