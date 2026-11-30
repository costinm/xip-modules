# `xip-runtime-gpu`

Vulkan 1.2 compute runtime for executing passive SPIR-V XIP modules (`vkCmdDispatchIndirect` event chains, parallel GPU router, automatic discrete-VRAM vs unified-UMA memory placement, and zero-external-dependency dynamic `libvulkan.so.1` loading).

## Probe hardware and run a module smoke check

```sh
. ./env.sh
cargo run --manifest-path crates/Cargo.toml -p xip-runtime-gpu --bin xip-gpu-probe -- --probe-only
```

With compiled `.spv` + `.rodata.bin` modules (such as `mod_router`, `mod_echo`, `mod_crc`):

```sh
cargo run --manifest-path crates/Cargo.toml -p xip-runtime-gpu --bin xip-gpu-probe -- \
    --spv-dir /path/to/spv-dir --smoke-echo 64
```

Select a specific Vulkan loader with `--lib /path/to/libvulkan.so.1`, memory placement with `--mem-mode auto|vram|cached|legacy`, and router mode with `--router-mode parallel|serial`.
