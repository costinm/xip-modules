//! Vulkan 1.2 runtime for passive SPIR-V XIP modules.
//!
//! Loads `libvulkan.so.1` dynamically with zero external crate dependencies,
//! exposes low-level Vulkan buffer/pipeline primitives in [`vk`], and provides
//! the reusable multi-module event-bus engine in [`runtime`].

pub mod runtime;
pub mod vk;

pub use xip_gpu_abi;
