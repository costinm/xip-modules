# `xip-runtime-pic`

Small, zero-external-dependency host runtime for passive position-independent (PIC) XIP modules (`.xip` / `.dmod`), sized for low-end Linux targets (`arm32`, `arm64`, `amd64`).

- Maps read-only executable PIC images directly via `mmap(PROT_READ | PROT_EXEC)` (no `dlopen`, no relocations, no `.data`/`.bss`, no WASM interpreter, no async runtime crate).
- Provides the standard `xip-abi` fixed-slot packet pool (`144 B` headroom, `1500 B` max payload, `60 B` tail), `Host` table, `(component, method)` router, per-context state blocks, alarms, and leak checking (`pkt_live == 0`, `mem_live == 0`).
- Use `xip-runtime-host` (`xip-wasm`) when you need WebAssembly testing or full ESP32 peripheral fixtures.

## Usage

```sh
# Build size-optimized binary
cargo build --manifest-path crates/Cargo.toml -p xip-runtime-pic --release --bin xip-pic

# Run a mapped flat PIC XIP module (components 64 = echo, 65 = crc32)
xip-pic --mod 64,65:target/amd64-xip-flat/mod_echo.amd64.xip --smoke-echo 1024
```
