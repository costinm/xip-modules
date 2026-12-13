#![no_std]

#[cfg(test)]
extern crate std;

use fval::compat as cbor;
use xip_abi::{export_module, CallView, Hw, Module, Packet, ERR_ARG, ERR_SIZE, RET_CONTINUE};

pub const COMP_ECHO: i32 = 64;
pub const COMP_CRC: i32 = 65;

/// Stateless portable module serving `echo` (64) and `crc32` (65).
#[derive(Default)]
pub struct PortableEcho;

impl Module for PortableEcho {
    fn handle(&mut self, _hw: &Hw, _call: &CallView) -> i32 {
        RET_CONTINUE as i32
    }
}

/// Component 64 (`echo`): zero-copy packet reply when an owned packet is attached,
/// otherwise copies `call.data` into a fresh reply packet.
pub fn handle_echo(
    _state: &mut PortableEcho,
    hw: &Hw,
    call: &CallView,
    packet: Option<Packet>,
) -> i32 {
    if !call.wants_response() {
        return RET_CONTINUE as i32;
    }
    if call.is_envelope() {
        return hw.reply(call, call.data);
    }
    match packet {
        Some(pkt) => hw.reply_pkt(call, pkt.into_raw(), call.data.len()),
        None => hw.reply(call, call.data),
    }
}

/// Standard IEEE 802.3 CRC-32 (bitwise, zero lookup-table `.rodata`).
#[inline]
pub fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    let mut i = 0usize;
    while i < bytes.len() {
        crc ^= bytes[i] as u32;
        let mut bit = 0u32;
        while bit < 8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            bit += 1;
        }
        i += 1;
    }
    !crc
}

/// Component 65 (`crc`): computes IEEE CRC-32 of `call.data` and replies with the 4-byte LE digest.
/// Reuses the incoming packet in-place when available (zero alloc).
pub fn handle_crc(
    _state: &mut PortableEcho,
    hw: &Hw,
    call: &CallView,
    packet: Option<Packet>,
) -> i32 {
    if !call.wants_response() {
        return RET_CONTINUE as i32;
    }
    let crc = crc32_ieee(call.data);
    if call.is_envelope() {
        let mut buf = [0u8; 16];
        let mut w = cbor::Writer::new(&mut buf);
        w.uint(crc as u64);
        return match w.finish() {
            Some(bytes) => hw.reply(call, bytes),
            None => ERR_SIZE,
        };
    }
    let digest = crc.to_le_bytes();
    if let Some(pkt) = packet {
        if let Ok((ptr, room)) = hw.pkt_buf(pkt.raw()) {
            if room >= 4 {
                unsafe {
                    core::ptr::copy_nonoverlapping(digest.as_ptr(), ptr, 4);
                }
                return hw.reply_pkt(call, pkt.into_raw(), 4);
            }
        }
        return ERR_ARG;
    }
    hw.reply(call, &digest)
}

export_module!(
    PortableEcho,
    stateless,
    components = [
        (64, 1, handle_echo),
        (65, 1, handle_crc),
    ]
);

#[cfg(all(not(test), any(target_arch = "wasm32", feature = "gpu")))]
#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}

#[cfg(all(test, not(feature = "gpu")))]
mod tests {
    use super::*;
    use core::ffi::c_void;
    use std::vec::Vec;
    use xip_abi::{Call, Host, ABI_VERSION, ADDR_MAIN, EV_REQUEST, PKT_HEADROOM, PKT_MAX};

    struct FakeHost {
        pkts: Vec<Option<Vec<u8>>>,
        sent: Vec<(u32, i32, i32, u64, Vec<u8>)>,
    }

    impl FakeHost {
        fn new() -> Self {
            Self {
                pkts: std::vec![None], // slot 0 is PKT_NONE
                sent: Vec::new(),
            }
        }
        fn alloc_with(&mut self, payload: &[u8]) -> u32 {
            let mut buf = std::vec![0u8; PKT_HEADROOM as usize + PKT_MAX as usize + 60];
            buf[PKT_HEADROOM as usize..PKT_HEADROOM as usize + payload.len()]
                .copy_from_slice(payload);
            self.pkts.push(Some(buf));
            (self.pkts.len() - 1) as u32
        }
        fn live_pkts(&self) -> usize {
            self.pkts.iter().filter(|p| p.is_some()).count()
        }
    }

    unsafe extern "C" fn h_pkt_alloc(u: *mut c_void, out: *mut u32) -> i32 {
        let fh = &mut *(u as *mut FakeHost);
        fh.pkts
            .push(Some(std::vec![0u8; PKT_HEADROOM as usize + PKT_MAX as usize + 60]));
        *out = (fh.pkts.len() - 1) as u32;
        0
    }
    unsafe extern "C" fn h_pkt_buf(
        u: *mut c_void,
        pkt: u32,
        ptr: *mut *mut u8,
        max: *mut usize,
    ) -> i32 {
        let fh = &mut *(u as *mut FakeHost);
        match fh.pkts.get_mut(pkt as usize).and_then(|s| s.as_mut()) {
            Some(buf) => {
                *ptr = buf.as_mut_ptr().add(PKT_HEADROOM as usize);
                *max = PKT_MAX as usize;
                0
            }
            None => -1,
        }
    }
    unsafe extern "C" fn h_pkt_free(u: *mut c_void, pkt: u32) -> i32 {
        let fh = &mut *(u as *mut FakeHost);
        if let Some(slot) = fh.pkts.get_mut(pkt as usize) {
            *slot = None;
        }
        0
    }
    unsafe extern "C" fn h_send(
        u: *mut c_void,
        pkt: u32,
        len: usize,
        dst: u32,
        component: i32,
        method: i32,
        id: u64,
    ) -> i32 {
        let fh = &mut *(u as *mut FakeHost);
        let buf = fh.pkts[pkt as usize].take().expect("double free/send");
        let start = PKT_HEADROOM as usize;
        fh.sent
            .push((dst, component, method, id, buf[start..start + len].to_vec()));
        0
    }

    fn make_host(fh: &mut FakeHost) -> Host {
        let mut h: Host = unsafe { core::mem::zeroed() };
        h.abi_version = ABI_VERSION;
        h.size = core::mem::size_of::<Host>() as u32;
        h.user = fh as *mut FakeHost as *mut c_void;
        h.pkt_alloc = Some(h_pkt_alloc);
        h.pkt_buf = Some(h_pkt_buf);
        h.pkt_free = Some(h_pkt_free);
        h.send = Some(h_send);
        h
    }

    #[test]
    fn native_cpu_xip_handle_echo_and_crc_zero_copy() {
        let mut fh = FakeHost::new();
        let payload = b"write-once-run-anywhere-xip";
        let pkt = fh.alloc_with(payload);
        let data_ptr = unsafe {
            fh.pkts[pkt as usize]
                .as_ref()
                .unwrap()
                .as_ptr()
                .add(PKT_HEADROOM as usize)
        };
        let host = make_host(&mut fh);
        let call = Call {
            size: core::mem::size_of::<Call>() as u32,
            component: COMP_ECHO,
            method: 1,
            value: 0,
            flags: EV_REQUEST,
            data: data_ptr,
            len: payload.len(),
            pkt,
            from: ADDR_MAIN,
            time_us: 0,
            id: 42,
            request_id: 0,
            request_has_id: 0,
            request_reserved: 0,
            src_ip: [0; 16],
            src_port: 0,
            src_scope: 0,
            context_id: 7,
            generation: 1,
        };
        let rc = unsafe { xip_handle(&host, core::ptr::null_mut(), &call) };
        assert_eq!(rc, 0);
        assert_eq!(fh.live_pkts(), 0);
        assert_eq!(fh.sent.len(), 1);
        assert_eq!(fh.sent[0], (ADDR_MAIN, COMP_ECHO, 1, 42, payload.to_vec()));

        // Now test component 65 (CRC-32) via packetless call
        let call_crc = Call {
            component: COMP_CRC,
            method: 1,
            data: payload.as_ptr(),
            len: payload.len(),
            pkt: 0,
            id: 99,
            ..call
        };
        let rc2 = unsafe { xip_handle(&host, core::ptr::null_mut(), &call_crc) };
        assert_eq!(rc2, 0);
        assert_eq!(fh.live_pkts(), 0);
        assert_eq!(fh.sent.len(), 2);
        let expected = crc32_ieee(payload).to_le_bytes().to_vec();
        assert_eq!(fh.sent[1], (ADDR_MAIN, COMP_CRC, 1, 99, expected));
    }
}

#[cfg(all(test, feature = "gpu"))]
mod gpu_tests {
    use super::*;
    use core::mem::{size_of, MaybeUninit};
    use core::sync::atomic::{AtomicU32, Ordering};
    use std::{boxed::Box, vec};
    use xip_abi::bus::{
        inbox_ptr, init_pkt_pool, pkt_buf, rebuild_route_lut, ring_events_mut, route_step,
        BusHeader, DispatchIndirectCmd, EventCtx, EventRingHeader, RouteEntry, INBOX_CAP,
        INBOX_RING_BYTES, MAX_MODULES, METHOD_ANY, PKT_HEADROOM, PKT_NONE, PKT_STRIDE,
        ROUTER_SCRATCH_U32S, ROUTES_BUF_ENTRIES, ROUTE_ACTIVE, ST_OK,
    };
    use xip_abi::{Event, ABI_VERSION, ADDR_MAIN, EV_REQUEST};

    const MOD_ID_ECHO: u32 = 5;

    #[repr(C, align(64))]
    #[derive(Clone, Copy)]
    struct Blk64([u8; 64]);

    #[test]
    fn gpu_mod_step_echo_and_crc_zero_leaks() {
        let max_pkts = 32usize;
        let ring_cap = 64usize;
        let ring_blks = (size_of::<EventRingHeader>() + ring_cap * size_of::<Event>() + 63) / 64;
        let mut pkts = vec![Blk64([0; 64]); (max_pkts * PKT_STRIDE) / 64].into_boxed_slice();
        let meta: Box<[AtomicU32]> = (0..max_pkts).map(|_| AtomicU32::new(0)).collect();
        let mut out = vec![Blk64([0; 64]); ring_blks].into_boxed_slice();
        let mut eg = vec![Blk64([0; 64]); ring_blks].into_boxed_slice();
        let mut def0 = vec![Blk64([0; 64]); ring_blks].into_boxed_slice();
        let mut def1 = vec![Blk64([0; 64]); ring_blks].into_boxed_slice();
        let mut inboxes =
            vec![Blk64([0; 64]); (MAX_MODULES * INBOX_RING_BYTES) / 64].into_boxed_slice();
        let mut routes = vec![RouteEntry::default(); ROUTES_BUF_ENTRIES].into_boxed_slice();
        let mut ind = vec![DispatchIndirectCmd::default(); MAX_MODULES + 1].into_boxed_slice();
        let mut scratch = vec![0u32; ROUTER_SCRATCH_U32S].into_boxed_slice();

        unsafe {
            for r in [&mut out, &mut eg, &mut def0, &mut def1] {
                let h = &mut *(r.as_mut_ptr() as *mut EventRingHeader);
                h.cap = ring_cap as u32;
            }
            for m in 0..MAX_MODULES {
                let h = &mut *((inboxes.as_mut_ptr() as *mut u8).add(m * INBOX_RING_BYTES)
                    as *mut EventRingHeader);
                h.cap = INBOX_CAP as u32;
                h.wg_size = 16;
            }
        }

        let mut bus: Box<BusHeader> = unsafe { Box::new(MaybeUninit::zeroed().assume_init()) };
        bus.abi_version = ABI_VERSION;
        bus.max_pkts = max_pkts as u32;
        bus.max_modules = MAX_MODULES as u32;
        bus.max_hops = 8;
        bus.defer_cap = ring_cap as u32;
        bus.pkts_data = pkts.as_mut_ptr() as usize as u64;
        bus.pkts_meta = meta.as_ptr() as usize as u64;
        bus.outbox_ring = out.as_mut_ptr() as usize as u64;
        bus.egress_ring = eg.as_mut_ptr() as usize as u64;
        bus.defer_rings = [
            def0.as_mut_ptr() as usize as u64,
            def1.as_mut_ptr() as usize as u64,
        ];
        bus.inboxes = inboxes.as_mut_ptr() as usize as u64;
        bus.routes = routes.as_mut_ptr() as usize as u64;
        bus.indirect = ind.as_mut_ptr() as usize as u64;
        bus.router_scratch = scratch.as_mut_ptr() as usize as u64;

        let bus_ptr = &mut *bus as *mut BusHeader;
        unsafe {
            init_pkt_pool(bus_ptr);
            routes[0] = RouteEntry {
                dst_component: COMP_ECHO as u32,
                method: METHOD_ANY,
                target_mod: MOD_ID_ECHO,
                target_comp: COMP_ECHO as u32,
                target_method: METHOD_ANY,
                flags: ROUTE_ACTIVE,
                _pad: [0; 2],
            };
            routes[1] = RouteEntry {
                dst_component: COMP_CRC as u32,
                method: METHOD_ANY,
                target_mod: MOD_ID_ECHO,
                target_comp: COMP_CRC as u32,
                target_method: METHOD_ANY,
                flags: ROUTE_ACTIVE,
                _pad: [0; 2],
            };
            bus.num_routes = 2;
            rebuild_route_lut(routes.as_mut_ptr(), 2);

            let ectx = EventCtx::new(bus_ptr, 0);
            let payload = b"single-xip-abi-gpu-test";

            let p_echo = ectx.pkt_alloc();
            assert_ne!(p_echo, PKT_NONE);
            let (mut ptr, mut room) = (core::ptr::null_mut(), 0usize);
            assert_eq!(pkt_buf(bus_ptr, 0, p_echo, &mut ptr, &mut room), 0);
            assert!(room >= payload.len());
            core::ptr::copy_nonoverlapping(payload.as_ptr(), ptr, payload.len());
            assert!(ectx.emit(Event {
                correlation_id: 11,
                src_component: ADDR_MAIN,
                dst_component: COMP_ECHO as u32,
                method: 1,
                flags: EV_REQUEST,
                context_id: 1,
                generation: 1,
                pkt_id: p_echo,
                data_off: PKT_HEADROOM as u16,
                data_len: payload.len() as u16,
                ..Default::default()
            }));

            let p_crc = ectx.pkt_alloc();
            assert_ne!(p_crc, PKT_NONE);
            assert_eq!(pkt_buf(bus_ptr, 0, p_crc, &mut ptr, &mut room), 0);
            core::ptr::copy_nonoverlapping(payload.as_ptr(), ptr, payload.len());
            assert!(ectx.emit(Event {
                correlation_id: 12,
                src_component: ADDR_MAIN,
                dst_component: COMP_CRC as u32,
                method: 1,
                flags: EV_REQUEST,
                context_id: 2,
                generation: 1,
                pkt_id: p_crc,
                data_off: PKT_HEADROOM as u16,
                data_len: payload.len() as u16,
                ..Default::default()
            }));

            route_step(bus_ptr, 16);
            let inb = inbox_ptr(bus_ptr, MOD_ID_ECHO);
            assert_eq!((*inb).count.load(Ordering::Relaxed), 2);
            for lane in 0..2 {
                gpu_mod_step(bus_ptr, core::ptr::null_mut(), MOD_ID_ECHO, lane);
            }
            route_step(bus_ptr, 16);

            let eg_hdr = eg.as_mut_ptr() as *mut EventRingHeader;
            assert_eq!((*eg_hdr).count.load(Ordering::Relaxed), 2);

            let ev0 = ring_events_mut(eg_hdr).add(0).read();
            assert_eq!(ev0.correlation_id, 11);
            assert_eq!(ev0.status, ST_OK);
            let s0 = ectx.pkt_slice(ev0.pkt_id).unwrap();
            assert_eq!(
                &s0[ev0.data_off as usize..ev0.data_off as usize + ev0.data_len as usize],
                payload
            );
            ectx.pkt_free(ev0.pkt_id);

            let ev1 = ring_events_mut(eg_hdr).add(1).read();
            assert_eq!(ev1.correlation_id, 12);
            assert_eq!(ev1.status, ST_OK);
            assert_eq!(ev1.data_len, 4);
            let s1 = ectx.pkt_slice(ev1.pkt_id).unwrap();
            let off1 = ev1.data_off as usize;
            let got_crc = u32::from_le_bytes([s1[off1], s1[off1 + 1], s1[off1 + 2], s1[off1 + 3]]);
            assert_eq!(got_crc, crc32_ieee(payload));
            ectx.pkt_free(ev1.pkt_id);

            assert_eq!(bus.pkt_live.load(Ordering::Relaxed), 0);
        }
    }
}
