//! Small, zero-dependency host runtime for passive PIC XIP modules (`amd64`, `arm64`, `arm32` Linux).

pub mod loader;
pub mod pool;
pub mod runtime;

pub use loader::{HandlerFn, ImageInfo, LoadedPic, MappedXip, parse_image_info};
pub use pool::{PacketPool, SLOT_STRIDE};
pub use runtime::{Config, MainMessage, PicRuntime};
pub use xip_abi;
