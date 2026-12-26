//! The cards as Windows knows them. Every input and every output is one of its own there, an endpoint.

use crate::card::{Joined, Level, Setting};
use std::ptr::null;
use std::sync::Once;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use windows::Win32::Foundation::PROPERTYKEY;
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, STGM_READ};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, Result, implement};

/// By which way it is connected: USB, HDAUDIO, BTHENUM and so on.
const WAY: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0), pid: 24 };
/// Windows has one level for each of them, and gives it no name.
const VOLUME: &str = "Volume";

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

fn endpoint(id: &str) -> Result<IMMDevice> {
    let name = HSTRING::from(id.rsplit(':').next().unwrap_or(id));
    // SAFETY: Windows only reads the name. What it gives is counted and given back by itself.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED); // it says no where the thread has begun with COM in another way, and that is right too
        CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)?.GetDevice(&name)
    }
}

/// Its level, and whether it is an input.
fn volume(id: &str) -> Result<(IAudioEndpointVolume, bool)> {
    let endpoint = endpoint(id)?;
    // SAFETY: as above.
    unsafe { Ok((endpoint.Activate(CLSCTX_ALL, None)?, endpoint.cast::<IMMEndpoint>()?.GetDataFlow()? == eCapture)) }
}

/// The same level as in the settings of Windows, and whether it is switched off there.
pub fn levels(id: &str) -> std::result::Result<Vec<Level>, &'static str> {
    // SAFETY: Windows gives numbers, and nothing else happens.
    let read = |(level, input): (IAudioEndpointVolume, bool)| unsafe {
        let (volume, decibels, on) = (Some(level.GetMasterVolumeLevelScalar()?), Some(level.GetMasterVolumeLevel()?), Some(!level.GetMute()?.as_bool()));
        Ok(Level { name: VOLUME.into(), index: 0, input, volume, decibels, on, choice: None, choices: vec![] })
    };
    volume(id).and_then(read).map(|level| vec![level]).map_err(|_| "card_gone")
}

pub fn set(id: &str, wanted: &Setting) -> std::result::Result<(), &'static str> {
    let (level, input) = volume(id).map_err(|_| "card_gone")?;
    if (wanted.name.as_str(), wanted.index, wanted.input) != (VOLUME, 0, input) {
        return Err("bad_request");
    }
    // SAFETY: Windows takes the numbers. It wants to know from nobody who it was.
    let write = || unsafe {
        if let Some(volume) = wanted.volume.filter(|volume| volume.is_finite()) {
            level.SetMasterVolumeLevelScalar(volume.clamp(0.0, 1.0), null())?;
        }
        wanted.on.map_or(Ok(()), |on| level.SetMute(!on, null()))
    };
    write().map_err(|_: windows::core::Error| "card_failed")
}

/// How a card came to this computer.
pub fn joined(id: &str) -> Joined {
    // SAFETY: it is only read.
    let way: Result<String> = endpoint(id).and_then(|endpoint| unsafe { Ok(endpoint.OpenPropertyStore(STGM_READ)?.GetValue(&WAY)?.to_string()) });
    match way.unwrap_or_default().to_ascii_uppercase().as_str() {
        "USB" | "PCI" | "1394" => Joined::Plugged,
        "ROOT" | "SW" | "SWD" | "MMDEVAPI" => Joined::Else,
        way if way.starts_with("BTH") => Joined::Air,
        _ => Joined::Inside,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_that_is_not_there_has_no_level() {
        let wanted = Setting { name: VOLUME.into(), index: 0, input: false, volume: Some(0.5), on: None, choice: None };
        for id in ["test", "wasapi:{0.0.0.00000000}.{00000000-0000-0000-0000-000000000000}"] {
            assert_eq!((levels(id).err(), set(id, &wanted).err()), (Some("card_gone"), Some("card_gone")), "{id}");
        }
    }
}
