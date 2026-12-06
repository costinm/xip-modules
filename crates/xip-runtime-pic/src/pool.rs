//! Fixed-slot packet pool matching the `xip-abi` geometry (`144 B` headroom, `1500 B` max payload, `60 B` tail).

use xip_abi::{
    ERR_ARG, ERR_BUSY, ERR_NOMEM, PKT_HEADROOM, PKT_MAX, PKT_SLOT_MIN, PacketPoolInfo,
};

/// Slot stride rounded up to 64-byte cache-line alignment (`1728 B`, >= `PKT_SLOT_MIN` 1704).
pub const SLOT_STRIDE: usize = ((PKT_SLOT_MIN as usize) + 63) & !63;

struct Slot {
    refs: u32,
}

pub struct PacketPool {
    storage: Vec<u8>,
    slots: Vec<Slot>,
    live: u32,
    next_hint: usize,
}

impl PacketPool {
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(4);
        // Slot 0 is reserved for `PKT_NONE = 0`.
        let total_slots = cap + 1;
        Self {
            storage: vec![0u8; total_slots * SLOT_STRIDE],
            slots: (0..total_slots).map(|_| Slot { refs: 0 }).collect(),
            live: 0,
            next_hint: 1,
        }
    }

    pub fn capacity(&self) -> u32 {
        (self.slots.len() - 1) as u32
    }

    pub fn live(&self) -> u32 {
        self.live
    }

    pub fn free_count(&self) -> u32 {
        self.capacity().saturating_sub(self.live)
    }

    pub fn info(&self) -> PacketPoolInfo {
        PacketPoolInfo {
            size: core::mem::size_of::<PacketPoolInfo>() as u32,
            slot_bytes: SLOT_STRIDE as u32,
            headroom: PKT_HEADROOM,
            max_packet: PKT_MAX,
            capacity: self.capacity(),
            available: self.free_count(),
        }
    }

    pub fn alloc(&mut self, reserve: u32) -> Result<u32, i32> {
        if self.free_count() <= reserve {
            return Err(ERR_NOMEM);
        }
        let usable = self.slots.len() - 1;
        for step in 0..usable {
            let idx = 1 + ((self.next_hint - 1 + step) % usable);
            if self.slots[idx].refs == 0 {
                self.slots[idx].refs = 1;
                self.live += 1;
                self.next_hint = 1 + (idx % usable);
                return Ok(idx as u32);
            }
        }
        Err(ERR_NOMEM)
    }

    pub fn keep(&mut self, pkt: u32) -> i32 {
        let idx = pkt as usize;
        if idx == 0 || idx >= self.slots.len() || self.slots[idx].refs == 0 {
            return ERR_ARG;
        }
        self.slots[idx].refs = self.slots[idx].refs.saturating_add(1);
        0
    }

    pub fn free(&mut self, pkt: u32) -> i32 {
        let idx = pkt as usize;
        if idx == 0 {
            return 0;
        }
        if idx >= self.slots.len() || self.slots[idx].refs == 0 {
            return ERR_ARG;
        }
        self.slots[idx].refs -= 1;
        if self.slots[idx].refs == 0 {
            self.live -= 1;
        }
        0
    }

    pub fn buf_mut(&mut self, pkt: u32) -> Result<(*mut u8, usize), i32> {
        let idx = pkt as usize;
        if idx == 0 || idx >= self.slots.len() || self.slots[idx].refs == 0 {
            return Err(ERR_ARG);
        }
        if self.slots[idx].refs > 1 {
            return Err(ERR_BUSY);
        }
        let base = idx * SLOT_STRIDE + PKT_HEADROOM as usize;
        Ok((unsafe { self.storage.as_mut_ptr().add(base) }, PKT_MAX as usize))
    }

    pub fn span_mut(&mut self, pkt: u32) -> Result<(*mut u8, usize), i32> {
        let idx = pkt as usize;
        if idx == 0 || idx >= self.slots.len() || self.slots[idx].refs == 0 {
            return Err(ERR_ARG);
        }
        let base = idx * SLOT_STRIDE;
        Ok((unsafe { self.storage.as_mut_ptr().add(base) }, SLOT_STRIDE))
    }

    pub fn payload_slice(&self, pkt: u32, off: usize, len: usize) -> Option<&[u8]> {
        let idx = pkt as usize;
        if idx == 0 || idx >= self.slots.len() || self.slots[idx].refs == 0 {
            return None;
        }
        if off + len > SLOT_STRIDE {
            return None;
        }
        let start = idx * SLOT_STRIDE + off;
        Some(&self.storage[start..start + len])
    }

    pub fn payload_ptr(&self, pkt: u32, off: usize) -> *const u8 {
        let idx = pkt as usize;
        if idx == 0 || idx >= self.slots.len() || self.slots[idx].refs == 0 || off >= SLOT_STRIDE {
            return core::ptr::null();
        }
        unsafe { self.storage.as_ptr().add(idx * SLOT_STRIDE + off) }
    }
}
