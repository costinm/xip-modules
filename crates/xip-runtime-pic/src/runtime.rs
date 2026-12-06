//! Minimal single-threaded event-driven runtime for passive PIC XIP modules.
//! Designed for small binary footprint on 32-bit and 64-bit Linux (`arm32`, `arm64`, `amd64`).

use core::alloc::Layout;
use core::ffi::c_void;
use std::collections::{HashMap, VecDeque};
use std::time::Instant;

use xip_abi::{
    ABI_VERSION, ADDR_MAIN, Call, ERR_ARG, ERR_LEAK, ERR_NOMEM, ERR_NOTFOUND, ERR_SIZE,
    EV_REQUEST, Event, HOST_COMPONENT, HOST_START, HOST_STOP, Host, PKT_HEADROOM, PKT_MAX,
    PacketPoolInfo, RET_DONE,
};

use crate::loader::LoadedPic;
use crate::pool::PacketPool;

/// Runtime sizing and safety limits.
#[derive(Clone, Debug)]
pub struct Config {
    pub pool_slots: usize,
    pub mem_quota: usize,
    pub max_drain_steps: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            pool_slots: 128,
            mem_quota: 256 * 1024,
            max_drain_steps: 65_536,
        }
    }
}

/// Message delivered to `ADDR_MAIN` (`0`) by a module via `Hw::send` / `Hw::reply`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MainMessage {
    pub from: u32,
    pub component: i32,
    pub method: i32,
    pub id: u64,
    pub payload: Vec<u8>,
}

struct QueuedCall {
    dst: u32,
    from: u32,
    component: i32,
    method: i32,
    flags: u32,
    id: u64,
    pkt: u32,
    len: usize,
    context_id: u32,
    generation: u32,
}

struct Alarm {
    id: i32,
    mod_idx: usize,
    due_ms: u64,
    interval_ms: u32,
    component: i32,
    method: i32,
}

struct ModuleInst {
    name: String,
    loaded: LoadedPic,
    components: Vec<i32>,
    state: Box<[u64]>,
    state_bytes: usize,
    state_objs: HashMap<u32, Box<[u8]>>,
    allocs: HashMap<usize, Layout>,
    alloc_bytes: usize,
    ended: bool,
}

struct SharedState {
    start: Instant,
    cfg: Config,
    pool: PacketPool,
    mods: Vec<ModuleInst>,
    routes: HashMap<i32, usize>,
    queue: VecDeque<QueuedCall>,
    main_inbox: VecDeque<MainMessage>,
    alarms: Vec<Alarm>,
    next_alarm_id: i32,
    settings: HashMap<Vec<u8>, Vec<u8>>,
    logs: Vec<String>,
    active_mod: usize,
}

/// Pure native PIC host runtime (zero external crate dependencies).
pub struct PicRuntime {
    sh: Box<SharedState>,
    host: Box<Host>,
}

impl PicRuntime {
    pub fn new(cfg: Config) -> Self {
        let mut sh = Box::new(SharedState {
            start: Instant::now(),
            pool: PacketPool::new(cfg.pool_slots),
            cfg,
            mods: Vec::new(),
            routes: HashMap::new(),
            queue: VecDeque::new(),
            main_inbox: VecDeque::new(),
            alarms: Vec::new(),
            next_alarm_id: 1,
            settings: HashMap::new(),
            logs: Vec::new(),
            active_mod: 0,
        });
        let user_ptr: *mut c_void = (&mut *sh as *mut SharedState).cast();
        let host = Box::new(build_host_table(user_ptr));
        Self { sh, host }
    }

    /// Register a PIC or statically linked module serving `components` with `state_bytes` root state.
    pub fn add_module(
        &mut self,
        name: impl Into<String>,
        loaded: LoadedPic,
        components: &[i32],
        state_bytes: usize,
    ) -> Result<usize, String> {
        let idx = self.sh.mods.len();
        let sb = if state_bytes > 0 {
            state_bytes
        } else {
            loaded.default_state_bytes()
        };
        let words = sb.div_ceil(8).max(1);
        for &c in components {
            if self.sh.routes.contains_key(&c) {
                return Err(format!("component {c} is already registered"));
            }
        }
        let inst = ModuleInst {
            name: name.into(),
            loaded,
            components: components.to_vec(),
            state: vec![0u64; words].into_boxed_slice(),
            state_bytes: sb,
            state_objs: HashMap::new(),
            allocs: HashMap::new(),
            alloc_bytes: 0,
            ended: false,
        };
        self.sh.mods.push(inst);
        for &c in components {
            self.sh.routes.insert(c, idx);
        }
        Ok(idx)
    }

    /// Send `HOST_START` to module `mod_idx`.
    pub fn start_module(&mut self, mod_idx: usize, request: &[u8]) -> i32 {
        let call = Call {
            size: core::mem::size_of::<Call>() as u32,
            component: HOST_COMPONENT as i32,
            method: HOST_START as i32,
            value: 0,
            flags: 0,
            data: if request.is_empty() {
                core::ptr::null()
            } else {
                request.as_ptr()
            },
            len: request.len(),
            pkt: 0,
            from: ADDR_MAIN,
            time_us: self.now_us_u32(),
            id: 0,
            request_id: 0,
            request_has_id: 0,
            request_reserved: 0,
            src_ip: [0; 16],
            src_port: 0,
            src_scope: 0,
            context_id: 0,
            generation: 0,
        };
        self.invoke(mod_idx, &call)
    }

    /// Enqueue a request carrying `payload` in an owned pool packet to `(component, method)`.
    #[allow(clippy::too_many_arguments)]
    pub fn send_request(
        &mut self,
        component: i32,
        method: i32,
        payload: &[u8],
        id: u64,
        context_id: u32,
        generation: u32,
    ) -> Result<(), i32> {
        if payload.len() > PKT_MAX as usize {
            return Err(ERR_SIZE);
        }
        let pkt = self.sh.pool.alloc(0)?;
        let (ptr, room) = self.sh.pool.buf_mut(pkt)?;
        if payload.len() > room {
            self.sh.pool.free(pkt);
            return Err(ERR_SIZE);
        }
        if !payload.is_empty() {
            unsafe { core::ptr::copy_nonoverlapping(payload.as_ptr(), ptr, payload.len()) };
        }
        self.sh.queue.push_back(QueuedCall {
            dst: component as u32,
            from: ADDR_MAIN,
            component,
            method,
            flags: EV_REQUEST,
            id,
            pkt,
            len: payload.len(),
            context_id,
            generation,
        });
        Ok(())
    }

    /// Enqueue a raw portable [`Event`] (the packet handle `ev.pkt_id`, if non-zero, is moved).
    pub fn enqueue_event(&mut self, ev: Event) {
        self.sh.queue.push_back(QueuedCall {
            dst: ev.dst_component,
            from: ev.src_component,
            component: ev.dst_component as i32,
            method: ev.method as i32,
            flags: ev.flags,
            id: ev.correlation_id,
            pkt: ev.pkt_id,
            len: ev.data_len as usize,
            context_id: ev.context_id,
            generation: ev.generation,
        });
    }

    /// Fire any due alarms and drain queued calls until the bus is idle.
    pub fn drain(&mut self) -> Result<usize, String> {
        let mut steps = 0usize;
        let now_ms = self.sh.start.elapsed().as_millis() as u64;
        let mut fired = Vec::new();
        let mut i = 0;
        while i < self.sh.alarms.len() {
            if self.sh.alarms[i].due_ms <= now_ms {
                let a = &mut self.sh.alarms[i];
                fired.push((a.mod_idx, a.component, a.method, now_ms.saturating_sub(a.due_ms) as i32));
                if a.interval_ms > 0 {
                    a.due_ms = now_ms + a.interval_ms as u64;
                    i += 1;
                } else {
                    self.sh.alarms.remove(i);
                }
            } else {
                i += 1;
            }
        }
        for (mod_idx, component, method, late) in fired {
            if !self.sh.mods[mod_idx].ended {
                let call = Call {
                    size: core::mem::size_of::<Call>() as u32,
                    component,
                    method,
                    value: late,
                    flags: 0,
                    data: core::ptr::null(),
                    len: 0,
                    pkt: 0,
                    from: ADDR_MAIN,
                    time_us: self.now_us_u32(),
                    id: 0,
                    request_id: 0,
                    request_has_id: 0,
                    request_reserved: 0,
                    src_ip: [0; 16],
                    src_port: 0,
                    src_scope: 0,
                    context_id: 0,
                    generation: 0,
                };
                let _ = self.invoke(mod_idx, &call);
                steps += 1;
            }
        }

        while let Some(item) = self.sh.queue.pop_front() {
            if steps >= self.sh.cfg.max_drain_steps {
                if item.pkt != 0 {
                    self.sh.pool.free(item.pkt);
                }
                return Err("drain exceeded max_drain_steps".into());
            }
            steps += 1;
            if item.dst == ADDR_MAIN {
                let payload = if item.pkt != 0 {
                    let data = self
                        .sh
                        .pool
                        .payload_slice(item.pkt, PKT_HEADROOM as usize, item.len)
                        .unwrap_or(&[])
                        .to_vec();
                    self.sh.pool.free(item.pkt);
                    data
                } else {
                    Vec::new()
                };
                self.sh.main_inbox.push_back(MainMessage {
                    from: item.from,
                    component: item.component,
                    method: item.method,
                    id: item.id,
                    payload,
                });
                continue;
            }
            let target_comp = if item.component > 0 {
                item.component
            } else {
                item.dst as i32
            };
            let Some(&mod_idx) = self.sh.routes.get(&target_comp) else {
                if item.pkt != 0 {
                    self.sh.pool.free(item.pkt);
                }
                continue;
            };
            if self.sh.mods[mod_idx].ended {
                if item.pkt != 0 {
                    self.sh.pool.free(item.pkt);
                }
                continue;
            }
            let data_ptr = if item.pkt != 0 && item.len > 0 {
                self.sh.pool.payload_ptr(item.pkt, PKT_HEADROOM as usize)
            } else {
                core::ptr::null()
            };
            let call = Call {
                size: core::mem::size_of::<Call>() as u32,
                component: item.component,
                method: item.method,
                value: 0,
                flags: item.flags,
                data: data_ptr,
                len: item.len,
                pkt: item.pkt,
                from: item.from,
                time_us: self.now_us_u32(),
                id: item.id,
                request_id: 0,
                request_has_id: 0,
                request_reserved: 0,
                src_ip: [0; 16],
                src_port: 0,
                src_scope: 0,
                context_id: item.context_id,
                generation: item.generation,
            };
            let _ = self.invoke(mod_idx, &call);
        }
        Ok(steps)
    }

    /// Pop the next message delivered to `ADDR_MAIN`.
    pub fn pop_main(&mut self) -> Option<MainMessage> {
        self.sh.main_inbox.pop_front()
    }

    pub fn pkt_live(&self) -> u32 {
        self.sh.pool.live()
    }

    pub fn logs(&self) -> &[String] {
        &self.sh.logs
    }

    /// Send `HOST_STOP` to all running modules and check for leaked memory/packets.
    pub fn stop_all(&mut self) -> Result<(), i32> {
        let mut err = 0i32;
        for idx in 0..self.sh.mods.len() {
            if self.sh.mods[idx].ended {
                continue;
            }
            let call = Call {
                size: core::mem::size_of::<Call>() as u32,
                component: HOST_COMPONENT as i32,
                method: HOST_STOP as i32,
                value: 0,
                flags: 0,
                data: core::ptr::null(),
                len: 0,
                pkt: 0,
                from: ADDR_MAIN,
                time_us: self.now_us_u32(),
                id: 0,
                request_id: 0,
                request_has_id: 0,
                request_reserved: 0,
                src_ip: [0; 16],
                src_port: 0,
                src_scope: 0,
                context_id: 0,
                generation: 0,
            };
            let _ = self.invoke(idx, &call);
            self.sh.mods[idx].ended = true;
            if !self.sh.mods[idx].allocs.is_empty() {
                err = ERR_LEAK;
            }
        }
        // Drain any remaining queued packets cleanly on shutdown.
        while let Some(q) = self.sh.queue.pop_front() {
            if q.pkt != 0 {
                self.sh.pool.free(q.pkt);
            }
        }
        if err != 0 {
            Err(err)
        } else if self.sh.pool.live() != 0 {
            Err(ERR_LEAK)
        } else {
            Ok(())
        }
    }

    fn now_us_u32(&self) -> u32 {
        (self.sh.start.elapsed().as_micros() & 0xFFFF_FFFF) as u32
    }

    fn invoke(&mut self, mod_idx: usize, call: &Call) -> i32 {
        let entry = self.sh.mods[mod_idx].loaded.entry();
        let state_ptr = if self.sh.mods[mod_idx].state_bytes > 0 {
            self.sh.mods[mod_idx].state.as_mut_ptr().cast::<u8>()
        } else {
            core::ptr::null_mut()
        };
        self.sh.active_mod = mod_idx;
        let host_ptr: *const Host = &*self.host;
        let rc = unsafe { entry(host_ptr, state_ptr, call) };
        if rc == RET_DONE as i32 || rc < 0 {
            self.sh.mods[mod_idx].ended = true;
        }
        rc
    }
}

impl Drop for PicRuntime {
    fn drop(&mut self) {
        for m in &mut self.sh.mods {
            for (ptr, layout) in m.allocs.drain() {
                unsafe { std::alloc::dealloc(ptr as *mut u8, layout) };
            }
        }
    }
}

// ---- `xip_abi::Host` C callbacks ----

unsafe fn sh<'a>(u: *mut c_void) -> &'a mut SharedState {
    &mut *(u as *mut SharedState)
}

unsafe extern "C" fn h_log(u: *mut c_void, data: *const u8, len: usize) -> i32 {
    let s = sh(u);
    if !data.is_null() && len > 0 {
        let bytes = core::slice::from_raw_parts(data, len);
        let text = String::from_utf8_lossy(bytes).into_owned();
        let name = &s.mods[s.active_mod].name;
        s.logs.push(format!("[{name}] {text}"));
    }
    0
}

unsafe extern "C" fn h_now_ms(u: *mut c_void) -> u64 {
    sh(u).start.elapsed().as_millis() as u64
}

unsafe extern "C" fn h_now_us(u: *mut c_void) -> u64 {
    sh(u).start.elapsed().as_micros() as u64
}

unsafe extern "C" fn h_pkt_info(_u: *mut c_void, headroom: *mut u32, max: *mut u32) -> i32 {
    if !headroom.is_null() {
        *headroom = PKT_HEADROOM;
    }
    if !max.is_null() {
        *max = PKT_MAX;
    }
    0
}

unsafe extern "C" fn h_pkt_pool_info(u: *mut c_void, out: *mut PacketPoolInfo) -> i32 {
    if out.is_null() {
        return ERR_ARG;
    }
    *out = sh(u).pool.info();
    0
}

unsafe extern "C" fn h_pkt_alloc(u: *mut c_void, out: *mut u32) -> i32 {
    if out.is_null() {
        return ERR_ARG;
    }
    match sh(u).pool.alloc(0) {
        Ok(p) => {
            *out = p;
            0
        }
        Err(e) => e,
    }
}

unsafe extern "C" fn h_pkt_acquire(u: *mut c_void, reserve: u32, out: *mut u32) -> i32 {
    if out.is_null() {
        return ERR_ARG;
    }
    match sh(u).pool.alloc(reserve) {
        Ok(p) => {
            *out = p;
            0
        }
        Err(e) => e,
    }
}

unsafe extern "C" fn h_pkt_buf(
    u: *mut c_void,
    pkt: u32,
    ptr: *mut *mut u8,
    max: *mut usize,
) -> i32 {
    if ptr.is_null() || max.is_null() {
        return ERR_ARG;
    }
    match sh(u).pool.buf_mut(pkt) {
        Ok((p, m)) => {
            *ptr = p;
            *max = m;
            0
        }
        Err(e) => e,
    }
}

unsafe extern "C" fn h_pkt_span(
    u: *mut c_void,
    pkt: u32,
    base: *mut *mut u8,
    cap: *mut usize,
) -> i32 {
    if base.is_null() || cap.is_null() {
        return ERR_ARG;
    }
    match sh(u).pool.span_mut(pkt) {
        Ok((p, c)) => {
            *base = p;
            *cap = c;
            0
        }
        Err(e) => e,
    }
}

unsafe extern "C" fn h_pkt_keep(u: *mut c_void, pkt: u32) -> i32 {
    sh(u).pool.keep(pkt)
}

unsafe extern "C" fn h_pkt_free(u: *mut c_void, pkt: u32) -> i32 {
    sh(u).pool.free(pkt)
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
    let s = sh(u);
    if len > PKT_MAX as usize {
        if pkt != 0 {
            s.pool.free(pkt);
        }
        return ERR_SIZE;
    }
    let from = s.mods[s.active_mod]
        .components
        .first()
        .copied()
        .unwrap_or(0) as u32;
    let flags = if dst == ADDR_MAIN { 0 } else { EV_REQUEST };
    s.queue.push_back(QueuedCall {
        dst,
        from,
        component,
        method,
        flags,
        id,
        pkt,
        len,
        context_id: 0,
        generation: 0,
    });
    0
}

unsafe extern "C" fn h_mem_alloc(u: *mut c_void, size: usize) -> *mut c_void {
    let s = sh(u);
    if size == 0 {
        return core::ptr::null_mut();
    }
    let m = &mut s.mods[s.active_mod];
    if m.alloc_bytes.saturating_add(size) > s.cfg.mem_quota {
        return core::ptr::null_mut();
    }
    let Ok(layout) = Layout::from_size_align(size, 16) else {
        return core::ptr::null_mut();
    };
    let ptr = std::alloc::alloc_zeroed(layout);
    if !ptr.is_null() {
        m.allocs.insert(ptr as usize, layout);
        m.alloc_bytes += size;
    }
    ptr.cast()
}

unsafe extern "C" fn h_mem_free(u: *mut c_void, ptr: *mut c_void) -> i32 {
    if ptr.is_null() {
        return 0;
    }
    let s = sh(u);
    let m = &mut s.mods[s.active_mod];
    match m.allocs.remove(&(ptr as usize)) {
        Some(layout) => {
            m.alloc_bytes -= layout.size();
            std::alloc::dealloc(ptr.cast(), layout);
            0
        }
        None => ERR_ARG,
    }
}

unsafe extern "C" fn h_state_resize(
    u: *mut c_void,
    key: u32,
    _class: u32,
    size: usize,
    out: *mut *mut u8,
) -> i32 {
    let s = sh(u);
    let m = &mut s.mods[s.active_mod];
    if size == 0 {
        m.state_objs.remove(&key);
        if !out.is_null() {
            *out = core::ptr::null_mut();
        }
        return 0;
    }
    if size > s.cfg.mem_quota {
        return ERR_NOMEM;
    }
    let mut next = vec![0u8; size].into_boxed_slice();
    if let Some(prev) = m.state_objs.get(&key) {
        let copy_n = prev.len().min(size);
        next[..copy_n].copy_from_slice(&prev[..copy_n]);
    }
    let ptr = next.as_mut_ptr();
    m.state_objs.insert(key, next);
    if !out.is_null() {
        *out = ptr;
    }
    0
}

unsafe extern "C" fn h_state_get(
    u: *mut c_void,
    key: u32,
    out: *mut *mut u8,
    size: *mut usize,
) -> i32 {
    let s = sh(u);
    let m = &mut s.mods[s.active_mod];
    match m.state_objs.get_mut(&key) {
        Some(buf) => {
            if !out.is_null() {
                *out = buf.as_mut_ptr();
            }
            if !size.is_null() {
                *size = buf.len();
            }
            0
        }
        None => ERR_NOTFOUND,
    }
}

unsafe extern "C" fn h_alarm_set(
    u: *mut c_void,
    delay: u32,
    _window: u32,
    interval: u32,
    _flags: u32,
    component: i32,
    method: i32,
) -> i32 {
    let s = sh(u);
    let id = s.next_alarm_id;
    s.next_alarm_id += 1;
    let now_ms = s.start.elapsed().as_millis() as u64;
    s.alarms.push(Alarm {
        id,
        mod_idx: s.active_mod,
        due_ms: now_ms + delay as u64,
        interval_ms: interval,
        component,
        method,
    });
    id
}

unsafe extern "C" fn h_alarm_cancel(u: *mut c_void, alarm: i32) -> i32 {
    let s = sh(u);
    if let Some(pos) = s.alarms.iter().position(|a| a.id == alarm) {
        s.alarms.remove(pos);
        0
    } else {
        ERR_NOTFOUND
    }
}

unsafe extern "C" fn h_get_setting(
    u: *mut c_void,
    key: *const u8,
    key_len: usize,
    value: *mut u8,
    cap: usize,
    len_out: *mut usize,
) -> i32 {
    if key.is_null() || len_out.is_null() {
        return ERR_ARG;
    }
    let k = core::slice::from_raw_parts(key, key_len);
    match sh(u).settings.get(k) {
        Some(v) => {
            *len_out = v.len();
            if v.len() > cap || value.is_null() {
                return ERR_SIZE;
            }
            core::ptr::copy_nonoverlapping(v.as_ptr(), value, v.len());
            0
        }
        None => ERR_NOTFOUND,
    }
}

unsafe extern "C" fn h_set_setting(
    u: *mut c_void,
    key: *const u8,
    key_len: usize,
    value: *const u8,
    len: usize,
) -> i32 {
    if key.is_null() {
        return ERR_ARG;
    }
    let k = core::slice::from_raw_parts(key, key_len).to_vec();
    let v = if value.is_null() || len == 0 {
        Vec::new()
    } else {
        core::slice::from_raw_parts(value, len).to_vec()
    };
    sh(u).settings.insert(k, v);
    0
}

fn build_host_table(user: *mut c_void) -> Host {
    let mut h: Host = unsafe { core::mem::zeroed() };
    h.abi_version = ABI_VERSION;
    h.size = core::mem::size_of::<Host>() as u32;
    h.user = user;
    h.log = Some(h_log);
    h.now_ms = Some(h_now_ms);
    h.now_us = Some(h_now_us);
    h.pkt_info = Some(h_pkt_info);
    h.pkt_pool_info = Some(h_pkt_pool_info);
    h.pkt_alloc = Some(h_pkt_alloc);
    h.pkt_acquire = Some(h_pkt_acquire);
    h.pkt_buf = Some(h_pkt_buf);
    h.pkt_span = Some(h_pkt_span);
    h.pkt_keep = Some(h_pkt_keep);
    h.pkt_free = Some(h_pkt_free);
    h.send = Some(h_send);
    h.mem_alloc = Some(h_mem_alloc);
    h.mem_free = Some(h_mem_free);
    h.state_resize = Some(h_state_resize);
    h.state_get = Some(h_state_get);
    h.alarm_set = Some(h_alarm_set);
    h.alarm_cancel = Some(h_alarm_cancel);
    h.get_setting = Some(h_get_setting);
    h.set_setting = Some(h_set_setting);
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loader::parse_image_info;
    use xip_abi::{CallView, DMOD_HEADER_SIZE, DMOD_KIND_MODULE, Hw, Packet};

    unsafe extern "C" fn forwarder_handle(
        host: *const Host,
        _state: *mut u8,
        call: *const Call,
    ) -> i32 {
        let hw = Hw::new(host).unwrap();
        let view = CallView::new(call).unwrap();
        let pkt = (view.pkt != 0).then(|| Packet::from_raw(hw, view.pkt));
        if view.component == 60 {
            // Forward zero-copy to component 61
            if let Some(p) = pkt {
                return hw.send(p.into_raw(), view.data.len(), 61, 61, view.method, view.id);
            }
        }
        0
    }

    unsafe extern "C" fn upper_echo_handle(
        host: *const Host,
        state: *mut u8,
        call: *const Call,
    ) -> i32 {
        let hw = Hw::new(host).unwrap();
        let view = CallView::new(call).unwrap();
        let pkt = (view.pkt != 0).then(|| Packet::from_raw(hw, view.pkt));
        if view.component == 61 {
            let count = &mut *(state as *mut u32);
            *count += 1;
            if let Some(p) = pkt {
                let (ptr, _) = hw.pkt_buf(p.raw()).unwrap();
                let slice = core::slice::from_raw_parts_mut(ptr, view.data.len());
                for b in slice.iter_mut() {
                    b.make_ascii_uppercase();
                }
                return hw.send(p.into_raw(), view.data.len(), ADDR_MAIN, 61, view.method, view.id);
            }
        }
        0
    }

    #[test]
    fn inter_module_zero_copy_routing_and_zero_leaks() {
        let mut rt = PicRuntime::new(Config::default());
        rt.add_module("fwd", LoadedPic::Linked(forwarder_handle), &[60], 0)
            .unwrap();
        rt.add_module("upper", LoadedPic::Linked(upper_echo_handle), &[61], 16)
            .unwrap();

        rt.send_request(60, 1, b"arm32-pic-xip", 77, 3, 1).unwrap();
        let steps = rt.drain().unwrap();
        assert_eq!(steps, 3);
        let msg = rt.pop_main().expect("missing reply");
        assert_eq!(msg.component, 61);
        assert_eq!(msg.id, 77);
        assert_eq!(msg.payload, b"ARM32-PIC-XIP");
        assert_eq!(rt.pkt_live(), 0);
        assert_eq!(rt.stop_all(), Ok(()));
    }

    #[test]
    fn dmod_header_validation_checks_abi_and_entry_bounds() {
        let mut img = vec![0u8; 128];
        img[0] = DMOD_KIND_MODULE;
        img[1] = ABI_VERSION as u8;
        img[2..4].copy_from_slice(&(DMOD_HEADER_SIZE as u16).to_le_bytes());
        img[4..8].copy_from_slice(&128u32.to_le_bytes());
        img[8..12].copy_from_slice(&64u32.to_le_bytes());
        img[16..18].copy_from_slice(&64u16.to_le_bytes());
        img[40..44].copy_from_slice(&32u32.to_le_bytes());
        let info = parse_image_info(&img).unwrap();
        assert!(info.has_dmod_header);
        assert_eq!(info.entry_offset, 64);
        assert_eq!(info.state_bytes, 32);
        assert_eq!(info.tag, 64);

        // Wrong ABI version rejected
        img[1] = 99;
        assert!(parse_image_info(&img).is_err());
    }
}
