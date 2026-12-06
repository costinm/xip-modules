# `xip-portable-echo`

Single-source `#![no_std]` portable XIP module serving components `64` (`echo`) and `65` (`crc32`).
Uses only `xip-abi` (`Hw`, `CallView`, `Packet`, `Module`, `export_module!`) with zero target-specific code in the handlers, compiling unchanged to native CPU, WebAssembly (`wasm32-unknown-unknown`), and Vulkan 1.2 SPIR-V (`--features gpu` + `tools/gpu/build_gpu_mod.py`).
