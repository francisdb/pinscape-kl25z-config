//! Controllers on USB.

use std::ffi::CString;
use std::time::Duration;

use hidapi::{HidApi, HidDevice};

use crate::device::{Error, Result, Transport};
use crate::protocol::Command;
use crate::say;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub path: CString,
    pub name: String,
    pub vendor: u16,
    pub product: u16,
}

fn io(e: hidapi::HidError) -> Error {
    Error::Io(e.to_string().into())
}

/// The control interface of every controller plugged in. The USB IDs are
/// configurable and shared with real LedWiz units, so the name decides,
/// as in the Windows tool. The controller's keyboard interface has the
/// same name; the usage tells them apart.
pub fn find() -> Result<Vec<Found>> {
    let api = HidApi::new().map_err(io)?;
    let mut found: Vec<Found> = api
        .device_list()
        .filter(|d| {
            d.product_string()
                .is_some_and(|n| n.to_lowercase().contains("pinscape controller"))
        })
        // Generic desktop: 4 is a joystick, 0 the interface with the
        // joystick turned off.
        .filter(|d| d.usage_page() == 1 && matches!(d.usage(), 0 | 4))
        .map(|d| Found {
            path: d.path().to_owned(),
            name: d.product_string().unwrap_or_default().to_owned(),
            vendor: d.vendor_id(),
            product: d.product_id(),
        })
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found.dedup_by(|a, b| a.path == b.path);
    Ok(found)
}

impl Found {
    pub fn label(&self) -> String {
        // An LedWiz ID holds the unit number.
        let unit = match (self.vendor, self.product) {
            (0xFAFA, p @ 0xF0..=0xFF) => format!(", LedWiz unit {}", p - 0xF0 + 1),
            _ => String::new(),
        };
        format!(
            "{} ({:04X}:{:04X}{unit})",
            self.name, self.vendor, self.product
        )
    }
}

pub struct Usb(HidDevice);

pub fn open(found: &Found) -> Result<Usb> {
    let api = HidApi::new().map_err(io)?;
    api.open_path(&found.path).map(Usb).map_err(|e| {
        let path = found.path.to_string_lossy();
        Error::Io(if cfg!(target_os = "linux") {
            say!(
                "can't open {path}: {why}. If that is about permission, install the udev rule from the README",
                path = path,
                why = e,
            )
        } else {
            say!("can't open {path}: {why}", path = path, why = e)
        })
    })
}

impl Transport for Usb {
    fn write(&mut self, command: &Command) -> Result<()> {
        // The leading zero stands for "no report ID".
        let mut out = vec![0];
        out.extend(command);
        self.0.write(&out).map(|_| ()).map_err(io)
    }

    fn read(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>> {
        let mut buffer = [0; 64];
        let ms = i32::try_from(timeout.as_millis()).unwrap_or(i32::MAX);
        let n = self.0.read_timeout(&mut buffer, ms).map_err(io)?;
        Ok(buffer
            .get(..n)
            .filter(|r| !r.is_empty())
            .map(<[u8]>::to_vec))
    }
}
