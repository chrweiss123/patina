// SPDX-License-Identifier: GPL-3.0-or-later
//! Load and temperature of an NVIDIA graphics card through NVML (`libnvidia-ml.so.1`, part of
//! the NVIDIA driver). The library is loaded only when a GPU value of the meter is shown and
//! the card is an NVIDIA one, from the system's library path, once per process; it stays
//! loaded. Without the library (no NVIDIA driver) the values stay unknown and that is logged
//! once. Only the first NVIDIA card is read.

use std::ffi::c_void;
use std::sync::OnceLock;

/// What NVML tells about the card.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    /// Busy share in percent.
    pub util: Option<u32>,
    /// Degrees Celsius.
    pub temp: Option<u32>,
    /// Memory used and in all, in bytes.
    pub memory: Option<(u64, u64)>,
}

type Device = *mut c_void;
/// `NVML_SUCCESS`
const SUCCESS: i32 = 0;
/// `NVML_TEMPERATURE_GPU`
const TEMPERATURE_GPU: i32 = 0;

#[repr(C)]
struct Utilization {
    gpu: u32,
    #[allow(dead_code, reason = "part of the C layout NVML fills in")]
    memory: u32,
}

#[repr(C)]
struct Memory {
    total: u64,
    #[allow(dead_code, reason = "part of the C layout NVML fills in")]
    free: u64,
    used: u64,
}

struct Nvml {
    /// Kept so the functions below stay valid (never unloaded).
    _lib: libloading::Library,
    handle_by_index: unsafe extern "C" fn(u32, *mut Device) -> i32,
    utilization: unsafe extern "C" fn(Device, *mut Utilization) -> i32,
    temperature: unsafe extern "C" fn(Device, i32, *mut u32) -> i32,
    memory: unsafe extern "C" fn(Device, *mut Memory) -> i32,
}

static NVML: OnceLock<Option<Nvml>> = OnceLock::new();

fn load() -> Option<Nvml> {
    // SAFETY: loading runs the library's initialisers; `libnvidia-ml.so.1` is the NVIDIA
    // driver's own library from the system path (the same driver whose Vulkan part the GPU
    // renderer loads into the process anyway).
    let lib = unsafe { libloading::Library::new("libnvidia-ml.so.1") }.ok()?;
    // SAFETY: the symbols are looked up with the signatures of NVML's public C API (nvml.h,
    // stable since driver 319); the pointers are only used while `lib` is alive, and it lives
    // in a static for the rest of the process.
    unsafe {
        let init: libloading::Symbol<unsafe extern "C" fn() -> i32> =
            lib.get(b"nvmlInit_v2\0").ok()?;
        if init() != SUCCESS {
            return None;
        }
        let handle_by_index = *lib.get(b"nvmlDeviceGetHandleByIndex_v2\0").ok()?;
        let utilization = *lib.get(b"nvmlDeviceGetUtilizationRates\0").ok()?;
        let temperature = *lib.get(b"nvmlDeviceGetTemperature\0").ok()?;
        let memory = *lib.get(b"nvmlDeviceGetMemoryInfo\0").ok()?;
        Some(Nvml {
            _lib: lib,
            handle_by_index,
            utilization,
            temperature,
            memory,
        })
    }
}

/// The first NVIDIA card's values; `None` if NVML is not available.
pub fn read() -> Option<Reading> {
    let nvml = NVML
        .get_or_init(|| {
            let loaded = load();
            if loaded.is_none() {
                log::warn!(
                    "meter: NVML (libnvidia-ml.so.1) is not available; GPU values stay unknown"
                );
            }
            loaded
        })
        .as_ref()?;
    let mut device: Device = std::ptr::null_mut();
    // SAFETY: NVML was initialised; every out pointer points to a local of the right type
    // that lives for the call, and `device` is only used after NVML filled it in.
    unsafe {
        if (nvml.handle_by_index)(0, &mut device) != SUCCESS || device.is_null() {
            return None;
        }
        let mut util = Utilization { gpu: 0, memory: 0 };
        let mut temp = 0u32;
        let mut memory = Memory {
            total: 0,
            free: 0,
            used: 0,
        };
        Some(Reading {
            util: ((nvml.utilization)(device, &mut util) == SUCCESS).then_some(util.gpu.min(100)),
            temp: ((nvml.temperature)(device, TEMPERATURE_GPU, &mut temp) == SUCCESS)
                .then_some(temp),
            memory: ((nvml.memory)(device, &mut memory) == SUCCESS)
                .then_some((memory.used, memory.total)),
        })
    }
}
