//! The cards as Windows knows them. Every input and every output is one of its own there, an endpoint.

use crate::card::Joined;
use std::sync::Once;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, STGM_READ};
use windows::core::{GUID, HSTRING, PCWSTR, Result, implement};

/// By which way it is connected: USB, HDAUDIO, BTHENUM and so on.
const WAY: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 24 };

static CHANGES: AtomicU64 = AtomicU64::new(0);

#[implement(IMMNotificationClient)]
struct Listener;

fn changed() -> Result<()> {
    CHANGES.fetch_add(1, Relaxed);
    Ok(())
}

#[allow(non_snake_case)] // so Windows calls them
impl IMMNotificationClient_Impl for Listener_Impl {
    fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
        changed()
    }

    fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
        changed()
    }

    fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
        changed()
    }

    fn OnDefaultDeviceChanged(&self, _: EDataFlow, _: ERole, _: &PCWSTR) -> Result<()> {
        changed()
    }

    /// Somebody chose another rate for it in the settings of Windows. Nothing else that is written there matters here.
    fn OnPropertyValueChanged(&self, _: &PCWSTR, what: &PROPERTYKEY) -> Result<()> {
        if *what == PKEY_AudioEngine_DeviceFormat { changed() } else { Ok(()) }
    }
}

/// How often a card came or went, or changed. Windows tells it by itself, so nobody waits for an answer here.
pub fn changes() -> u64 {
    static ASKED: Once = Once::new();
    ASKED.call_once(|| {
        // Windows calls as long as this thread is there, so it only sleeps from then on.
        std::thread::spawn(|| {
            // SAFETY: both are kept as long as the program runs, and what is called only counts.
            let _kept = unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let listener: IMMNotificationClient = Listener.into();
                let all: Result<IMMDeviceEnumerator> = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL);
                (all.and_then(|all| all.RegisterEndpointNotificationCallback(&listener).map(|()| all)), listener)
            };
            loop {
                std::thread::park();
            }
        });
    });
    CHANGES.load(Relaxed)
}

/// How a card came to this computer.
pub fn joined(id: &str) -> Joined {
    let name = HSTRING::from(id.rsplit(':').next().unwrap_or(id));
    // SAFETY: Windows only reads the name. What it gives is counted and given back by itself.
    let way: Result<String> = unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED); // it says no where the thread has begun with COM in another way, and that is right too
        CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL).and_then(|all| Ok(all.GetDevice(&name)?.OpenPropertyStore(STGM_READ)?.GetValue(&WAY)?.to_string()))
    };
    match way.unwrap_or_default().to_ascii_uppercase().as_str() {
        "USB" | "PCI" | "1394" => Joined::Plugged,
        "ROOT" | "SW" | "SWD" | "MMDEVAPI" => Joined::Else,
        way if way.starts_with("BTH") => Joined::Air,
        _ => Joined::Inside,
    }
}
