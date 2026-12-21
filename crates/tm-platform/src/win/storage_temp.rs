//! Driverless physical disk temperature reader via `IOCTL_STORAGE_QUERY_PROPERTY`
//! (`StorageDeviceTemperatureProperty`).
//!
//! Works for NVMe and modern SATA/AHCI/SCSI drives without kernel drivers or
//! third-party DLLs. Opens `\\.\PhysicalDrive<n>` with `dwDesiredAccess = 0`
//! first (metadata-only query, which works without administrator privileges on
//! many Windows 10/11 `stornvme.sys` drives), falling back to `GENERIC_READ`
//! if needed. When unelevated and denied (`ERROR_ACCESS_DENIED`), the reader
//! backs off gracefully and returns `None` instead of retrying every tick.

use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::size_of;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED, GENERIC_READ,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::core::PCWSTR;

const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
const STORAGE_DEVICE_TEMPERATURE_PROPERTY: u32 = 51;
const PROPERTY_STANDARD_QUERY: u32 = 0;

/// How long to reuse a temperature reading (or non-fatal miss) per disk.
const REFRESH_INTERVAL: Duration = Duration::from_secs(5);
/// Longer backoff after `ERROR_ACCESS_DENIED` so unelevated sessions incur
/// essentially zero overhead.
const DENIED_BACKOFF: Duration = Duration::from_secs(60);

#[repr(C)]
struct StoragePropertyQuery {
    property_id: u32,
    query_type: u32,
    additional_parameters: [u8; 1],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct StorageTemperatureInfo {
    index: u16,
    temperature: i16,
    over_threshold: i16,
    under_threshold: i16,
    over_threshold_changeable: u8,
    under_threshold_changeable: u8,
    event_generated: u8,
    reserved0: u8,
    reserved1: u32,
}

#[repr(C)]
struct StorageTemperatureDataDescriptorHeader {
    version: u32,
    size: u32,
    critical_temperature: i16,
    warning_temperature: i16,
    info_count: u16,
    reserved0: [u8; 2],
    reserved1: [u32; 2],
}

enum CacheEntry {
    Temp {
        value: Option<f32>,
        next_probe: Instant,
    },
    Unsupported,
}

static CACHE: Mutex<Option<HashMap<u32, CacheEntry>>> = Mutex::new(None);

/// Query the current temperature (in °C) for `\\.\PhysicalDrive<disk_number>`.
///
/// Throttled per disk so sampler ticks stay cheap. Returns `None` when the
/// drive does not support `StorageDeviceTemperatureProperty` or when the
/// current process lacks permission to open the physical drive handle.
pub fn read_disk_temperature_c(disk_number: u32) -> Option<f32> {
    let now = Instant::now();
    {
        let guard = tm_core::sync::lock(&CACHE);
        if let Some(map) = guard.as_ref()
            && let Some(entry) = map.get(&disk_number)
        {
            match entry {
                CacheEntry::Unsupported => return None,
                CacheEntry::Temp { value, next_probe } if now < *next_probe => return *value,
                CacheEntry::Temp { .. } => {}
            }
        }
    }

    let entry = probe_disk_temperature(disk_number, now);
    let result = match &entry {
        CacheEntry::Temp { value, .. } => *value,
        CacheEntry::Unsupported => None,
    };

    let mut guard = tm_core::sync::lock(&CACHE);
    guard
        .get_or_insert_with(HashMap::new)
        .insert(disk_number, entry);
    result
}

fn open_drive(
    path_ptr: *const u16,
    desired_access: u32,
) -> Result<windows::Win32::Foundation::HANDLE, u32> {
    unsafe {
        CreateFileW(
            PCWSTR::from_raw(path_ptr),
            desired_access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            None,
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            None,
        )
    }
    .map_err(|err| err.code().0 as u32 & 0xFFFF)
}

fn probe_disk_temperature(disk_number: u32, now: Instant) -> CacheEntry {
    let path: Vec<u16> = format!(r"\\.\PhysicalDrive{disk_number}")
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();

    let handle = match open_drive(path.as_ptr(), 0) {
        Ok(h) => h,
        Err(code) if code == ERROR_ACCESS_DENIED.0 => {
            match open_drive(path.as_ptr(), GENERIC_READ.0) {
                Ok(h) => h,
                Err(code2) => {
                    let backoff = if code2 == ERROR_ACCESS_DENIED.0 {
                        DENIED_BACKOFF
                    } else {
                        REFRESH_INTERVAL
                    };
                    return CacheEntry::Temp {
                        value: None,
                        next_probe: now + backoff,
                    };
                }
            }
        }
        Err(_) => {
            return CacheEntry::Temp {
                value: None,
                next_probe: now + REFRESH_INTERVAL,
            };
        }
    };

    let query = StoragePropertyQuery {
        property_id: STORAGE_DEVICE_TEMPERATURE_PROPERTY,
        query_type: PROPERTY_STANDARD_QUERY,
        additional_parameters: [0],
    };
    let mut buffer = [0u8; 512];
    let mut bytes_returned: u32 = 0;

    let io_res = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_STORAGE_QUERY_PROPERTY,
            Some((&raw const query).cast::<c_void>()),
            size_of::<StoragePropertyQuery>() as u32,
            Some(buffer.as_mut_ptr().cast::<c_void>()),
            buffer.len() as u32,
            Some(&mut bytes_returned),
            None,
        )
    };
    let _ = unsafe { CloseHandle(handle) };

    match io_res {
        Ok(()) => CacheEntry::Temp {
            value: parse_temperature_descriptor(&buffer[..bytes_returned as usize]),
            next_probe: now + REFRESH_INTERVAL,
        },
        Err(err) => {
            let code = err.code().0 as u32 & 0xFFFF;
            if code == ERROR_INVALID_FUNCTION.0 || code == ERROR_NOT_SUPPORTED.0 {
                CacheEntry::Unsupported
            } else {
                CacheEntry::Temp {
                    value: None,
                    next_probe: now + REFRESH_INTERVAL,
                }
            }
        }
    }
}

/// Extract the first sane temperature reading (°C) from a raw
/// `STORAGE_TEMPERATURE_DATA_DESCRIPTOR` buffer.
fn parse_temperature_descriptor(bytes: &[u8]) -> Option<f32> {
    let header_size = size_of::<StorageTemperatureDataDescriptorHeader>();
    let info_size = size_of::<StorageTemperatureInfo>();
    if bytes.len() < header_size + info_size {
        return None;
    }
    let info_count = u16::from_ne_bytes([bytes[12], bytes[13]]) as usize;
    let max_entries = (bytes.len() - header_size) / info_size;
    let count = info_count.min(max_entries);

    for i in 0..count {
        let offset = header_size + i * info_size;
        let temp_i16 = i16::from_ne_bytes([bytes[offset + 2], bytes[offset + 3]]);
        if (-20..=120).contains(&temp_i16) && temp_i16 != 0 {
            return Some(temp_i16 as f32);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_descriptor(temps: &[i16]) -> Vec<u8> {
        let header_size = size_of::<StorageTemperatureDataDescriptorHeader>();
        let info_size = size_of::<StorageTemperatureInfo>();
        let mut buf = vec![0u8; header_size + temps.len() * info_size];
        // info_count sits at offset 12..14 in STORAGE_TEMPERATURE_DATA_DESCRIPTOR.
        buf[12..14].copy_from_slice(&(temps.len() as u16).to_ne_bytes());
        for (i, &temp) in temps.iter().enumerate() {
            let offset = header_size + i * info_size;
            buf[offset + 2..offset + 4].copy_from_slice(&temp.to_ne_bytes());
        }
        buf
    }

    #[test]
    fn parses_valid_temperature_descriptor() {
        let buf = build_descriptor(&[42, 45]);
        assert_eq!(parse_temperature_descriptor(&buf), Some(42.0));
    }

    #[test]
    fn skips_zero_and_sentinel_temperatures() {
        let buf = build_descriptor(&[0, 300, -100, 38]);
        assert_eq!(parse_temperature_descriptor(&buf), Some(38.0));
    }

    #[test]
    fn rejects_truncated_descriptor() {
        assert_eq!(parse_temperature_descriptor(&[0u8; 16]), None);
    }
}
