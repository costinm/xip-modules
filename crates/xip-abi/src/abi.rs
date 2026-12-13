//! XIP module host/runtime ABI constants and C status/event re-exports.
//!
//! Portable RPC/event status codes and the 64-byte [`Event`] descriptor live in [`frpc::status`],
//! while XIP-specific ABI versioning, pool slot geometry constants, leakage/CBOR aliases, and
//! runtime component/link routing addresses stay local to `xip-abi`.

pub use frpc::status::*;

/// Host table ABI version expected by modules built against this crate.
pub const ABI_VERSION: u32 = 4;

/// A module stopped while still owning runtime-allocated memory (`mem_alloc`); not recoverable live.
pub const ERR_LEAK: i32 = -9;

/// Malformed or unexpected CBOR payload (alias of portable [`frpc::status::ERR_WIRE`]).
pub const ERR_CBOR: i32 = -13;

/// Bytes reserved before the active packet payload for link, relay, crypto, and envelope headers.
pub const PKT_HEADROOM: u32 = 144;

/// Largest payload bytes a module can write or send in one packet.
pub const PKT_MAX: u32 = 1500;

/// Smallest packet pool slot size holding [`PKT_HEADROOM`], [`PKT_MAX`], and [`PKT_TAIL`].
pub const PKT_SLOT_MIN: u32 = 1704;

/// Tail reserve behind the active payload window for AEAD tags and frame check sequences.
pub const PKT_TAIL: u32 = 60;

/// Host application packet-hook address (`from` = 0 when originating from main/host).
pub const ADDR_MAIN: u32 = 0;

/// Base address for runtime/module-provided links (`ADDR_LINK + n`), staying below `2^31`.
pub const ADDR_LINK: u32 = 0x4000_0000;

/// Reserved destination address instructing the runtime to parse and dispatch a CBOR envelope.
pub const ADDR_ENVELOPE: u32 = 0x3fff_fff0;

const _: () = assert!(ERR_CBOR == frpc::status::ERR_WIRE);
const _: () = assert!(PKT_HEADROOM as usize == frpc::pool::DEFAULT_HEADROOM);
const _: () = assert!(PKT_MAX as usize == frpc::pool::DEFAULT_MAX_PAYLOAD);
const _: () = assert!(PKT_TAIL as usize == frpc::pool::DEFAULT_TAIL);
const _: () = assert!(PKT_SLOT_MIN as usize == frpc::pool::DEFAULT_SLOT_SIZE);
