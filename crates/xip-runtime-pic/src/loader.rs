//! Read-only executable `mmap(PROT_READ | PROT_EXEC)` loader for passive PIC XIP modules.
//! Zero external crate dependencies; works on 32-bit and 64-bit Unix/Linux (`arm32`, `arm64`, `amd64`).

use core::ffi::{c_int, c_void};
use std::fs::File;
use std::path::Path;
use std::sync::Arc;

use xip_abi::{ABI_VERSION, Call, DMOD_HEADER_SIZE, DMOD_KIND_MODULE, Host};

/// Module entry point signature (`xip_handle`).
pub type HandlerFn = unsafe extern "C" fn(*const Host, *mut u8, *const Call) -> i32;

/// Parsed metadata from an optional 64-byte `DmodHeader` prefix.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageInfo {
    pub image_size: usize,
    pub entry_offset: usize,
    pub state_bytes: usize,
    pub tag: u16,
    pub has_dmod_header: bool,
}

/// Passive flat PIC image mapped `PROT_READ | PROT_EXEC` (no `dlopen`, no relocations).
pub struct MappedXip {
    ptr: *mut c_void,
    len: usize,
    entry: HandlerFn,
    info: ImageInfo,
}

// SAFETY: The mapped pages are immutable (PROT_READ | PROT_EXEC) and contain zero writable globals.
unsafe impl Send for MappedXip {}
unsafe impl Sync for MappedXip {}

impl MappedXip {
    /// Validate and map a `.xip` (raw flat PIC, entry at 0) or `.dmod` (`DmodHeader`-prefixed) file.
    #[cfg(unix)]
    pub fn open(path: impl AsRef<Path>) -> Result<Arc<Self>, String> {
        use std::os::unix::io::AsRawFd;

        extern "C" {
            fn mmap(
                addr: *mut c_void,
                len: usize,
                prot: c_int,
                flags: c_int,
                fd: c_int,
                offset: isize,
            ) -> *mut c_void;
        }
        const PROT_READ: c_int = 1;
        const PROT_EXEC: c_int = 4;
        const MAP_PRIVATE: c_int = 2;
        const MAP_FAILED: *mut c_void = !0usize as *mut c_void;

        let path = path.as_ref();
        let file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let len = file
            .metadata()
            .map_err(|e| format!("{}: {e}", path.display()))?
            .len() as usize;
        if len == 0 {
            return Err(format!("{}: empty XIP image", path.display()));
        }

        let ptr = unsafe {
            mmap(
                core::ptr::null_mut(),
                len,
                PROT_READ | PROT_EXEC,
                MAP_PRIVATE,
                file.as_raw_fd(),
                0,
            )
        };
        if ptr == MAP_FAILED || ptr.is_null() {
            return Err(format!(
                "{}: mmap(PROT_READ | PROT_EXEC, {len}) failed",
                path.display()
            ));
        }

        let bytes = unsafe { core::slice::from_raw_parts(ptr as *const u8, len) };
        let info = match parse_image_info(bytes) {
            Ok(i) => i,
            Err(e) => {
                unsafe { unmap_raw(ptr, len) };
                return Err(format!("{}: {e}", path.display()));
            }
        };

        let entry_addr = (ptr as usize).wrapping_add(info.entry_offset);
        let entry: HandlerFn = unsafe { core::mem::transmute::<usize, HandlerFn>(entry_addr) };
        Ok(Arc::new(Self {
            ptr,
            len,
            entry,
            info,
        }))
    }

    #[inline]
    pub fn entry(&self) -> HandlerFn {
        self.entry
    }

    #[inline]
    pub fn info(&self) -> ImageInfo {
        self.info
    }

    #[inline]
    pub fn mapped_len(&self) -> usize {
        self.len
    }
}

#[cfg(unix)]
unsafe fn unmap_raw(ptr: *mut c_void, len: usize) {
    extern "C" {
        fn munmap(addr: *mut c_void, len: usize) -> c_int;
    }
    if !ptr.is_null() && len > 0 {
        munmap(ptr, len);
    }
}

#[cfg(unix)]
impl Drop for MappedXip {
    fn drop(&mut self) {
        unsafe { unmap_raw(self.ptr, self.len) };
    }
}

/// Inspect a raw buffer for either a valid 64-byte `DmodHeader` or a raw flat PIC image.
pub fn parse_image_info(bytes: &[u8]) -> Result<ImageInfo, String> {
    let len = bytes.len();
    if len == 0 {
        return Err("empty image".into());
    }
    if len >= DMOD_HEADER_SIZE as usize && bytes[0] == DMOD_KIND_MODULE {
        let abi = bytes[1] as u32;
        let hdr_sz = u16::from_le_bytes([bytes[2], bytes[3]]) as u32;
        let image_size = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize;
        let entry_offset =
            u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]) as usize;
        let tag = u16::from_le_bytes([bytes[16], bytes[17]]);
        // `state_bytes` lives at byte offset 40 in DmodHeader (packed 64B header)
        let state_bytes =
            u32::from_le_bytes([bytes[40], bytes[41], bytes[42], bytes[43]]) as usize;
        if hdr_sz == DMOD_HEADER_SIZE && image_size >= DMOD_HEADER_SIZE as usize && image_size <= len {
            if abi != ABI_VERSION {
                return Err(format!(
                    "DmodHeader ABI mismatch: got {abi}, expected {ABI_VERSION}"
                ));
            }
            if entry_offset < DMOD_HEADER_SIZE as usize || entry_offset >= image_size {
                return Err(format!(
                    "invalid DmodHeader entry_offset {entry_offset} (image_size={image_size})"
                ));
            }
            return Ok(ImageInfo {
                image_size,
                entry_offset,
                state_bytes,
                tag,
                has_dmod_header: true,
            });
        }
    }
    Ok(ImageInfo {
        image_size: len,
        entry_offset: 0,
        state_bytes: 0,
        tag: 0,
        has_dmod_header: false,
    })
}

/// Either a mapped PIC image on disk or a statically linked `xip_handle` function.
#[derive(Clone)]
pub enum LoadedPic {
    Mapped(Arc<MappedXip>),
    Linked(HandlerFn),
}

impl LoadedPic {
    #[inline]
    pub fn entry(&self) -> HandlerFn {
        match self {
            LoadedPic::Mapped(m) => m.entry(),
            LoadedPic::Linked(f) => *f,
        }
    }

    pub fn default_state_bytes(&self) -> usize {
        match self {
            LoadedPic::Mapped(m) => m.info().state_bytes,
            LoadedPic::Linked(_) => 0,
        }
    }
}
