//! Re-export of the canonical lock-free event bus from `mesh_api::bus`, plus the
//! `xip-abi`-specific [`call_view_from_event`] adapter.

pub use crate::CallView;
pub use mesh_api::bus::*;

/// Construct a standard `CallView` from a bus inbox [`Event`].
///
/// # Safety
/// `bus` and any referenced `ev.pkt_id` slot must remain valid while `CallView` is borrowed.
#[inline(always)]
pub unsafe fn call_view_from_event<'a>(
    bus: *mut BusHeader,
    mod_id: u32,
    ev: &Event,
) -> CallView<'a> {
    let ectx = EventCtx::new(bus, mod_id);
    let data: &'a [u8] = if ev.pkt_id != PKT_NONE && ev.data_len > 0 {
        match ectx.pkt_slice(ev.pkt_id) {
            Some(pkt) => {
                let off = ev.data_off as usize;
                let end = off.saturating_add(ev.data_len as usize).min(pkt.len());
                if off <= end {
                    &pkt[off..end]
                } else {
                    &[]
                }
            }
            None => &[],
        }
    } else {
        &[]
    };
    CallView {
        component: ev.dst_component as i32,
        method: ev.method as i32,
        value: ev.status as i32,
        flags: ev.flags,
        data,
        time_us: ev.timestamp_us,
        pkt: ev.pkt_id,
        from: ev.src_component,
        id: ev.correlation_id,
        request_id: None,
        src: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::MaybeUninit;
    use core::sync::atomic::AtomicU32;
    use std::{boxed::Box, vec};

    #[repr(C, align(64))]
    #[derive(Clone, Copy)]
    struct Blk64([u8; 64]);

    #[test]
    fn call_view_from_event_slices_bus_packet_payload() {
        let max_pkts = 8usize;
        let mut pkts = vec![Blk64([0; 64]); (max_pkts * PKT_STRIDE) / 64].into_boxed_slice();
        let meta: Box<[AtomicU32]> = (0..max_pkts).map(|_| AtomicU32::new(0)).collect();
        let mut bus: Box<BusHeader> = unsafe { Box::new(MaybeUninit::zeroed().assume_init()) };
        bus.abi_version = ABI_VERSION;
        bus.max_pkts = max_pkts as u32;
        bus.pkts_data = pkts.as_mut_ptr() as usize as u64;
        bus.pkts_meta = meta.as_ptr() as usize as u64;
        let bus_ptr = &mut *bus as *mut BusHeader;

        unsafe {
            init_pkt_pool(bus_ptr);
            let ctx = EventCtx::new(bus_ptr, 5);
            let p = ctx.pkt_alloc();
            assert_ne!(p, PKT_NONE);
            let payload = b"bus-call-view";
            let mut ptr = core::ptr::null_mut();
            let mut room = 0usize;
            assert_eq!(pkt_buf(bus_ptr, 5, p, &mut ptr, &mut room), 0);
            assert_eq!(room, PKT_MAX as usize);
            core::ptr::copy_nonoverlapping(payload.as_ptr(), ptr, payload.len());

            let ev = Event {
                correlation_id: 77,
                src_component: ADDR_MAIN,
                dst_component: 64,
                method: 1,
                flags: EV_REQUEST,
                context_id: 4,
                generation: 9,
                pkt_id: p,
                data_off: PKT_HEADROOM as u16,
                data_len: payload.len() as u16,
                ..Default::default()
            };
            let view = call_view_from_event(bus_ptr, 5, &ev);
            assert_eq!(view.component, 64);
            assert_eq!(view.method, 1);
            assert_eq!(view.data, payload);
            assert_eq!(view.pkt, p);
            assert_eq!(view.from, ADDR_MAIN);
            assert_eq!(view.id, 77);
            assert!(view.wants_response());

            ctx.pkt_free(p);
        }
    }
}
