//! `xip-runtime-host`: the xip runtime for a development host.
//!
//! It loads modules as shared objects (or takes a handler function), gives each an instance with the same event model as
//! the device runtimes (one call at a time, alarms, interrupts, requests, packets), and implements the host table of
//! the host table (`include/xip.h`) in Rust. Time is virtual by default: nothing sleeps, [`Runtime::run`] advances the clock. Peripherals are
//! fixtures: pins can be wired together, an SPI chip select can be a loopback, a scripted device, or a recording replayed
//! later ([`fixtures`]). What a module did is observable: events, log lines, packets sent to the application, the serial
//! output, and an optional trace of every host call ([`Trace`]).
//!
//! Pure Rust. The packet pool, the table of held packets and the memory balance ([`pool`]) follow the semantics of the C
//! runtime's `xip_pool.c`; the contract both implement is `include/xip.h`. There is room for hooks and checks that a device
//! has no space for.
pub mod fixtures;
pub mod pool;
mod hostcalls;
pub mod flash;
mod streams;
mod network;
mod runtime;
mod state;
mod link;
mod envelope;
mod hosted;
pub mod quic;
mod quic_udp;
mod crypto;
mod native;
mod wifi;
mod power;

pub use link::NativeTx;
pub use quic::{QuicClass, QuicHeader, QuicInfo, QuicKind, QuicPacket, QuicStats};
pub use network::Ports;
pub use quic_udp::{QuicUdp, DEFAULT_PORT as QUIC_UDP_PORT};
pub use runtime::{Config, Event, Instance, MainMsg, Runtime, Trace, TraceKind};
pub use xip_abi;
/// Where the device identity persists (call before the first use; see `xip_psa::set_identity_dir`).
pub use xip_psa::set_identity_dir;
#[cfg(feature = "wasm")]
pub use xip_wasm as wasm;

/// A module handler: what a module exports as `xip_handle`.
pub type HandlerFn = unsafe extern "C" fn(*const xip_abi::Host, *mut u8, *const xip_abi::Call) -> i32;

/// A module loaded from a WebAssembly file built for this host (see `scripts/build-host-modules.sh`), or a handler linked into this process.
///
/// A wasm module is linked at the address of its slot (`modules/mod_wasm3/WASM.md`), so the runtime needs one file per slot: for
/// `mod_rtest.wasm` it reads `mod_rtest.s1.wasm` for the first wasm module of the runtime, `mod_rtest.s2.wasm` for the second, and so on.
#[derive(Clone, serde::Deserialize)]
pub struct ModuleMetadata { pub state_bytes: usize, pub manifest: Vec<u8> }

/// Read-only `PROT_READ | PROT_EXEC` mapping of a native flat PIC XIP module (`amd64` / `arm64`, zero relocations).
pub struct MappedXip {
    ptr: *mut core::ffi::c_void,
    len: usize,
    entry: HandlerFn,
}

impl MappedXip {
    pub fn entry(&self) -> HandlerFn {
        self.entry
    }
}

#[cfg(unix)]
impl Drop for MappedXip {
    fn drop(&mut self) {
        extern "C" {
            fn munmap(addr: *mut core::ffi::c_void, len: usize) -> core::ffi::c_int;
        }
        if !self.ptr.is_null() && self.len > 0 {
            unsafe { munmap(self.ptr, self.len) };
        }
    }
}

pub(crate) enum Kind {
    Native(HandlerFn),
    MappedXip(std::sync::Arc<MappedXip>),
    #[cfg(feature = "wasm")]
    Wasm { stem: std::path::PathBuf },
}

pub struct Loaded {
    pub(crate) kind: Kind,
    metadata: Option<ModuleMetadata>,
}

impl Loaded {
    /// Open a module image: `.xip`/`.dmod` as native flat PIC XIP (`open_xip`), or `.wasm` when the `wasm` feature is enabled.
    pub fn open(path: impl AsRef<std::path::Path>) -> Result<Loaded, String> {
        let path = path.as_ref();
        #[cfg(unix)]
        if matches!(path.extension().and_then(|e| e.to_str()), Some("xip" | "dmod")) {
            return Self::open_xip(path);
        }
        #[cfg(feature = "wasm")]
        {
            if path.extension().is_none_or(|e| e != "wasm") {
                return Err(format!("{}: expected a .wasm or .xip/.dmod module", path.display()));
            }
            let stem = path.with_extension("");
            let first = slot_file(&stem, 1);
            if !first.exists() {
                return Err(format!("{}: missing, run scripts/build-host-modules.sh", first.display()));
            }
            let sidecar = path.with_extension("json");
            let metadata = if sidecar.exists() {
                Some(serde_json::from_slice(&std::fs::read(&sidecar).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?)
            } else { None };
            Ok(Loaded { kind: Kind::Wasm { stem }, metadata })
        }
        #[cfg(not(feature = "wasm"))]
        {
            Err(format!("{}: wasm support disabled (rebuild xip-runtime-host with --features wasm, or load a .xip/.dmod image)", path.display()))
        }
    }
    /// Map a native flat PIC XIP image (`.xip` or `.dmod` with `DmodHeader`) read-only executable (`PROT_READ | PROT_EXEC`).
    /// No dynamic linker, relocations, `.data`, or init constructors are run.
    #[cfg(unix)]
    pub fn open_xip(path: impl AsRef<std::path::Path>) -> Result<Loaded, String> {
        use std::os::unix::io::AsRawFd;
        extern "C" {
            fn mmap(
                addr: *mut core::ffi::c_void,
                len: usize,
                prot: core::ffi::c_int,
                flags: core::ffi::c_int,
                fd: core::ffi::c_int,
                offset: i64,
            ) -> *mut core::ffi::c_void;
        }
        const PROT_READ: core::ffi::c_int = 1;
        const PROT_EXEC: core::ffi::c_int = 4;
        const MAP_PRIVATE: core::ffi::c_int = 2;
        const MAP_FAILED: *mut core::ffi::c_void = !0usize as *mut core::ffi::c_void;

        let path = path.as_ref();
        let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let len = file.metadata().map_err(|e| format!("{}: {e}", path.display()))?.len() as usize;
        if len == 0 {
            return Err(format!("{}: empty XIP image", path.display()));
        }
        let ptr = unsafe { mmap(core::ptr::null_mut(), len, PROT_READ | PROT_EXEC, MAP_PRIVATE, file.as_raw_fd(), 0) };
        if ptr == MAP_FAILED || ptr.is_null() {
            return Err(format!("{}: mmap(PROT_READ|PROT_EXEC) failed", path.display()));
        }
        let bytes = unsafe { core::slice::from_raw_parts(ptr as *const u8, len) };
        let entry_offset = if len >= xip_abi::DMOD_HEADER_SIZE as usize && bytes[0] == xip_abi::DMOD_KIND_MODULE {
            u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize
        } else {
            0
        };
        if entry_offset >= len {
            let _ = MappedXip { ptr, len, entry: unsafe { core::mem::transmute::<usize, HandlerFn>(ptr as usize) } };
            return Err(format!("{}: entry_offset {entry_offset} >= image length {len}", path.display()));
        }
        let entry: HandlerFn = unsafe { core::mem::transmute::<usize, HandlerFn>((ptr as usize) + entry_offset) };
        let sidecar = path.with_extension("json");
        let metadata = if sidecar.exists() {
            Some(serde_json::from_slice(&std::fs::read(&sidecar).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?)
        } else { None };
        Ok(Loaded { kind: Kind::MappedXip(std::sync::Arc::new(MappedXip { ptr, len, entry })), metadata })
    }
    /// The same module description (metadata) with `handler`, linked into this process, instead of the wasm code: a test checks the
    /// ABI with native Rust allocations in the place of a module.
    pub fn with_handler(mut self, handler: HandlerFn) -> Loaded {
        self.kind = Kind::Native(handler);
        self
    }
    /// A handler linked into this process.
    pub fn linked(handler: HandlerFn) -> Loaded {
        Loaded { kind: Kind::Native(handler), metadata: None }
    }
    /// A handler linked into this process whose manifest says version `version` (key 8, as an image's): the version rules of
    /// retained state (`Host::state_resize`) are checked with it. No state block.
    pub fn linked_with_version(handler: HandlerFn, version: u32) -> Loaded {
        // a one-entry CBOR map {8: version}
        let mut manifest = vec![0xa1, 0x08];
        match version {
            0..=23 => manifest.push(version as u8),
            24..=0xff => manifest.extend([0x18, version as u8]),
            0x100..=0xffff => manifest.extend([0x19, (version >> 8) as u8, version as u8]),
            _ => manifest.extend([0x1a, (version >> 24) as u8, (version >> 16) as u8, (version >> 8) as u8, version as u8]),
        }
        Loaded { kind: Kind::Native(handler), metadata: Some(ModuleMetadata { state_bytes: 0, manifest }) }
    }
}

#[cfg(feature = "wasm")]
pub(crate) fn slot_file(stem: &std::path::Path, slot: usize) -> std::path::PathBuf {
    let mut name = stem.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".s{slot}.wasm"));
    stem.with_file_name(name)
}
