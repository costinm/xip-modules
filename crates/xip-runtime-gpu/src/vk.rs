use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::fs;
use std::path::Path;
use std::ptr;
use std::time::Instant;

pub type VkBool32 = u32;
pub type VkFlags = u32;
pub type VkDeviceSize = u64;
pub type VkResult = i32;
pub type VkStructureType = u32;

pub type VkInstance = *mut c_void;
pub type VkPhysicalDevice = *mut c_void;
pub type VkDevice = *mut c_void;
pub type VkQueue = *mut c_void;
pub type VkCommandBuffer = *mut c_void;

pub type VkDeviceMemory = u64;
pub type VkBuffer = u64;
pub type VkShaderModule = u64;
pub type VkDescriptorSetLayout = u64;
pub type VkPipelineLayout = u64;
pub type VkPipelineCache = u64;
pub type VkPipeline = u64;
pub type VkDescriptorPool = u64;
pub type VkDescriptorSet = u64;
pub type VkCommandPool = u64;
pub type VkFence = u64;

pub const VK_SUCCESS: VkResult = 0;
#[allow(dead_code)]
pub const VK_TIMEOUT: VkResult = 2;
pub const VK_TRUE: VkBool32 = 1;
pub const VK_NULL_HANDLE: u64 = 0;
pub const VK_WHOLE_SIZE: VkDeviceSize = u64::MAX;

pub const VK_PHYSICAL_DEVICE_TYPE_OTHER: u32 = 0;
pub const VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU: u32 = 1;
pub const VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU: u32 = 2;
pub const VK_PHYSICAL_DEVICE_TYPE_VIRTUAL_GPU: u32 = 3;
pub const VK_PHYSICAL_DEVICE_TYPE_CPU: u32 = 4;

const VK_QUEUE_COMPUTE_BIT: VkFlags = 0x0000_0002;
const VK_BUFFER_USAGE_TRANSFER_SRC_BIT: VkFlags = 0x0000_0001;
const VK_BUFFER_USAGE_TRANSFER_DST_BIT: VkFlags = 0x0000_0002;
const VK_BUFFER_USAGE_STORAGE_BUFFER_BIT: VkFlags = 0x0000_0020;
const VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT: VkFlags = 0x0000_0100;
const VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT: VkFlags = 0x0002_0000;
pub const VK_BUFFER_USAGE_INDIRECT_EXTRA: VkFlags = VK_BUFFER_USAGE_INDIRECT_BUFFER_BIT;
pub const VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT: VkFlags = 0x0000_0001;
pub const VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT: VkFlags = 0x0000_0002;
pub const VK_MEMORY_PROPERTY_HOST_COHERENT_BIT: VkFlags = 0x0000_0004;
pub const VK_MEMORY_PROPERTY_HOST_CACHED_BIT: VkFlags = 0x0000_0008;
const VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT: VkFlags = 0x0000_0002;

const VK_ACCESS_INDIRECT_COMMAND_READ_BIT: VkFlags = 0x0000_0001;
const VK_ACCESS_SHADER_READ_BIT: VkFlags = 0x0000_0020;
const VK_ACCESS_SHADER_WRITE_BIT: VkFlags = 0x0000_0040;
const VK_ACCESS_TRANSFER_READ_BIT: VkFlags = 0x0000_0800;
const VK_ACCESS_TRANSFER_WRITE_BIT: VkFlags = 0x0000_1000;
const VK_PIPELINE_STAGE_DRAW_INDIRECT_BIT: VkFlags = 0x0000_0002;
const VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT: VkFlags = 0x0000_0800;
const VK_PIPELINE_STAGE_TRANSFER_BIT: VkFlags = 0x0000_1000;

const VK_SHADER_STAGE_COMPUTE_BIT: VkFlags = 0x0000_0020;
const VK_DESCRIPTOR_TYPE_STORAGE_BUFFER: u32 = 7;
const VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER: u32 = 6;
const VK_PIPELINE_BIND_POINT_COMPUTE: u32 = 1;
const VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT: VkFlags = 0x0000_0002;
const VK_COMMAND_BUFFER_LEVEL_PRIMARY: u32 = 0;
const VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT: VkFlags = 0x0000_0001;

const VK_STRUCTURE_TYPE_APPLICATION_INFO: VkStructureType = 0;
const VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO: VkStructureType = 1;
const VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO: VkStructureType = 2;
const VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO: VkStructureType = 3;
const VK_STRUCTURE_TYPE_SUBMIT_INFO: VkStructureType = 4;
const VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO: VkStructureType = 5;
const VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE: VkStructureType = 6;
const VK_STRUCTURE_TYPE_FENCE_CREATE_INFO: VkStructureType = 8;
const VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO: VkStructureType = 12;
const VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO: VkStructureType = 16;
const VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO: VkStructureType = 17;
const VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO: VkStructureType = 18;
const VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO: VkStructureType = 29;
const VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO: VkStructureType = 30;
const VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO: VkStructureType = 32;
const VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO: VkStructureType = 33;
const VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO: VkStructureType = 34;
const VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET: VkStructureType = 35;
const VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO: VkStructureType = 39;
const VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO: VkStructureType = 40;
const VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO: VkStructureType = 42;
const VK_STRUCTURE_TYPE_MEMORY_BARRIER: VkStructureType = 46;
const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES: VkStructureType = 51;
const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2: VkStructureType = 1000059000;
const VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_FLAGS_INFO: VkStructureType = 1000060000;
const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_FLOAT16_INT8_FEATURES: VkStructureType = 1000082000;
const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VARIABLE_POINTERS_FEATURES: VkStructureType = 1000120000;
const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_8BIT_STORAGE_FEATURES: VkStructureType = 1000177000;
const VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO: VkStructureType = 1000244001;
const VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_BUFFER_DEVICE_ADDRESS_FEATURES: VkStructureType = 1000257000;

const RTLD_NOW: i32 = 2;

pub const fn vk_make_version(major: u32, minor: u32, patch: u32) -> u32 {
    (major << 22) | (minor << 12) | patch
}

pub fn fmt_vk_version(v: u32) -> String {
    format!("{}.{}.{}", v >> 22, (v >> 12) & 0x3ff, v & 0xfff)
}

pub fn dev_type_str(t: u32) -> &'static str {
    match t {
        VK_PHYSICAL_DEVICE_TYPE_OTHER => "other",
        VK_PHYSICAL_DEVICE_TYPE_INTEGRATED_GPU => "integrated_gpu",
        VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU => "discrete_gpu",
        VK_PHYSICAL_DEVICE_TYPE_VIRTUAL_GPU => "virtual_gpu",
        VK_PHYSICAL_DEVICE_TYPE_CPU => "cpu",
        _ => "unknown",
    }
}

extern "C" {
    fn dlopen(filename: *const c_char, flags: i32) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
}

#[repr(C)]
struct VkApplicationInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    p_application_name: *const c_char,
    application_version: u32,
    p_engine_name: *const c_char,
    engine_version: u32,
    api_version: u32,
}

#[repr(C)]
struct VkInstanceCreateInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
    p_application_info: *const VkApplicationInfo,
    enabled_layer_count: u32,
    pp_enabled_layer_names: *const *const c_char,
    enabled_extension_count: u32,
    pp_enabled_extension_names: *const *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VkExtensionProperties {
    extension_name: [u8; 256],
    spec_version: u32,
}

#[repr(C)]
struct VkPhysicalDevicePropertiesRaw {
    api_version: u32,
    driver_version: u32,
    vendor_id: u32,
    device_id: u32,
    device_type: u32,
    device_name: [u8; 256],
    pipeline_cache_uuid: [u8; 16],
    _pad_limits: u32,
    limits_raw: [u8; 504],
    sparse_raw: [u8; 20],
    _pad_end: u32,
}
const _: () = assert!(std::mem::size_of::<VkPhysicalDevicePropertiesRaw>() == 824);

impl VkPhysicalDevicePropertiesRaw {
    fn u32_at_limit(&self, off: usize) -> u32 {
        u32::from_ne_bytes(self.limits_raw[off..off + 4].try_into().unwrap())
    }
    fn u64_at_limit(&self, off: usize) -> u64 {
        u64::from_ne_bytes(self.limits_raw[off..off + 8].try_into().unwrap())
    }
    fn name(&self) -> String {
        CStr::from_bytes_until_nul(&self.device_name)
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VkPhysicalDeviceFeaturesRaw {
    words: [VkBool32; 55],
}
impl Default for VkPhysicalDeviceFeaturesRaw {
    fn default() -> Self {
        Self { words: [0; 55] }
    }
}
const _: () = assert!(std::mem::size_of::<VkPhysicalDeviceFeaturesRaw>() == 220);

#[repr(C)]
struct VkPhysicalDeviceFeatures2 {
    s_type: VkStructureType,
    p_next: *mut c_void,
    features: VkPhysicalDeviceFeaturesRaw,
}

#[repr(C)]
struct VkPhysicalDeviceVulkan12Features {
    s_type: VkStructureType,
    p_next: *mut c_void,
    words: [VkBool32; 48],
}
const _: () = assert!(std::mem::size_of::<VkPhysicalDeviceVulkan12Features>() == 208);

const VK12_STORAGE_BUFFER_8BIT_ACCESS: usize = 2;
const VK12_UNIFORM_STORAGE_BUFFER_8BIT_ACCESS: usize = 3;
const VK12_SHADER_INT8: usize = 8;
const VK12_BUFFER_DEVICE_ADDRESS: usize = 38;

#[repr(C)]
#[derive(Clone, Copy)]
struct VkPhysicalDeviceVariablePointersFeatures {
    s_type: VkStructureType,
    p_next: *mut c_void,
    variable_pointers_storage_buffer: VkBool32,
    variable_pointers: VkBool32,
}
const _: () = assert!(std::mem::size_of::<VkPhysicalDeviceVariablePointersFeatures>() == 24);

#[repr(C)]
#[derive(Clone, Copy)]
struct VkPhysicalDeviceBufferDeviceAddressFeatures {
    s_type: VkStructureType,
    p_next: *mut c_void,
    buffer_device_address: VkBool32,
    buffer_device_address_capture_replay: VkBool32,
    buffer_device_address_multi_device: VkBool32,
}
const _: () = assert!(std::mem::size_of::<VkPhysicalDeviceBufferDeviceAddressFeatures>() == 32);

#[repr(C)]
#[derive(Clone, Copy)]
struct VkPhysicalDevice8BitStorageFeatures {
    s_type: VkStructureType,
    p_next: *mut c_void,
    storage_buffer_8bit_access: VkBool32,
    uniform_and_storage_buffer_8bit_access: VkBool32,
    storage_push_constant8: VkBool32,
}
const _: () = assert!(std::mem::size_of::<VkPhysicalDevice8BitStorageFeatures>() == 32);

#[repr(C)]
#[derive(Clone, Copy)]
struct VkPhysicalDeviceShaderFloat16Int8Features {
    s_type: VkStructureType,
    p_next: *mut c_void,
    shader_float16: VkBool32,
    shader_int8: VkBool32,
}
const _: () = assert!(std::mem::size_of::<VkPhysicalDeviceShaderFloat16Int8Features>() == 24);

#[repr(C)]
#[derive(Clone, Copy)]
struct VkQueueFamilyProperties {
    queue_flags: VkFlags,
    queue_count: u32,
    timestamp_valid_bits: u32,
    min_image_transfer_granularity: [u32; 3],
}
const _: () = assert!(std::mem::size_of::<VkQueueFamilyProperties>() == 24);

#[repr(C)]
#[derive(Clone, Copy)]
struct VkMemoryType {
    property_flags: VkFlags,
    heap_index: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VkMemoryHeap {
    size: VkDeviceSize,
    flags: VkFlags,
}

#[repr(C)]
struct VkPhysicalDeviceMemoryProperties {
    memory_type_count: u32,
    memory_types: [VkMemoryType; 32],
    memory_heap_count: u32,
    memory_heaps: [VkMemoryHeap; 16],
}
const _: () = assert!(std::mem::size_of::<VkPhysicalDeviceMemoryProperties>() == 520);

#[repr(C)]
struct VkDeviceQueueCreateInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
    queue_family_index: u32,
    queue_count: u32,
    p_queue_priorities: *const f32,
}

#[repr(C)]
struct VkDeviceCreateInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
    queue_create_info_count: u32,
    p_queue_create_infos: *const VkDeviceQueueCreateInfo,
    enabled_layer_count: u32,
    pp_enabled_layer_names: *const *const c_char,
    enabled_extension_count: u32,
    pp_enabled_extension_names: *const *const c_char,
    p_enabled_features: *const VkPhysicalDeviceFeaturesRaw,
}

#[repr(C)]
struct VkBufferCreateInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
    size: VkDeviceSize,
    usage: VkFlags,
    sharing_mode: u32,
    queue_family_index_count: u32,
    p_queue_family_indices: *const u32,
}

#[repr(C)]
struct VkMemoryRequirements {
    size: VkDeviceSize,
    alignment: VkDeviceSize,
    memory_type_bits: u32,
}

#[repr(C)]
struct VkMemoryAllocateFlagsInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
    device_mask: u32,
}

#[repr(C)]
struct VkMemoryAllocateInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    allocation_size: VkDeviceSize,
    memory_type_index: u32,
}

#[repr(C)]
struct VkBufferDeviceAddressInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    buffer: VkBuffer,
}

#[repr(C)]
struct VkShaderModuleCreateInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
    code_size: usize,
    p_code: *const u32,
}

#[repr(C)]
struct VkPipelineCacheCreateInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
    initial_data_size: usize,
    p_initial_data: *const c_void,
}
const _: () = assert!(std::mem::size_of::<VkPipelineCacheCreateInfo>() == 40);

#[repr(C)]
struct VkDescriptorSetLayoutBinding {
    binding: u32,
    descriptor_type: u32,
    descriptor_count: u32,
    stage_flags: VkFlags,
    p_immutable_samplers: *const u64,
}
const _: () = assert!(std::mem::size_of::<VkDescriptorSetLayoutBinding>() == 24);

#[repr(C)]
struct VkDescriptorSetLayoutCreateInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
    binding_count: u32,
    p_bindings: *const VkDescriptorSetLayoutBinding,
}

#[repr(C)]
struct VkPushConstantRange {
    stage_flags: VkFlags,
    offset: u32,
    size: u32,
}
const _: () = assert!(std::mem::size_of::<VkPushConstantRange>() == 12);

#[repr(C)]
struct VkPipelineLayoutCreateInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
    set_layout_count: u32,
    p_set_layouts: *const VkDescriptorSetLayout,
    push_constant_range_count: u32,
    p_push_constant_ranges: *const VkPushConstantRange,
}

#[repr(C)]
struct VkSpecializationMapEntry {
    constant_id: u32,
    offset: u32,
    size: usize,
}
const _: () = assert!(std::mem::size_of::<VkSpecializationMapEntry>() == 16);

#[repr(C)]
struct VkSpecializationInfo {
    map_entry_count: u32,
    p_map_entries: *const VkSpecializationMapEntry,
    data_size: usize,
    p_data: *const c_void,
}
const _: () = assert!(std::mem::size_of::<VkSpecializationInfo>() == 32);

#[repr(C)]
struct VkPipelineShaderStageCreateInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
    stage: VkFlags,
    module: VkShaderModule,
    p_name: *const c_char,
    p_specialization_info: *const VkSpecializationInfo,
}
const _: () = assert!(std::mem::size_of::<VkPipelineShaderStageCreateInfo>() == 48);

#[repr(C)]
struct VkComputePipelineCreateInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
    stage: VkPipelineShaderStageCreateInfo,
    layout: VkPipelineLayout,
    base_pipeline_handle: VkPipeline,
    base_pipeline_index: i32,
}
const _: () = assert!(std::mem::size_of::<VkComputePipelineCreateInfo>() == 96);

#[repr(C)]
struct VkDescriptorPoolSize {
    typ: u32,
    descriptor_count: u32,
}

#[repr(C)]
struct VkDescriptorPoolCreateInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
    max_sets: u32,
    pool_size_count: u32,
    p_pool_sizes: *const VkDescriptorPoolSize,
}

#[repr(C)]
struct VkDescriptorSetAllocateInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    descriptor_pool: VkDescriptorPool,
    descriptor_set_count: u32,
    p_set_layouts: *const VkDescriptorSetLayout,
}

#[repr(C)]
struct VkDescriptorBufferInfo {
    buffer: VkBuffer,
    offset: VkDeviceSize,
    range: VkDeviceSize,
}
const _: () = assert!(std::mem::size_of::<VkDescriptorBufferInfo>() == 24);

#[repr(C)]
struct VkWriteDescriptorSet {
    s_type: VkStructureType,
    p_next: *const c_void,
    dst_set: VkDescriptorSet,
    dst_binding: u32,
    dst_array_element: u32,
    descriptor_count: u32,
    descriptor_type: u32,
    p_image_info: *const c_void,
    p_buffer_info: *const VkDescriptorBufferInfo,
    p_texel_buffer_view: *const u64,
}
const _: () = assert!(std::mem::size_of::<VkWriteDescriptorSet>() == 64);

#[repr(C)]
struct VkCommandPoolCreateInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
    queue_family_index: u32,
}

#[repr(C)]
struct VkCommandBufferAllocateInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    command_pool: VkCommandPool,
    level: u32,
    command_buffer_count: u32,
}

#[repr(C)]
struct VkCommandBufferBeginInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
    p_inheritance_info: *const c_void,
}
const _: () = assert!(std::mem::size_of::<VkCommandBufferBeginInfo>() == 32);

#[repr(C)]
struct VkSubmitInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    wait_semaphore_count: u32,
    p_wait_semaphores: *const u64,
    p_wait_dst_stage_mask: *const VkFlags,
    command_buffer_count: u32,
    p_command_buffers: *const VkCommandBuffer,
    signal_semaphore_count: u32,
    p_signal_semaphores: *const u64,
}
const _: () = assert!(std::mem::size_of::<VkSubmitInfo>() == 72);

#[repr(C)]
struct VkFenceCreateInfo {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
}

type FnGetInstanceProcAddr = unsafe extern "C" fn(VkInstance, *const c_char) -> *mut c_void;
type FnEnumerateInstanceVersion = unsafe extern "C" fn(*mut u32) -> VkResult;
type FnCreateInstance =
    unsafe extern "C" fn(*const VkInstanceCreateInfo, *const c_void, *mut VkInstance) -> VkResult;
type FnDestroyInstance = unsafe extern "C" fn(VkInstance, *const c_void);
type FnEnumeratePhysicalDevices =
    unsafe extern "C" fn(VkInstance, *mut u32, *mut VkPhysicalDevice) -> VkResult;
type FnGetPhysicalDeviceProperties =
    unsafe extern "C" fn(VkPhysicalDevice, *mut VkPhysicalDevicePropertiesRaw);
type FnGetPhysicalDeviceFeatures =
    unsafe extern "C" fn(VkPhysicalDevice, *mut VkPhysicalDeviceFeaturesRaw);
type FnGetPhysicalDeviceFeatures2 =
    unsafe extern "C" fn(VkPhysicalDevice, *mut VkPhysicalDeviceFeatures2);
type FnGetPhysicalDeviceMemoryProperties =
    unsafe extern "C" fn(VkPhysicalDevice, *mut VkPhysicalDeviceMemoryProperties);
type FnGetPhysicalDeviceQueueFamilyProperties =
    unsafe extern "C" fn(VkPhysicalDevice, *mut u32, *mut VkQueueFamilyProperties);
type FnEnumerateDeviceExtensionProperties = unsafe extern "C" fn(
    VkPhysicalDevice,
    *const c_char,
    *mut u32,
    *mut VkExtensionProperties,
) -> VkResult;
type FnCreateDevice = unsafe extern "C" fn(
    VkPhysicalDevice,
    *const VkDeviceCreateInfo,
    *const c_void,
    *mut VkDevice,
) -> VkResult;
type FnGetDeviceProcAddr = unsafe extern "C" fn(VkDevice, *const c_char) -> *mut c_void;

type FnDestroyDevice = unsafe extern "C" fn(VkDevice, *const c_void);
type FnGetDeviceQueue = unsafe extern "C" fn(VkDevice, u32, u32, *mut VkQueue);
type FnQueueWaitIdle = unsafe extern "C" fn(VkQueue) -> VkResult;
type FnQueueSubmit = unsafe extern "C" fn(VkQueue, u32, *const VkSubmitInfo, VkFence) -> VkResult;
type FnCreateBuffer =
    unsafe extern "C" fn(VkDevice, *const VkBufferCreateInfo, *const c_void, *mut VkBuffer) -> VkResult;
type FnDestroyBuffer = unsafe extern "C" fn(VkDevice, VkBuffer, *const c_void);
type FnGetBufferMemoryRequirements =
    unsafe extern "C" fn(VkDevice, VkBuffer, *mut VkMemoryRequirements);
type FnAllocateMemory =
    unsafe extern "C" fn(VkDevice, *const VkMemoryAllocateInfo, *const c_void, *mut VkDeviceMemory) -> VkResult;
type FnFreeMemory = unsafe extern "C" fn(VkDevice, VkDeviceMemory, *const c_void);
type FnBindBufferMemory =
    unsafe extern "C" fn(VkDevice, VkBuffer, VkDeviceMemory, VkDeviceSize) -> VkResult;
#[repr(C)]
struct VkMappedMemoryRange {
    s_type: VkStructureType,
    p_next: *const c_void,
    memory: VkDeviceMemory,
    offset: VkDeviceSize,
    size: VkDeviceSize,
}
const _: () = assert!(std::mem::size_of::<VkMappedMemoryRange>() == 40);

#[repr(C)]
struct VkBufferCopy {
    src_offset: VkDeviceSize,
    dst_offset: VkDeviceSize,
    size: VkDeviceSize,
}
const _: () = assert!(std::mem::size_of::<VkBufferCopy>() == 24);

type FnMapMemory =
    unsafe extern "C" fn(VkDevice, VkDeviceMemory, VkDeviceSize, VkDeviceSize, VkFlags, *mut *mut c_void) -> VkResult;
type FnUnmapMemory = unsafe extern "C" fn(VkDevice, VkDeviceMemory);
type FnFlushMappedMemoryRanges =
    unsafe extern "C" fn(VkDevice, u32, *const VkMappedMemoryRange) -> VkResult;
type FnInvalidateMappedMemoryRanges =
    unsafe extern "C" fn(VkDevice, u32, *const VkMappedMemoryRange) -> VkResult;
type FnCmdCopyBuffer =
    unsafe extern "C" fn(VkCommandBuffer, VkBuffer, VkBuffer, u32, *const VkBufferCopy);
type FnGetBufferDeviceAddress =
    unsafe extern "C" fn(VkDevice, *const VkBufferDeviceAddressInfo) -> u64;
type FnCreateShaderModule =
    unsafe extern "C" fn(VkDevice, *const VkShaderModuleCreateInfo, *const c_void, *mut VkShaderModule) -> VkResult;
type FnDestroyShaderModule = unsafe extern "C" fn(VkDevice, VkShaderModule, *const c_void);
type FnCreatePipelineCache =
    unsafe extern "C" fn(VkDevice, *const VkPipelineCacheCreateInfo, *const c_void, *mut VkPipelineCache) -> VkResult;
type FnDestroyPipelineCache = unsafe extern "C" fn(VkDevice, VkPipelineCache, *const c_void);
type FnGetPipelineCacheData =
    unsafe extern "C" fn(VkDevice, VkPipelineCache, *mut usize, *mut c_void) -> VkResult;
type FnCreateDescriptorSetLayout = unsafe extern "C" fn(
    VkDevice,
    *const VkDescriptorSetLayoutCreateInfo,
    *const c_void,
    *mut VkDescriptorSetLayout,
) -> VkResult;
type FnDestroyDescriptorSetLayout =
    unsafe extern "C" fn(VkDevice, VkDescriptorSetLayout, *const c_void);
type FnCreatePipelineLayout =
    unsafe extern "C" fn(VkDevice, *const VkPipelineLayoutCreateInfo, *const c_void, *mut VkPipelineLayout) -> VkResult;
type FnDestroyPipelineLayout = unsafe extern "C" fn(VkDevice, VkPipelineLayout, *const c_void);
type FnCreateComputePipelines = unsafe extern "C" fn(
    VkDevice,
    VkPipelineCache,
    u32,
    *const VkComputePipelineCreateInfo,
    *const c_void,
    *mut VkPipeline,
) -> VkResult;
type FnDestroyPipeline = unsafe extern "C" fn(VkDevice, VkPipeline, *const c_void);
type FnCreateDescriptorPool =
    unsafe extern "C" fn(VkDevice, *const VkDescriptorPoolCreateInfo, *const c_void, *mut VkDescriptorPool) -> VkResult;
type FnDestroyDescriptorPool = unsafe extern "C" fn(VkDevice, VkDescriptorPool, *const c_void);
type FnAllocateDescriptorSets =
    unsafe extern "C" fn(VkDevice, *const VkDescriptorSetAllocateInfo, *mut VkDescriptorSet) -> VkResult;
type FnUpdateDescriptorSets =
    unsafe extern "C" fn(VkDevice, u32, *const VkWriteDescriptorSet, u32, *const c_void);
type FnCreateCommandPool =
    unsafe extern "C" fn(VkDevice, *const VkCommandPoolCreateInfo, *const c_void, *mut VkCommandPool) -> VkResult;
type FnDestroyCommandPool = unsafe extern "C" fn(VkDevice, VkCommandPool, *const c_void);
type FnAllocateCommandBuffers =
    unsafe extern "C" fn(VkDevice, *const VkCommandBufferAllocateInfo, *mut VkCommandBuffer) -> VkResult;
type FnResetCommandBuffer = unsafe extern "C" fn(VkCommandBuffer, VkFlags) -> VkResult;
type FnBeginCommandBuffer =
    unsafe extern "C" fn(VkCommandBuffer, *const VkCommandBufferBeginInfo) -> VkResult;
type FnEndCommandBuffer = unsafe extern "C" fn(VkCommandBuffer) -> VkResult;
type FnCmdBindPipeline = unsafe extern "C" fn(VkCommandBuffer, u32, VkPipeline);
type FnCmdBindDescriptorSets = unsafe extern "C" fn(
    VkCommandBuffer,
    u32,
    VkPipelineLayout,
    u32,
    u32,
    *const VkDescriptorSet,
    u32,
    *const u32,
);
type FnCmdPushConstants =
    unsafe extern "C" fn(VkCommandBuffer, VkPipelineLayout, VkFlags, u32, u32, *const c_void);
#[repr(C)]
struct VkMemoryBarrier {
    s_type: VkStructureType,
    p_next: *const c_void,
    src_access_mask: VkFlags,
    dst_access_mask: VkFlags,
}
const _: () = assert!(std::mem::size_of::<VkMemoryBarrier>() == 24);

type FnCmdDispatch = unsafe extern "C" fn(VkCommandBuffer, u32, u32, u32);
type FnCmdDispatchIndirect = unsafe extern "C" fn(VkCommandBuffer, VkBuffer, VkDeviceSize);
type FnCmdPipelineBarrier = unsafe extern "C" fn(
    VkCommandBuffer,
    VkFlags,
    VkFlags,
    VkFlags,
    u32,
    *const VkMemoryBarrier,
    u32,
    *const c_void,
    u32,
    *const c_void,
);
type FnCreateFence =
    unsafe extern "C" fn(VkDevice, *const VkFenceCreateInfo, *const c_void, *mut VkFence) -> VkResult;
type FnDestroyFence = unsafe extern "C" fn(VkDevice, VkFence, *const c_void);
type FnWaitForFences = unsafe extern "C" fn(VkDevice, u32, *const VkFence, VkBool32, u64) -> VkResult;
type FnResetFences = unsafe extern "C" fn(VkDevice, u32, *const VkFence) -> VkResult;

unsafe fn vk_iproc<T: Copy>(gipa: FnGetInstanceProcAddr, inst: VkInstance, name: &str) -> Option<T> {
    let c = CString::new(name).unwrap();
    let p = gipa(inst, c.as_ptr());
    if p.is_null() {
        None
    } else {
        Some(std::mem::transmute_copy(&p))
    }
}

unsafe fn vk_dproc<T: Copy>(gdpa: FnGetDeviceProcAddr, dev: VkDevice, name: &str) -> Option<T> {
    let c = CString::new(name).unwrap();
    let p = gdpa(dev, c.as_ptr());
    if p.is_null() {
        None
    } else {
        Some(std::mem::transmute_copy(&p))
    }
}

pub fn vk_check(rc: VkResult, label: &str) {
    assert_eq!(rc, VK_SUCCESS, "Vulkan failure at {label}: rc={rc}");
}

const VK_FALSE: VkBool32 = 0;
const VK_STRUCTURE_TYPE_DEBUG_UTILS_MESSENGER_CREATE_INFO_EXT: VkStructureType = 1_000_128_004;
const VK_DEBUG_UTILS_MESSAGE_SEVERITY_WARNING_BIT_EXT: VkFlags = 0x0000_0100;
const VK_DEBUG_UTILS_MESSAGE_SEVERITY_ERROR_BIT_EXT: VkFlags = 0x0000_1000;
const VK_DEBUG_UTILS_MESSAGE_TYPE_GENERAL_BIT_EXT: VkFlags = 0x0000_0001;
const VK_DEBUG_UTILS_MESSAGE_TYPE_VALIDATION_BIT_EXT: VkFlags = 0x0000_0002;
const VK_DEBUG_UTILS_MESSAGE_TYPE_PERFORMANCE_BIT_EXT: VkFlags = 0x0000_0004;

pub type VkDebugUtilsMessengerEXT = u64;

#[repr(C)]
struct VkDebugUtilsMessengerCallbackDataEXT {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
    p_message_id_name: *const c_char,
    message_id_number: i32,
    p_message: *const c_char,
    queue_label_count: u32,
    p_queue_labels: *const c_void,
    cmd_buf_label_count: u32,
    p_cmd_buf_labels: *const c_void,
    object_count: u32,
    p_objects: *const c_void,
}

type PfnVkDebugUtilsMessengerCallbackEXT = unsafe extern "system" fn(
    VkFlags,
    VkFlags,
    *const VkDebugUtilsMessengerCallbackDataEXT,
    *mut c_void,
) -> VkBool32;

#[repr(C)]
struct VkDebugUtilsMessengerCreateInfoEXT {
    s_type: VkStructureType,
    p_next: *const c_void,
    flags: VkFlags,
    message_severity: VkFlags,
    message_type: VkFlags,
    pfn_user_callback: PfnVkDebugUtilsMessengerCallbackEXT,
    p_user_data: *mut c_void,
}

type FnCreateDebugUtilsMessengerEXT = unsafe extern "system" fn(
    VkInstance,
    *const VkDebugUtilsMessengerCreateInfoEXT,
    *const c_void,
    *mut VkDebugUtilsMessengerEXT,
) -> VkResult;

type FnDestroyDebugUtilsMessengerEXT =
    unsafe extern "system" fn(VkInstance, VkDebugUtilsMessengerEXT, *const c_void);

struct ValidationCounters {
    errors: std::sync::atomic::AtomicU32,
    warnings: std::sync::atomic::AtomicU32,
}

unsafe extern "system" fn debug_utils_callback(
    severity: VkFlags,
    _msg_type: VkFlags,
    callback_data: *const VkDebugUtilsMessengerCallbackDataEXT,
    user_data: *mut c_void,
) -> VkBool32 {
    if !user_data.is_null() {
        let st = unsafe { &*(user_data as *const ValidationCounters) };
        if severity & VK_DEBUG_UTILS_MESSAGE_SEVERITY_ERROR_BIT_EXT != 0 {
            st.errors.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        } else if severity & VK_DEBUG_UTILS_MESSAGE_SEVERITY_WARNING_BIT_EXT != 0 {
            st.warnings.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }
    let msg = if callback_data.is_null() {
        "<null callback data>".to_string()
    } else {
        let data = unsafe { &*callback_data };
        if data.p_message.is_null() {
            "<empty validation message>".to_string()
        } else {
            unsafe { CStr::from_ptr(data.p_message) }
                .to_string_lossy()
                .into_owned()
        }
    };
    let tag = if severity & VK_DEBUG_UTILS_MESSAGE_SEVERITY_ERROR_BIT_EXT != 0 {
        "ERROR"
    } else if severity & VK_DEBUG_UTILS_MESSAGE_SEVERITY_WARNING_BIT_EXT != 0 {
        "WARN"
    } else {
        "INFO"
    };
    eprintln!("[VK_VALIDATION][{tag}] {msg}");
    VK_FALSE
}

pub struct VkInst {
    _lib: *mut c_void,
    pub lib_path: String,
    pub inst: VkInstance,
    pub instance_api: u32,
    enumerate_physical_devices: FnEnumeratePhysicalDevices,
    get_physical_device_properties: FnGetPhysicalDeviceProperties,
    get_physical_device_features: FnGetPhysicalDeviceFeatures,
    get_physical_device_features2: Option<FnGetPhysicalDeviceFeatures2>,
    get_physical_device_memory_properties: FnGetPhysicalDeviceMemoryProperties,
    get_physical_device_queue_family_properties: FnGetPhysicalDeviceQueueFamilyProperties,
    enumerate_device_extension_properties: FnEnumerateDeviceExtensionProperties,
    create_device: FnCreateDevice,
    get_device_proc_addr: FnGetDeviceProcAddr,
    destroy_instance: FnDestroyInstance,
    debug_messenger: VkDebugUtilsMessengerEXT,
    destroy_debug_utils_messenger: Option<FnDestroyDebugUtilsMessengerEXT>,
    validation_state: *mut ValidationCounters,
}

impl Drop for VkInst {
    fn drop(&mut self) {
        if !self.inst.is_null() {
            if self.debug_messenger != VK_NULL_HANDLE {
                if let Some(destroy_dbg) = self.destroy_debug_utils_messenger {
                    unsafe { destroy_dbg(self.inst, self.debug_messenger, ptr::null()) };
                }
            }
            unsafe { (self.destroy_instance)(self.inst, ptr::null()) };
        }
        if !self.validation_state.is_null() {
            drop(unsafe { Box::from_raw(self.validation_state) });
            self.validation_state = ptr::null_mut();
        }
    }
}

impl VkInst {
    pub fn load(override_lib: Option<&str>) -> Self {
        Self::load_with_validation(override_lib, false)
    }

    pub fn load_with_validation(override_lib: Option<&str>, enable_validation: bool) -> Self {
        let defaults: &[&str] = if cfg!(target_os = "android") {
            &["/system/lib64/libvulkan.so", "libvulkan.so"]
        } else {
            &["libvulkan.so.1", "libvulkan.so"]
        };
        let candidates: Vec<&str> = match override_lib {
            Some(p) => vec![p],
            None => defaults.to_vec(),
        };
        let mut errs = Vec::new();
        for cand in candidates {
            let c = CString::new(cand).unwrap();
            let lib = unsafe { dlopen(c.as_ptr(), RTLD_NOW) };
            if lib.is_null() {
                let e = unsafe { dlerror() };
                let msg = if e.is_null() {
                    "unknown dlopen error".to_string()
                } else {
                    unsafe { CStr::from_ptr(e) }.to_string_lossy().into_owned()
                };
                errs.push(format!("{cand}: {msg}"));
                continue;
            }
            let sym = CString::new("vkGetInstanceProcAddr").unwrap();
            let p = unsafe { dlsym(lib, sym.as_ptr()) };
            assert!(!p.is_null(), "missing vkGetInstanceProcAddr in {cand}");
            let gipa: FnGetInstanceProcAddr = unsafe { std::mem::transmute_copy(&p) };

            let mut inst_ver = vk_make_version(1, 0, 0);
            if let Some(enum_ver) =
                unsafe { vk_iproc::<FnEnumerateInstanceVersion>(gipa, ptr::null_mut(), "vkEnumerateInstanceVersion") }
            {
                let mut v = 0u32;
                if unsafe { enum_ver(&mut v) } == VK_SUCCESS {
                    inst_ver = v;
                }
            }
            let mut req_ver = inst_ver.min(vk_make_version(1, 3, 0));
            let create_instance: FnCreateInstance =
                unsafe { vk_iproc(gipa, ptr::null_mut(), "vkCreateInstance") }.expect("missing vkCreateInstance");

            let app_name = CString::new("async-limits-host").unwrap();
            let layer_name = CString::new("VK_LAYER_KHRONOS_validation").unwrap();
            let ext_name = CString::new("VK_EXT_debug_utils").unwrap();
            let layer_ptrs = [layer_name.as_ptr()];
            let ext_ptrs = [ext_name.as_ptr()];
            let validation_state = if enable_validation {
                Box::into_raw(Box::new(ValidationCounters {
                    errors: std::sync::atomic::AtomicU32::new(0),
                    warnings: std::sync::atomic::AtomicU32::new(0),
                }))
            } else {
                ptr::null_mut()
            };
            let dbg_ci = VkDebugUtilsMessengerCreateInfoEXT {
                s_type: VK_STRUCTURE_TYPE_DEBUG_UTILS_MESSENGER_CREATE_INFO_EXT,
                p_next: ptr::null(),
                flags: 0,
                message_severity: VK_DEBUG_UTILS_MESSAGE_SEVERITY_WARNING_BIT_EXT
                    | VK_DEBUG_UTILS_MESSAGE_SEVERITY_ERROR_BIT_EXT,
                message_type: VK_DEBUG_UTILS_MESSAGE_TYPE_GENERAL_BIT_EXT
                    | VK_DEBUG_UTILS_MESSAGE_TYPE_VALIDATION_BIT_EXT
                    | VK_DEBUG_UTILS_MESSAGE_TYPE_PERFORMANCE_BIT_EXT,
                pfn_user_callback: debug_utils_callback,
                p_user_data: validation_state as *mut c_void,
            };

            let mut inst: VkInstance = ptr::null_mut();
            let mut created = false;
            for try_ver in [
                req_ver,
                vk_make_version(1, 2, 0),
                vk_make_version(1, 1, 0),
                vk_make_version(1, 0, 0),
            ] {
                if try_ver > req_ver {
                    continue;
                }
                let app_info = VkApplicationInfo {
                    s_type: VK_STRUCTURE_TYPE_APPLICATION_INFO,
                    p_next: ptr::null(),
                    p_application_name: app_name.as_ptr(),
                    application_version: 1,
                    p_engine_name: app_name.as_ptr(),
                    engine_version: 1,
                    api_version: try_ver,
                };
                let ci = VkInstanceCreateInfo {
                    s_type: VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
                    p_next: if enable_validation {
                        &dbg_ci as *const _ as *const c_void
                    } else {
                        ptr::null()
                    },
                    flags: 0,
                    p_application_info: &app_info,
                    enabled_layer_count: u32::from(enable_validation),
                    pp_enabled_layer_names: if enable_validation {
                        layer_ptrs.as_ptr()
                    } else {
                        ptr::null()
                    },
                    enabled_extension_count: u32::from(enable_validation),
                    pp_enabled_extension_names: if enable_validation {
                        ext_ptrs.as_ptr()
                    } else {
                        ptr::null()
                    },
                };
                if unsafe { create_instance(&ci, ptr::null(), &mut inst) } == VK_SUCCESS {
                    req_ver = try_ver;
                    created = true;
                    break;
                }
            }
            if !created && !validation_state.is_null() {
                drop(unsafe { Box::from_raw(validation_state) });
            }
            assert!(
                created,
                "vkCreateInstance failed for {cand} (validation={enable_validation})"
            );

            let mut debug_messenger = VK_NULL_HANDLE;
            let mut destroy_debug_utils_messenger = None;
            if enable_validation {
                let create_dbg: FnCreateDebugUtilsMessengerEXT =
                    unsafe { vk_iproc(gipa, inst, "vkCreateDebugUtilsMessengerEXT") }
                        .expect("missing vkCreateDebugUtilsMessengerEXT with validation enabled");
                let destroy_dbg: FnDestroyDebugUtilsMessengerEXT =
                    unsafe { vk_iproc(gipa, inst, "vkDestroyDebugUtilsMessengerEXT") }
                        .expect("missing vkDestroyDebugUtilsMessengerEXT with validation enabled");
                vk_check(
                    unsafe { create_dbg(inst, &dbg_ci, ptr::null(), &mut debug_messenger) },
                    "vkCreateDebugUtilsMessengerEXT",
                );
                destroy_debug_utils_messenger = Some(destroy_dbg);
            }

            return unsafe {
                Self {
                    _lib: lib,
                    lib_path: cand.to_string(),
                    inst,
                    instance_api: req_ver,
                    enumerate_physical_devices: vk_iproc(gipa, inst, "vkEnumeratePhysicalDevices").unwrap(),
                    get_physical_device_properties: vk_iproc(gipa, inst, "vkGetPhysicalDeviceProperties").unwrap(),
                    get_physical_device_features: vk_iproc(gipa, inst, "vkGetPhysicalDeviceFeatures").unwrap(),
                    get_physical_device_features2: vk_iproc(gipa, inst, "vkGetPhysicalDeviceFeatures2")
                        .or_else(|| vk_iproc(gipa, inst, "vkGetPhysicalDeviceFeatures2KHR")),
                    get_physical_device_memory_properties: vk_iproc(
                        gipa,
                        inst,
                        "vkGetPhysicalDeviceMemoryProperties",
                    )
                    .unwrap(),
                    get_physical_device_queue_family_properties: vk_iproc(
                        gipa,
                        inst,
                        "vkGetPhysicalDeviceQueueFamilyProperties",
                    )
                    .unwrap(),
                    enumerate_device_extension_properties: vk_iproc(
                        gipa,
                        inst,
                        "vkEnumerateDeviceExtensionProperties",
                    )
                    .unwrap(),
                    create_device: vk_iproc(gipa, inst, "vkCreateDevice").unwrap(),
                    get_device_proc_addr: vk_iproc(gipa, inst, "vkGetDeviceProcAddr").unwrap(),
                    destroy_instance: vk_iproc(gipa, inst, "vkDestroyInstance").unwrap(),
                    debug_messenger,
                    destroy_debug_utils_messenger,
                    validation_state,
                }
            };
        }
        panic!("failed to load Vulkan library:\n  {}", errs.join("\n  "));
    }

    pub fn validation_enabled(&self) -> bool {
        !self.validation_state.is_null()
    }

    pub fn validation_counts(&self) -> (u32, u32) {
        if self.validation_state.is_null() {
            return (0, 0);
        }
        let st = unsafe { &*self.validation_state };
        (
            st.errors.load(std::sync::atomic::Ordering::SeqCst),
            st.warnings.load(std::sync::atomic::Ordering::SeqCst),
        )
    }

    pub fn probe_all(&self) -> Vec<PhysCaps> {
        let mut n = 0u32;
        vk_check(
            unsafe { (self.enumerate_physical_devices)(self.inst, &mut n, ptr::null_mut()) },
            "vkEnumeratePhysicalDevices(count)",
        );
        let mut pds = vec![ptr::null_mut(); n as usize];
        if n > 0 {
            vk_check(
                unsafe { (self.enumerate_physical_devices)(self.inst, &mut n, pds.as_mut_ptr()) },
                "vkEnumeratePhysicalDevices(list)",
            );
        }
        pds.into_iter()
            .enumerate()
            .map(|(i, pd)| probe_device(self, pd, i))
            .collect()
    }
}

pub struct PhysCaps {
    pub pd: VkPhysicalDevice,
    pub idx: usize,
    pub name: String,
    pub device_type: u32,
    pub vendor_id: u32,
    pub device_id: u32,
    pub api_version: u32,
    pub driver_version: u32,
    pub max_ssbo_range: u32,
    pub max_push_bytes: u32,
    pub max_shared_mem: u32,
    #[allow(dead_code)]
    pub max_wg_count: [u32; 3],
    pub max_wg_invoc: u32,
    pub max_wg_size: [u32; 3],
    pub non_coherent_atom_size: u64,
    pub shader_int64: bool,
    pub shader_int16: bool,
    pub shader_int8: bool,
    pub ssbo_8bit: bool,
    pub ubo_ssbo_8bit: bool,
    pub bda: bool,
    pub var_ptrs_ssbo: bool,
    pub var_ptrs: bool,
    pub has_khr_bda: bool,
    pub has_khr_8bit: bool,
    pub has_khr_f16_i8: bool,
    pub has_khr_var_ptrs: bool,
    pub has_khr_spirv_14: bool,
    pub compute_qf: Option<u32>,
}

fn probe_device(vk: &VkInst, pd: VkPhysicalDevice, idx: usize) -> PhysCaps {
    let mut props: VkPhysicalDevicePropertiesRaw = unsafe { std::mem::zeroed() };
    unsafe { (vk.get_physical_device_properties)(pd, &mut props) };
    let mut base_feat: VkPhysicalDeviceFeaturesRaw = unsafe { std::mem::zeroed() };
    unsafe { (vk.get_physical_device_features)(pd, &mut base_feat) };

    let mut ext_count = 0u32;
    let _ = unsafe { (vk.enumerate_device_extension_properties)(pd, ptr::null(), &mut ext_count, ptr::null_mut()) };
    let mut exts = vec![
        VkExtensionProperties {
            extension_name: [0; 256],
            spec_version: 0
        };
        ext_count as usize
    ];
    if ext_count > 0 {
        let _ = unsafe {
            (vk.enumerate_device_extension_properties)(pd, ptr::null(), &mut ext_count, exts.as_mut_ptr())
        };
    }
    let has_ext = |target: &str| -> bool {
        exts.iter().any(|e| {
            CStr::from_bytes_until_nul(&e.extension_name)
                .map(|s| s.to_str() == Ok(target))
                .unwrap_or(false)
        })
    };

    let has_khr_bda = has_ext("VK_KHR_buffer_device_address");
    let has_khr_8bit = has_ext("VK_KHR_8bit_storage");
    let has_khr_f16_i8 = has_ext("VK_KHR_shader_float16_int8");
    let has_khr_var_ptrs = has_ext("VK_KHR_variable_pointers");
    let has_khr_spirv_14 = has_ext("VK_KHR_spirv_1_4");

    let mut shader_int8 = false;
    let mut ssbo_8bit = false;
    let mut ubo_ssbo_8bit = false;
    let mut bda = false;
    let mut var_ptrs_ssbo = false;
    let mut var_ptrs = false;

    if let Some(get_f2) = vk.get_physical_device_features2 {
        let mut vp = VkPhysicalDeviceVariablePointersFeatures {
            s_type: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VARIABLE_POINTERS_FEATURES,
            p_next: ptr::null_mut(),
            variable_pointers_storage_buffer: 0,
            variable_pointers: 0,
        };
        if props.api_version >= vk_make_version(1, 2, 0) {
            let mut vk12 = VkPhysicalDeviceVulkan12Features {
                s_type: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES,
                p_next: (&mut vp as *mut VkPhysicalDeviceVariablePointersFeatures).cast(),
                words: [0; 48],
            };
            let mut f2 = VkPhysicalDeviceFeatures2 {
                s_type: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                p_next: (&mut vk12 as *mut VkPhysicalDeviceVulkan12Features).cast(),
                features: VkPhysicalDeviceFeaturesRaw::default(),
            };
            unsafe { get_f2(pd, &mut f2) };
            ssbo_8bit = vk12.words[VK12_STORAGE_BUFFER_8BIT_ACCESS] != 0;
            ubo_ssbo_8bit = vk12.words[VK12_UNIFORM_STORAGE_BUFFER_8BIT_ACCESS] != 0;
            shader_int8 = vk12.words[VK12_SHADER_INT8] != 0;
            bda = vk12.words[VK12_BUFFER_DEVICE_ADDRESS] != 0;
            var_ptrs_ssbo = vp.variable_pointers_storage_buffer != 0;
            var_ptrs = vp.variable_pointers != 0;
        } else {
            let mut p_next: *mut c_void = (&mut vp as *mut VkPhysicalDeviceVariablePointersFeatures).cast();
            let mut f_bda = VkPhysicalDeviceBufferDeviceAddressFeatures {
                s_type: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_BUFFER_DEVICE_ADDRESS_FEATURES,
                p_next: ptr::null_mut(),
                buffer_device_address: 0,
                buffer_device_address_capture_replay: 0,
                buffer_device_address_multi_device: 0,
            };
            let mut f_8b = VkPhysicalDevice8BitStorageFeatures {
                s_type: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_8BIT_STORAGE_FEATURES,
                p_next: ptr::null_mut(),
                storage_buffer_8bit_access: 0,
                uniform_and_storage_buffer_8bit_access: 0,
                storage_push_constant8: 0,
            };
            let mut f_i8 = VkPhysicalDeviceShaderFloat16Int8Features {
                s_type: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_FLOAT16_INT8_FEATURES,
                p_next: ptr::null_mut(),
                shader_float16: 0,
                shader_int8: 0,
            };
            if has_khr_bda {
                f_bda.p_next = p_next;
                p_next = (&mut f_bda as *mut VkPhysicalDeviceBufferDeviceAddressFeatures).cast();
            }
            if has_khr_8bit {
                f_8b.p_next = p_next;
                p_next = (&mut f_8b as *mut VkPhysicalDevice8BitStorageFeatures).cast();
            }
            if has_khr_f16_i8 {
                f_i8.p_next = p_next;
                p_next = (&mut f_i8 as *mut VkPhysicalDeviceShaderFloat16Int8Features).cast();
            }
            let mut f2 = VkPhysicalDeviceFeatures2 {
                s_type: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_FEATURES_2,
                p_next,
                features: VkPhysicalDeviceFeaturesRaw::default(),
            };
            unsafe { get_f2(pd, &mut f2) };
            bda = f_bda.buffer_device_address != 0;
            ssbo_8bit = f_8b.storage_buffer_8bit_access != 0;
            ubo_ssbo_8bit = f_8b.uniform_and_storage_buffer_8bit_access != 0;
            shader_int8 = f_i8.shader_int8 != 0;
            var_ptrs_ssbo = vp.variable_pointers_storage_buffer != 0;
            var_ptrs = vp.variable_pointers != 0;
        }
    }

    let mut qf_count = 0u32;
    unsafe { (vk.get_physical_device_queue_family_properties)(pd, &mut qf_count, ptr::null_mut()) };
    let mut qfs = vec![
        VkQueueFamilyProperties {
            queue_flags: 0,
            queue_count: 0,
            timestamp_valid_bits: 0,
            min_image_transfer_granularity: [0; 3],
        };
        qf_count as usize
    ];
    if qf_count > 0 {
        unsafe { (vk.get_physical_device_queue_family_properties)(pd, &mut qf_count, qfs.as_mut_ptr()) };
    }
    let compute_qf = qfs
        .iter()
        .position(|q| (q.queue_flags & VK_QUEUE_COMPUTE_BIT) != 0 && q.queue_count > 0)
        .map(|i| i as u32);

    PhysCaps {
        pd,
        idx,
        name: props.name(),
        device_type: props.device_type,
        vendor_id: props.vendor_id,
        device_id: props.device_id,
        api_version: props.api_version,
        driver_version: props.driver_version,
        max_ssbo_range: props.u32_at_limit(28),
        max_push_bytes: props.u32_at_limit(32),
        max_shared_mem: props.u32_at_limit(216),
        max_wg_count: [
            props.u32_at_limit(220),
            props.u32_at_limit(224),
            props.u32_at_limit(228),
        ],
        max_wg_invoc: props.u32_at_limit(232),
        max_wg_size: [
            props.u32_at_limit(236),
            props.u32_at_limit(240),
            props.u32_at_limit(244),
        ],
        non_coherent_atom_size: props.u64_at_limit(496).max(64),
        shader_int64: base_feat.words[40] != 0,
        shader_int16: base_feat.words[41] != 0,
        shader_int8,
        ssbo_8bit,
        ubo_ssbo_8bit,
        bda,
        var_ptrs_ssbo,
        var_ptrs,
        has_khr_bda,
        has_khr_8bit,
        has_khr_f16_i8,
        has_khr_var_ptrs,
        has_khr_spirv_14,
        compute_qf,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ArgKind {
    StorageBuf,
    UniformBuf,
    Pod,
    PhysPtr,
}

#[derive(Clone)]
pub struct KernelParam {
    pub ordinal: u32,
    pub kind: ArgKind,
    #[allow(dead_code)]
    pub set: u32,
    pub binding: u32,
    pub offset: u32,
    pub size: u32,
}

pub struct ConstantDataBinding {
    #[allow(dead_code)]
    pub set: u32,
    pub binding: u32,
    pub bytes: Vec<u8>,
}

pub struct SpvReflection {
    pub kernels: HashMap<String, Vec<KernelParam>>,
    pub const_data: Option<ConstantDataBinding>,
    pub push_total_size: u32,
    pub local_size_spec_ids: [Option<u32>; 3],
}

fn decode_spv_str(words: &[u32]) -> String {
    let mut bytes = Vec::with_capacity(words.len() * 4);
    for &w in words {
        for b in w.to_le_bytes() {
            if b == 0 {
                return String::from_utf8_lossy(&bytes).into_owned();
            }
            bytes.push(b);
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

pub fn parse_clspv_reflection(spv: &[u32]) -> SpvReflection {
    assert!(spv.len() >= 5 && spv[0] == 0x0723_0203, "invalid SPIR-V magic");
    let mut strings: HashMap<u32, String> = HashMap::new();
    let mut consts: HashMap<u32, u32> = HashMap::new();
    let mut spec_ids: HashMap<u32, u32> = HashMap::new();
    let mut wg_builtin_id: Option<u32> = None;
    let mut spec_composites: HashMap<u32, [u32; 3]> = HashMap::new();
    let mut clspv_refl_id: Option<u32> = None;
    let mut entry_name_ids: HashMap<u32, String> = HashMap::new();
    let mut local_size_ids: [Option<u32>; 3] = [None, None, None];

    let mut pos = 5usize;
    while pos < spv.len() {
        let head = spv[pos];
        let wc = (head >> 16) as usize;
        let op = (head & 0xffff) as u16;
        assert!(wc >= 1 && pos + wc <= spv.len(), "corrupt SPIR-V word count");
        let w = &spv[pos..pos + wc];
        match op {
            7 if wc >= 3 => {
                strings.insert(w[1], decode_spv_str(&w[2..]));
            }
            11 if wc >= 3 => {
                if decode_spv_str(&w[2..]).starts_with("NonSemantic.ClspvReflection.") {
                    clspv_refl_id = Some(w[1]);
                }
            }
            15 if wc >= 4 => {
                entry_name_ids.insert(w[2], decode_spv_str(&w[3..]));
            }
            16 if wc >= 6 && w[2] == 38 => {
                local_size_ids = [Some(w[3]), Some(w[4]), Some(w[5])];
            }
            43 if wc == 4 => {
                consts.insert(w[2], w[3]);
            }
            46 if wc == 3 => {
                consts.insert(w[2], 0);
            }
            51 if wc == 6 => {
                // OpSpecConstantComposite %ty %res c0 c1 c2
                spec_composites.insert(w[2], [w[3], w[4], w[5]]);
            }
            71 if wc >= 4 => {
                // OpDecorate %target Dec val: SpecId=1, BuiltIn=11 (WorkgroupSize=25)
                if w[2] == 1 {
                    spec_ids.insert(w[1], w[3]);
                } else if w[2] == 11 && w[3] == 25 {
                    wg_builtin_id = Some(w[1]);
                }
            }
            _ => {}
        }
        pos += wc;
    }

    if local_size_ids == [None, None, None] {
        if let Some(wg_id) = wg_builtin_id {
            if let Some([c0, c1, c2]) = spec_composites.get(&wg_id) {
                local_size_ids = [Some(*c0), Some(*c1), Some(*c2)];
            }
        }
    }

    let local_size_spec_ids = [
        local_size_ids[0].and_then(|id| spec_ids.get(&id).copied()),
        local_size_ids[1].and_then(|id| spec_ids.get(&id).copied()),
        local_size_ids[2].and_then(|id| spec_ids.get(&id).copied()),
    ];

    let mut kernels: HashMap<String, Vec<KernelParam>> = HashMap::new();
    let mut const_data: Option<ConstantDataBinding> = None;
    let mut push_total_size = 0u32;

    if let Some(ext_id) = clspv_refl_id {
        let mut pos = 5usize;
        while pos < spv.len() {
            let head = spv[pos];
            let wc = (head >> 16) as usize;
            let op = (head & 0xffff) as u16;
            let w = &spv[pos..pos + wc];
            if op == 12 && wc >= 6 && w[3] == ext_id {
                let inst_op = w[4];
                let args = &w[5..];
                let c_u32 = |i: usize| -> u32 { consts.get(&args[i]).copied().unwrap_or(0) };
                match inst_op {
                    1 if args.len() >= 2 => {
                        let kname = strings.get(&args[1]).cloned().unwrap_or_else(|| {
                            entry_name_ids.get(&args[0]).cloned().unwrap_or_default()
                        });
                        kernels.insert(kname.clone(), Vec::new());
                        strings.insert(w[2], kname);
                    }
                    3 | 4 if args.len() >= 4 => {
                        let kname = strings.get(&args[0]).cloned().unwrap();
                        let kind = if inst_op == 3 { ArgKind::StorageBuf } else { ArgKind::UniformBuf };
                        kernels.entry(kname).or_default().push(KernelParam {
                            ordinal: c_u32(1),
                            kind,
                            set: c_u32(2),
                            binding: c_u32(3),
                            offset: 0,
                            size: 0,
                        });
                    }
                    7 | 26 if args.len() >= 4 => {
                        let kname = strings.get(&args[0]).cloned().unwrap();
                        let off = c_u32(2);
                        let sz = c_u32(3);
                        push_total_size = push_total_size.max(off + sz);
                        kernels.entry(kname).or_default().push(KernelParam {
                            ordinal: c_u32(1),
                            kind: if inst_op == 26 { ArgKind::PhysPtr } else { ArgKind::Pod },
                            set: 0,
                            binding: 0,
                            offset: off,
                            size: sz,
                        });
                    }
                    9 if args.len() >= 3 => {
                        let hex_s = strings.get(&args[2]).cloned().unwrap_or_default();
                        let mut bytes = Vec::with_capacity(hex_s.len() / 2);
                        let raw = hex_s.as_bytes();
                        let mut i = 0;
                        while i + 1 < raw.len() {
                            if let Ok(b) = u8::from_str_radix(&hex_s[i..i + 2], 16) {
                                bytes.push(b);
                            }
                            i += 2;
                        }
                        const_data = Some(ConstantDataBinding {
                            set: c_u32(0),
                            binding: c_u32(1),
                            bytes,
                        });
                    }
                    _ => {}
                }
            }
            pos += wc;
        }
    }

    for params in kernels.values_mut() {
        params.sort_by_key(|p| p.ordinal);
    }

    SpvReflection {
        kernels,
        const_data,
        push_total_size,
        local_size_spec_ids,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MemMode {
    Auto,
    Cached,
    Vram,
}

impl MemMode {
    pub fn resolve(self, device_type: u32) -> Self {
        match self {
            MemMode::Auto => {
                if device_type == VK_PHYSICAL_DEVICE_TYPE_DISCRETE_GPU {
                    MemMode::Vram
                } else {
                    MemMode::Cached
                }
            }
            other => other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            MemMode::Auto => "auto",
            MemMode::Cached => "cached",
            MemMode::Vram => "vram",
        }
    }
}

pub struct VkBuf {
    pub buf: VkBuffer,
    pub mem: VkDeviceMemory,
    pub ptr: *mut u8,
    pub bda: u64,
    pub size: usize,
    pub alloc_size: u64,
    pub mem_flags: VkFlags,
    pub mem_type_idx: u32,
}

impl VkBuf {
    pub fn is_host_coherent(&self) -> bool {
        (self.mem_flags & VK_MEMORY_PROPERTY_HOST_COHERENT_BIT) != 0
    }
    pub fn is_host_visible(&self) -> bool {
        !self.ptr.is_null()
    }
}

/// GPU buffer paired with an optional `HOST_CACHED` staging mirror when `dev` lives in
/// non-host-visible `DEVICE_LOCAL` VRAM.
pub struct ManagedBuf {
    pub dev: VkBuf,
    pub stg: Option<VkBuf>,
}

impl ManagedBuf {
    pub fn host_ptr(&self) -> *mut u8 {
        match self.stg {
            Some(ref s) => s.ptr,
            None => self.dev.ptr,
        }
    }

    pub fn bda(&self) -> u64 {
        self.dev.bda
    }

    pub fn size(&self) -> usize {
        self.dev.size
    }

    pub fn dev_ref(&self) -> &VkBuf {
        &self.dev
    }

    pub fn is_staged(&self) -> bool {
        self.stg.is_some()
    }

    pub fn host_buf(&self) -> &VkBuf {
        match self.stg {
            Some(ref s) => s,
            None => &self.dev,
        }
    }
}

#[derive(Clone, Copy)]
pub struct CopySpan<'a> {
    pub buf: &'a ManagedBuf,
    pub offset: u64,
    pub len: u64,
}

impl<'a> CopySpan<'a> {
    pub fn full(buf: &'a ManagedBuf) -> Self {
        Self {
            buf,
            offset: 0,
            len: buf.size() as u64,
        }
    }
    pub fn range(buf: &'a ManagedBuf, offset: u64, len: u64) -> Self {
        let max_len = (buf.size() as u64).saturating_sub(offset);
        Self {
            buf,
            offset,
            len: len.min(max_len),
        }
    }
}

#[allow(dead_code)]
pub struct VkEnv<'a> {
    vk: &'a VkInst,
    pub dev: VkDevice,
    pub queue: VkQueue,
    pub use_bda: bool,
    pub device_type: u32,
    pub non_coherent_atom_size: u64,
    destroy_device: FnDestroyDevice,
    queue_wait_idle: FnQueueWaitIdle,
    queue_submit: FnQueueSubmit,
    create_buffer: FnCreateBuffer,
    destroy_buffer: FnDestroyBuffer,
    get_buffer_memory_requirements: FnGetBufferMemoryRequirements,
    allocate_memory: FnAllocateMemory,
    free_memory: FnFreeMemory,
    bind_buffer_memory: FnBindBufferMemory,
    map_memory: FnMapMemory,
    unmap_memory: FnUnmapMemory,
    flush_mapped_memory_ranges: FnFlushMappedMemoryRanges,
    invalidate_mapped_memory_ranges: FnInvalidateMappedMemoryRanges,
    get_buffer_device_address: Option<FnGetBufferDeviceAddress>,
    create_shader_module: FnCreateShaderModule,
    destroy_shader_module: FnDestroyShaderModule,
    create_pipeline_cache: FnCreatePipelineCache,
    destroy_pipeline_cache: FnDestroyPipelineCache,
    get_pipeline_cache_data: FnGetPipelineCacheData,
    create_descriptor_set_layout: FnCreateDescriptorSetLayout,
    destroy_descriptor_set_layout: FnDestroyDescriptorSetLayout,
    create_pipeline_layout: FnCreatePipelineLayout,
    destroy_pipeline_layout: FnDestroyPipelineLayout,
    create_compute_pipelines: FnCreateComputePipelines,
    destroy_pipeline: FnDestroyPipeline,
    create_descriptor_pool: FnCreateDescriptorPool,
    destroy_descriptor_pool: FnDestroyDescriptorPool,
    allocate_descriptor_sets: FnAllocateDescriptorSets,
    update_descriptor_sets: FnUpdateDescriptorSets,
    create_command_pool: FnCreateCommandPool,
    destroy_command_pool: FnDestroyCommandPool,
    allocate_command_buffers: FnAllocateCommandBuffers,
    reset_command_buffer: FnResetCommandBuffer,
    begin_command_buffer: FnBeginCommandBuffer,
    end_command_buffer: FnEndCommandBuffer,
    cmd_bind_pipeline: FnCmdBindPipeline,
    cmd_bind_descriptor_sets: FnCmdBindDescriptorSets,
    cmd_push_constants: FnCmdPushConstants,
    cmd_dispatch: FnCmdDispatch,
    cmd_dispatch_indirect: FnCmdDispatchIndirect,
    cmd_pipeline_barrier: FnCmdPipelineBarrier,
    cmd_copy_buffer: FnCmdCopyBuffer,
    create_fence: FnCreateFence,
    destroy_fence: FnDestroyFence,
    wait_for_fences: FnWaitForFences,
    reset_fences: FnResetFences,
    mem_props: VkPhysicalDeviceMemoryProperties,
    cmd_pool: VkCommandPool,
    cmd_buf: VkCommandBuffer,
    fence: VkFence,
}

impl<'a> Drop for VkEnv<'a> {
    fn drop(&mut self) {
        unsafe {
            let _ = (self.queue_wait_idle)(self.queue);
            if self.fence != VK_NULL_HANDLE {
                (self.destroy_fence)(self.dev, self.fence, ptr::null());
            }
            if self.cmd_pool != VK_NULL_HANDLE {
                (self.destroy_command_pool)(self.dev, self.cmd_pool, ptr::null());
            }
            (self.destroy_device)(self.dev, ptr::null());
        }
    }
}

impl<'a> VkEnv<'a> {
    pub fn new(vk: &'a VkInst, caps: &PhysCaps, want_bda: bool) -> Self {
        let qf = caps.compute_qf.expect("device has no compute queue family");
        let prio = 1.0f32;
        let qci = VkDeviceQueueCreateInfo {
            s_type: VK_STRUCTURE_TYPE_DEVICE_QUEUE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            queue_family_index: qf,
            queue_count: 1,
            p_queue_priorities: &prio,
        };

        let mut ext_names: Vec<CString> = Vec::new();
        if caps.api_version < vk_make_version(1, 2, 0) {
            if want_bda && caps.has_khr_bda {
                ext_names.push(CString::new("VK_KHR_buffer_device_address").unwrap());
            }
            if caps.has_khr_8bit {
                ext_names.push(CString::new("VK_KHR_8bit_storage").unwrap());
            }
            if caps.has_khr_f16_i8 {
                ext_names.push(CString::new("VK_KHR_shader_float16_int8").unwrap());
            }
            if caps.has_khr_spirv_14 {
                ext_names.push(CString::new("VK_KHR_spirv_1_4").unwrap());
            }
            if caps.has_khr_var_ptrs {
                ext_names.push(CString::new("VK_KHR_variable_pointers").unwrap());
            }
        }
        let ext_ptrs: Vec<*const c_char> = ext_names.iter().map(|s| s.as_ptr()).collect();

        let mut enabled_base = VkPhysicalDeviceFeaturesRaw::default();
        if caps.shader_int64 {
            enabled_base.words[40] = VK_TRUE;
        }
        if caps.shader_int16 {
            enabled_base.words[41] = VK_TRUE;
        }

        let mut vp = VkPhysicalDeviceVariablePointersFeatures {
            s_type: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VARIABLE_POINTERS_FEATURES,
            p_next: ptr::null_mut(),
            variable_pointers_storage_buffer: if caps.var_ptrs_ssbo { VK_TRUE } else { 0 },
            variable_pointers: if caps.var_ptrs { VK_TRUE } else { 0 },
        };
        let mut vk12 = VkPhysicalDeviceVulkan12Features {
            s_type: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_VULKAN_1_2_FEATURES,
            p_next: (&mut vp as *mut VkPhysicalDeviceVariablePointersFeatures).cast(),
            words: [0; 48],
        };
        let mut f_bda = VkPhysicalDeviceBufferDeviceAddressFeatures {
            s_type: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_BUFFER_DEVICE_ADDRESS_FEATURES,
            p_next: (&mut vp as *mut VkPhysicalDeviceVariablePointersFeatures).cast(),
            buffer_device_address: if want_bda && caps.bda { VK_TRUE } else { 0 },
            buffer_device_address_capture_replay: 0,
            buffer_device_address_multi_device: 0,
        };
        let mut f_8b = VkPhysicalDevice8BitStorageFeatures {
            s_type: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_8BIT_STORAGE_FEATURES,
            p_next: ptr::null_mut(),
            storage_buffer_8bit_access: if caps.ssbo_8bit { VK_TRUE } else { 0 },
            uniform_and_storage_buffer_8bit_access: if caps.ubo_ssbo_8bit { VK_TRUE } else { 0 },
            storage_push_constant8: 0,
        };
        let mut f_i8 = VkPhysicalDeviceShaderFloat16Int8Features {
            s_type: VK_STRUCTURE_TYPE_PHYSICAL_DEVICE_SHADER_FLOAT16_INT8_FEATURES,
            p_next: ptr::null_mut(),
            shader_float16: 0,
            shader_int8: if caps.shader_int8 { VK_TRUE } else { 0 },
        };

        let p_next_dev: *const c_void = if caps.api_version >= vk_make_version(1, 2, 0) {
            if caps.ssbo_8bit {
                vk12.words[VK12_STORAGE_BUFFER_8BIT_ACCESS] = VK_TRUE;
            }
            if caps.ubo_ssbo_8bit {
                vk12.words[VK12_UNIFORM_STORAGE_BUFFER_8BIT_ACCESS] = VK_TRUE;
            }
            if caps.shader_int8 {
                vk12.words[VK12_SHADER_INT8] = VK_TRUE;
            }
            if want_bda && caps.bda {
                vk12.words[VK12_BUFFER_DEVICE_ADDRESS] = VK_TRUE;
            }
            (&vk12 as *const VkPhysicalDeviceVulkan12Features).cast()
        } else {
            let mut head: *mut c_void = (&mut vp as *mut VkPhysicalDeviceVariablePointersFeatures).cast();
            if want_bda && caps.has_khr_bda {
                f_bda.p_next = head;
                head = (&mut f_bda as *mut VkPhysicalDeviceBufferDeviceAddressFeatures).cast();
            }
            if caps.has_khr_8bit {
                f_8b.p_next = head;
                head = (&mut f_8b as *mut VkPhysicalDevice8BitStorageFeatures).cast();
            }
            if caps.has_khr_f16_i8 {
                f_i8.p_next = head;
                head = (&mut f_i8 as *mut VkPhysicalDeviceShaderFloat16Int8Features).cast();
            }
            head.cast_const()
        };

        let dci = VkDeviceCreateInfo {
            s_type: VK_STRUCTURE_TYPE_DEVICE_CREATE_INFO,
            p_next: p_next_dev,
            flags: 0,
            queue_create_info_count: 1,
            p_queue_create_infos: &qci,
            enabled_layer_count: 0,
            pp_enabled_layer_names: ptr::null(),
            enabled_extension_count: ext_ptrs.len() as u32,
            pp_enabled_extension_names: ext_ptrs.as_ptr(),
            p_enabled_features: &enabled_base,
        };
        let mut dev: VkDevice = ptr::null_mut();
        vk_check(unsafe { (vk.create_device)(caps.pd, &dci, ptr::null(), &mut dev) }, "vkCreateDevice");

        let gdpa = vk.get_device_proc_addr;
        let get_device_queue: FnGetDeviceQueue = unsafe { vk_dproc(gdpa, dev, "vkGetDeviceQueue") }.unwrap();
        let mut queue: VkQueue = ptr::null_mut();
        unsafe { get_device_queue(dev, qf, 0, &mut queue) };

        let create_command_pool: FnCreateCommandPool = unsafe { vk_dproc(gdpa, dev, "vkCreateCommandPool") }.unwrap();
        let allocate_command_buffers: FnAllocateCommandBuffers =
            unsafe { vk_dproc(gdpa, dev, "vkAllocateCommandBuffers") }.unwrap();
        let create_fence: FnCreateFence = unsafe { vk_dproc(gdpa, dev, "vkCreateFence") }.unwrap();

        let cp_ci = VkCommandPoolCreateInfo {
            s_type: VK_STRUCTURE_TYPE_COMMAND_POOL_CREATE_INFO,
            p_next: ptr::null(),
            flags: VK_COMMAND_POOL_CREATE_RESET_COMMAND_BUFFER_BIT,
            queue_family_index: qf,
        };
        let mut cmd_pool = VK_NULL_HANDLE;
        vk_check(unsafe { create_command_pool(dev, &cp_ci, ptr::null(), &mut cmd_pool) }, "vkCreateCommandPool");

        let cb_ai = VkCommandBufferAllocateInfo {
            s_type: VK_STRUCTURE_TYPE_COMMAND_BUFFER_ALLOCATE_INFO,
            p_next: ptr::null(),
            command_pool: cmd_pool,
            level: VK_COMMAND_BUFFER_LEVEL_PRIMARY,
            command_buffer_count: 1,
        };
        let mut cmd_buf: VkCommandBuffer = ptr::null_mut();
        vk_check(unsafe { allocate_command_buffers(dev, &cb_ai, &mut cmd_buf) }, "vkAllocateCommandBuffers");

        let f_ci = VkFenceCreateInfo {
            s_type: VK_STRUCTURE_TYPE_FENCE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
        };
        let mut fence = VK_NULL_HANDLE;
        vk_check(unsafe { create_fence(dev, &f_ci, ptr::null(), &mut fence) }, "vkCreateFence");

        let mut mem_props: VkPhysicalDeviceMemoryProperties = unsafe { std::mem::zeroed() };
        unsafe { (vk.get_physical_device_memory_properties)(caps.pd, &mut mem_props) };

        let get_bda: Option<FnGetBufferDeviceAddress> = if want_bda {
            unsafe {
                vk_dproc(gdpa, dev, "vkGetBufferDeviceAddress")
                    .or_else(|| vk_dproc(gdpa, dev, "vkGetBufferDeviceAddressKHR"))
            }
        } else {
            None
        };

        unsafe {
            Self {
                vk,
                dev,
                queue,
                use_bda: want_bda && get_bda.is_some(),
                device_type: caps.device_type,
                non_coherent_atom_size: caps.non_coherent_atom_size,
                destroy_device: vk_dproc(gdpa, dev, "vkDestroyDevice").unwrap(),
                queue_wait_idle: vk_dproc(gdpa, dev, "vkQueueWaitIdle").unwrap(),
                queue_submit: vk_dproc(gdpa, dev, "vkQueueSubmit").unwrap(),
                create_buffer: vk_dproc(gdpa, dev, "vkCreateBuffer").unwrap(),
                destroy_buffer: vk_dproc(gdpa, dev, "vkDestroyBuffer").unwrap(),
                get_buffer_memory_requirements: vk_dproc(gdpa, dev, "vkGetBufferMemoryRequirements").unwrap(),
                allocate_memory: vk_dproc(gdpa, dev, "vkAllocateMemory").unwrap(),
                free_memory: vk_dproc(gdpa, dev, "vkFreeMemory").unwrap(),
                bind_buffer_memory: vk_dproc(gdpa, dev, "vkBindBufferMemory").unwrap(),
                map_memory: vk_dproc(gdpa, dev, "vkMapMemory").unwrap(),
                unmap_memory: vk_dproc(gdpa, dev, "vkUnmapMemory").unwrap(),
                flush_mapped_memory_ranges: vk_dproc(gdpa, dev, "vkFlushMappedMemoryRanges").unwrap(),
                invalidate_mapped_memory_ranges: vk_dproc(gdpa, dev, "vkInvalidateMappedMemoryRanges").unwrap(),
                get_buffer_device_address: get_bda,
                create_shader_module: vk_dproc(gdpa, dev, "vkCreateShaderModule").unwrap(),
                destroy_shader_module: vk_dproc(gdpa, dev, "vkDestroyShaderModule").unwrap(),
                create_pipeline_cache: vk_dproc(gdpa, dev, "vkCreatePipelineCache").unwrap(),
                destroy_pipeline_cache: vk_dproc(gdpa, dev, "vkDestroyPipelineCache").unwrap(),
                get_pipeline_cache_data: vk_dproc(gdpa, dev, "vkGetPipelineCacheData").unwrap(),
                create_descriptor_set_layout: vk_dproc(gdpa, dev, "vkCreateDescriptorSetLayout").unwrap(),
                destroy_descriptor_set_layout: vk_dproc(gdpa, dev, "vkDestroyDescriptorSetLayout").unwrap(),
                create_pipeline_layout: vk_dproc(gdpa, dev, "vkCreatePipelineLayout").unwrap(),
                destroy_pipeline_layout: vk_dproc(gdpa, dev, "vkDestroyPipelineLayout").unwrap(),
                create_compute_pipelines: vk_dproc(gdpa, dev, "vkCreateComputePipelines").unwrap(),
                destroy_pipeline: vk_dproc(gdpa, dev, "vkDestroyPipeline").unwrap(),
                create_descriptor_pool: vk_dproc(gdpa, dev, "vkCreateDescriptorPool").unwrap(),
                destroy_descriptor_pool: vk_dproc(gdpa, dev, "vkDestroyDescriptorPool").unwrap(),
                allocate_descriptor_sets: vk_dproc(gdpa, dev, "vkAllocateDescriptorSets").unwrap(),
                update_descriptor_sets: vk_dproc(gdpa, dev, "vkUpdateDescriptorSets").unwrap(),
                create_command_pool,
                destroy_command_pool: vk_dproc(gdpa, dev, "vkDestroyCommandPool").unwrap(),
                allocate_command_buffers,
                reset_command_buffer: vk_dproc(gdpa, dev, "vkResetCommandBuffer").unwrap(),
                begin_command_buffer: vk_dproc(gdpa, dev, "vkBeginCommandBuffer").unwrap(),
                end_command_buffer: vk_dproc(gdpa, dev, "vkEndCommandBuffer").unwrap(),
                cmd_bind_pipeline: vk_dproc(gdpa, dev, "vkCmdBindPipeline").unwrap(),
                cmd_bind_descriptor_sets: vk_dproc(gdpa, dev, "vkCmdBindDescriptorSets").unwrap(),
                cmd_push_constants: vk_dproc(gdpa, dev, "vkCmdPushConstants").unwrap(),
                cmd_dispatch: vk_dproc(gdpa, dev, "vkCmdDispatch").unwrap(),
                cmd_dispatch_indirect: vk_dproc(gdpa, dev, "vkCmdDispatchIndirect").unwrap(),
                cmd_pipeline_barrier: vk_dproc(gdpa, dev, "vkCmdPipelineBarrier").unwrap(),
                cmd_copy_buffer: vk_dproc(gdpa, dev, "vkCmdCopyBuffer").unwrap(),
                create_fence,
                destroy_fence: vk_dproc(gdpa, dev, "vkDestroyFence").unwrap(),
                wait_for_fences: vk_dproc(gdpa, dev, "vkWaitForFences").unwrap(),
                reset_fences: vk_dproc(gdpa, dev, "vkResetFences").unwrap(),
                mem_props,
                cmd_pool,
                cmd_buf,
                fence,
            }
        }
    }

    fn pick_mem_type(&self, type_bits: u32, prefs: &[(VkFlags, VkFlags)]) -> Option<(u32, VkFlags)> {
        for &(req_flags, forbid_flags) in prefs {
            if let Some(i) = (0..self.mem_props.memory_type_count).find(|&i| {
                let f = self.mem_props.memory_types[i as usize].property_flags;
                (type_bits & (1u32 << i)) != 0 && (f & req_flags) == req_flags && (f & forbid_flags) == 0
            }) {
                return Some((i, self.mem_props.memory_types[i as usize].property_flags));
            }
        }
        None
    }

    pub fn log_mem_types(&self, mode: MemMode) {
        let resolved = mode.resolve(self.device_type);
        let types: Vec<String> = (0..self.mem_props.memory_type_count)
            .map(|i| {
                let mt = self.mem_props.memory_types[i as usize];
                let h = self.mem_props.memory_heaps[mt.heap_index as usize];
                format!(
                    "{}:flags=0x{:x}/heap{}({:.0}MiB)",
                    i,
                    mt.property_flags,
                    mt.heap_index,
                    h.size as f64 / 1048576.0
                )
            })
            .collect();
        println!(
            "VK_MEM mem_mode={} atom={} (DEVICE_LOCAL=0x1 HOST_VISIBLE=0x2 HOST_COHERENT=0x4 HOST_CACHED=0x8) types=[{}]",
            resolved.label(),
            self.non_coherent_atom_size,
            types.join(", ")
        );
    }

    fn alloc_buf_with_prefs(
        &self,
        size: usize,
        usage: VkFlags,
        need_bda: bool,
        prefs: &[(VkFlags, VkFlags)],
    ) -> VkBuf {
        let full_usage = usage
            | if need_bda && self.use_bda {
                VK_BUFFER_USAGE_SHADER_DEVICE_ADDRESS_BIT
            } else {
                0
            };
        let bci = VkBufferCreateInfo {
            s_type: VK_STRUCTURE_TYPE_BUFFER_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            size: size.max(64) as u64,
            usage: full_usage,
            sharing_mode: 0,
            queue_family_index_count: 0,
            p_queue_family_indices: ptr::null(),
        };
        let mut buf = VK_NULL_HANDLE;
        vk_check(unsafe { (self.create_buffer)(self.dev, &bci, ptr::null(), &mut buf) }, "vkCreateBuffer");

        let mut req = VkMemoryRequirements {
            size: 0,
            alignment: 0,
            memory_type_bits: 0,
        };
        unsafe { (self.get_buffer_memory_requirements)(self.dev, buf, &mut req) };

        let (mem_idx, mem_flags) = self
            .pick_mem_type(req.memory_type_bits, prefs)
            .expect("no matching Vulkan memory type");

        let mfi = VkMemoryAllocateFlagsInfo {
            s_type: VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_FLAGS_INFO,
            p_next: ptr::null(),
            flags: VK_MEMORY_ALLOCATE_DEVICE_ADDRESS_BIT,
            device_mask: 0,
        };
        let mai = VkMemoryAllocateInfo {
            s_type: VK_STRUCTURE_TYPE_MEMORY_ALLOCATE_INFO,
            p_next: if need_bda && self.use_bda {
                (&mfi as *const VkMemoryAllocateFlagsInfo).cast()
            } else {
                ptr::null()
            },
            allocation_size: req.size,
            memory_type_index: mem_idx,
        };
        let mut mem = VK_NULL_HANDLE;
        vk_check(unsafe { (self.allocate_memory)(self.dev, &mai, ptr::null(), &mut mem) }, "vkAllocateMemory");
        vk_check(unsafe { (self.bind_buffer_memory)(self.dev, buf, mem, 0) }, "vkBindBufferMemory");

        let ptr = if (mem_flags & VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT) != 0 {
            let mut mapped: *mut c_void = ptr::null_mut();
            vk_check(unsafe { (self.map_memory)(self.dev, mem, 0, VK_WHOLE_SIZE, 0, &mut mapped) }, "vkMapMemory");
            unsafe { ptr::write_bytes(mapped.cast::<u8>(), 0, size.max(64)) };
            if (mem_flags & VK_MEMORY_PROPERTY_HOST_COHERENT_BIT) == 0 {
                let r = VkMappedMemoryRange {
                    s_type: VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
                    p_next: ptr::null(),
                    memory: mem,
                    offset: 0,
                    size: VK_WHOLE_SIZE,
                };
                vk_check(unsafe { (self.flush_mapped_memory_ranges)(self.dev, 1, &r) }, "vkFlushMappedMemoryRanges(init)");
            }
            mapped.cast::<u8>()
        } else {
            ptr::null_mut()
        };

        let bda = if need_bda {
            if let Some(get_bda) = self.get_buffer_device_address {
                let info = VkBufferDeviceAddressInfo {
                    s_type: VK_STRUCTURE_TYPE_BUFFER_DEVICE_ADDRESS_INFO,
                    p_next: ptr::null(),
                    buffer: buf,
                };
                unsafe { get_bda(self.dev, &info) }
            } else {
                0
            }
        } else {
            0
        };

        VkBuf {
            buf,
            mem,
            ptr,
            bda,
            size,
            alloc_size: req.size,
            mem_flags,
            mem_type_idx: mem_idx,
        }
    }

    pub fn alloc_host_buf(&self, size: usize) -> VkBuf {
        self.alloc_host_buf_usage(size, 0)
    }

    pub fn alloc_host_buf_usage(&self, size: usize, extra_usage: VkFlags) -> VkBuf {
        let prefs = [(
            VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
            0,
        )];
        self.alloc_buf_with_prefs(
            size,
            VK_BUFFER_USAGE_STORAGE_BUFFER_BIT | extra_usage,
            true,
            &prefs,
        )
    }

    pub fn alloc_managed(
        &self,
        size: usize,
        extra_usage: VkFlags,
        gpu_only: bool,
        mode: MemMode,
    ) -> ManagedBuf {
        let resolved = mode.resolve(self.device_type);
        let base_usage = VK_BUFFER_USAGE_STORAGE_BUFFER_BIT
            | VK_BUFFER_USAGE_TRANSFER_SRC_BIT
            | VK_BUFFER_USAGE_TRANSFER_DST_BIT
            | extra_usage;

        let cached_prefs = [
            (
                VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT
                    | VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT
                    | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT
                    | VK_MEMORY_PROPERTY_HOST_CACHED_BIT,
                0,
            ),
            (
                VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT
                    | VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT
                    | VK_MEMORY_PROPERTY_HOST_CACHED_BIT,
                0,
            ),
            (
                VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT
                    | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT
                    | VK_MEMORY_PROPERTY_HOST_CACHED_BIT,
                0,
            ),
            (
                VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_CACHED_BIT,
                0,
            ),
            (
                VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT
                    | VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT
                    | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
                0,
            ),
            (
                VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
                0,
            ),
        ];

        let staging_prefs = [
            (
                VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT
                    | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT
                    | VK_MEMORY_PROPERTY_HOST_CACHED_BIT,
                0,
            ),
            (
                VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_CACHED_BIT,
                0,
            ),
            (
                VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
                0,
            ),
        ];

        let vram_prefs = [
            (
                VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT,
                VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT,
            ),
            (VK_MEMORY_PROPERTY_DEVICE_LOCAL_BIT, 0),
        ];

        match resolved {
            MemMode::Vram => {
                let dev = self.alloc_buf_with_prefs(size, base_usage, true, &vram_prefs);
                if gpu_only {
                    ManagedBuf { dev, stg: None }
                } else {
                    let stg = self.alloc_buf_with_prefs(
                        size,
                        VK_BUFFER_USAGE_TRANSFER_SRC_BIT | VK_BUFFER_USAGE_TRANSFER_DST_BIT,
                        false,
                        &staging_prefs,
                    );
                    let mb = ManagedBuf { dev, stg: Some(stg) };
                    self.upload_spans_sync(&[CopySpan::full(&mb)]);
                    mb
                }
            }
            MemMode::Cached | MemMode::Auto => {
                let dev = if gpu_only {
                    self.alloc_buf_with_prefs(size, base_usage, true, &vram_prefs)
                } else {
                    self.alloc_buf_with_prefs(size, base_usage, true, &cached_prefs)
                };
                ManagedBuf { dev, stg: None }
            }
        }
    }

    pub fn free_buf(&self, b: VkBuf) {
        unsafe {
            if !b.ptr.is_null() {
                (self.unmap_memory)(self.dev, b.mem);
            }
            (self.destroy_buffer)(self.dev, b.buf, ptr::null());
            (self.free_memory)(self.dev, b.mem, ptr::null());
        }
    }

    pub fn free_managed(&self, m: ManagedBuf) {
        if let Some(s) = m.stg {
            self.free_buf(s);
        }
        self.free_buf(m.dev);
    }

    fn build_noncoh_ranges(&self, spans: &[CopySpan]) -> Vec<VkMappedMemoryRange> {
        let atom = self.non_coherent_atom_size.max(1);
        let mut ranges = Vec::new();
        for s in spans {
            if s.len == 0 {
                continue;
            }
            let hb = s.buf.host_buf();
            if hb.is_host_coherent() || !hb.is_host_visible() {
                continue;
            }
            let off = (s.offset / atom) * atom;
            let raw_end = s.offset.saturating_add(s.len);
            let aligned_end = ((raw_end + atom - 1) / atom) * atom;
            let sz = if aligned_end >= hb.alloc_size {
                VK_WHOLE_SIZE
            } else {
                aligned_end - off
            };
            ranges.push(VkMappedMemoryRange {
                s_type: VK_STRUCTURE_TYPE_MAPPED_MEMORY_RANGE,
                p_next: ptr::null(),
                memory: hb.mem,
                offset: off,
                size: sz,
            });
        }
        ranges
    }

    pub fn flush_spans(&self, spans: &[CopySpan]) {
        let ranges = self.build_noncoh_ranges(spans);
        if !ranges.is_empty() {
            vk_check(
                unsafe { (self.flush_mapped_memory_ranges)(self.dev, ranges.len() as u32, ranges.as_ptr()) },
                "vkFlushMappedMemoryRanges",
            );
        }
    }

    pub fn invalidate_spans(&self, spans: &[CopySpan]) {
        let ranges = self.build_noncoh_ranges(spans);
        if !ranges.is_empty() {
            vk_check(
                unsafe { (self.invalidate_mapped_memory_ranges)(self.dev, ranges.len() as u32, ranges.as_ptr()) },
                "vkInvalidateMappedMemoryRanges",
            );
        }
    }

    pub fn upload_spans_sync(&self, spans: &[CopySpan]) {
        self.flush_spans(spans);
        let has_staged = spans.iter().any(|s| s.len > 0 && s.buf.is_staged());
        if !has_staged {
            return;
        }
        vk_check(unsafe { (self.reset_fences)(self.dev, 1, &self.fence) }, "reset_fences(upload)");
        vk_check(unsafe { (self.reset_command_buffer)(self.cmd_buf, 0) }, "reset_cmd(upload)");
        let cbbi = VkCommandBufferBeginInfo {
            s_type: VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
            p_next: ptr::null(),
            flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
            p_inheritance_info: ptr::null(),
        };
        vk_check(unsafe { (self.begin_command_buffer)(self.cmd_buf, &cbbi) }, "begin_cmd(upload)");
        unsafe {
            for s in spans {
                if s.len == 0 {
                    continue;
                }
                if let Some(ref stg) = s.buf.stg {
                    let region = VkBufferCopy {
                        src_offset: s.offset,
                        dst_offset: s.offset,
                        size: s.len,
                    };
                    (self.cmd_copy_buffer)(self.cmd_buf, stg.buf, s.buf.dev.buf, 1, &region);
                }
            }
        }
        vk_check(unsafe { (self.end_command_buffer)(self.cmd_buf) }, "end_cmd(upload)");
        let si = VkSubmitInfo {
            s_type: VK_STRUCTURE_TYPE_SUBMIT_INFO,
            p_next: ptr::null(),
            wait_semaphore_count: 0,
            p_wait_semaphores: ptr::null(),
            p_wait_dst_stage_mask: ptr::null(),
            command_buffer_count: 1,
            p_command_buffers: &self.cmd_buf,
            signal_semaphore_count: 0,
            p_signal_semaphores: ptr::null(),
        };
        vk_check(unsafe { (self.queue_submit)(self.queue, 1, &si, self.fence) }, "queue_submit(upload)");
        vk_check(
            unsafe { (self.wait_for_fences)(self.dev, 1, &self.fence, VK_TRUE, 30_000_000_000) },
            "wait_for_fences(upload)",
        );
    }

    #[allow(dead_code)]
    pub fn download_spans_sync(&self, spans: &[CopySpan]) {
        let has_staged = spans.iter().any(|s| s.len > 0 && s.buf.is_staged());
        if has_staged {
            vk_check(unsafe { (self.reset_fences)(self.dev, 1, &self.fence) }, "reset_fences(download)");
            vk_check(unsafe { (self.reset_command_buffer)(self.cmd_buf, 0) }, "reset_cmd(download)");
            let cbbi = VkCommandBufferBeginInfo {
                s_type: VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
                p_next: ptr::null(),
                flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
                p_inheritance_info: ptr::null(),
            };
            vk_check(unsafe { (self.begin_command_buffer)(self.cmd_buf, &cbbi) }, "begin_cmd(download)");
            unsafe {
                for s in spans {
                    if s.len == 0 {
                        continue;
                    }
                    if let Some(ref stg) = s.buf.stg {
                        let region = VkBufferCopy {
                            src_offset: s.offset,
                            dst_offset: s.offset,
                            size: s.len,
                        };
                        (self.cmd_copy_buffer)(self.cmd_buf, s.buf.dev.buf, stg.buf, 1, &region);
                    }
                }
            }
            vk_check(unsafe { (self.end_command_buffer)(self.cmd_buf) }, "end_cmd(download)");
            let si = VkSubmitInfo {
                s_type: VK_STRUCTURE_TYPE_SUBMIT_INFO,
                p_next: ptr::null(),
                wait_semaphore_count: 0,
                p_wait_semaphores: ptr::null(),
                p_wait_dst_stage_mask: ptr::null(),
                command_buffer_count: 1,
                p_command_buffers: &self.cmd_buf,
                signal_semaphore_count: 0,
                p_signal_semaphores: ptr::null(),
            };
            vk_check(unsafe { (self.queue_submit)(self.queue, 1, &si, self.fence) }, "queue_submit(download)");
            vk_check(
                unsafe { (self.wait_for_fences)(self.dev, 1, &self.fence, VK_TRUE, 30_000_000_000) },
                "wait_for_fences(download)",
            );
        }
        self.invalidate_spans(spans);
    }

    pub fn upload_bytes_to_gpu_only(&self, dst: &ManagedBuf, data: &[u8]) {
        if data.is_empty() {
            return;
        }
        if dst.dev.is_host_visible() {
            unsafe { ptr::copy_nonoverlapping(data.as_ptr(), dst.dev.ptr, data.len()) };
            self.flush_spans(&[CopySpan::range(dst, 0, data.len() as u64)]);
            return;
        }
        let stg = self.alloc_buf_with_prefs(
            data.len(),
            VK_BUFFER_USAGE_TRANSFER_SRC_BIT,
            false,
            &[(
                VK_MEMORY_PROPERTY_HOST_VISIBLE_BIT | VK_MEMORY_PROPERTY_HOST_COHERENT_BIT,
                0,
            )],
        );
        unsafe { ptr::copy_nonoverlapping(data.as_ptr(), stg.ptr, data.len()) };
        vk_check(unsafe { (self.reset_fences)(self.dev, 1, &self.fence) }, "reset_fences(ro)");
        vk_check(unsafe { (self.reset_command_buffer)(self.cmd_buf, 0) }, "reset_cmd(ro)");
        let cbbi = VkCommandBufferBeginInfo {
            s_type: VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
            p_next: ptr::null(),
            flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
            p_inheritance_info: ptr::null(),
        };
        vk_check(unsafe { (self.begin_command_buffer)(self.cmd_buf, &cbbi) }, "begin_cmd(ro)");
        unsafe {
            let region = VkBufferCopy {
                src_offset: 0,
                dst_offset: 0,
                size: data.len() as u64,
            };
            (self.cmd_copy_buffer)(self.cmd_buf, stg.buf, dst.dev.buf, 1, &region);
        }
        vk_check(unsafe { (self.end_command_buffer)(self.cmd_buf) }, "end_cmd(ro)");
        let si = VkSubmitInfo {
            s_type: VK_STRUCTURE_TYPE_SUBMIT_INFO,
            p_next: ptr::null(),
            wait_semaphore_count: 0,
            p_wait_semaphores: ptr::null(),
            p_wait_dst_stage_mask: ptr::null(),
            command_buffer_count: 1,
            p_command_buffers: &self.cmd_buf,
            signal_semaphore_count: 0,
            p_signal_semaphores: ptr::null(),
        };
        vk_check(unsafe { (self.queue_submit)(self.queue, 1, &si, self.fence) }, "queue_submit(ro)");
        vk_check(
            unsafe { (self.wait_for_fences)(self.dev, 1, &self.fence, VK_TRUE, 30_000_000_000) },
            "wait_for_fences(ro)",
        );
        self.free_buf(stg);
    }
}

pub struct CompiledModule {
    shader: VkShaderModule,
    dsl: VkDescriptorSetLayout,
    pub pl: VkPipelineLayout,
    dpool: VkDescriptorPool,
    pub dset: VkDescriptorSet,
    pub const_buf: Option<VkBuf>,
    pub refl: SpvReflection,
    pub pipelines: HashMap<(String, u32), VkPipeline>,
    pub pipe_cache: VkPipelineCache,
}

#[derive(Clone, Debug)]
pub struct CompileTiming {
    pub spv_bytes: usize,
    pub cold_ms: f64,
    pub warm_ms: f64,
    pub cache_bytes: usize,
}

impl CompiledModule {
    pub fn load_measured(
        env: &VkEnv,
        mod_name: &str,
        spv_path: &Path,
        default_wg: u32,
        cache_dir: Option<&Path>,
    ) -> (Self, CompileTiming) {
        Self::try_load_measured(env, mod_name, spv_path, default_wg, cache_dir)
            .unwrap_or_else(|e| panic!("{mod_name}: {e}"))
    }

    pub fn try_load_measured(
        env: &VkEnv,
        mod_name: &str,
        spv_path: &Path,
        default_wg: u32,
        cache_dir: Option<&Path>,
    ) -> Result<(Self, CompileTiming), String> {
        let spv_bytes = fs::read(spv_path).map_err(|e| format!("read {}: {e}", spv_path.display()))?;
        if spv_bytes.len() % 4 != 0 {
            return Err("SPIR-V length not multiple of 4".to_string());
        }
        let words: Vec<u32> = spv_bytes
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        let refl = parse_clspv_reflection(&words);

        let smci = VkShaderModuleCreateInfo {
            s_type: VK_STRUCTURE_TYPE_SHADER_MODULE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            code_size: spv_bytes.len(),
            p_code: words.as_ptr(),
        };
        let mut shader = VK_NULL_HANDLE;
        let rc = unsafe { (env.create_shader_module)(env.dev, &smci, ptr::null(), &mut shader) };
        if rc != VK_SUCCESS {
            return Err(format!("vkCreateShaderModule rc={rc}"));
        }

        let mut bindings_seen: Vec<(u32, u32)> = Vec::new();
        if let Some(ref cd) = refl.const_data {
            bindings_seen.push((cd.binding, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER));
        }
        for params in refl.kernels.values() {
            for p in params {
                match p.kind {
                    ArgKind::StorageBuf if !bindings_seen.iter().any(|x| x.0 == p.binding) => {
                        bindings_seen.push((p.binding, VK_DESCRIPTOR_TYPE_STORAGE_BUFFER));
                    }
                    ArgKind::UniformBuf if !bindings_seen.iter().any(|x| x.0 == p.binding) => {
                        bindings_seen.push((p.binding, VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER));
                    }
                    _ => {}
                }
            }
        }
        bindings_seen.sort_by_key(|x| x.0);

        let dsl_bindings: Vec<VkDescriptorSetLayoutBinding> = bindings_seen
            .iter()
            .map(|&(binding, dtype)| VkDescriptorSetLayoutBinding {
                binding,
                descriptor_type: dtype,
                descriptor_count: 1,
                stage_flags: VK_SHADER_STAGE_COMPUTE_BIT,
                p_immutable_samplers: ptr::null(),
            })
            .collect();

        let dsl_ci = VkDescriptorSetLayoutCreateInfo {
            s_type: VK_STRUCTURE_TYPE_DESCRIPTOR_SET_LAYOUT_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            binding_count: dsl_bindings.len() as u32,
            p_bindings: if dsl_bindings.is_empty() { ptr::null() } else { dsl_bindings.as_ptr() },
        };
        let mut dsl = VK_NULL_HANDLE;
        vk_check(unsafe { (env.create_descriptor_set_layout)(env.dev, &dsl_ci, ptr::null(), &mut dsl) }, "vkCreateDescriptorSetLayout");

        let pc_range = VkPushConstantRange {
            stage_flags: VK_SHADER_STAGE_COMPUTE_BIT,
            offset: 0,
            size: refl.push_total_size,
        };
        let pl_ci = VkPipelineLayoutCreateInfo {
            s_type: VK_STRUCTURE_TYPE_PIPELINE_LAYOUT_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            set_layout_count: 1,
            p_set_layouts: &dsl,
            push_constant_range_count: if refl.push_total_size > 0 { 1 } else { 0 },
            p_push_constant_ranges: if refl.push_total_size > 0 { &pc_range } else { ptr::null() },
        };
        let mut pl = VK_NULL_HANDLE;
        vk_check(unsafe { (env.create_pipeline_layout)(env.dev, &pl_ci, ptr::null(), &mut pl) }, "vkCreatePipelineLayout");

        let pool_sz = VkDescriptorPoolSize {
            typ: VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
            descriptor_count: bindings_seen.len().max(1) as u32,
        };
        let dp_ci = VkDescriptorPoolCreateInfo {
            s_type: VK_STRUCTURE_TYPE_DESCRIPTOR_POOL_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            max_sets: 1,
            pool_size_count: 1,
            p_pool_sizes: &pool_sz,
        };
        let mut dpool = VK_NULL_HANDLE;
        vk_check(unsafe { (env.create_descriptor_pool)(env.dev, &dp_ci, ptr::null(), &mut dpool) }, "vkCreateDescriptorPool");

        let ds_ai = VkDescriptorSetAllocateInfo {
            s_type: VK_STRUCTURE_TYPE_DESCRIPTOR_SET_ALLOCATE_INFO,
            p_next: ptr::null(),
            descriptor_pool: dpool,
            descriptor_set_count: 1,
            p_set_layouts: &dsl,
        };
        let mut dset = VK_NULL_HANDLE;
        vk_check(unsafe { (env.allocate_descriptor_sets)(env.dev, &ds_ai, &mut dset) }, "vkAllocateDescriptorSets");

        let const_buf = if let Some(ref cd) = refl.const_data {
            let b = env.alloc_host_buf(cd.bytes.len());
            unsafe { ptr::copy_nonoverlapping(cd.bytes.as_ptr(), b.ptr, cd.bytes.len()) };
            let binfo = VkDescriptorBufferInfo {
                buffer: b.buf,
                offset: 0,
                range: VK_WHOLE_SIZE,
            };
            let wds = VkWriteDescriptorSet {
                s_type: VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
                p_next: ptr::null(),
                dst_set: dset,
                dst_binding: cd.binding,
                dst_array_element: 0,
                descriptor_count: 1,
                descriptor_type: VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
                p_image_info: ptr::null(),
                p_buffer_info: &binfo,
                p_texel_buffer_view: ptr::null(),
            };
            unsafe { (env.update_descriptor_sets)(env.dev, 1, &wds, 0, ptr::null()) };
            Some(b)
        } else {
            None
        };

        let mut cache0 = VK_NULL_HANDLE;
        let pcci0 = VkPipelineCacheCreateInfo {
            s_type: VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            initial_data_size: 0,
            p_initial_data: ptr::null(),
        };
        vk_check(unsafe { (env.create_pipeline_cache)(env.dev, &pcci0, ptr::null(), &mut cache0) }, "vkCreatePipelineCache(0)");

        let t0 = Instant::now();
        let cold_pipes = match try_build_all_pipelines(env, shader, pl, &refl, default_wg, cache0) {
            Ok(p) => p,
            Err(e) => {
                unsafe {
                    (env.destroy_pipeline_cache)(env.dev, cache0, ptr::null());
                    if let Some(cb) = const_buf {
                        env.free_buf(cb);
                    }
                    (env.destroy_descriptor_pool)(env.dev, dpool, ptr::null());
                    (env.destroy_pipeline_layout)(env.dev, pl, ptr::null());
                    (env.destroy_descriptor_set_layout)(env.dev, dsl, ptr::null());
                    (env.destroy_shader_module)(env.dev, shader, ptr::null());
                }
                return Err(e);
            }
        };
        let cold_ms = t0.elapsed().as_secs_f64() * 1e3;

        let mut cache_sz = 0usize;
        vk_check(
            unsafe { (env.get_pipeline_cache_data)(env.dev, cache0, &mut cache_sz, ptr::null_mut()) },
            "vkGetPipelineCacheData(size)",
        );
        let mut cache_blob = vec![0u8; cache_sz];
        if cache_sz > 0 {
            vk_check(
                unsafe { (env.get_pipeline_cache_data)(env.dev, cache0, &mut cache_sz, cache_blob.as_mut_ptr().cast()) },
                "vkGetPipelineCacheData(data)",
            );
            cache_blob.truncate(cache_sz);
        }

        if let Some(dir) = cache_dir {
            let _ = fs::create_dir_all(dir);
            let _ = fs::write(dir.join(format!("{mod_name}_wg{default_wg}.vkcache")), &cache_blob);
        }

        unsafe {
            for p in cold_pipes.values() {
                (env.destroy_pipeline)(env.dev, *p, ptr::null());
            }
            (env.destroy_pipeline_cache)(env.dev, cache0, ptr::null());
        }

        let mut cache1 = VK_NULL_HANDLE;
        let pcci1 = VkPipelineCacheCreateInfo {
            s_type: VK_STRUCTURE_TYPE_PIPELINE_CACHE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            initial_data_size: cache_blob.len(),
            p_initial_data: if cache_blob.is_empty() { ptr::null() } else { cache_blob.as_ptr().cast() },
        };
        vk_check(unsafe { (env.create_pipeline_cache)(env.dev, &pcci1, ptr::null(), &mut cache1) }, "vkCreatePipelineCache(warm)");

        let t1 = Instant::now();
        let warm_pipes = try_build_all_pipelines(env, shader, pl, &refl, default_wg, cache1)?;
        let warm_ms = t1.elapsed().as_secs_f64() * 1e3;

        let mut pipelines = HashMap::new();
        for (kname, pipe) in warm_pipes {
            pipelines.insert((kname, default_wg), pipe);
        }

        let module = Self {
            shader,
            dsl,
            pl,
            dpool,
            dset,
            const_buf,
            refl,
            pipelines,
            pipe_cache: cache1,
        };
        let timing = CompileTiming {
            spv_bytes: spv_bytes.len(),
            cold_ms,
            warm_ms,
            cache_bytes: cache_blob.len(),
        };
        Ok((module, timing))
    }

    pub fn ensure_wg(&mut self, env: &VkEnv, kname: &str, wg_x: u32) -> VkPipeline {
        if let Some(&p) = self.pipelines.get(&(kname.to_string(), wg_x)) {
            return p;
        }
        let pipe = try_build_single_pipeline(env, self.shader, self.pl, &self.refl, kname, wg_x, self.pipe_cache)
            .unwrap_or_else(|e| panic!("{e}"));
        self.pipelines.insert((kname.to_string(), wg_x), pipe);
        pipe
    }

    pub fn destroy(self, env: &VkEnv) {
        unsafe {
            for &p in self.pipelines.values() {
                (env.destroy_pipeline)(env.dev, p, ptr::null());
            }
            if self.pipe_cache != VK_NULL_HANDLE {
                (env.destroy_pipeline_cache)(env.dev, self.pipe_cache, ptr::null());
            }
            if let Some(cb) = self.const_buf {
                env.free_buf(cb);
            }
            (env.destroy_descriptor_pool)(env.dev, self.dpool, ptr::null());
            (env.destroy_pipeline_layout)(env.dev, self.pl, ptr::null());
            (env.destroy_descriptor_set_layout)(env.dev, self.dsl, ptr::null());
            (env.destroy_shader_module)(env.dev, self.shader, ptr::null());
        }
    }
}

fn try_build_all_pipelines(
    env: &VkEnv,
    shader: VkShaderModule,
    pl: VkPipelineLayout,
    refl: &SpvReflection,
    wg_x: u32,
    cache: VkPipelineCache,
) -> Result<HashMap<String, VkPipeline>, String> {
    let mut map = HashMap::new();
    for kname in refl.kernels.keys() {
        let p = try_build_single_pipeline(env, shader, pl, refl, kname, wg_x, cache)?;
        map.insert(kname.clone(), p);
    }
    Ok(map)
}

fn try_build_single_pipeline(
    env: &VkEnv,
    shader: VkShaderModule,
    pl: VkPipelineLayout,
    refl: &SpvReflection,
    kname: &str,
    wg_x: u32,
    cache: VkPipelineCache,
) -> Result<VkPipeline, String> {
    let mut spec_entries: Vec<VkSpecializationMapEntry> = Vec::new();
    let spec_vals = [wg_x.max(1), 1u32, 1u32];
    for (i, id_opt) in refl.local_size_spec_ids.iter().enumerate() {
        if let Some(cid) = *id_opt {
            spec_entries.push(VkSpecializationMapEntry {
                constant_id: cid,
                offset: (i * 4) as u32,
                size: 4,
            });
        }
    }
    let spec_info = VkSpecializationInfo {
        map_entry_count: spec_entries.len() as u32,
        p_map_entries: spec_entries.as_ptr(),
        data_size: 12,
        p_data: spec_vals.as_ptr().cast(),
    };
    let cname = CString::new(kname).unwrap();
    let cpci = VkComputePipelineCreateInfo {
        s_type: VK_STRUCTURE_TYPE_COMPUTE_PIPELINE_CREATE_INFO,
        p_next: ptr::null(),
        flags: 0,
        stage: VkPipelineShaderStageCreateInfo {
            s_type: VK_STRUCTURE_TYPE_PIPELINE_SHADER_STAGE_CREATE_INFO,
            p_next: ptr::null(),
            flags: 0,
            stage: VK_SHADER_STAGE_COMPUTE_BIT,
            module: shader,
            p_name: cname.as_ptr(),
            p_specialization_info: if spec_entries.is_empty() { ptr::null() } else { &spec_info },
        },
        layout: pl,
        base_pipeline_handle: VK_NULL_HANDLE,
        base_pipeline_index: -1,
    };
    let mut pipe = VK_NULL_HANDLE;
    let rc = unsafe { (env.create_compute_pipelines)(env.dev, cache, 1, &cpci, ptr::null(), &mut pipe) };
    if rc != VK_SUCCESS {
        return Err(format!("vkCreateComputePipelines({kname}, wg={wg_x}) failed: rc={rc}"));
    }
    Ok(pipe)
}

pub enum DispatchArg<'a> {
    Buf(&'a VkBuf),
    U32(u32),
}

#[allow(dead_code)]
pub fn dispatch_kernel_rc(
    env: &VkEnv,
    module: &mut CompiledModule,
    kname: &str,
    gx: u32,
    wg_x: u32,
    args: &[DispatchArg],
    timeout_ns: u64,
) -> Result<(), VkResult> {
    let pipe = module.ensure_wg(env, kname, wg_x);
    let params = module.refl.kernels.get(kname).unwrap().clone();
    assert_eq!(params.len(), args.len(), "arg count mismatch for {kname}");

    let mut pc_buf = vec![0u8; module.refl.push_total_size as usize];
    let mut writes: Vec<(u32, VkDescriptorBufferInfo, u32)> = Vec::new();
    for (p, a) in params.iter().zip(args.iter()) {
        match (p.kind, a) {
            (ArgKind::PhysPtr, DispatchArg::Buf(b)) => {
                assert_eq!(p.size, 8);
                pc_buf[p.offset as usize..p.offset as usize + 8].copy_from_slice(&b.bda.to_le_bytes());
            }
            (ArgKind::Pod, DispatchArg::U32(v)) => {
                assert_eq!(p.size, 4);
                pc_buf[p.offset as usize..p.offset as usize + 4].copy_from_slice(&v.to_le_bytes());
            }
            (ArgKind::StorageBuf, DispatchArg::Buf(b)) => {
                writes.push((
                    p.binding,
                    VkDescriptorBufferInfo {
                        buffer: b.buf,
                        offset: 0,
                        range: VK_WHOLE_SIZE,
                    },
                    VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
                ));
            }
            (ArgKind::UniformBuf, DispatchArg::Buf(b)) => {
                writes.push((
                    p.binding,
                    VkDescriptorBufferInfo {
                        buffer: b.buf,
                        offset: 0,
                        range: VK_WHOLE_SIZE,
                    },
                    VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER,
                ));
            }
            _ => panic!("kernel {kname} arg kind mismatch"),
        }
    }

    if !writes.is_empty() {
        let wds: Vec<VkWriteDescriptorSet> = writes
            .iter()
            .map(|(binding, info, dtype)| VkWriteDescriptorSet {
                s_type: VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
                p_next: ptr::null(),
                dst_set: module.dset,
                dst_binding: *binding,
                dst_array_element: 0,
                descriptor_count: 1,
                descriptor_type: *dtype,
                p_image_info: ptr::null(),
                p_buffer_info: info,
                p_texel_buffer_view: ptr::null(),
            })
            .collect();
        unsafe { (env.update_descriptor_sets)(env.dev, wds.len() as u32, wds.as_ptr(), 0, ptr::null()) };
    }

    let rc = unsafe { (env.reset_fences)(env.dev, 1, &env.fence) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    let rc = unsafe { (env.reset_command_buffer)(env.cmd_buf, 0) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    let cbbi = VkCommandBufferBeginInfo {
        s_type: VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
        p_next: ptr::null(),
        flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
        p_inheritance_info: ptr::null(),
    };
    let rc = unsafe { (env.begin_command_buffer)(env.cmd_buf, &cbbi) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    unsafe {
        (env.cmd_bind_pipeline)(env.cmd_buf, VK_PIPELINE_BIND_POINT_COMPUTE, pipe);
        if module.const_buf.is_some() || !writes.is_empty() {
            (env.cmd_bind_descriptor_sets)(
                env.cmd_buf,
                VK_PIPELINE_BIND_POINT_COMPUTE,
                module.pl,
                0,
                1,
                &module.dset,
                0,
                ptr::null(),
            );
        }
        if !pc_buf.is_empty() {
            (env.cmd_push_constants)(
                env.cmd_buf,
                module.pl,
                VK_SHADER_STAGE_COMPUTE_BIT,
                0,
                pc_buf.len() as u32,
                pc_buf.as_ptr().cast(),
            );
        }
        (env.cmd_dispatch)(env.cmd_buf, gx, 1, 1);
    }
    let rc = unsafe { (env.end_command_buffer)(env.cmd_buf) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    let si = VkSubmitInfo {
        s_type: VK_STRUCTURE_TYPE_SUBMIT_INFO,
        p_next: ptr::null(),
        wait_semaphore_count: 0,
        p_wait_semaphores: ptr::null(),
        p_wait_dst_stage_mask: ptr::null(),
        command_buffer_count: 1,
        p_command_buffers: &env.cmd_buf,
        signal_semaphore_count: 0,
        p_signal_semaphores: ptr::null(),
    };
    let rc = unsafe { (env.queue_submit)(env.queue, 1, &si, env.fence) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    let rc = unsafe { (env.wait_for_fences)(env.dev, 1, &env.fence, VK_TRUE, timeout_ns) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    Ok(())
}

pub fn dispatch_kernel_transfers_rc(
    env: &VkEnv,
    module: &mut CompiledModule,
    kname: &str,
    gx: u32,
    wg_x: u32,
    args: &[DispatchArg],
    uploads: &[CopySpan],
    downloads: &[CopySpan],
    timeout_ns: u64,
) -> Result<(), VkResult> {
    env.flush_spans(uploads);
    let pipe = module.ensure_wg(env, kname, wg_x);
    let params = module.refl.kernels.get(kname).unwrap().clone();
    assert_eq!(params.len(), args.len(), "arg count mismatch for {kname}");

    let mut pc_buf = vec![0u8; module.refl.push_total_size as usize];
    let mut writes: Vec<(u32, VkDescriptorBufferInfo, u32)> = Vec::new();
    for (p, a) in params.iter().zip(args.iter()) {
        match (p.kind, a) {
            (ArgKind::PhysPtr, DispatchArg::Buf(b)) => {
                assert_eq!(p.size, 8);
                pc_buf[p.offset as usize..p.offset as usize + 8].copy_from_slice(&b.bda.to_le_bytes());
            }
            (ArgKind::Pod, DispatchArg::U32(v)) => {
                assert_eq!(p.size, 4);
                pc_buf[p.offset as usize..p.offset as usize + 4].copy_from_slice(&v.to_le_bytes());
            }
            (ArgKind::StorageBuf, DispatchArg::Buf(b)) => {
                writes.push((
                    p.binding,
                    VkDescriptorBufferInfo {
                        buffer: b.buf,
                        offset: 0,
                        range: VK_WHOLE_SIZE,
                    },
                    VK_DESCRIPTOR_TYPE_STORAGE_BUFFER,
                ));
            }
            (ArgKind::UniformBuf, DispatchArg::Buf(b)) => {
                writes.push((
                    p.binding,
                    VkDescriptorBufferInfo {
                        buffer: b.buf,
                        offset: 0,
                        range: VK_WHOLE_SIZE,
                    },
                    VK_DESCRIPTOR_TYPE_UNIFORM_BUFFER,
                ));
            }
            _ => panic!("kernel {kname} arg kind mismatch"),
        }
    }

    if !writes.is_empty() {
        let wds: Vec<VkWriteDescriptorSet> = writes
            .iter()
            .map(|(binding, info, dtype)| VkWriteDescriptorSet {
                s_type: VK_STRUCTURE_TYPE_WRITE_DESCRIPTOR_SET,
                p_next: ptr::null(),
                dst_set: module.dset,
                dst_binding: *binding,
                dst_array_element: 0,
                descriptor_count: 1,
                descriptor_type: *dtype,
                p_image_info: ptr::null(),
                p_buffer_info: info,
                p_texel_buffer_view: ptr::null(),
            })
            .collect();
        unsafe { (env.update_descriptor_sets)(env.dev, wds.len() as u32, wds.as_ptr(), 0, ptr::null()) };
    }

    let rc = unsafe { (env.reset_fences)(env.dev, 1, &env.fence) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    let rc = unsafe { (env.reset_command_buffer)(env.cmd_buf, 0) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    let cbbi = VkCommandBufferBeginInfo {
        s_type: VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
        p_next: ptr::null(),
        flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
        p_inheritance_info: ptr::null(),
    };
    let rc = unsafe { (env.begin_command_buffer)(env.cmd_buf, &cbbi) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    unsafe {
        let mut did_up = false;
        for s in uploads {
            if s.len == 0 {
                continue;
            }
            if let Some(ref stg) = s.buf.stg {
                let region = VkBufferCopy {
                    src_offset: s.offset,
                    dst_offset: s.offset,
                    size: s.len,
                };
                (env.cmd_copy_buffer)(env.cmd_buf, stg.buf, s.buf.dev.buf, 1, &region);
                did_up = true;
            }
        }
        if did_up {
            let b_up = VkMemoryBarrier {
                s_type: VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                p_next: ptr::null(),
                src_access_mask: VK_ACCESS_TRANSFER_WRITE_BIT,
                dst_access_mask: VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT,
            };
            (env.cmd_pipeline_barrier)(
                env.cmd_buf,
                VK_PIPELINE_STAGE_TRANSFER_BIT,
                VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                0,
                1,
                &b_up,
                0,
                ptr::null(),
                0,
                ptr::null(),
            );
        }

        (env.cmd_bind_pipeline)(env.cmd_buf, VK_PIPELINE_BIND_POINT_COMPUTE, pipe);
        if module.const_buf.is_some() || !writes.is_empty() {
            (env.cmd_bind_descriptor_sets)(
                env.cmd_buf,
                VK_PIPELINE_BIND_POINT_COMPUTE,
                module.pl,
                0,
                1,
                &module.dset,
                0,
                ptr::null(),
            );
        }
        if !pc_buf.is_empty() {
            (env.cmd_push_constants)(
                env.cmd_buf,
                module.pl,
                VK_SHADER_STAGE_COMPUTE_BIT,
                0,
                pc_buf.len() as u32,
                pc_buf.as_ptr().cast(),
            );
        }
        (env.cmd_dispatch)(env.cmd_buf, gx, 1, 1);

        let has_dn = downloads.iter().any(|s| s.len > 0 && s.buf.is_staged());
        if has_dn {
            let b_dn = VkMemoryBarrier {
                s_type: VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                p_next: ptr::null(),
                src_access_mask: VK_ACCESS_SHADER_WRITE_BIT,
                dst_access_mask: VK_ACCESS_TRANSFER_READ_BIT,
            };
            (env.cmd_pipeline_barrier)(
                env.cmd_buf,
                VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                VK_PIPELINE_STAGE_TRANSFER_BIT,
                0,
                1,
                &b_dn,
                0,
                ptr::null(),
                0,
                ptr::null(),
            );
            for s in downloads {
                if s.len == 0 {
                    continue;
                }
                if let Some(ref stg) = s.buf.stg {
                    let region = VkBufferCopy {
                        src_offset: s.offset,
                        dst_offset: s.offset,
                        size: s.len,
                    };
                    (env.cmd_copy_buffer)(env.cmd_buf, s.buf.dev.buf, stg.buf, 1, &region);
                }
            }
        }
    }
    let rc = unsafe { (env.end_command_buffer)(env.cmd_buf) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    let si = VkSubmitInfo {
        s_type: VK_STRUCTURE_TYPE_SUBMIT_INFO,
        p_next: ptr::null(),
        wait_semaphore_count: 0,
        p_wait_semaphores: ptr::null(),
        p_wait_dst_stage_mask: ptr::null(),
        command_buffer_count: 1,
        p_command_buffers: &env.cmd_buf,
        signal_semaphore_count: 0,
        p_signal_semaphores: ptr::null(),
    };
    let rc = unsafe { (env.queue_submit)(env.queue, 1, &si, env.fence) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    let rc = unsafe { (env.wait_for_fences)(env.dev, 1, &env.fence, VK_TRUE, timeout_ns) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    env.invalidate_spans(downloads);
    Ok(())
}

#[allow(dead_code)]
pub fn dispatch_kernel(
    env: &VkEnv,
    module: &mut CompiledModule,
    kname: &str,
    gx: u32,
    wg_x: u32,
    args: &[DispatchArg],
) {
    dispatch_kernel_rc(env, module, kname, gx, wg_x, args, 60_000_000_000)
        .unwrap_or_else(|rc| panic!("Vulkan dispatch({kname}, gx={gx}, wg={wg_x}) failed: rc={rc}"));
}

pub fn encode_pc_args(module: &CompiledModule, kname: &str, args: &[DispatchArg]) -> Vec<u8> {
    let params = module.refl.kernels.get(kname).unwrap_or_else(|| panic!("missing {kname}"));
    assert_eq!(params.len(), args.len(), "arg count mismatch for {kname}");
    let mut pc_buf = vec![0u8; module.refl.push_total_size as usize];
    for (p, a) in params.iter().zip(args.iter()) {
        match (p.kind, a) {
            (ArgKind::PhysPtr, DispatchArg::Buf(b)) => {
                assert_eq!(p.size, 8);
                pc_buf[p.offset as usize..p.offset as usize + 8].copy_from_slice(&b.bda.to_le_bytes());
            }
            (ArgKind::Pod, DispatchArg::U32(v)) => {
                assert_eq!(p.size, 4);
                pc_buf[p.offset as usize..p.offset as usize + 4].copy_from_slice(&v.to_le_bytes());
            }
            _ => panic!("kernel {kname} expected PushConstant arg"),
        }
    }
    pc_buf
}

pub struct PreparedModCall {
    pub mod_id: u32,
    pub pipe: VkPipeline,
    pub pl: VkPipelineLayout,
    pub dset: VkDescriptorSet,
    pub has_const: bool,
    pub pc_buf: Vec<u8>,
}

pub enum RouterCalls {
    Serial(PreparedModCall),
    Parallel {
        prep: PreparedModCall,
        claim: PreparedModCall,
        emit: PreparedModCall,
        finalize: PreparedModCall,
        indirect_slot: u32,
    },
}

pub fn prepare_mod_call(
    env: &VkEnv,
    module: &mut CompiledModule,
    kname: &str,
    wg_x: u32,
    mod_id: u32,
    args: &[DispatchArg],
) -> PreparedModCall {
    let pipe = module.ensure_wg(env, kname, wg_x);
    let pc_buf = encode_pc_args(module, kname, args);
    PreparedModCall {
        mod_id,
        pipe,
        pl: module.pl,
        dset: module.dset,
        has_const: module.const_buf.is_some(),
        pc_buf,
    }
}

pub fn submit_indirect_chain(
    env: &VkEnv,
    router: &RouterCalls,
    workers: &[PreparedModCall],
    d_indirect: &VkBuf,
    max_hops: u32,
    start_with_workers: bool,
    flush_tail_router: bool,
    uploads: &[CopySpan],
    downloads: &[CopySpan],
    timeout_ns: u64,
) -> Result<(), VkResult> {
    env.flush_spans(uploads);

    let rc = unsafe { (env.reset_fences)(env.dev, 1, &env.fence) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    let rc = unsafe { (env.reset_command_buffer)(env.cmd_buf, 0) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    let cbbi = VkCommandBufferBeginInfo {
        s_type: VK_STRUCTURE_TYPE_COMMAND_BUFFER_BEGIN_INFO,
        p_next: ptr::null(),
        flags: VK_COMMAND_BUFFER_USAGE_ONE_TIME_SUBMIT_BIT,
        p_inheritance_info: ptr::null(),
    };
    let rc = unsafe { (env.begin_command_buffer)(env.cmd_buf, &cbbi) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }

    let b_ind = VkMemoryBarrier {
        s_type: VK_STRUCTURE_TYPE_MEMORY_BARRIER,
        p_next: ptr::null(),
        src_access_mask: VK_ACCESS_SHADER_WRITE_BIT,
        dst_access_mask: VK_ACCESS_SHADER_READ_BIT
            | VK_ACCESS_SHADER_WRITE_BIT
            | VK_ACCESS_INDIRECT_COMMAND_READ_BIT,
    };
    let b_cs = VkMemoryBarrier {
        s_type: VK_STRUCTURE_TYPE_MEMORY_BARRIER,
        p_next: ptr::null(),
        src_access_mask: VK_ACCESS_SHADER_WRITE_BIT,
        dst_access_mask: VK_ACCESS_SHADER_READ_BIT | VK_ACCESS_SHADER_WRITE_BIT,
    };

    unsafe {
        let mut did_up = false;
        for s in uploads {
            if s.len == 0 {
                continue;
            }
            if let Some(ref stg) = s.buf.stg {
                let region = VkBufferCopy {
                    src_offset: s.offset,
                    dst_offset: s.offset,
                    size: s.len,
                };
                (env.cmd_copy_buffer)(env.cmd_buf, stg.buf, s.buf.dev.buf, 1, &region);
                did_up = true;
            }
        }
        if did_up {
            let b_up = VkMemoryBarrier {
                s_type: VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                p_next: ptr::null(),
                src_access_mask: VK_ACCESS_TRANSFER_WRITE_BIT,
                dst_access_mask: VK_ACCESS_SHADER_READ_BIT
                    | VK_ACCESS_SHADER_WRITE_BIT
                    | VK_ACCESS_INDIRECT_COMMAND_READ_BIT,
            };
            (env.cmd_pipeline_barrier)(
                env.cmd_buf,
                VK_PIPELINE_STAGE_TRANSFER_BIT,
                VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT | VK_PIPELINE_STAGE_DRAW_INDIRECT_BIT,
                0,
                1,
                &b_up,
                0,
                ptr::null(),
                0,
                ptr::null(),
            );
        }

        let bind_and_pc = |c: &PreparedModCall| {
            (env.cmd_bind_pipeline)(env.cmd_buf, VK_PIPELINE_BIND_POINT_COMPUTE, c.pipe);
            if c.has_const {
                (env.cmd_bind_descriptor_sets)(
                    env.cmd_buf,
                    VK_PIPELINE_BIND_POINT_COMPUTE,
                    c.pl,
                    0,
                    1,
                    &c.dset,
                    0,
                    ptr::null(),
                );
            }
            if !c.pc_buf.is_empty() {
                (env.cmd_push_constants)(
                    env.cmd_buf,
                    c.pl,
                    VK_SHADER_STAGE_COMPUTE_BIT,
                    0,
                    c.pc_buf.len() as u32,
                    c.pc_buf.as_ptr().cast(),
                );
            }
        };

        let emit_router_step = |need_indirect_barrier: bool| {
            match router {
                RouterCalls::Serial(r) => {
                    bind_and_pc(r);
                    (env.cmd_dispatch)(env.cmd_buf, 1, 1, 1);
                }
                RouterCalls::Parallel {
                    prep,
                    claim,
                    emit,
                    finalize,
                    indirect_slot,
                } => {
                    let r_off = (*indirect_slot as u64) * 16;
                    bind_and_pc(prep);
                    (env.cmd_dispatch)(env.cmd_buf, 1, 1, 1);
                    (env.cmd_pipeline_barrier)(
                        env.cmd_buf,
                        VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                        VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT | VK_PIPELINE_STAGE_DRAW_INDIRECT_BIT,
                        0,
                        1,
                        &b_ind,
                        0,
                        ptr::null(),
                        0,
                        ptr::null(),
                    );
                    bind_and_pc(claim);
                    (env.cmd_dispatch_indirect)(env.cmd_buf, d_indirect.buf, r_off);
                    (env.cmd_pipeline_barrier)(
                        env.cmd_buf,
                        VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                        VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                        0,
                        1,
                        &b_cs,
                        0,
                        ptr::null(),
                        0,
                        ptr::null(),
                    );
                    bind_and_pc(emit);
                    (env.cmd_dispatch_indirect)(env.cmd_buf, d_indirect.buf, r_off);
                    (env.cmd_pipeline_barrier)(
                        env.cmd_buf,
                        VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                        VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                        0,
                        1,
                        &b_cs,
                        0,
                        ptr::null(),
                        0,
                        ptr::null(),
                    );
                    bind_and_pc(finalize);
                    (env.cmd_dispatch)(env.cmd_buf, 1, 1, 1);
                }
            }
            if need_indirect_barrier {
                (env.cmd_pipeline_barrier)(
                    env.cmd_buf,
                    VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                    VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT | VK_PIPELINE_STAGE_DRAW_INDIRECT_BIT,
                    0,
                    1,
                    &b_ind,
                    0,
                    ptr::null(),
                    0,
                    ptr::null(),
                );
            }
        };

        if start_with_workers {
            for w in workers {
                bind_and_pc(w);
                (env.cmd_dispatch_indirect)(env.cmd_buf, d_indirect.buf, (w.mod_id as u64) * 16);
            }
            (env.cmd_pipeline_barrier)(
                env.cmd_buf,
                VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                0,
                1,
                &b_cs,
                0,
                ptr::null(),
                0,
                ptr::null(),
            );
        }

        for _ in 0..max_hops {
            emit_router_step(true);
            for w in workers {
                bind_and_pc(w);
                (env.cmd_dispatch_indirect)(env.cmd_buf, d_indirect.buf, (w.mod_id as u64) * 16);
            }
            (env.cmd_pipeline_barrier)(
                env.cmd_buf,
                VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                0,
                1,
                &b_cs,
                0,
                ptr::null(),
                0,
                ptr::null(),
            );
        }
        if flush_tail_router {
            emit_router_step(false);
        }

        let has_dn = downloads.iter().any(|s| s.len > 0 && s.buf.is_staged());
        if has_dn {
            let b_dn = VkMemoryBarrier {
                s_type: VK_STRUCTURE_TYPE_MEMORY_BARRIER,
                p_next: ptr::null(),
                src_access_mask: VK_ACCESS_SHADER_WRITE_BIT,
                dst_access_mask: VK_ACCESS_TRANSFER_READ_BIT,
            };
            (env.cmd_pipeline_barrier)(
                env.cmd_buf,
                VK_PIPELINE_STAGE_COMPUTE_SHADER_BIT,
                VK_PIPELINE_STAGE_TRANSFER_BIT,
                0,
                1,
                &b_dn,
                0,
                ptr::null(),
                0,
                ptr::null(),
            );
            for s in downloads {
                if s.len == 0 {
                    continue;
                }
                if let Some(ref stg) = s.buf.stg {
                    let region = VkBufferCopy {
                        src_offset: s.offset,
                        dst_offset: s.offset,
                        size: s.len,
                    };
                    (env.cmd_copy_buffer)(env.cmd_buf, s.buf.dev.buf, stg.buf, 1, &region);
                }
            }
        }
    }

    let rc = unsafe { (env.end_command_buffer)(env.cmd_buf) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    let si = VkSubmitInfo {
        s_type: VK_STRUCTURE_TYPE_SUBMIT_INFO,
        p_next: ptr::null(),
        wait_semaphore_count: 0,
        p_wait_semaphores: ptr::null(),
        p_wait_dst_stage_mask: ptr::null(),
        command_buffer_count: 1,
        p_command_buffers: &env.cmd_buf,
        signal_semaphore_count: 0,
        p_signal_semaphores: ptr::null(),
    };
    let rc = unsafe { (env.queue_submit)(env.queue, 1, &si, env.fence) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    let rc = unsafe { (env.wait_for_fences)(env.dev, 1, &env.fence, VK_TRUE, timeout_ns) };
    if rc != VK_SUCCESS {
        return Err(rc);
    }
    env.invalidate_spans(downloads);
    Ok(())
}
