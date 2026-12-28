//! Moving a board from Betaflight or iNav to ArduPilot: read it, find its ArduPilot board, translate its settings,
//! and flash it through the STM32 ROM bootloader (DFU).
pub mod boards;
pub mod dfu;
mod draft;
pub mod dump;
mod hex;
pub mod hw;
pub mod plan;
mod translate;
pub use translate::against_vehicle;
#[cfg(not(target_os = "android"))]
pub mod usb;
