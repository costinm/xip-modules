# `xip-gpu-abi`

`no_std` event-bus ABI shared between host runtimes (`xip-runtime-gpu`) and Vulkan SPIR-V XIP modules compiled with `tools/gpu/build_gpu_mod.py`.

Defines:
- `BusHeader`, `EventRingHeader`, `GpuEvent`, `RouteEntry`, and O(1) route lookup (`rebuild_route_lut`).
- `EventCtx` packet ownership (`pkt_alloc`, `pkt_free`, `pkt_slice`, `pkt_slice_mut`, `emit`) and per-context state slots.
- Parallel 4-pass GPU router (`router_prep_lane`, `router_claim_lane`, `router_emit_lane`, `router_finalize_lane`) and serial fallback (`route_step`).
- Portable `no_std` helpers (`cbor`, `crc32_bytes`, `Sha256`, `aead_open`/`aead_seal`).

```sh
cargo test --manifest-path crates/Cargo.toml -p xip-gpu-abi
```
