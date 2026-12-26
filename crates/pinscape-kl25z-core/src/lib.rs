//! What the config tool knows without a window: the USB protocol of the
//! Pinscape Controller firmware for the KL25Z, and the operations on it.
//!
//! The protocol is documented in the firmware's `USBProtocol.h`; the way
//! it is used follows the Windows config tool by M J Roberts.

pub mod check;
pub mod device;
pub mod download;
pub mod fields;
pub mod firmware;
pub mod hid;
pub mod ir;
pub mod monitor;
pub mod names;
pub mod op;
pub mod outputs;
pub mod pins;
pub mod protocol;
pub mod settings;
pub mod sim;
pub mod store;
pub mod text;
#[rustfmt::skip]
mod tables;
