use core::mem::size_of;
use core::sync::atomic::Ordering;
use std::fs;
use std::path::Path;
use std::ptr;
use std::time::Instant;

use xip_abi::bus::{
    init_pkt_pool, rebuild_route_lut, ring_events_mut, route_step, BusHeader, EventRingHeader,
    RouteEntry, INBOX_CAP, INBOX_RING_BYTES, MAX_MODULES, MAX_ROUTER_IN, PKT_STRIDE,
    ROUTER_INDIRECT_SLOT, ROUTER_SCRATCH_U32S, ROUTES_BUF_ENTRIES,
};
use xip_abi::{Event, ABI_VERSION};

use crate::vk::{
    dispatch_kernel_transfers_rc, prepare_mod_call, submit_indirect_chain, CompiledModule,
    CompileTiming, CopySpan, DispatchArg, ManagedBuf, MemMode, PreparedModCall, RouterCalls,
    VkEnv, VK_BUFFER_USAGE_INDIRECT_EXTRA,
};

pub const DEFAULT_MAX_PKTS: usize = 4096;
pub const DEFAULT_RING_CAP: usize = 4096;
pub const DEFAULT_SCRATCH_STRIDE: usize = 2048;
pub const DEFAULT_ROUTER_SCRATCH_STRIDE: usize = 128;

/// Configuration for a single loaded GPU XIP module slot.
#[derive(Clone, Debug)]
pub struct ModuleSpec {
    pub name: String,
    pub mod_id: u32,
    pub ctx_bytes: usize,
    pub scratch_bytes: usize,
}

impl ModuleSpec {
    pub fn new(name: impl Into<String>, mod_id: u32, ctx_bytes: usize, scratch_bytes: usize) -> Self {
        Self {
            name: name.into(),
            mod_id,
            ctx_bytes: ctx_bytes.max(64),
            scratch_bytes: scratch_bytes.max(64),
        }
    }
}

/// Runtime-wide allocation and scheduling parameters.
#[derive(Clone, Debug)]
pub struct GpuRuntimeConfig {
    pub max_pkts: usize,
    pub ring_cap: usize,
    pub default_wg: u32,
    pub scratch_stride: usize,
    pub router_scratch_stride: usize,
    pub max_hops: u16,
    pub mem_mode: MemMode,
    pub parallel_router: bool,
    pub timeout_ns: u64,
}

impl Default for GpuRuntimeConfig {
    fn default() -> Self {
        Self {
            max_pkts: DEFAULT_MAX_PKTS,
            ring_cap: DEFAULT_RING_CAP,
            default_wg: 1,
            scratch_stride: DEFAULT_SCRATCH_STRIDE,
            router_scratch_stride: DEFAULT_ROUTER_SCRATCH_STRIDE,
            max_hops: 12,
            mem_mode: MemMode::Auto,
            parallel_router: true,
            timeout_ns: 30_000_000_000,
        }
    }
}

/// Summary of compiled modules and device/staging memory allocated by [`GpuRuntime`].
#[derive(Clone, Debug)]
pub struct RuntimeStats {
    pub mem_mode: MemMode,
    pub parallel_router: bool,
    pub dev_mem_type_idx: u32,
    pub dev_mem_flags: u32,
    pub stg_mem_flags: u32,
    pub total_bytes: usize,
    pub module_timings: Vec<(String, CompileTiming, usize)>,
}

struct LoadedModule {
    spec: ModuleSpec,
    module: CompiledModule,
    d_ctx: ManagedBuf,
    d_scratch: ManagedBuf,
    d_rodata: ManagedBuf,
}

/// Multi-module Vulkan compute runtime for passive XIP modules.
pub struct GpuRuntime<'a> {
    pub env: VkEnv<'a>,
    pub cfg: GpuRuntimeConfig,
    pub resolved_mem: MemMode,
    pub stats: RuntimeStats,
    router_mod: CompiledModule,
    d_router_rodata: ManagedBuf,
    mods: Vec<LoadedModule>,
    d_bus: ManagedBuf,
    d_pkts: ManagedBuf,
    d_pkts_meta: ManagedBuf,
    d_outbox: ManagedBuf,
    d_egress: ManagedBuf,
    d_defer0: ManagedBuf,
    d_defer1: ManagedBuf,
    d_inboxes: ManagedBuf,
    d_routes: ManagedBuf,
    d_programs: ManagedBuf,
    d_indirect: ManagedBuf,
    d_router_scratch: ManagedBuf,
    d_router_stack: ManagedBuf,
}

fn load_module_files(
    env: &VkEnv,
    spv_dir: &Path,
    name: &str,
    default_wg: u32,
    mem_mode: MemMode,
) -> Result<(CompiledModule, ManagedBuf, CompileTiming, usize), String> {
    let spv_path = spv_dir.join(format!("{name}.spv"));
    let ro_path = spv_dir.join(format!("{name}.rodata.bin"));
    let (m, tm) = CompiledModule::try_load_measured(env, name, &spv_path, default_wg, None)?;
    let ro_bytes = if ro_path.exists() {
        fs::read(&ro_path).map_err(|e| format!("read {}: {e}", ro_path.display()))?
    } else {
        vec![0u8; 64]
    };
    let ro_buf = env.alloc_managed(ro_bytes.len().max(64), 0, true, mem_mode);
    env.upload_bytes_to_gpu_only(&ro_buf, &ro_bytes);
    Ok((m, ro_buf, tm, ro_bytes.len()))
}

impl<'a> GpuRuntime<'a> {
    /// Load `mod_router` and each module in `specs` from `spv_dir` (`<name>.spv` + `<name>.rodata.bin`).
    pub fn from_spv_dir(
        env: VkEnv<'a>,
        spv_dir: &Path,
        specs: &[ModuleSpec],
        cfg: GpuRuntimeConfig,
    ) -> Result<Self, String> {
        let resolved_mem = cfg.mem_mode.resolve(env.device_type);
        let mut module_timings = Vec::with_capacity(specs.len() + 1);

        let (router_mod, d_router_rodata, rtm, rro) =
            load_module_files(&env, spv_dir, "mod_router", cfg.default_wg, resolved_mem)?;
        module_timings.push(("mod_router".to_string(), rtm, rro));

        let mut mods = Vec::with_capacity(specs.len());
        for spec in specs {
            if (spec.mod_id as usize) >= MAX_MODULES {
                return Err(format!(
                    "module {} has mod_id={} >= MAX_MODULES ({MAX_MODULES})",
                    spec.name, spec.mod_id
                ));
            }
            let (module, d_rodata, tm, ro_len) =
                load_module_files(&env, spv_dir, &spec.name, cfg.default_wg, resolved_mem)?;
            let d_ctx = env.alloc_managed(spec.ctx_bytes, 0, false, resolved_mem);
            let d_scratch = env.alloc_managed(spec.scratch_bytes, 0, true, resolved_mem);
            module_timings.push((spec.name.clone(), tm, ro_len));
            mods.push(LoadedModule {
                spec: spec.clone(),
                module,
                d_ctx,
                d_scratch,
                d_rodata,
            });
        }

        let ring_bytes = size_of::<EventRingHeader>() + cfg.ring_cap * size_of::<Event>();
        let d_bus = env.alloc_managed(4096, 0, false, resolved_mem);
        let d_pkts = env.alloc_managed(cfg.max_pkts * PKT_STRIDE, 0, false, resolved_mem);
        let d_pkts_meta = env.alloc_managed(cfg.max_pkts * 4, 0, false, resolved_mem);
        let d_outbox = env.alloc_managed(ring_bytes, 0, false, resolved_mem);
        let d_egress = env.alloc_managed(ring_bytes, 0, false, resolved_mem);
        let d_defer0 = env.alloc_managed(ring_bytes, 0, false, resolved_mem);
        let d_defer1 = env.alloc_managed(ring_bytes, 0, false, resolved_mem);
        let d_inboxes = env.alloc_managed(MAX_MODULES * INBOX_RING_BYTES, 0, false, resolved_mem);
        let d_routes = env.alloc_managed(
            (ROUTES_BUF_ENTRIES * size_of::<RouteEntry>()).max(8192),
            0,
            false,
            resolved_mem,
        );
        let d_programs = env.alloc_managed(4096, 0, false, resolved_mem);
        let d_indirect =
            env.alloc_managed(4096, VK_BUFFER_USAGE_INDIRECT_EXTRA, false, resolved_mem);
        let d_router_scratch = env.alloc_managed(ROUTER_SCRATCH_U32S * 4, 0, false, resolved_mem);
        let d_router_stack =
            env.alloc_managed(MAX_ROUTER_IN * cfg.router_scratch_stride, 0, true, resolved_mem);

        let mod_bytes: usize = mods
            .iter()
            .map(|m| m.d_ctx.size() + m.d_scratch.size() + m.d_rodata.size())
            .sum();
        let total_bytes = d_bus.size()
            + d_pkts.size()
            + d_pkts_meta.size()
            + d_outbox.size()
            + d_egress.size()
            + d_defer0.size()
            + d_defer1.size()
            + d_inboxes.size()
            + d_routes.size()
            + d_programs.size()
            + d_indirect.size()
            + d_router_scratch.size()
            + d_router_stack.size()
            + d_router_rodata.size()
            + mod_bytes;

        let stats = RuntimeStats {
            mem_mode: resolved_mem,
            parallel_router: cfg.parallel_router,
            dev_mem_type_idx: d_pkts.dev.mem_type_idx,
            dev_mem_flags: d_pkts.dev.mem_flags,
            stg_mem_flags: d_pkts.stg.as_ref().map(|s| s.mem_flags).unwrap_or(0),
            total_bytes,
            module_timings,
        };

        unsafe {
            for r in [&d_outbox, &d_egress, &d_defer0, &d_defer1] {
                let h = &mut *(r.host_ptr() as *mut EventRingHeader);
                h.cap = cfg.ring_cap as u32;
                h.wg_size = 1;
            }
            for m in 0..MAX_MODULES {
                let h =
                    &mut *(d_inboxes.host_ptr().add(m * INBOX_RING_BYTES) as *mut EventRingHeader);
                h.cap = INBOX_CAP as u32;
                h.wg_size = cfg.default_wg;
            }
            let bus = &mut *(d_bus.host_ptr() as *mut BusHeader);
            bus.abi_version = ABI_VERSION;
            bus.max_pkts = cfg.max_pkts as u32;
            bus.max_modules = MAX_MODULES as u32;
            bus.num_routes = 0;
            bus.max_hops = cfg.max_hops;
            bus.defer_sel = 0;
            bus.defer_count = 0;
            bus.defer_cap = cfg.ring_cap as u32;
            bus.pkts_data = d_pkts.bda();
            bus.pkts_meta = d_pkts_meta.bda();
            bus.outbox_ring = d_outbox.bda();
            bus.egress_ring = d_egress.bda();
            bus.defer_rings = [d_defer0.bda(), d_defer1.bda()];
            bus.inboxes = d_inboxes.bda();
            bus.routes = d_routes.bda();
            bus.programs = d_programs.bda();
            bus.indirect = d_indirect.bda();
            bus.router_scratch = d_router_scratch.bda();
        }

        let mut rt = Self {
            env,
            cfg,
            resolved_mem,
            stats,
            router_mod,
            d_router_rodata,
            mods,
            d_bus,
            d_pkts,
            d_pkts_meta,
            d_outbox,
            d_egress,
            d_defer0,
            d_defer1,
            d_inboxes,
            d_routes,
            d_programs,
            d_indirect,
            d_router_scratch,
            d_router_stack,
        };
        rt.reset_bus_state(rt.cfg.default_wg);
        Ok(rt)
    }

    /// Execute a closure against `BusHeader` using host virtual pointers (automatically restoring GPU BDAs).
    ///
    /// # Safety
    /// Caller must ensure no GPU submission is concurrently accessing the bus buffers.
    pub unsafe fn with_host_bus<R, F: FnOnce(*mut BusHeader) -> R>(&self, f: F) -> R {
        let bus = &mut *(self.d_bus.host_ptr() as *mut BusHeader);
        let saved = (
            bus.pkts_data,
            bus.pkts_meta,
            bus.outbox_ring,
            bus.egress_ring,
            bus.defer_rings,
            bus.inboxes,
            bus.routes,
            bus.programs,
            bus.indirect,
            bus.router_scratch,
        );
        bus.pkts_data = self.d_pkts.host_ptr() as u64;
        bus.pkts_meta = self.d_pkts_meta.host_ptr() as u64;
        bus.outbox_ring = self.d_outbox.host_ptr() as u64;
        bus.egress_ring = self.d_egress.host_ptr() as u64;
        bus.defer_rings = [self.d_defer0.host_ptr() as u64, self.d_defer1.host_ptr() as u64];
        bus.inboxes = self.d_inboxes.host_ptr() as u64;
        bus.routes = self.d_routes.host_ptr() as u64;
        bus.programs = self.d_programs.host_ptr() as u64;
        bus.indirect = self.d_indirect.host_ptr() as u64;
        bus.router_scratch = self.d_router_scratch.host_ptr() as u64;

        let res = f(bus as *mut BusHeader);

        bus.pkts_data = saved.0;
        bus.pkts_meta = saved.1;
        bus.outbox_ring = saved.2;
        bus.egress_ring = saved.3;
        bus.defer_rings = saved.4;
        bus.inboxes = saved.5;
        bus.routes = saved.6;
        bus.programs = saved.7;
        bus.indirect = saved.8;
        bus.router_scratch = saved.9;
        res
    }

    pub fn bus_ref(&self) -> &BusHeader {
        unsafe { &*(self.d_bus.host_ptr() as *const BusHeader) }
    }

    pub fn pkt_live(&self) -> u32 {
        self.bus_ref().pkt_live.load(Ordering::Acquire)
    }

    /// Direct host pointer to a module's context buffer by `mod_id`.
    pub fn module_ctx_ptr(&self, mod_id: u32) -> Option<(*mut u8, usize)> {
        self.mods
            .iter()
            .find(|m| m.spec.mod_id == mod_id)
            .map(|m| (m.d_ctx.host_ptr(), m.d_ctx.size()))
    }

    /// Upload a module's context buffer to device memory after host-side initialization.
    pub fn sync_module_ctx(&self, mod_id: u32) {
        if let Some(m) = self.mods.iter().find(|m| m.spec.mod_id == mod_id) {
            self.env.upload_spans_sync(&[CopySpan::full(&m.d_ctx)]);
        }
    }

    /// Reset rings, packet pool, router scratch, and module contexts, then sync to device.
    pub fn reset_bus_state(&mut self, wg: u32) {
        unsafe {
            self.with_host_bus(|bus| init_pkt_pool(bus));
            (*(self.d_outbox.host_ptr() as *mut EventRingHeader)).count.store(0, Ordering::Relaxed);
            (*(self.d_egress.host_ptr() as *mut EventRingHeader)).count.store(0, Ordering::Relaxed);
            (*(self.d_defer0.host_ptr() as *mut EventRingHeader)).count.store(0, Ordering::Relaxed);
            (*(self.d_defer1.host_ptr() as *mut EventRingHeader)).count.store(0, Ordering::Relaxed);
            for m in 0..MAX_MODULES {
                let h = &mut *(self.d_inboxes.host_ptr().add(m * INBOX_RING_BYTES)
                    as *mut EventRingHeader);
                h.count.store(0, Ordering::Relaxed);
                h.wg_size = wg;
            }
            for m in &self.mods {
                ptr::write_bytes(m.d_ctx.host_ptr(), 0, m.d_ctx.size());
            }
        }
        let mut spans = vec![
            CopySpan::range(&self.d_bus, 0, size_of::<BusHeader>() as u64),
            CopySpan::full(&self.d_pkts_meta),
            CopySpan::full(&self.d_router_scratch),
            CopySpan::range(&self.d_outbox, 0, 64),
            CopySpan::range(&self.d_egress, 0, 64),
            CopySpan::range(&self.d_defer0, 0, 64),
            CopySpan::range(&self.d_defer1, 0, 64),
        ];
        for m in 0..MAX_MODULES {
            spans.push(CopySpan::range(
                &self.d_inboxes,
                (m * INBOX_RING_BYTES) as u64,
                64,
            ));
        }
        for m in &self.mods {
            spans.push(CopySpan::full(&m.d_ctx));
        }
        self.env.upload_spans_sync(&spans);
    }

    /// Install a routing table, rebuild the O(1) unicast LUT, and sync to device.
    pub fn install_routes(&mut self, entries: &[RouteEntry]) {
        unsafe {
            let dst = self.d_routes.host_ptr() as *mut RouteEntry;
            for (i, e) in entries.iter().enumerate() {
                dst.add(i).write(*e);
            }
            rebuild_route_lut(dst, entries.len() as u32);
            (*(self.d_bus.host_ptr() as *mut BusHeader)).num_routes = entries.len() as u32;
        }
        self.env.upload_spans_sync(&[
            CopySpan::full(&self.d_routes),
            CopySpan::range(&self.d_bus, 0, size_of::<BusHeader>() as u64),
        ]);
    }

    /// Hot-swap a loaded module's SPIR-V and `.rodata.bin` at runtime. Returns pipeline ready time in ms.
    pub fn hot_swap_module(
        &mut self,
        mod_id: u32,
        spv_dir: &Path,
        new_name: &str,
        wg: u32,
    ) -> Result<f64, String> {
        let slot = self
            .mods
            .iter_mut()
            .find(|m| m.spec.mod_id == mod_id)
            .ok_or_else(|| format!("no loaded module with mod_id={mod_id}"))?;
        let spv_path = spv_dir.join(format!("{new_name}.spv"));
        let ro_path = spv_dir.join(format!("{new_name}.rodata.bin"));
        let (new_mod, _) = CompiledModule::try_load_measured(&self.env, new_name, &spv_path, wg, None)?;
        let old = std::mem::replace(&mut slot.module, new_mod);
        old.destroy(&self.env);
        let ro_bytes = if ro_path.exists() {
            fs::read(&ro_path).map_err(|e| format!("read {}: {e}", ro_path.display()))?
        } else {
            vec![0u8; 64]
        };
        if ro_bytes.len() > slot.d_rodata.size() {
            let new_buf = self
                .env
                .alloc_managed(ro_bytes.len().max(64), 0, true, self.resolved_mem);
            let old_buf = std::mem::replace(&mut slot.d_rodata, new_buf);
            self.env.free_managed(old_buf);
        }
        self.env.upload_bytes_to_gpu_only(&slot.d_rodata, &ro_bytes);
        let t0 = Instant::now();
        slot.module.ensure_wg(&self.env, "k_mod_step", wg);
        slot.spec.name = new_name.to_string();
        Ok(t0.elapsed().as_secs_f64() * 1e3)
    }

    fn prepare_indirect_calls(&mut self, wg: u32) -> (RouterCalls, Vec<PreparedModCall>) {
        let rstride = self.cfg.router_scratch_stride as u32;
        let router_calls = if self.cfg.parallel_router {
            let prep = prepare_mod_call(
                &self.env,
                &mut self.router_mod,
                "k_router_prep",
                MAX_MODULES as u32,
                0,
                &[
                    DispatchArg::Buf(self.d_bus.dev_ref()),
                    DispatchArg::Buf(self.d_router_stack.dev_ref()),
                    DispatchArg::Buf(self.d_router_rodata.dev_ref()),
                    DispatchArg::U32(wg),
                    DispatchArg::U32(rstride),
                ],
            );
            let claim = prepare_mod_call(
                &self.env,
                &mut self.router_mod,
                "k_router_claim",
                wg,
                0,
                &[
                    DispatchArg::Buf(self.d_bus.dev_ref()),
                    DispatchArg::Buf(self.d_router_stack.dev_ref()),
                    DispatchArg::Buf(self.d_router_rodata.dev_ref()),
                    DispatchArg::U32(rstride),
                ],
            );
            let emit = prepare_mod_call(
                &self.env,
                &mut self.router_mod,
                "k_router_emit",
                wg,
                0,
                &[
                    DispatchArg::Buf(self.d_bus.dev_ref()),
                    DispatchArg::Buf(self.d_router_stack.dev_ref()),
                    DispatchArg::Buf(self.d_router_rodata.dev_ref()),
                    DispatchArg::U32(rstride),
                ],
            );
            let finalize = prepare_mod_call(
                &self.env,
                &mut self.router_mod,
                "k_router_finalize",
                MAX_MODULES as u32,
                0,
                &[
                    DispatchArg::Buf(self.d_bus.dev_ref()),
                    DispatchArg::Buf(self.d_router_stack.dev_ref()),
                    DispatchArg::Buf(self.d_router_rodata.dev_ref()),
                    DispatchArg::U32(wg),
                    DispatchArg::U32(rstride),
                ],
            );
            RouterCalls::Parallel {
                prep,
                claim,
                emit,
                finalize,
                indirect_slot: ROUTER_INDIRECT_SLOT as u32,
            }
        } else {
            let serial = prepare_mod_call(
                &self.env,
                &mut self.router_mod,
                "k_router_step",
                1,
                0,
                &[
                    DispatchArg::Buf(self.d_bus.dev_ref()),
                    DispatchArg::Buf(self.d_router_stack.dev_ref()),
                    DispatchArg::Buf(self.d_router_rodata.dev_ref()),
                    DispatchArg::U32(wg),
                ],
            );
            RouterCalls::Serial(serial)
        };

        let sstride = self.cfg.scratch_stride as u32;
        let mut workers = Vec::with_capacity(self.mods.len());
        for m in &mut self.mods {
            let c = prepare_mod_call(
                &self.env,
                &mut m.module,
                "k_mod_step",
                wg,
                m.spec.mod_id,
                &[
                    DispatchArg::Buf(self.d_bus.dev_ref()),
                    DispatchArg::Buf(m.d_ctx.dev_ref()),
                    DispatchArg::Buf(m.d_scratch.dev_ref()),
                    DispatchArg::Buf(m.d_rodata.dev_ref()),
                    DispatchArg::U32(m.spec.mod_id),
                    DispatchArg::U32(sstride),
                ],
            );
            workers.push(c);
        }
        (router_calls, workers)
    }

    /// Drain all queued outbox events using GPU indirect dispatch chains until idle.
    pub fn drain_gpu_indirect(&mut self, wg: u32, max_hops_per_submit: u32) -> Result<u32, i32> {
        let (router_calls, workers) = self.prepare_indirect_calls(wg);
        let init_out = unsafe {
            (*(self.d_outbox.host_ptr() as *const EventRingHeader))
                .count
                .load(Ordering::Acquire) as usize
        };
        // Compute exact packet-buffer span covering every packet referenced in outbox (pkt_next_hint advances across batches).
        let mut min_pkt = usize::MAX;
        let mut max_pkt = 0usize;
        unsafe {
            let evs = ring_events_mut(self.d_outbox.host_ptr() as *mut EventRingHeader);
            for i in 0..init_out {
                let p = (*evs.add(i)).pkt_id as usize;
                if p != 0 && p < self.cfg.max_pkts {
                    if p < min_pkt {
                        min_pkt = p;
                    }
                    if p > max_pkt {
                        max_pkt = p;
                    }
                }
            }
        }
        let up_pkt_span = if min_pkt <= max_pkt {
            CopySpan::range(
                &self.d_pkts,
                (min_pkt * PKT_STRIDE) as u64,
                ((max_pkt - min_pkt + 1) * PKT_STRIDE) as u64,
            )
        } else {
            CopySpan::range(&self.d_pkts, 0, 0)
        };

        let mut submits = 0u32;
        loop {
            let uploads = if submits == 0 {
                vec![
                    CopySpan::range(&self.d_bus, 0, size_of::<BusHeader>() as u64),
                    CopySpan::range(&self.d_outbox, 0, (64 + init_out * 64) as u64),
                    CopySpan::range(&self.d_egress, 0, 64),
                    CopySpan::full(&self.d_pkts_meta),
                    up_pkt_span,
                ]
            } else {
                Vec::new()
            };
            let mut downloads = vec![
                CopySpan::range(&self.d_bus, 0, size_of::<BusHeader>() as u64),
                CopySpan::range(&self.d_outbox, 0, 64),
                CopySpan::full(&self.d_egress),
                CopySpan::full(&self.d_pkts_meta),
                CopySpan::full(&self.d_pkts),
            ];
            for m in &self.mods {
                downloads.push(CopySpan::range(
                    &self.d_inboxes,
                    (m.spec.mod_id as usize * INBOX_RING_BYTES) as u64,
                    64,
                ));
            }
            submit_indirect_chain(
                &self.env,
                &router_calls,
                &workers,
                self.d_indirect.dev_ref(),
                max_hops_per_submit,
                submits > 0,
                true,
                &uploads,
                &downloads,
                self.cfg.timeout_ns,
            )?;
            submits += 1;
            let out_cnt = unsafe {
                (*(self.d_outbox.host_ptr() as *const EventRingHeader))
                    .count
                    .load(Ordering::Acquire)
            };
            let def_cnt = self.bus_ref().defer_count;
            let any_inbox = self.mods.iter().any(|m| unsafe {
                (*(self
                    .d_inboxes
                    .host_ptr()
                    .add(m.spec.mod_id as usize * INBOX_RING_BYTES)
                    as *const EventRingHeader))
                    .count
                    .load(Ordering::Acquire)
                    > 0
            });
            if !any_inbox && out_cnt == 0 && def_cnt == 0 {
                break;
            }
            if submits >= 64 {
                return Err(-1);
            }
        }
        Ok(submits)
    }

    /// Drain all queued outbox events using the CPU router + per-hop GPU module dispatches.
    pub fn drain_cpu_router(&mut self, wg: u32) -> Result<u32, i32> {
        let mut submits = 0u32;
        let sstride = self.cfg.scratch_stride as u32;
        loop {
            unsafe { self.with_host_bus(|bus| route_step(bus, wg)) };
            let mut any_work = false;
            for idx in 0..self.mods.len() {
                let m_id = self.mods[idx].spec.mod_id;
                let cnt = unsafe {
                    (*(self
                        .d_inboxes
                        .host_ptr()
                        .add(m_id as usize * INBOX_RING_BYTES)
                        as *const EventRingHeader))
                        .count
                        .load(Ordering::Relaxed)
                };
                if cnt == 0 {
                    continue;
                }
                any_work = true;
                let gx = cnt.div_ceil(wg);
                let out_cur = unsafe {
                    (*(self.d_outbox.host_ptr() as *const EventRingHeader))
                        .count
                        .load(Ordering::Relaxed) as usize
                };
                let uploads = [
                    CopySpan::range(&self.d_bus, 0, size_of::<BusHeader>() as u64),
                    CopySpan::range(
                        &self.d_inboxes,
                        (m_id as usize * INBOX_RING_BYTES) as u64,
                        (64 + (cnt as usize) * 64) as u64,
                    ),
                    CopySpan::range(&self.d_outbox, 0, (64 + out_cur * 64) as u64),
                    CopySpan::full(&self.d_pkts_meta),
                    CopySpan::full(&self.d_pkts),
                ];
                let downloads = [
                    CopySpan::range(&self.d_bus, 0, size_of::<BusHeader>() as u64),
                    CopySpan::full(&self.d_outbox),
                    CopySpan::full(&self.d_pkts_meta),
                    CopySpan::full(&self.d_pkts),
                ];
                let m = &mut self.mods[idx];
                dispatch_kernel_transfers_rc(
                    &self.env,
                    &mut m.module,
                    "k_mod_step",
                    gx,
                    wg,
                    &[
                        DispatchArg::Buf(self.d_bus.dev_ref()),
                        DispatchArg::Buf(m.d_ctx.dev_ref()),
                        DispatchArg::Buf(m.d_scratch.dev_ref()),
                        DispatchArg::Buf(m.d_rodata.dev_ref()),
                        DispatchArg::U32(m_id),
                        DispatchArg::U32(sstride),
                    ],
                    &uploads,
                    &downloads,
                    self.cfg.timeout_ns,
                )?;
                submits += 1;
            }
            let out_cnt = unsafe {
                (*(self.d_outbox.host_ptr() as *const EventRingHeader))
                    .count
                    .load(Ordering::Acquire)
            };
            let def_cnt = self.bus_ref().defer_count;
            if !any_work && out_cnt == 0 && def_cnt == 0 {
                break;
            }
            if submits >= 256 {
                return Err(-1);
            }
        }
        Ok(submits)
    }

    /// Release all Vulkan pipelines, buffers, and device memory cleanly.
    pub fn destroy(mut self) {
        for m in self.mods.drain(..) {
            m.module.destroy(&self.env);
            self.env.free_managed(m.d_ctx);
            self.env.free_managed(m.d_scratch);
            self.env.free_managed(m.d_rodata);
        }
        self.router_mod.destroy(&self.env);
        self.env.free_managed(self.d_router_rodata);
        self.env.free_managed(self.d_router_stack);
        self.env.free_managed(self.d_router_scratch);
        self.env.free_managed(self.d_indirect);
        self.env.free_managed(self.d_programs);
        self.env.free_managed(self.d_routes);
        self.env.free_managed(self.d_inboxes);
        self.env.free_managed(self.d_defer1);
        self.env.free_managed(self.d_defer0);
        self.env.free_managed(self.d_egress);
        self.env.free_managed(self.d_outbox);
        self.env.free_managed(self.d_pkts_meta);
        self.env.free_managed(self.d_pkts);
        self.env.free_managed(self.d_bus);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vk::{
        VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU, VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU,
    };

    #[test]
    fn mem_mode_auto_resolves_vram_for_discrete_and_cached_for_uma() {
        assert_eq!(
            MemMode::Auto.resolve(VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU),
            MemMode::Vram
        );
        assert_eq!(
            MemMode::Auto.resolve(VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU),
            MemMode::Cached
        );
    }

    #[test]
    fn module_spec_enforces_minimum_alignment_sizes() {
        let s = ModuleSpec::new("mod_echo", 5, 0, 16);
        assert_eq!(s.ctx_bytes, 64);
        assert_eq!(s.scratch_bytes, 64);
        assert_eq!(s.mod_id, 5);
    }

    #[test]
    fn default_runtime_config_uses_auto_mem_wg1_and_parallel_router() {
        let cfg = GpuRuntimeConfig::default();
        assert_eq!(cfg.mem_mode, MemMode::Auto);
        assert_eq!(cfg.default_wg, 1);
        assert!(cfg.parallel_router);
        assert_eq!(cfg.max_pkts, DEFAULT_MAX_PKTS);
        assert_eq!(cfg.ring_cap, DEFAULT_RING_CAP);
    }
}
