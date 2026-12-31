# xip-abi

The single module ABI for all XIP modules (ESP32, native CPU/PIC, WASM32, and GPU/event-bus via `bus` and `--features gpu`), declared in Rust. The C header [include/xip.h](../../include/xip.h) is generated from it with `scripts/gen.sh`. Modules for the C, Rust and host runtimes use `Hw` for hardware and services, and `task::Task` to write handlers as `async` functions.

API reference: `cargo doc --manifest-path crates/xip-abi/Cargo.toml`.
Wire contracts: canonical device protos live in `/ws/dmesh/proto/` (`DMESH_PROTO_DIR`).
Native C hostcall tables: [quic](docs/quic.md), [stream](docs/stream.md), [host-services](docs/host-services.md).
Examples: [mod_rtest](../../modules/mod_rtest/src/lib.rs), [xip-portable-echo](../xip-portable-echo/src/lib.rs).
