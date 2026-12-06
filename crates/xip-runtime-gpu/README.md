# `xip-runtime-gpu`

Runtime for executing xip-modules on GPU. This treats the GPU as a micro-controller with a lot of (simpler) 'cores' with 'hardware threads'.
By default the module is regular rust-nostd-async - and works the same on a real microcontroller (ESP32), CPU or on GPU. Specialized modules
may take advantage of the GPU additional SIMD/'waves' capabilities, or co-exist with GPU modules (kernels) used for graphics or inference.

The goals:
- provide a clean way to write generic Rust (or C) code that can be tested and run on host - but also works on controllers and GPUs
- supplement CPU capabilities with additional scalar cores and threads on devices and low-end laptops/servers. GPUs can run lower-priority, less latency sensitive workloads.
- allow modules that take advantage of SIMD or higher memory bandwidth as 'accelerators'.

The modules are currently Vulkan SPIR-V bytecode - so they run on Android, Intel and Nvidia. More specialized CUDA or zero modules can be added later.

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

Select a specific Vulkan loader with `--lib /path/to/libvulkan.so.1`, memory placement with `--mem-mode auto|vram|cached`, workgroup size with `--wg W` (default `1`), and router mode with `--router-mode parallel|serial`.
