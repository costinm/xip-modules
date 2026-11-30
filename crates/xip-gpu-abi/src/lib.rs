#![no_std]

#[cfg(test)]
extern crate std;

pub mod cbor;

use core::future::Future;
use core::mem::{size_of, MaybeUninit};
use core::pin::Pin;
use core::sync::atomic::{AtomicU32, Ordering};
use core::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

pub const ABI_VERSION: u32 = 3;
pub const PKT_STRIDE: usize = 2048;
pub const PKT_HEADROOM: usize = 144;
pub const PKT_TAIL: usize = 60;
pub const PKT_MAX_PAYLOAD: usize = PKT_STRIDE - PKT_HEADROOM - PKT_TAIL; // 1844
pub const PKT_NONE: u32 = 0;

pub const MAX_MODULES: usize = 16;
pub const MAX_ROUTES: usize = 64;
pub const MAX_COMPONENTS: usize = 128;
pub const ROUTES_BUF_ENTRIES: usize = MAX_ROUTES + MAX_COMPONENTS;
pub const ROUTER_INDIRECT_SLOT: usize = MAX_MODULES;
pub const INBOX_CAP: usize = 2048;
pub const MAX_CTXS: usize = 1024;
pub const MAX_ROUTER_IN: usize = 8192;
pub const ROUTER_SCRATCH_HDR_U32S: usize = 16;
pub const ROUTER_SCRATCH_U32S: usize =
    ROUTER_SCRATCH_HDR_U32S + MAX_MODULES * MAX_CTXS + MAX_ROUTER_IN;
pub const CTX_STATELESS: u32 = 0xFFFF_FFFF;

pub const ADDR_MAIN: u32 = 0;
pub const MOD_CPU: u32 = 0xFFFF_FFFF;
pub const METHOD_ANY: u32 = 0xFFFF_FFFF;

// Registered component IDs
pub const COMP_QUIC_AEAD: u32 = 55;
pub const COMP_CEL: u32 = 60;
pub const COMP_APP: u32 = 61;
pub const COMP_HASH: u32 = 62;
pub const COMP_AUDIT: u32 = 63;
pub const COMP_ECHO: u32 = 64;
pub const COMP_CRC: u32 = 65;
pub const COMP_TELEM_TOPIC: u32 = 70;

// Logical module slot IDs (matches GPU inbox / indirect table indices)
pub const MOD_ID_QUIC_AEAD: u32 = 0;
pub const MOD_ID_CEL: u32 = 1;
pub const MOD_ID_APP: u32 = 2;
pub const MOD_ID_HASH: u32 = 3;
pub const MOD_ID_AUDIT: u32 = 4;
pub const MOD_ID_ECHO: u32 = 5;
pub const MOD_ID_CRC: u32 = 6;

// Methods
pub const M_QUIC_RX: u32 = 1;
pub const M_QUIC_TX: u32 = 2;
pub const M_CEL_EVAL: u32 = 1;
pub const M_APP_REQ: u32 = 1;
pub const M_HASH_SHA256: u32 = 1;
pub const M_AUDIT_LOG: u32 = 1;
pub const M_ECHO: u32 = 1;
pub const M_CRC_CHECK: u32 = 1;
pub const M_TELEM_EVT: u32 = 1;

// Event delivery flags
pub const EV_REQUEST: u32 = 1 << 0;
pub const EV_ONEWAY: u32 = 1 << 1;
pub const EV_REPLY: u32 = 1 << 2;
pub const EV_PUBLISH: u32 = 1 << 3;
pub const EV_CANCEL: u32 = 1 << 4;

// Route entry flags
pub const ROUTE_ACTIVE: u32 = 1 << 0;
pub const ROUTE_SUBSCRIBER: u32 = 1 << 1;
pub const ROUTE_FALLBACK: u32 = 1 << 2;

// Status codes (aligned with xip-abi negative errno conventions)
pub const ST_OK: i16 = 0;
pub const ST_ERR_ARG: i16 = -1;
pub const ST_ERR_BUSY: i16 = -5;
pub const ST_ERR_NOMEM: i16 = -6;
pub const ST_ERR_NOTFOUND: i16 = -7;
pub const ST_ERR_SIZE: i16 = -8;
pub const ST_ERR_AUTH: i16 = -11;
pub const ST_ERR_DENIED: i16 = -12;
pub const ST_ERR_CBOR: i16 = -13;
pub const ST_ERR_HOPS: i16 = -14;
pub const ST_ERR_CANCELED: i16 = -15;

pub const APP_SLOT_STRIDE: usize = 512;
pub const APP_SLOTS_PER_CTX: usize = 8;
pub const INBOX_RING_BYTES: usize = 64 + INBOX_CAP * 64; // 131136

/// Fixed 64-byte event descriptor shared across CPU and GPU modules.
/// Payloads live in `d_pkts[pkt_id]`; only `GpuEvent` descriptors move on the bus.
#[repr(C, align(64))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct GpuEvent {
    pub correlation_id: u64,
    pub src_component: u32,
    pub dst_component: u32,
    pub method: u32,
    pub flags: u32,
    pub context_id: u32,
    pub generation: u32,
    pub pkt_id: u32,
    pub data_off: u16,
    pub data_len: u16,
    pub hop_count: u16,
    pub status: i16,
    pub timestamp_us: u32,
    pub aux: [u32; 4],
}
const _: () = assert!(size_of::<GpuEvent>() == 64);

/// Lock-free / single-writer event ring header stored at the front of every ring buffer.
/// Immediately followed in memory by `events: [GpuEvent; cap]`.
#[repr(C, align(64))]
pub struct EventRingHeader {
    pub count: AtomicU32,
    pub cap: u32,
    pub wg_size: u32,
    pub _pad: [u32; 13],
}
const _: () = assert!(size_of::<EventRingHeader>() == 64);

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct RouteEntry {
    pub dst_component: u32,
    pub method: u32,
    pub target_mod: u32,
    pub target_comp: u32,
    pub target_method: u32,
    pub flags: u32,
    pub _pad: [u32; 2],
}
const _: () = assert!(size_of::<RouteEntry>() == 32);

#[repr(C, align(16))]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct DispatchIndirectCmd {
    pub x: u32,
    pub y: u32,
    pub z: u32,
    pub _pad: u32,
}
const _: () = assert!(size_of::<DispatchIndirectCmd>() == 16);

#[repr(C, align(64))]
pub struct BusHeader {
    pub abi_version: u32,
    pub max_pkts: u32,
    pub max_modules: u32,
    pub num_routes: u32,
    pub max_hops: u16,
    pub defer_sel: u16,
    pub defer_count: u32,
    pub defer_cap: u32,
    pub _pad0: u32,

    // Device/host flat BDA pointers
    pub pkts_data: u64,
    pub pkts_meta: u64,
    pub outbox_ring: u64,
    pub egress_ring: u64,
    pub defer_rings: [u64; 2],
    pub inboxes: u64,
    pub routes: u64,
    pub programs: u64,
    pub indirect: u64,
    pub router_scratch: u64,

    // 32-bit atomic allocator & router counters
    pub pkt_next_hint: AtomicU32,
    pub pkt_live: AtomicU32,
    pub dropped_hops: AtomicU32,
    pub dropped_unrouted: AtomicU32,
    pub dropped_overflow: AtomicU32,
    pub deferred_count: AtomicU32,
    pub total_routed: AtomicU32,
    pub total_fanout: AtomicU32,
    pub now_us: AtomicU32,
    pub _pad1: [u32; 3],
}
const _: () = assert!(size_of::<BusHeader>() == 192);

/// Per-connection QUIC crypto state (`mod_quic_aead`).
#[repr(C, align(64))]
#[derive(Clone, Copy)]
pub struct QuicConnCtx {
    pub key: [u8; 32],
    pub rx_count: u32,
    pub tx_count: u32,
    pub last_seq: u32,
    pub order_violations: u32,
    pub _pad: [u32; 20],
}
const _: () = assert!(size_of::<QuicConnCtx>() == 128);

/// Compact CEL policy rule bytecode (`mod_cel`).
pub const CEL_OP_NONE: u32 = 0;
pub const CEL_OP_DENY_OP_EQ: u32 = 1;
pub const CEL_OP_DENY_LEN_GT: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct CelRule {
    pub op: u32,
    pub arg0: u32,
    pub arg1: u32,
    pub arg2: u32,
}
const _: () = assert!(size_of::<CelRule>() == 16);

#[repr(C)]
#[derive(Clone, Copy)]
pub struct CelProgram {
    pub num_rules: u32,
    pub policy_tag: u32,
    pub max_body_len: u32,
    pub _pad: u32,
    pub rules: [CelRule; 16],
}
const _: () = assert!(size_of::<CelProgram>() == 272);

#[repr(C, align(64))]
pub struct AuditCtx {
    pub events_seen: AtomicU32,
    pub crc_sum: AtomicU32,
    pub last_seq: AtomicU32,
    pub bytes_seen: AtomicU32,
    pub _pad: [u32; 12],
}
const _: () = assert!(size_of::<AuditCtx>() == 64);

// ---------- Shared Ring & Packet Helpers ----------

#[inline(always)]
pub unsafe fn ring_events_mut(ring: *mut EventRingHeader) -> *mut GpuEvent {
    (ring as *mut u8).add(size_of::<EventRingHeader>()) as *mut GpuEvent
}

#[inline(always)]
pub unsafe fn ring_push_atomic(ring: *mut EventRingHeader, ev: GpuEvent) -> bool {
    let r = &*ring;
    let idx = r.count.fetch_add(1, Ordering::AcqRel);
    if idx >= r.cap {
        // Clamp excess cleanly using saturating retry or track drop externally
        let _ = r.count.fetch_sub(1, Ordering::AcqRel);
        return false;
    }
    ring_events_mut(ring).add(idx as usize).write(ev);
    true
}

#[inline(always)]
pub unsafe fn ring_push_single(ring: *mut EventRingHeader, ev: GpuEvent) -> bool {
    let r = &*ring;
    let idx = r.count.load(Ordering::Relaxed);
    if idx >= r.cap {
        return false;
    }
    ring_events_mut(ring).add(idx as usize).write(ev);
    r.count.store(idx + 1, Ordering::Release);
    true
}

#[inline(always)]
pub unsafe fn inbox_ptr(bus: *const BusHeader, mod_id: u32) -> *mut EventRingHeader {
    let base = (*bus).inboxes as *mut u8;
    base.add((mod_id as usize) * INBOX_RING_BYTES) as *mut EventRingHeader
}

#[derive(Clone, Copy)]
pub struct EventCtx {
    pub bus: *mut BusHeader,
    pub mod_id: u32,
}

impl EventCtx {
    #[inline(always)]
    pub unsafe fn new(bus: *mut BusHeader, mod_id: u32) -> Self {
        Self { bus, mod_id }
    }

    #[inline(always)]
    pub unsafe fn inbox(&self) -> *mut EventRingHeader {
        inbox_ptr(self.bus, self.mod_id)
    }

    #[inline(always)]
    pub unsafe fn pkt_slice(&self, pkt_id: u32) -> Option<&'static [u8]> {
        let b = &*self.bus;
        if pkt_id == PKT_NONE || pkt_id >= b.max_pkts || b.pkts_data == 0 {
            return None;
        }
        let p = (b.pkts_data as *const u8).add((pkt_id as usize) * PKT_STRIDE);
        Some(core::slice::from_raw_parts(p, PKT_STRIDE))
    }

    #[inline(always)]
    pub unsafe fn pkt_slice_mut(&self, pkt_id: u32) -> Option<&'static mut [u8]> {
        let b = &*self.bus;
        if pkt_id == PKT_NONE || pkt_id >= b.max_pkts || b.pkts_data == 0 {
            return None;
        }
        let p = (b.pkts_data as *mut u8).add((pkt_id as usize) * PKT_STRIDE);
        Some(core::slice::from_raw_parts_mut(p, PKT_STRIDE))
    }

    #[inline(never)]
    pub unsafe fn pkt_alloc(&self) -> u32 {
        let b = &*self.bus;
        if b.max_pkts <= 1 || b.pkts_meta == 0 {
            return PKT_NONE;
        }
        let usable = (b.max_pkts - 1) as usize;
        let meta = b.pkts_meta as *const AtomicU32;
        let start = (b.pkt_next_hint.fetch_add(1, Ordering::Relaxed) as usize) % usable;
        for step in 0..usable {
            let mut slot0 = start + step;
            if slot0 >= usable {
                slot0 -= usable;
            }
            let idx = 1 + slot0;
            if (*meta.add(idx))
                .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                b.pkt_live.fetch_add(1, Ordering::Relaxed);
                return idx as u32;
            }
        }
        PKT_NONE
    }

    #[inline(never)]
    pub unsafe fn pkt_keep(&self, pkt_id: u32) {
        self.pkt_keep_n(pkt_id, 1);
    }

    #[inline(never)]
    pub unsafe fn pkt_keep_n(&self, pkt_id: u32, extra: u32) {
        let b = &*self.bus;
        if extra == 0 || pkt_id == PKT_NONE || pkt_id >= b.max_pkts || b.pkts_meta == 0 {
            return;
        }
        let meta = b.pkts_meta as *const AtomicU32;
        (*meta.add(pkt_id as usize)).fetch_add(extra, Ordering::AcqRel);
    }

    #[inline(never)]
    pub unsafe fn pkt_free(&self, pkt_id: u32) {
        let b = &*self.bus;
        if pkt_id == PKT_NONE || pkt_id >= b.max_pkts || b.pkts_meta == 0 {
            return;
        }
        let meta = b.pkts_meta as *const AtomicU32;
        let prev = (*meta.add(pkt_id as usize)).fetch_sub(1, Ordering::AcqRel);
        if prev == 1 {
            b.pkt_live.fetch_sub(1, Ordering::Relaxed);
        }
    }

    #[inline(never)]
    pub unsafe fn emit(&self, ev: GpuEvent) -> bool {
        let b = &*self.bus;
        let out = b.outbox_ring as *mut EventRingHeader;
        if ring_push_atomic(out, ev) {
            true
        } else {
            b.dropped_overflow.fetch_add(1, Ordering::Relaxed);
            self.pkt_free(ev.pkt_id);
            false
        }
    }

    #[inline(always)]
    pub unsafe fn program(&self, idx: usize) -> *const CelProgram {
        ( (*self.bus).programs as *const CelProgram ).add(idx)
    }
}

// ---------- O(1) Unicast Route LUT + CPU/GPU Bus Routers ----------

/// Populate the direct-indexed O(1) unicast LUT stored immediately after `routes[0..MAX_ROUTES]`.
/// Entries with multiple active unicast routes for the same `dst_component` (e.g. distinct methods)
/// set `ROUTE_FALLBACK` so lookup falls back to scanning `routes[0..num_routes]`.
pub unsafe fn rebuild_route_lut(routes_base: *mut RouteEntry, num_routes: u32) {
    let lut = routes_base.add(MAX_ROUTES);
    for c in 0..MAX_COMPONENTS {
        lut.add(c).write(RouteEntry::default());
    }
    let n = (num_routes as usize).min(MAX_ROUTES);
    for i in 0..n {
        let r = *routes_base.add(i);
        if (r.flags & (ROUTE_ACTIVE | ROUTE_SUBSCRIBER)) != ROUTE_ACTIVE {
            continue;
        }
        let comp = r.dst_component as usize;
        if comp >= MAX_COMPONENTS {
            continue;
        }
        let slot = &mut *lut.add(comp);
        if (slot.flags & ROUTE_ACTIVE) == 0 {
            *slot = r;
        } else {
            slot.flags |= ROUTE_FALLBACK;
        }
    }
}

#[inline(always)]
unsafe fn lookup_unicast(
    routes: *const RouteEntry,
    n_routes: usize,
    dst_component: u32,
    method: u32,
) -> (bool, RouteEntry) {
    if (dst_component as usize) < MAX_COMPONENTS {
        let lut_e = *routes.add(MAX_ROUTES + (dst_component as usize));
        if (lut_e.flags & ROUTE_FALLBACK) == 0 {
            if (lut_e.flags & ROUTE_ACTIVE) != 0
                && (lut_e.method == METHOD_ANY || lut_e.method == method)
            {
                return (true, lut_e);
            }
            return (false, RouteEntry::default());
        }
    }

    let mut found_idx: u32 = u32::MAX;
    let mut r_i: usize = 0;
    while r_i < n_routes {
        let r = *routes.add(r_i);
        let is_first = (found_idx == u32::MAX) as u32;
        let is_uni = ((r.flags & (ROUTE_ACTIVE | ROUTE_SUBSCRIBER)) == ROUTE_ACTIVE) as u32;
        let comp_ok = (r.dst_component == dst_component) as u32;
        let meth_ok = ((r.method == METHOD_ANY) as u32) | ((r.method == method) as u32);
        let hit = is_first & is_uni & comp_ok & meth_ok;
        let mask = 0u32.wrapping_sub(hit);
        found_idx = (found_idx & !mask) | ((r_i as u32) & mask);
        r_i += 1;
    }
    if found_idx == u32::MAX {
        (false, RouteEntry::default())
    } else {
        (true, *routes.add(found_idx as usize))
    }
}

#[inline(always)]
unsafe fn reset_router_scratch_tables(scratch: *mut u32) {
    let ctx_winner = scratch.add(ROUTER_SCRATCH_HDR_U32S);
    let mut i = 0usize;
    while i < MAX_MODULES * MAX_CTXS {
        *ctx_winner.add(i) = u32::MAX;
        i += 1;
    }
    let defer_mark = scratch.add(ROUTER_SCRATCH_HDR_U32S + MAX_MODULES * MAX_CTXS);
    let mut j = 0usize;
    while j < MAX_ROUTER_IN {
        *defer_mark.add(j) = 0;
        j += 1;
    }
}

#[inline(always)]
unsafe fn advance_round_gen(scratch: *mut u32) -> u32 {
    let mut round_gen = (*scratch).wrapping_add(1);
    if round_gen == 0 || round_gen >= 65535 {
        reset_router_scratch_tables(scratch);
        round_gen = 1;
    }
    *scratch = round_gen;
    round_gen
}

#[inline(always)]
unsafe fn route_deliver(
    b: &BusHeader,
    ctx: &EventCtx,
    mut ev: GpuEvent,
    target_mod: u32,
    defer_out: *mut EventRingHeader,
    ctx_winner: *mut u32,
    round_tag: u32,
) {
    if target_mod == MOD_CPU || ev.dst_component == ADDR_MAIN {
        let eg = b.egress_ring as *mut EventRingHeader;
        if !ring_push_single(eg, ev) {
            b.dropped_overflow.fetch_add(1, Ordering::Relaxed);
            ctx.pkt_free(ev.pkt_id);
        }
        return;
    }
    if target_mod >= b.max_modules {
        b.dropped_unrouted.fetch_add(1, Ordering::Relaxed);
        ctx.pkt_free(ev.pkt_id);
        return;
    }

    if ev.context_id != CTX_STATELESS {
        let slot_idx = (target_mod as usize) * MAX_CTXS + ((ev.context_id as usize) & (MAX_CTXS - 1));
        if (*ctx_winner.add(slot_idx) & 0xFFFF_0000) == round_tag {
            // Preserve per-context FIFO exclusivity: defer second event to next round
            ev.flags &= !EV_PUBLISH;
            if ev.hop_count > 0 {
                ev.hop_count -= 1; // Do not charge hop count for deferral
            }
            if ring_push_single(defer_out, ev) {
                b.deferred_count.fetch_add(1, Ordering::Relaxed);
            } else {
                b.dropped_overflow.fetch_add(1, Ordering::Relaxed);
                ctx.pkt_free(ev.pkt_id);
            }
            return;
        }
        *ctx_winner.add(slot_idx) = round_tag;
    }

    let inb = inbox_ptr(b as *const BusHeader, target_mod);
    if !ring_push_single(inb, ev) {
        b.dropped_overflow.fetch_add(1, Ordering::Relaxed);
        ctx.pkt_free(ev.pkt_id);
    } else {
        b.total_routed.fetch_add(1, Ordering::Relaxed);
    }
}

#[inline(never)]
pub unsafe fn route_step(bus: *mut BusHeader, default_wg: u32) {
    let b = &mut *bus;
    let ctx = EventCtx::new(bus, 0);
    let routes = b.routes as *const RouteEntry;
    let n_routes = (b.num_routes as usize).min(MAX_ROUTES);

    let sel = (b.defer_sel as usize) & 1;
    let defer_in = b.defer_rings[sel] as *mut EventRingHeader;
    let defer_out = b.defer_rings[sel ^ 1] as *mut EventRingHeader;
    let outbox = b.outbox_ring as *mut EventRingHeader;

    let scratch = b.router_scratch as *mut u32;
    let round_gen = advance_round_gen(scratch);
    let round_tag = (0xFFFFu32 - round_gen) << 16;
    let ctx_winner = scratch.add(ROUTER_SCRATCH_HDR_U32S);

    // Clear module inboxes and outgoing defer ring cleanly
    for m in 0..(b.max_modules as usize).min(MAX_MODULES) {
        let inb = inbox_ptr(bus, m as u32);
        (*inb).count.store(0, Ordering::Relaxed);
    }
    (*defer_out).count.store(0, Ordering::Relaxed);

    let n_defer = b.defer_count.min((*defer_in).cap);
    let n_out = (*outbox).count.load(Ordering::Acquire).min((*outbox).cap);
    (*outbox).count.store(0, Ordering::Relaxed);

    let total_in = (n_defer as usize) + (n_out as usize);
    for i in 0..total_in {
        let mut ev = if i < (n_defer as usize) {
            ring_events_mut(defer_in).add(i).read()
        } else {
            ring_events_mut(outbox).add(i - (n_defer as usize)).read()
        };

        if ev.hop_count >= b.max_hops {
            b.dropped_hops.fetch_add(1, Ordering::Relaxed);
            ctx.pkt_free(ev.pkt_id);
            continue;
        }
        if ev.dst_component == ADDR_MAIN {
            ev.hop_count = ev.hop_count.wrapping_add(1);
            let eg = b.egress_ring as *mut EventRingHeader;
            if !ring_push_single(eg, ev) {
                b.dropped_overflow.fetch_add(1, Ordering::Relaxed);
                ctx.pkt_free(ev.pkt_id);
            }
            continue;
        }

        if (ev.flags & EV_PUBLISH) != 0 {
            let mut match_cnt = 0u32;
            let mut r_i = 0usize;
            while r_i < n_routes {
                let r = *routes.add(r_i);
                let is_sub = ((r.flags & (ROUTE_ACTIVE | ROUTE_SUBSCRIBER)) == (ROUTE_ACTIVE | ROUTE_SUBSCRIBER)) as u32;
                let comp_ok = (r.dst_component == ev.dst_component) as u32;
                let meth_ok = ((r.method == METHOD_ANY) as u32) | ((r.method == ev.method) as u32);
                match_cnt += is_sub & comp_ok & meth_ok;
                r_i += 1;
            }
            if match_cnt == 0 {
                ctx.pkt_free(ev.pkt_id);
                continue;
            }
            if match_cnt > 1 {
                ctx.pkt_keep_n(ev.pkt_id, match_cnt - 1);
            }
            b.total_fanout.fetch_add(match_cnt, Ordering::Relaxed);
            for r_i in 0..n_routes {
                let r = &*routes.add(r_i);
                if (r.flags & (ROUTE_ACTIVE | ROUTE_SUBSCRIBER)) == (ROUTE_ACTIVE | ROUTE_SUBSCRIBER)
                    && r.dst_component == ev.dst_component
                    && (r.method == METHOD_ANY || r.method == ev.method)
                {
                    let mut sub = ev;
                    sub.flags = (ev.flags & !EV_PUBLISH) | EV_ONEWAY;
                    sub.dst_component = r.target_comp;
                    if r.target_method != METHOD_ANY {
                        sub.method = r.target_method;
                    }
                    sub.hop_count = sub.hop_count.wrapping_add(1);
                    route_deliver(b, &ctx, sub, r.target_mod, defer_out, ctx_winner, round_tag);
                }
            }
        } else {
            let (found, r) = lookup_unicast(routes, n_routes, ev.dst_component, ev.method);
            if !found {
                b.dropped_unrouted.fetch_add(1, Ordering::Relaxed);
                ctx.pkt_free(ev.pkt_id);
                continue;
            }
            if r.target_comp != 0 {
                ev.dst_component = r.target_comp;
            }
            if r.target_method != METHOD_ANY {
                ev.method = r.target_method;
            }
            ev.hop_count = ev.hop_count.wrapping_add(1);
            route_deliver(b, &ctx, ev, r.target_mod, defer_out, ctx_winner, round_tag);
        }
    }

    (*defer_in).count.store(0, Ordering::Relaxed);
    b.defer_sel = (sel ^ 1) as u16;
    b.defer_count = (*defer_out).count.load(Ordering::Relaxed);

    let indirect = b.indirect as *mut DispatchIndirectCmd;
    if !indirect.is_null() {
        for m in 0..(b.max_modules as usize).min(MAX_MODULES) {
            let inb = inbox_ptr(bus, m as u32);
            let cnt = (*inb).count.load(Ordering::Relaxed).min((*inb).cap);
            let wg = (*inb).wg_size.max(default_wg).max(1);
            let gx = if cnt == 0 { 0 } else { (cnt + wg - 1) / wg };
            indirect.add(m).write(DispatchIndirectCmd {
                x: gx,
                y: 1,
                z: 1,
                _pad: 0,
            });
        }
    }
}

// ---------- Parallel Multi-Lane GPU Bus Router (Prep -> Claim -> Emit -> Finalize) ----------

/// Pass 0 (`gx = 1, wg = 16`): clear module inboxes in parallel, snapshot `n_defer`/`n_out`,
/// advance `round_gen` (clearing tables only on 65535 wrap), and write `d_indirect[ROUTER_INDIRECT_SLOT]`.
#[inline(never)]
pub unsafe fn router_prep_lane(bus: *mut BusHeader, router_wg: u32, lane: u32) {
    let b = &*bus;
    let max_m = (b.max_modules as usize).min(MAX_MODULES);
    if (lane as usize) < max_m {
        let inb = inbox_ptr(bus, lane);
        (*inb).count.store(0, Ordering::Relaxed);
    }
    if lane == 0 {
        let scratch = b.router_scratch as *mut u32;
        let round_gen = advance_round_gen(scratch);
        let sel = (b.defer_sel as usize) & 1;
        let defer_in = b.defer_rings[sel] as *mut EventRingHeader;
        let defer_out = b.defer_rings[sel ^ 1] as *mut EventRingHeader;
        let outbox = b.outbox_ring as *mut EventRingHeader;

        let n_defer = b.defer_count.min((*defer_in).cap);
        let n_out = (*outbox).count.load(Ordering::Acquire).min((*outbox).cap);
        let total_in = (n_defer + n_out).min(MAX_ROUTER_IN as u32);

        (*defer_out).count.store(0, Ordering::Relaxed);
        *scratch.add(1) = n_defer;
        *scratch.add(2) = n_out;
        *scratch.add(3) = total_in;
        *scratch.add(4) = sel as u32;
        (*(scratch.add(5) as *const AtomicU32)).store(0, Ordering::Relaxed);

        let indirect = b.indirect as *mut DispatchIndirectCmd;
        if !indirect.is_null() {
            let rwg = router_wg.max(1);
            let rgx = if total_in == 0 { 0 } else { (total_in + rwg - 1) / rwg };
            indirect.add(ROUTER_INDIRECT_SLOT).write(DispatchIndirectCmd {
                x: rgx,
                y: 1,
                z: 1,
                _pad: 0,
            });
        }
        let _ = round_gen;
    }
}

/// Pass 1 (`indirect[ROUTER_INDIRECT_SLOT]`): stateful GPU-bound unicast events race via
/// `atomic_min(&ctx_winner[slot], round_tag | lane)` so strictly the lowest input index wins FIFO.
#[inline(never)]
pub unsafe fn router_claim_lane(bus: *mut BusHeader, lane: u32) {
    let b = &*bus;
    let scratch = b.router_scratch as *const u32;
    let total_in = *scratch.add(3);
    if lane >= total_in {
        return;
    }
    let round_gen = *scratch;
    let n_defer = *scratch.add(1);
    let sel = (*scratch.add(4) as usize) & 1;
    let defer_in = b.defer_rings[sel] as *mut EventRingHeader;
    let outbox = b.outbox_ring as *mut EventRingHeader;

    let ev = if lane < n_defer {
        ring_events_mut(defer_in).add(lane as usize).read()
    } else {
        ring_events_mut(outbox).add((lane - n_defer) as usize).read()
    };

    if ev.hop_count >= b.max_hops
        || ev.dst_component == ADDR_MAIN
        || (ev.flags & EV_PUBLISH) != 0
        || ev.context_id == CTX_STATELESS
    {
        return;
    }

    let routes = b.routes as *const RouteEntry;
    let n_routes = (b.num_routes as usize).min(MAX_ROUTES);
    let (found, r) = lookup_unicast(routes, n_routes, ev.dst_component, ev.method);
    if !found || r.target_mod == MOD_CPU || r.target_mod >= b.max_modules {
        return;
    }

    let slot = (r.target_mod as usize) * MAX_CTXS + ((ev.context_id as usize) & (MAX_CTXS - 1));
    let round_tag = (0xFFFFu32 - round_gen) << 16;
    let key = round_tag | (lane & 0xFFFF);
    let ctx_winner = (b.router_scratch as *const AtomicU32).add(ROUTER_SCRATCH_HDR_U32S);
    let _ = (*ctx_winner.add(slot)).fetch_min(key, Ordering::AcqRel);
}

/// Pass 2 (`indirect[ROUTER_INDIRECT_SLOT]`): deliver winning/stateless/egress/pub-sub events in
/// parallel via `ring_push_atomic`; mark losing same-context events in `defer_mark[lane] = round_gen`.
#[inline(never)]
pub unsafe fn router_emit_lane(bus: *mut BusHeader, lane: u32) {
    let b = &*bus;
    let scratch = b.router_scratch as *mut u32;
    let total_in = *scratch.add(3);
    if lane >= total_in {
        return;
    }
    let ctx = EventCtx::new(bus, 0);
    let round_gen = *scratch;
    let n_defer = *scratch.add(1);
    let sel = (*scratch.add(4) as usize) & 1;
    let defer_in = b.defer_rings[sel] as *mut EventRingHeader;
    let outbox = b.outbox_ring as *mut EventRingHeader;
    let egress = b.egress_ring as *mut EventRingHeader;

    let mut ev = if lane < n_defer {
        ring_events_mut(defer_in).add(lane as usize).read()
    } else {
        ring_events_mut(outbox).add((lane - n_defer) as usize).read()
    };

    if ev.hop_count >= b.max_hops {
        b.dropped_hops.fetch_add(1, Ordering::Relaxed);
        ctx.pkt_free(ev.pkt_id);
        return;
    }
    if ev.dst_component == ADDR_MAIN {
        ev.hop_count = ev.hop_count.wrapping_add(1);
        if !ring_push_atomic(egress, ev) {
            b.dropped_overflow.fetch_add(1, Ordering::Relaxed);
            ctx.pkt_free(ev.pkt_id);
        }
        return;
    }

    let routes = b.routes as *const RouteEntry;
    let n_routes = (b.num_routes as usize).min(MAX_ROUTES);

    if (ev.flags & EV_PUBLISH) != 0 {
        let mut match_cnt = 0u32;
        let mut r_i = 0usize;
        while r_i < n_routes {
            let r = *routes.add(r_i);
            let is_sub =
                ((r.flags & (ROUTE_ACTIVE | ROUTE_SUBSCRIBER)) == (ROUTE_ACTIVE | ROUTE_SUBSCRIBER)) as u32;
            let comp_ok = (r.dst_component == ev.dst_component) as u32;
            let meth_ok = ((r.method == METHOD_ANY) as u32) | ((r.method == ev.method) as u32);
            match_cnt += is_sub & comp_ok & meth_ok;
            r_i += 1;
        }
        if match_cnt == 0 {
            ctx.pkt_free(ev.pkt_id);
            return;
        }
        if match_cnt > 1 {
            ctx.pkt_keep_n(ev.pkt_id, match_cnt - 1);
        }
        b.total_fanout.fetch_add(match_cnt, Ordering::Relaxed);

        let mut r_j = 0usize;
        while r_j < n_routes {
            let r = *routes.add(r_j);
            if (r.flags & (ROUTE_ACTIVE | ROUTE_SUBSCRIBER)) == (ROUTE_ACTIVE | ROUTE_SUBSCRIBER)
                && r.dst_component == ev.dst_component
                && (r.method == METHOD_ANY || r.method == ev.method)
            {
                let mut sub = ev;
                sub.flags = (ev.flags & !EV_PUBLISH) | EV_ONEWAY;
                sub.dst_component = r.target_comp;
                if r.target_method != METHOD_ANY {
                    sub.method = r.target_method;
                }
                sub.hop_count = sub.hop_count.wrapping_add(1);
                if r.target_mod == MOD_CPU || sub.dst_component == ADDR_MAIN {
                    if !ring_push_atomic(egress, sub) {
                        b.dropped_overflow.fetch_add(1, Ordering::Relaxed);
                        ctx.pkt_free(sub.pkt_id);
                    }
                } else if r.target_mod < b.max_modules {
                    let inb = inbox_ptr(bus, r.target_mod);
                    if !ring_push_atomic(inb, sub) {
                        b.dropped_overflow.fetch_add(1, Ordering::Relaxed);
                        ctx.pkt_free(sub.pkt_id);
                    } else {
                        b.total_routed.fetch_add(1, Ordering::Relaxed);
                    }
                } else {
                    b.dropped_unrouted.fetch_add(1, Ordering::Relaxed);
                    ctx.pkt_free(sub.pkt_id);
                }
            }
            r_j += 1;
        }
        return;
    }

    let (found, r) = lookup_unicast(routes, n_routes, ev.dst_component, ev.method);
    if !found {
        b.dropped_unrouted.fetch_add(1, Ordering::Relaxed);
        ctx.pkt_free(ev.pkt_id);
        return;
    }
    if r.target_comp != 0 {
        ev.dst_component = r.target_comp;
    }
    if r.target_method != METHOD_ANY {
        ev.method = r.target_method;
    }
    if r.target_mod == MOD_CPU || ev.dst_component == ADDR_MAIN {
        ev.hop_count = ev.hop_count.wrapping_add(1);
        if !ring_push_atomic(egress, ev) {
            b.dropped_overflow.fetch_add(1, Ordering::Relaxed);
            ctx.pkt_free(ev.pkt_id);
        }
        return;
    }
    if r.target_mod >= b.max_modules {
        b.dropped_unrouted.fetch_add(1, Ordering::Relaxed);
        ctx.pkt_free(ev.pkt_id);
        return;
    }

    if ev.context_id != CTX_STATELESS {
        let slot = (r.target_mod as usize) * MAX_CTXS + ((ev.context_id as usize) & (MAX_CTXS - 1));
        let round_tag = (0xFFFFu32 - round_gen) << 16;
        let key = round_tag | (lane & 0xFFFF);
        let ctx_winner = (b.router_scratch as *const AtomicU32).add(ROUTER_SCRATCH_HDR_U32S);
        let win = (*ctx_winner.add(slot)).load(Ordering::Acquire);
        if win != key {
            let defer_mark = scratch.add(ROUTER_SCRATCH_HDR_U32S + MAX_MODULES * MAX_CTXS);
            *defer_mark.add(lane as usize) = round_gen;
            (*(scratch.add(5) as *const AtomicU32)).fetch_add(1, Ordering::Relaxed);
            b.deferred_count.fetch_add(1, Ordering::Relaxed);
            return;
        }
    }

    ev.hop_count = ev.hop_count.wrapping_add(1);
    let inb = inbox_ptr(bus, r.target_mod);
    if !ring_push_atomic(inb, ev) {
        b.dropped_overflow.fetch_add(1, Ordering::Relaxed);
        ctx.pkt_free(ev.pkt_id);
    } else {
        b.total_routed.fetch_add(1, Ordering::Relaxed);
    }
}

/// Pass 3 (`gx = 1, wg = 16`): compute `d_indirect[0..15]` in parallel; lane 0 compacts any
/// deferred events in strict ascending arrival order (fast-path no-op when `defer_any == 0`),
/// clears `outbox`/`defer_in`, and flips `defer_sel`.
#[inline(never)]
pub unsafe fn router_finalize_lane(bus: *mut BusHeader, default_wg: u32, lane: u32) {
    let b = &mut *bus;
    let max_m = (b.max_modules as usize).min(MAX_MODULES);
    let indirect = b.indirect as *mut DispatchIndirectCmd;
    if !indirect.is_null() && (lane as usize) < max_m {
        let inb = inbox_ptr(bus, lane);
        let cnt = (*inb).count.load(Ordering::Acquire).min((*inb).cap);
        let wg = (*inb).wg_size.max(default_wg).max(1);
        let gx = if cnt == 0 { 0 } else { (cnt + wg - 1) / wg };
        indirect.add(lane as usize).write(DispatchIndirectCmd {
            x: gx,
            y: 1,
            z: 1,
            _pad: 0,
        });
    }

    if lane == 0 {
        let scratch = b.router_scratch as *mut u32;
        let round_gen = *scratch;
        let n_defer = *scratch.add(1) as usize;
        let total_in = *scratch.add(3) as usize;
        let sel = (*scratch.add(4) as usize) & 1;
        let defer_any = (*(scratch.add(5) as *const AtomicU32)).load(Ordering::Acquire);

        let defer_in = b.defer_rings[sel] as *mut EventRingHeader;
        let defer_out = b.defer_rings[sel ^ 1] as *mut EventRingHeader;
        let outbox = b.outbox_ring as *mut EventRingHeader;

        let mut out_cnt = 0u32;
        if defer_any != 0 {
            let ctx = EventCtx::new(bus, 0);
            let defer_mark = scratch.add(ROUTER_SCRATCH_HDR_U32S + MAX_MODULES * MAX_CTXS);
            let cap = (*defer_out).cap;
            let mut i = 0usize;
            while i < total_in {
                if *defer_mark.add(i) == round_gen {
                    let mut ev = if i < n_defer {
                        ring_events_mut(defer_in).add(i).read()
                    } else {
                        ring_events_mut(outbox).add(i - n_defer).read()
                    };
                    ev.flags &= !EV_PUBLISH;
                    if out_cnt < cap {
                        ring_events_mut(defer_out).add(out_cnt as usize).write(ev);
                        out_cnt += 1;
                    } else {
                        b.dropped_overflow.fetch_add(1, Ordering::Relaxed);
                        ctx.pkt_free(ev.pkt_id);
                    }
                }
                i += 1;
            }
            (*defer_out).count.store(out_cnt, Ordering::Release);
        }

        (*outbox).count.store(0, Ordering::Release);
        (*defer_in).count.store(0, Ordering::Release);
        b.defer_sel = (sel ^ 1) as u16;
        b.defer_count = out_cnt;
    }
}

pub unsafe fn init_pkt_pool(bus: *mut BusHeader) {
    let b = &mut *bus;
    if b.pkts_meta != 0 {
        let meta = b.pkts_meta as *const AtomicU32;
        for i in 0..b.max_pkts as usize {
            (*meta.add(i)).store(0, Ordering::Relaxed);
        }
    }
    if b.router_scratch != 0 {
        let scratch = b.router_scratch as *mut u32;
        let mut h = 0usize;
        while h < ROUTER_SCRATCH_HDR_U32S {
            *scratch.add(h) = 0;
            h += 1;
        }
        reset_router_scratch_tables(scratch);
    }
    b.pkt_next_hint.store(0, Ordering::Relaxed);
    b.pkt_live.store(0, Ordering::Relaxed);
    b.dropped_hops.store(0, Ordering::Relaxed);
    b.dropped_unrouted.store(0, Ordering::Relaxed);
    b.dropped_overflow.store(0, Ordering::Relaxed);
    b.deferred_count.store(0, Ordering::Relaxed);
    b.total_routed.store(0, Ordering::Relaxed);
    b.total_fanout.store(0, Ordering::Relaxed);
    b.defer_sel = 0;
    b.defer_count = 0;
}

// ---------- Compact Pinned Async Coroutine Slot (no payload buffers in Future!) ----------

#[repr(C)]
pub struct PollBridge {
    pub reply_seq: u32,
    pub reply_pkt: u32,
    pub reply_off: u16,
    pub reply_len: u16,
    pub reply_status: i16,
    pub _pad: u16,
}

impl PollBridge {
    #[inline(always)]
    pub fn from_context<'a>(cx: &Context<'a>) -> &'a Self {
        let p = cx.waker().data() as *const PollBridge;
        unsafe { &*p }
    }
}

#[derive(Clone, Copy)]
pub struct AsyncReply {
    pub pkt_id: u32,
    pub data_off: u16,
    pub data_len: u16,
    pub status: i16,
}

pub struct WaitReply {
    expected_gen: u32,
}

impl Future for WaitReply {
    type Output = AsyncReply;

    #[inline]
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let b = PollBridge::from_context(cx);
        if b.reply_seq == self.expected_gen && self.expected_gen != 0 {
            Poll::Ready(AsyncReply {
                pkt_id: b.reply_pkt,
                data_off: b.reply_off,
                data_len: b.reply_len,
                status: b.reply_status,
            })
        } else {
            Poll::Pending
        }
    }
}

#[inline(always)]
pub fn wait_reply(expected_gen: u32) -> WaitReply {
    WaitReply { expected_gen }
}

/// Drop guard that automatically releases a retained packet if a suspended async task is canceled.
pub struct PacketGuard {
    pub ctx: EventCtx,
    pub pkt_id: u32,
}

impl PacketGuard {
    #[inline(always)]
    pub fn new(ctx: EventCtx, pkt_id: u32) -> Self {
        Self { ctx, pkt_id }
    }

    #[inline(always)]
    pub fn disarm(mut self) -> u32 {
        let p = self.pkt_id;
        self.pkt_id = PKT_NONE;
        p
    }
}

impl Drop for PacketGuard {
    #[inline]
    fn drop(&mut self) {
        if self.pkt_id != PKT_NONE {
            unsafe { self.ctx.pkt_free(self.pkt_id) };
            self.pkt_id = PKT_NONE;
        }
    }
}

#[repr(C)]
pub struct TaskSlot<F> {
    pub active: u32,
    pub generation: u32,
    pub poll_count: u32,
    pub cancel_count: u32,
    pub future: MaybeUninit<F>,
}

impl<F> TaskSlot<F> {
    pub const fn empty() -> Self {
        Self {
            active: 0,
            generation: 0,
            poll_count: 0,
            cancel_count: 0,
            future: MaybeUninit::uninit(),
        }
    }
}

static NOOP_VTABLE: RawWakerVTable = RawWakerVTable::new(
    |p| RawWaker::new(p, &NOOP_VTABLE),
    |_| {},
    |_| {},
    |_| {},
);

#[inline]
unsafe fn make_waker(bridge: &PollBridge) -> Waker {
    Waker::from_raw(RawWaker::new((bridge as *const PollBridge).cast(), &NOOP_VTABLE))
}

#[inline]
pub unsafe fn drive_async_slot<F, M>(
    ctx: &EventCtx,
    ev: &GpuEvent,
    slot: *mut TaskSlot<F>,
    make_fut: M,
) where
    F: Future<Output = ()>,
    M: FnOnce(EventCtx, GpuEvent) -> F,
{
    let st = &mut *slot;
    if (ev.flags & EV_CANCEL) != 0 {
        if st.active != 0 && st.generation == ev.generation {
            core::ptr::drop_in_place(st.future.as_mut_ptr());
            st.active = 0;
            st.cancel_count = st.cancel_count.wrapping_add(1);
        }
        ctx.pkt_free(ev.pkt_id);
        return;
    }

    let is_reply = (ev.flags & EV_REPLY) != 0;
    if !is_reply {
        // Fresh request starts a pinned coroutine in `slot`
        if st.active != 0 {
            core::ptr::drop_in_place(st.future.as_mut_ptr());
            st.active = 0;
        }
        st.generation = ev.generation;
        st.poll_count = 0;
        st.future.as_mut_ptr().write(make_fut(*ctx, *ev));
        st.active = 1;
    } else if st.active == 0 || st.generation != ev.generation {
        // Stale reply for an already completed or canceled coroutine
        ctx.pkt_free(ev.pkt_id);
        return;
    }

    let bridge = PollBridge {
        reply_seq: if is_reply { ev.generation } else { 0 },
        reply_pkt: if is_reply { ev.pkt_id } else { PKT_NONE },
        reply_off: ev.data_off,
        reply_len: ev.data_len,
        reply_status: ev.status,
        _pad: 0,
    };
    let waker = make_waker(&bridge);
    let mut cx = Context::from_waker(&waker);
    let fut = Pin::new_unchecked(&mut *st.future.as_mut_ptr());
    st.poll_count = st.poll_count.wrapping_add(1);
    if let Poll::Ready(()) = fut.poll(&mut cx) {
        core::ptr::drop_in_place(st.future.as_mut_ptr());
        st.active = 0;
    }
}

// ---------- Crypto Primitives (SHA-256 + RFC 8439 AEAD + CRC32) ----------

pub fn crc32_bytes(data: &[u8]) -> u32 {
    let mut crc = 0xffff_ffffu32;
    let mut i = 0;
    while i < data.len() {
        crc ^= data[i] as u32;
        let mut bit = 0;
        while bit < 8 {
            let mask = 0u32.wrapping_sub(crc & 1);
            crc = (crc >> 1) ^ (0xedb8_8320u32 & mask);
            bit += 1;
        }
        i += 1;
    }
    !crc
}

pub static SHA256_IV: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
    0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

pub static SHA256_K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

pub static CHACHA_SIGMA: [u32; 4] = [0x61707865, 0x3320646e, 0x79622d32, 0x6b206574];

#[derive(Clone, Copy)]
pub struct Sha256 {
    state: [u32; 8],
    block: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            state: SHA256_IV,
            block: [0; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    fn compress(state: &mut [u32; 8], block: &[u8; 64]) {
        let mut w = [0u32; 64];
        let mut i = 0;
        while i < 16 {
            let j = i * 4;
            w[i] = u32::from_be_bytes([block[j], block[j + 1], block[j + 2], block[j + 3]]);
            i += 1;
        }
        while i < 64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
            i += 1;
        }
        let mut a = state[0];
        let mut b = state[1];
        let mut c = state[2];
        let mut d = state[3];
        let mut e = state[4];
        let mut f = state[5];
        let mut g = state[6];
        let mut h = state[7];
        let mut r = 0;
        while r < 64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(SHA256_K[r])
                .wrapping_add(w[r]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
            r += 1;
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    pub fn update(&mut self, data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        let mut idx = 0;
        if self.buf_len > 0 {
            while idx < data.len() && self.buf_len < 64 {
                self.block[self.buf_len] = data[idx];
                self.buf_len += 1;
                idx += 1;
            }
            if self.buf_len == 64 {
                Self::compress(&mut self.state, &self.block);
                self.buf_len = 0;
            }
        }
        while idx + 64 <= data.len() {
            let mut blk = [0u8; 64];
            blk.copy_from_slice(&data[idx..idx + 64]);
            Self::compress(&mut self.state, &blk);
            idx += 64;
        }
        while idx < data.len() {
            self.block[self.buf_len] = data[idx];
            self.buf_len += 1;
            idx += 1;
        }
    }

    pub fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.block[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            while self.buf_len < 64 {
                self.block[self.buf_len] = 0;
                self.buf_len += 1;
            }
            Self::compress(&mut self.state, &self.block);
            self.buf_len = 0;
        }
        while self.buf_len < 56 {
            self.block[self.buf_len] = 0;
            self.buf_len += 1;
        }
        let len_be = bit_len.to_be_bytes();
        self.block[56..64].copy_from_slice(&len_be);
        Self::compress(&mut self.state, &self.block);

        let mut out = [0u8; 32];
        let mut i = 0;
        while i < 8 {
            let b = self.state[i].to_be_bytes();
            out[i * 4..i * 4 + 4].copy_from_slice(&b);
            i += 1;
        }
        out
    }
}

#[inline(always)]
fn qr(x: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize) {
    x[a] = x[a].wrapping_add(x[b]);
    x[d] ^= x[a];
    x[d] = x[d].rotate_left(16);
    x[c] = x[c].wrapping_add(x[d]);
    x[b] ^= x[c];
    x[b] = x[b].rotate_left(12);
    x[a] = x[a].wrapping_add(x[b]);
    x[d] ^= x[a];
    x[d] = x[d].rotate_left(8);
    x[c] = x[c].wrapping_add(x[d]);
    x[b] ^= x[c];
    x[b] = x[b].rotate_left(7);
}

#[inline(always)]
fn load_le32(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

pub fn chacha20_block(key: &[u8; 32], counter: u32, nonce: &[u8; 12]) -> [u8; 64] {
    let init = [
        CHACHA_SIGMA[0],
        CHACHA_SIGMA[1],
        CHACHA_SIGMA[2],
        CHACHA_SIGMA[3],
        load_le32(&key[0..4]),
        load_le32(&key[4..8]),
        load_le32(&key[8..12]),
        load_le32(&key[12..16]),
        load_le32(&key[16..20]),
        load_le32(&key[20..24]),
        load_le32(&key[24..28]),
        load_le32(&key[28..32]),
        counter,
        load_le32(&nonce[0..4]),
        load_le32(&nonce[4..8]),
        load_le32(&nonce[8..12]),
    ];
    let mut st = init;
    let mut r = 0;
    while r < 10 {
        qr(&mut st, 0, 4, 8, 12);
        qr(&mut st, 1, 5, 9, 13);
        qr(&mut st, 2, 6, 10, 14);
        qr(&mut st, 3, 7, 11, 15);
        qr(&mut st, 0, 5, 10, 15);
        qr(&mut st, 1, 6, 11, 12);
        qr(&mut st, 2, 7, 8, 13);
        qr(&mut st, 3, 4, 9, 14);
        r += 1;
    }
    let mut out = [0u8; 64];
    let mut i = 0;
    while i < 16 {
        let b = st[i].wrapping_add(init[i]).to_le_bytes();
        out[i * 4..i * 4 + 4].copy_from_slice(&b);
        i += 1;
    }
    out
}

pub fn chacha20_xor(key: &[u8; 32], mut counter: u32, nonce: &[u8; 12], data: &mut [u8]) {
    let mut off = 0;
    while off < data.len() {
        let blk = chacha20_block(key, counter, nonce);
        counter = counter.wrapping_add(1);
        let take = (data.len() - off).min(64);
        let mut i = 0;
        while i < take {
            data[off + i] ^= blk[i];
            i += 1;
        }
        off += take;
    }
}

struct Poly1305 {
    r: [u32; 5],
    h: [u32; 5],
    pad: [u32; 4],
    block: [u8; 16],
    leftover: usize,
}

impl Poly1305 {
    fn new(key: &[u8; 32]) -> Self {
        let t0 = load_le32(&key[0..4]);
        let t1 = load_le32(&key[4..8]);
        let t2 = load_le32(&key[8..12]);
        let t3 = load_le32(&key[12..16]);
        let r0 = t0 & 0x03ff_ffff;
        let r1 = ((t0 >> 26) | (t1 << 6)) & 0x03ff_ff03;
        let r2 = ((t1 >> 20) | (t2 << 12)) & 0x03ff_c0ff;
        let r3 = ((t2 >> 14) | (t3 << 18)) & 0x03f0_3fff;
        let r4 = (t3 >> 8) & 0x000f_ffff;
        Self {
            r: [r0, r1, r2, r3, r4],
            h: [0; 5],
            pad: [
                load_le32(&key[16..20]),
                load_le32(&key[20..24]),
                load_le32(&key[24..28]),
                load_le32(&key[28..32]),
            ],
            block: [0; 16],
            leftover: 0,
        }
    }

    fn compress_block(&mut self, blk: &[u8; 16], hibit: u32) {
        let r0 = self.r[0] as u64;
        let r1 = self.r[1] as u64;
        let r2 = self.r[2] as u64;
        let r3 = self.r[3] as u64;
        let r4 = self.r[4] as u64;
        let s1 = r1 * 5;
        let s2 = r2 * 5;
        let s3 = r3 * 5;
        let s4 = r4 * 5;

        let t0 = load_le32(&blk[0..4]);
        let t1 = load_le32(&blk[4..8]);
        let t2 = load_le32(&blk[8..12]);
        let t3 = load_le32(&blk[12..16]);

        let h0 = self.h[0] as u64 + (t0 & 0x03ff_ffff) as u64;
        let h1 = self.h[1] as u64 + (((t0 >> 26) | (t1 << 6)) & 0x03ff_ffff) as u64;
        let h2 = self.h[2] as u64 + (((t1 >> 20) | (t2 << 12)) & 0x03ff_ffff) as u64;
        let h3 = self.h[3] as u64 + (((t2 >> 14) | (t3 << 18)) & 0x03ff_ffff) as u64;
        let h4 = self.h[4] as u64 + ((t3 >> 8) | hibit) as u64;

        let d0 = h0 * r0 + h1 * s4 + h2 * s3 + h3 * s2 + h4 * s1;
        let mut d1 = h0 * r1 + h1 * r0 + h2 * s4 + h3 * s3 + h4 * s2;
        let mut d2 = h0 * r2 + h1 * r1 + h2 * r0 + h3 * s4 + h4 * s3;
        let mut d3 = h0 * r3 + h1 * r2 + h2 * r1 + h3 * r0 + h4 * s4;
        let mut d4 = h0 * r4 + h1 * r3 + h2 * r2 + h3 * r1 + h4 * r0;

        let mut c = d0 >> 26;
        let mut nh0 = (d0 & 0x03ff_ffff) as u32;
        d1 += c;
        c = d1 >> 26;
        let nh1 = (d1 & 0x03ff_ffff) as u32;
        d2 += c;
        c = d2 >> 26;
        let nh2 = (d2 & 0x03ff_ffff) as u32;
        d3 += c;
        c = d3 >> 26;
        let nh3 = (d3 & 0x03ff_ffff) as u32;
        d4 += c;
        c = d4 >> 26;
        let nh4 = (d4 & 0x03ff_ffff) as u32;
        nh0 += (c * 5) as u32;
        let c2 = nh0 >> 26;
        nh0 &= 0x03ff_ffff;
        let nh1 = nh1 + c2;
        self.h = [nh0, nh1, nh2, nh3, nh4];
    }

    fn update(&mut self, data: &[u8]) {
        let mut i = 0;
        if self.leftover > 0 {
            while i < data.len() && self.leftover < 16 {
                self.block[self.leftover] = data[i];
                self.leftover += 1;
                i += 1;
            }
            if self.leftover == 16 {
                let blk = self.block;
                self.compress_block(&blk, 1 << 24);
                self.leftover = 0;
            }
        }
        while i + 16 <= data.len() {
            let mut blk = [0u8; 16];
            blk.copy_from_slice(&data[i..i + 16]);
            self.compress_block(&blk, 1 << 24);
            i += 16;
        }
        while i < data.len() {
            self.block[self.leftover] = data[i];
            self.leftover += 1;
            i += 1;
        }
    }

    fn pad16_zero(&mut self, len: usize) {
        let rem = len & 15;
        if rem != 0 {
            let zeros = [0u8; 16];
            self.update(&zeros[..16 - rem]);
        }
    }

    fn finalize(mut self) -> [u8; 16] {
        if self.leftover > 0 {
            let mut blk = [0u8; 16];
            blk[..self.leftover].copy_from_slice(&self.block[..self.leftover]);
            blk[self.leftover] = 1;
            self.compress_block(&blk, 0);
        }

        let mut h0 = self.h[0];
        let mut h1 = self.h[1];
        let mut h2 = self.h[2];
        let mut h3 = self.h[3];
        let mut h4 = self.h[4];

        let mut c = h1 >> 26;
        h1 &= 0x03ff_ffff;
        h2 += c;
        c = h2 >> 26;
        h2 &= 0x03ff_ffff;
        h3 += c;
        c = h3 >> 26;
        h3 &= 0x03ff_ffff;
        h4 += c;
        c = h4 >> 26;
        h4 &= 0x03ff_ffff;
        h0 += c * 5;
        c = h0 >> 26;
        h0 &= 0x03ff_ffff;
        h1 += c;

        let mut g0 = h0.wrapping_add(5);
        c = g0 >> 26;
        g0 &= 0x03ff_ffff;
        let mut g1 = h1.wrapping_add(c);
        c = g1 >> 26;
        g1 &= 0x03ff_ffff;
        let mut g2 = h2.wrapping_add(c);
        c = g2 >> 26;
        g2 &= 0x03ff_ffff;
        let mut g3 = h3.wrapping_add(c);
        c = g3 >> 26;
        g3 &= 0x03ff_ffff;
        let g4 = h4.wrapping_add(c).wrapping_sub(1 << 26);

        let mask = (g4 >> 31).wrapping_sub(1);
        g0 &= mask;
        g1 &= mask;
        g2 &= mask;
        g3 &= mask;
        let mask_not = !mask;
        h0 = (h0 & mask_not) | g0;
        h1 = (h1 & mask_not) | g1;
        h2 = (h2 & mask_not) | g2;
        h3 = (h3 & mask_not) | g3;
        h4 = (h4 & mask_not) | (g4 & mask);

        let f0 = ((h0) | (h1 << 26)) as u64 + self.pad[0] as u64;
        let f1 = (((h1 >> 6) | (h2 << 20)) as u64) + self.pad[1] as u64 + (f0 >> 32);
        let f2 = (((h2 >> 12) | (h3 << 14)) as u64) + self.pad[2] as u64 + (f1 >> 32);
        let f3 = (((h3 >> 18) | (h4 << 8)) as u64) + self.pad[3] as u64 + (f2 >> 32);

        let mut tag = [0u8; 16];
        tag[0..4].copy_from_slice(&(f0 as u32).to_le_bytes());
        tag[4..8].copy_from_slice(&(f1 as u32).to_le_bytes());
        tag[8..12].copy_from_slice(&(f2 as u32).to_le_bytes());
        tag[12..16].copy_from_slice(&(f3 as u32).to_le_bytes());
        tag
    }
}

fn poly1305_aead_tag(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], ct: &[u8]) -> [u8; 16] {
    let blk0 = chacha20_block(key, 0, nonce);
    let mut otk = [0u8; 32];
    otk.copy_from_slice(&blk0[..32]);
    let mut poly = Poly1305::new(&otk);
    poly.update(aad);
    poly.pad16_zero(aad.len());
    poly.update(ct);
    poly.pad16_zero(ct.len());
    poly.update(&(aad.len() as u64).to_le_bytes());
    poly.update(&(ct.len() as u64).to_le_bytes());
    poly.finalize()
}

pub fn aead_seal(key: &[u8; 32], nonce: &[u8; 12], aad: &[u8], data: &mut [u8]) -> [u8; 16] {
    chacha20_xor(key, 1, nonce, data);
    poly1305_aead_tag(key, nonce, aad, data)
}

pub fn aead_open(
    key: &[u8; 32],
    nonce: &[u8; 12],
    aad: &[u8],
    data: &mut [u8],
    tag: &[u8; 16],
) -> bool {
    let expected = poly1305_aead_tag(key, nonce, aad, data);
    let mut diff = 0u8;
    let mut i = 0;
    while i < 16 {
        diff |= expected[i] ^ tag[i];
        i += 1;
    }
    if diff != 0 {
        return false;
    }
    chacha20_xor(key, 1, nonce, data);
    true
}

/// Shared data-driven CEL policy step evaluated by both `mod_cel` (v1) and `mod_cel_v2` (v2).
#[inline(always)]
pub unsafe fn cel_eval_step(ctx: &EventCtx, ev: &GpuEvent, cel_version: u32) {
    let Some(pkt) = ctx.pkt_slice(ev.pkt_id) else {
        ctx.emit(GpuEvent {
            correlation_id: ev.correlation_id,
            src_component: COMP_CEL,
            dst_component: ADDR_MAIN,
            flags: EV_REPLY,
            context_id: ev.context_id,
            generation: ev.generation,
            status: ST_ERR_ARG,
            ..Default::default()
        });
        return;
    };
    let off = ev.data_off as usize;
    let len = ev.data_len as usize;
    if off.saturating_add(len) > pkt.len() {
        ctx.pkt_free(ev.pkt_id);
        ctx.emit(GpuEvent {
            correlation_id: ev.correlation_id,
            src_component: COMP_CEL,
            dst_component: ADDR_MAIN,
            flags: EV_REPLY,
            context_id: ev.context_id,
            generation: ev.generation,
            status: ST_ERR_SIZE,
            ..Default::default()
        });
        return;
    }
    let req = &pkt[off..off + len];
    let op = match cbor::get_int(req, 1) {
        Ok(Some(v)) if v >= 0 => v as u32,
        _ => {
            ctx.pkt_free(ev.pkt_id);
            ctx.emit(GpuEvent {
                correlation_id: ev.correlation_id,
                src_component: COMP_CEL,
                dst_component: ADDR_MAIN,
                flags: EV_REPLY,
                context_id: ev.context_id,
                generation: ev.generation,
                status: ST_ERR_CBOR,
                ..Default::default()
            });
            return;
        }
    };
    let seq = match cbor::get_int(req, 2) {
        Ok(Some(v)) if v >= 0 => v as u32,
        _ => 0,
    };

    let prog = &*ctx.program(0);
    let mut denied = len as u32 > prog.max_body_len;
    let n_rules = (prog.num_rules as usize).min(16);
    for r in 0..n_rules {
        let rule = prog.rules[r];
        if rule.op == CEL_OP_DENY_OP_EQ && op == rule.arg0 {
            denied = true;
        } else if rule.op == CEL_OP_DENY_LEN_GT && (len as u32) > rule.arg0 {
            denied = true;
        }
    }
    if denied {
        ctx.pkt_free(ev.pkt_id);
        ctx.emit(GpuEvent {
            correlation_id: ev.correlation_id,
            src_component: COMP_CEL,
            dst_component: ADDR_MAIN,
            flags: EV_REPLY,
            context_id: ev.context_id,
            generation: ev.generation,
            status: ST_ERR_DENIED,
            aux: [op, seq, cel_version, prog.policy_tag],
            ..Default::default()
        });
        return;
    }

    // Allocate compact telemetry packet and publish fanout event before forwarding zero-copy payload
    let tpkt = ctx.pkt_alloc();
    if tpkt != PKT_NONE {
        if let Some(tbuf) = ctx.pkt_slice_mut(tpkt) {
            let mut enc = [0u8; 64];
            let elen = {
                let mut wr = cbor::Writer::new(&mut enc);
                wr.map(4)
                    .uint(1)
                    .uint(op as u64)
                    .uint(2)
                    .uint(seq as u64)
                    .uint(3)
                    .uint(cel_version as u64)
                    .uint(4)
                    .uint(len as u64);
                wr.finish().map_or(0, |s| s.len())
            };
            if elen > 0 {
                tbuf[PKT_HEADROOM..PKT_HEADROOM + elen].copy_from_slice(&enc[..elen]);
                ctx.emit(GpuEvent {
                    correlation_id: ev.correlation_id,
                    src_component: COMP_CEL,
                    dst_component: COMP_TELEM_TOPIC,
                    method: M_TELEM_EVT,
                    flags: EV_PUBLISH,
                    context_id: CTX_STATELESS,
                    generation: ev.generation,
                    pkt_id: tpkt,
                    data_off: PKT_HEADROOM as u16,
                    data_len: elen as u16,
                    hop_count: ev.hop_count,
                    status: ST_OK,
                    aux: [op, seq, cel_version, crc32_bytes(&enc[..elen])],
                    ..Default::default()
                });
            } else {
                ctx.pkt_free(tpkt);
            }
        } else {
            ctx.pkt_free(tpkt);
        }
    }

    let mut fwd = *ev;
    fwd.src_component = COMP_CEL;
    fwd.dst_component = COMP_APP;
    fwd.method = M_APP_REQ;
    fwd.flags = EV_REQUEST;
    fwd.aux[2] = cel_version;
    fwd.aux[3] = prog.policy_tag;
    ctx.emit(fwd);
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::MaybeUninit;
    use std::{boxed::Box, vec};

    #[repr(C, align(64))]
    #[derive(Clone, Copy)]
    struct Blk64([u8; 64]);

    struct TestBus {
        bus: Box<BusHeader>,
        _pkts: Box<[Blk64]>,
        _meta: Box<[AtomicU32]>,
        _out: Box<[Blk64]>,
        _eg: Box<[Blk64]>,
        _def0: Box<[Blk64]>,
        _def1: Box<[Blk64]>,
        _inboxes: Box<[Blk64]>,
        _routes: Box<[RouteEntry]>,
        _ind: Box<[DispatchIndirectCmd]>,
        _scratch: Box<[u32]>,
    }

    impl TestBus {
        fn new() -> Self {
            let max_pkts = 128usize;
            let ring_sz = size_of::<EventRingHeader>() + 2048 * size_of::<GpuEvent>();
            let ring_blks = (ring_sz + 63) / 64;
            let mut pkts = vec![Blk64([0; 64]); (max_pkts * PKT_STRIDE) / 64].into_boxed_slice();
            let meta: Box<[AtomicU32]> = (0..max_pkts).map(|_| AtomicU32::new(0)).collect();
            let mut out = vec![Blk64([0; 64]); ring_blks].into_boxed_slice();
            let mut eg = vec![Blk64([0; 64]); ring_blks].into_boxed_slice();
            let mut def0 = vec![Blk64([0; 64]); ring_blks].into_boxed_slice();
            let mut def1 = vec![Blk64([0; 64]); ring_blks].into_boxed_slice();
            let mut inboxes = vec![Blk64([0; 64]); (MAX_MODULES * INBOX_RING_BYTES) / 64].into_boxed_slice();
            let routes = vec![RouteEntry::default(); ROUTES_BUF_ENTRIES].into_boxed_slice();
            let ind = vec![DispatchIndirectCmd::default(); MAX_MODULES + 1].into_boxed_slice();
            let scratch = vec![0u32; ROUTER_SCRATCH_U32S].into_boxed_slice();

            unsafe {
                for r in [&mut out, &mut eg, &mut def0, &mut def1] {
                    let h = &mut *(r.as_mut_ptr() as *mut EventRingHeader);
                    h.cap = 2048;
                }
                for m in 0..MAX_MODULES {
                    let h = &mut *((inboxes.as_mut_ptr() as *mut u8).add(m * INBOX_RING_BYTES) as *mut EventRingHeader);
                    h.cap = INBOX_CAP as u32;
                    h.wg_size = 16;
                }
            }

            let mut bus: Box<BusHeader> = unsafe { Box::new(MaybeUninit::zeroed().assume_init()) };
            bus.abi_version = ABI_VERSION;
            bus.max_pkts = max_pkts as u32;
            bus.max_modules = MAX_MODULES as u32;
            bus.max_hops = 8;
            bus.defer_cap = 2048;
            bus.pkts_data = pkts.as_mut_ptr() as u64;
            bus.pkts_meta = meta.as_ptr() as u64;
            bus.outbox_ring = out.as_mut_ptr() as u64;
            bus.egress_ring = eg.as_mut_ptr() as u64;
            bus.defer_rings = [def0.as_mut_ptr() as u64, def1.as_mut_ptr() as u64];
            bus.inboxes = inboxes.as_mut_ptr() as u64;
            bus.routes = routes.as_ptr() as u64;
            bus.indirect = ind.as_ptr() as u64;
            bus.router_scratch = scratch.as_ptr() as u64;
            unsafe { init_pkt_pool(&mut *bus) };

            Self {
                bus,
                _pkts: pkts,
                _meta: meta,
                _out: out,
                _eg: eg,
                _def0: def0,
                _def1: def1,
                _inboxes: inboxes,
                _routes: routes,
                _ind: ind,
                _scratch: scratch,
            }
        }
    }

    #[test]
    fn route_unicast_defer_fifo_and_publish_fanout() {
        let mut tb = TestBus::new();
        let bus_ptr = &mut *tb.bus as *mut BusHeader;
        unsafe {
            let routes = tb.bus.routes as *mut RouteEntry;
            routes.add(0).write(RouteEntry {
                dst_component: COMP_QUIC_AEAD,
                method: METHOD_ANY,
                target_mod: MOD_ID_QUIC_AEAD,
                target_comp: COMP_QUIC_AEAD,
                target_method: METHOD_ANY,
                flags: ROUTE_ACTIVE,
                _pad: [0; 2],
            });
            routes.add(1).write(RouteEntry {
                dst_component: COMP_TELEM_TOPIC,
                method: METHOD_ANY,
                target_mod: MOD_ID_AUDIT,
                target_comp: COMP_AUDIT,
                target_method: M_AUDIT_LOG,
                flags: ROUTE_ACTIVE | ROUTE_SUBSCRIBER,
                _pad: [0; 2],
            });
            routes.add(2).write(RouteEntry {
                dst_component: COMP_TELEM_TOPIC,
                method: METHOD_ANY,
                target_mod: MOD_CPU,
                target_comp: ADDR_MAIN,
                target_method: M_TELEM_EVT,
                flags: ROUTE_ACTIVE | ROUTE_SUBSCRIBER,
                _pad: [0; 2],
            });
            tb.bus.num_routes = 3;
            rebuild_route_lut(routes, tb.bus.num_routes);

            let ctx = EventCtx::new(bus_ptr, 0);
            let p1 = ctx.pkt_alloc();
            let p2 = ctx.pkt_alloc();
            let pt = ctx.pkt_alloc();
            assert_eq!(tb.bus.pkt_live.load(Ordering::Relaxed), 3);

            // Two back-to-back events for same context_id=7 + one publish
            ctx.emit(GpuEvent {
                correlation_id: 1,
                dst_component: COMP_QUIC_AEAD,
                method: M_QUIC_RX,
                flags: EV_ONEWAY,
                context_id: 7,
                pkt_id: p1,
                ..Default::default()
            });
            ctx.emit(GpuEvent {
                correlation_id: 2,
                dst_component: COMP_QUIC_AEAD,
                method: M_QUIC_RX,
                flags: EV_ONEWAY,
                context_id: 7,
                pkt_id: p2,
                ..Default::default()
            });
            ctx.emit(GpuEvent {
                correlation_id: 3,
                dst_component: COMP_TELEM_TOPIC,
                method: M_TELEM_EVT,
                flags: EV_PUBLISH,
                context_id: CTX_STATELESS,
                pkt_id: pt,
                ..Default::default()
            });

            // Round 1: p1 goes to QUIC inbox, p2 is deferred FIFO, pt fans out to audit + CPU egress!
            route_step(bus_ptr, 16);
            let inb_q = inbox_ptr(bus_ptr, MOD_ID_QUIC_AEAD);
            let inb_a = inbox_ptr(bus_ptr, MOD_ID_AUDIT);
            let eg = tb.bus.egress_ring as *mut EventRingHeader;
            assert_eq!((*inb_q).count.load(Ordering::Relaxed), 1);
            assert_eq!(ring_events_mut(inb_q).read().correlation_id, 1);
            assert_eq!(tb.bus.defer_count, 1);
            assert_eq!((*inb_a).count.load(Ordering::Relaxed), 1);
            assert_eq!((*eg).count.load(Ordering::Relaxed), 1);
            // pt now has refcount 2, plus p1 + p2 -> pkt_live == 3!
            assert_eq!(tb.bus.pkt_live.load(Ordering::Relaxed), 3);
            assert_eq!(tb._ind[MOD_ID_QUIC_AEAD as usize].x, 1);
            assert_eq!(tb._ind[MOD_ID_CEL as usize].x, 0);

            // Free audit + CPU copies of pt, and p1
            ctx.pkt_free(pt);
            ctx.pkt_free(pt);
            ctx.pkt_free(p1);
            assert_eq!(tb.bus.pkt_live.load(Ordering::Relaxed), 1);

            // Round 2: deferred p2 is admitted cleanly to QUIC inbox
            route_step(bus_ptr, 16);
            assert_eq!((*inb_q).count.load(Ordering::Relaxed), 1);
            assert_eq!(ring_events_mut(inb_q).read().correlation_id, 2);
            assert_eq!(tb.bus.defer_count, 0);
            ctx.pkt_free(p2);
            assert_eq!(tb.bus.pkt_live.load(Ordering::Relaxed), 0);
        }
    }

    #[test]
    fn hop_limit_drops_and_frees_packet() {
        let mut tb = TestBus::new();
        let bus_ptr = &mut *tb.bus as *mut BusHeader;
        unsafe {
            let ctx = EventCtx::new(bus_ptr, 0);
            let p = ctx.pkt_alloc();
            ctx.emit(GpuEvent {
                dst_component: COMP_QUIC_AEAD,
                hop_count: 8,
                pkt_id: p,
                ..Default::default()
            });
            route_step(bus_ptr, 16);
            assert_eq!(tb.bus.dropped_hops.load(Ordering::Relaxed), 1);
            assert_eq!(tb.bus.pkt_live.load(Ordering::Relaxed), 0);
        }
    }

    #[test]
    fn parallel_router_strict_fifo_reverse_lanes_and_fanout() {
        let mut tb = TestBus::new();
        let bus_ptr = &mut *tb.bus as *mut BusHeader;
        unsafe {
            let routes = tb.bus.routes as *mut RouteEntry;
            routes.add(0).write(RouteEntry {
                dst_component: COMP_QUIC_AEAD,
                method: METHOD_ANY,
                target_mod: MOD_ID_QUIC_AEAD,
                target_comp: COMP_QUIC_AEAD,
                target_method: METHOD_ANY,
                flags: ROUTE_ACTIVE,
                _pad: [0; 2],
            });
            routes.add(1).write(RouteEntry {
                dst_component: COMP_TELEM_TOPIC,
                method: METHOD_ANY,
                target_mod: MOD_ID_AUDIT,
                target_comp: COMP_AUDIT,
                target_method: M_AUDIT_LOG,
                flags: ROUTE_ACTIVE | ROUTE_SUBSCRIBER,
                _pad: [0; 2],
            });
            routes.add(2).write(RouteEntry {
                dst_component: COMP_TELEM_TOPIC,
                method: METHOD_ANY,
                target_mod: MOD_CPU,
                target_comp: ADDR_MAIN,
                target_method: M_TELEM_EVT,
                flags: ROUTE_ACTIVE | ROUTE_SUBSCRIBER,
                _pad: [0; 2],
            });
            tb.bus.num_routes = 3;
            rebuild_route_lut(routes, tb.bus.num_routes);

            let ctx = EventCtx::new(bus_ptr, 0);
            // 8 connections x 8 packets = 64 stateful events + 2 pub/sub events
            for seq in 1..=8u32 {
                for c in 0..8u32 {
                    let p = ctx.pkt_alloc();
                    assert_ne!(p, PKT_NONE);
                    assert!(ctx.emit(GpuEvent {
                        correlation_id: ((seq as u64) << 8) | (c as u64),
                        dst_component: COMP_QUIC_AEAD,
                        method: M_QUIC_RX,
                        flags: EV_REQUEST,
                        context_id: c,
                        pkt_id: p,
                        aux: [seq, 0, 0, 0],
                        ..Default::default()
                    }));
                }
            }
            for t in 0..2u32 {
                let pt = ctx.pkt_alloc();
                assert!(ctx.emit(GpuEvent {
                    correlation_id: 900 + t as u64,
                    dst_component: COMP_TELEM_TOPIC,
                    method: M_TELEM_EVT,
                    flags: EV_PUBLISH,
                    context_id: CTX_STATELESS,
                    pkt_id: pt,
                    ..Default::default()
                }));
            }

            let mut expected_seq = [1u32; 8];
            let mut total_delivered = 0usize;
            for round in 0..8usize {
                for lane in (0..MAX_MODULES as u32).rev() {
                    router_prep_lane(bus_ptr, 32, lane);
                }
                let gx = tb._ind[ROUTER_INDIRECT_SLOT].x;
                assert!(gx >= 1);
                let total_lanes = gx * 32;
                // Execute claim & emit in REVERSE lane order to stress-test FIFO determinism!
                for lane in (0..total_lanes).rev() {
                    router_claim_lane(bus_ptr, lane);
                }
                for lane in (0..total_lanes).rev() {
                    router_emit_lane(bus_ptr, lane);
                }
                for lane in (0..MAX_MODULES as u32).rev() {
                    router_finalize_lane(bus_ptr, 16, lane);
                }

                let inb_q = inbox_ptr(bus_ptr, MOD_ID_QUIC_AEAD);
                let qcnt = (*inb_q).count.load(Ordering::Relaxed) as usize;
                assert_eq!(qcnt, 8, "round {round} expected 8 events (1 per conn)");
                let mut seen_conn = [false; 8];
                for i in 0..qcnt {
                    let ev = ring_events_mut(inb_q).add(i).read();
                    let c = ev.context_id as usize;
                    assert!(!seen_conn[c], "duplicate conn {c} in same round {round}");
                    seen_conn[c] = true;
                    assert_eq!(ev.aux[0], expected_seq[c], "FIFO violation conn {c} round {round}");
                    expected_seq[c] += 1;
                    ctx.pkt_free(ev.pkt_id);
                    total_delivered += 1;
                }

                if round == 0 {
                    let inb_a = inbox_ptr(bus_ptr, MOD_ID_AUDIT);
                    let eg = tb.bus.egress_ring as *mut EventRingHeader;
                    assert_eq!((*inb_a).count.load(Ordering::Relaxed), 2);
                    assert_eq!((*eg).count.load(Ordering::Relaxed), 2);
                    for i in 0..2 {
                        ctx.pkt_free(ring_events_mut(inb_a).add(i).read().pkt_id);
                        ctx.pkt_free(ring_events_mut(eg).add(i).read().pkt_id);
                    }
                    (*eg).count.store(0, Ordering::Relaxed);
                }
            }
            assert_eq!(total_delivered, 64);
            assert_eq!(tb.bus.defer_count, 0);
            assert_eq!(tb.bus.pkt_live.load(Ordering::Relaxed), 0);
        }
    }

    #[test]
    fn parallel_router_round_gen_wrap_and_cpu_interop() {
        let mut tb = TestBus::new();
        let bus_ptr = &mut *tb.bus as *mut BusHeader;
        unsafe {
            let routes = tb.bus.routes as *mut RouteEntry;
            routes.add(0).write(RouteEntry {
                dst_component: COMP_ECHO,
                method: METHOD_ANY,
                target_mod: MOD_ID_ECHO,
                target_comp: COMP_ECHO,
                target_method: METHOD_ANY,
                flags: ROUTE_ACTIVE,
                _pad: [0; 2],
            });
            tb.bus.num_routes = 1;
            rebuild_route_lut(routes, 1);

            // Force round_gen to wrap on next prep!
            *(tb.bus.router_scratch as *mut u32) = 65534;
            let ctx = EventCtx::new(bus_ptr, 0);
            ctx.emit(GpuEvent {
                correlation_id: 42,
                dst_component: COMP_ECHO,
                method: M_ECHO,
                flags: EV_REQUEST,
                context_id: 3,
                ..Default::default()
            });
            for lane in 0..MAX_MODULES as u32 {
                router_prep_lane(bus_ptr, 16, lane);
            }
            assert_eq!(*(tb.bus.router_scratch as *const u32), 1);
            for lane in 0..16 {
                router_claim_lane(bus_ptr, lane);
            }
            for lane in 0..16 {
                router_emit_lane(bus_ptr, lane);
            }
            for lane in 0..MAX_MODULES as u32 {
                router_finalize_lane(bus_ptr, 16, lane);
            }
            let inb = inbox_ptr(bus_ptr, MOD_ID_ECHO);
            assert_eq!((*inb).count.load(Ordering::Relaxed), 1);
            assert_eq!(ring_events_mut(inb).read().correlation_id, 42);

            // Follow immediately with CPU route_step on the exact same context_id=3!
            ctx.emit(GpuEvent {
                correlation_id: 43,
                dst_component: COMP_ECHO,
                method: M_ECHO,
                flags: EV_REQUEST,
                context_id: 3,
                ..Default::default()
            });
            route_step(bus_ptr, 16);
            assert_eq!((*inb).count.load(Ordering::Relaxed), 1);
            assert_eq!(ring_events_mut(inb).read().correlation_id, 43);
        }
    }
}
