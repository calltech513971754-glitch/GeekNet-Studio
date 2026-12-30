//! What is different on a Mac: the card's own volumes are those of Core Audio, the same ones that macOS shows in its
//! settings. macOS keeps them itself.

use crate::card::{Joined, Level, Setting};
use objc2_core_audio::*;
use objc2_core_audio_types::AudioValueTranslation;
use objc2_core_foundation::{CFRetained, CFString};
use std::ffi::c_void;
use std::ptr::{NonNull, null, null_mut};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Once, mpsc};
use std::time::Duration;

/// A volume with its decibels, and a switch with what it says while there is sound.
type Kind = (&'static str, Option<[AudioObjectPropertySelector; 2]>, AudioObjectPropertySelector, u32);
/// The names are for the page. A number behind one is the plug that it belongs to, and a number alone is its volume.
const KINDS: [Kind; 3] = [
    ("Volume", Some([kAudioDevicePropertyVolumeScalar, kAudioDevicePropertyVolumeDecibels]), kAudioDevicePropertyMute, 0),
    ("Phantom Power", None, kAudioDevicePropertyPhantomPower, 1),
    ("Direct Monitor", Some([kAudioDevicePropertyPlayThruVolumeScalar, kAudioDevicePropertyPlayThruVolumeDecibels]), kAudioDevicePropertyPlayThru, 1),
];
/// More plugs than a studio uses.
const PLUGS: u32 = 64;

fn source(input: bool) -> &'static str {
    if input { "Input Source" } else { "Output Source" }
}

fn title(kind: &str, plug: u32) -> String {
    match plug {
        0 => kind.into(),
        _ if kind == KINDS[0].0 => plug.to_string(),
        _ => format!("{kind} {plug}"),
    }
}

/// A place on a card: one of its sides, or the way from the one straight to the other, and there 0 for all of it or the
/// number of a plug.
#[derive(Clone, Copy)]
struct Spot {
    card: AudioObjectID,
    scope: AudioObjectPropertyScope,
    plug: u32,
}

impl Spot {
    fn on(card: AudioObjectID, kind: &str, input: bool, plug: u32) -> Self {
        let scope = if kind == KINDS[2].0 { kAudioObjectPropertyScopePlayThrough } else if input { kAudioObjectPropertyScopeInput } else { kAudioObjectPropertyScopeOutput };
        Spot { card, scope, plug }
    }

    fn address(self, what: AudioObjectPropertySelector) -> AudioObjectPropertyAddress {
        AudioObjectPropertyAddress { mSelector: what, mScope: self.scope, mElement: self.plug }
    }

    fn get<T: Copy>(self, what: AudioObjectPropertySelector, mut value: T) -> Option<T> {
        let (address, mut size) = (self.address(what), size_of::<T>() as u32);
        // SAFETY: it writes no more than the size that it is told.
        let said = unsafe { AudioObjectGetPropertyData(self.card, NonNull::from(&address), 0, null(), NonNull::from(&mut size), NonNull::from(&mut value).cast()) };
        (said == 0 && size as usize == size_of::<T>()).then_some(value)
    }

    /// What it says now, if it is something that can be set.
    fn knob<T: Copy>(self, what: AudioObjectPropertySelector, empty: T) -> Option<T> {
        let (address, mut able) = (self.address(what), 0);
        // SAFETY: they only look, and write one answer.
        let there = unsafe { AudioObjectHasProperty(self.card, NonNull::from(&address)) && AudioObjectIsPropertySettable(self.card, NonNull::from(&address), NonNull::from(&mut able)) == 0 };
        (there && able != 0).then(|| self.get(what, empty)).flatten()
    }

    fn set<T: Copy>(self, what: AudioObjectPropertySelector, value: T) -> Result<(), &'static str> {
        self.knob(what, value).ok_or("bad_request")?;
        let address = self.address(what);
        // SAFETY: it reads no more than the size that it is told.
        let said = unsafe { AudioObjectSetPropertyData(self.card, NonNull::from(&address), 0, null(), size_of::<T>() as u32, NonNull::from(&value).cast()) };
        if said == 0 { Ok(()) } else { Err("card_failed") }
    }

    /// Between what a side can choose, such as a microphone and a line.
    fn sources(self) -> Vec<u32> {
        self.list(kAudioDevicePropertyDataSources)
    }

    fn list(self, what: AudioObjectPropertySelector) -> Vec<u32> {
        let (address, mut size) = (self.address(what), 0);
        // SAFETY: the list has room for as many as it says that there are.
        unsafe {
            if !AudioObjectHasProperty(self.card, NonNull::from(&address)) || AudioObjectGetPropertyDataSize(self.card, NonNull::from(&address), 0, null(), NonNull::from(&mut size)) != 0 {
                return vec![];
            }
            let mut list = vec![0u32; (size as usize / 4).min(100)];
            size = list.len() as u32 * 4;
            let Some(place) = NonNull::new(list.as_mut_ptr()).filter(|_| size > 0) else { return vec![] };
            let said = AudioObjectGetPropertyData(self.card, NonNull::from(&address), 0, null(), NonNull::from(&mut size), place.cast());
            list.truncate(if said == 0 { size as usize / 4 } else { 0 });
            list
        }
    }

    fn called(self, mut source: u32) -> String {
        let mut name: *const CFString = null();
        let way = AudioValueTranslation { mInputData: NonNull::from(&mut source).cast(), mInputDataSize: 4, mOutputData: NonNull::from(&mut name).cast(), mOutputDataSize: size_of::<*const CFString>() as u32 };
        self.get(kAudioDevicePropertyDataSourceNameForIDCFString, way);
        // SAFETY: the text is ours from then on.
        NonNull::new(name.cast_mut()).map(|name| unsafe { CFRetained::from_raw(name) }.to_string()).unwrap_or_default()
    }
}

fn card(id: &str) -> Result<AudioObjectID, &'static str> {
    let name = CFString::from_str(id.strip_prefix("coreaudio:").ok_or("card_gone")?);
    let place = CFRetained::as_ptr(&name);
    let address = AudioObjectPropertyAddress { mSelector: kAudioHardwarePropertyTranslateUIDToDevice, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain };
    let (mut card, mut size) = (kAudioObjectUnknown, 4);
    // SAFETY: it reads the name, and writes one number.
    let said = unsafe { AudioObjectGetPropertyData(kAudioObjectSystemObject as AudioObjectID, NonNull::from(&address), size_of_val(&place) as u32, (&raw const place).cast(), NonNull::from(&mut size), NonNull::from(&mut card).cast()) };
    if said == 0 && card != kAudioObjectUnknown { Ok(card) } else { Err("card_gone") }
}

/// How often a card came or went. macOS tells it by itself, so nobody waits for an answer here.
pub fn changes() -> u64 {
    static CHANGES: AtomicU64 = AtomicU64::new(0);
    static ASKED: Once = Once::new();
    unsafe extern "C-unwind" fn changed(_: AudioObjectID, _: u32, _: NonNull<AudioObjectPropertyAddress>, _: *mut c_void) -> i32 {
        CHANGES.fetch_add(1, Relaxed);
        0
    }
    ASKED.call_once(|| {
        let address = AudioObjectPropertyAddress { mSelector: kAudioHardwarePropertyDevices, mScope: kAudioObjectPropertyScopeGlobal, mElement: kAudioObjectPropertyElementMain };
        // SAFETY: what macOS calls from then on is there for as long as the program, and only counts.
        unsafe { AudioObjectAddPropertyListener(kAudioObjectSystemObject as AudioObjectID, NonNull::from(&address), Some(changed), null_mut()) };
    });
    CHANGES.load(Relaxed)
}

/// How a card came to this Mac. An iPhone that lies near it is one of those in the air.
#[allow(non_upper_case_globals)]
pub fn joined(id: &str) -> Joined {
    let kind = card(id).ok().and_then(|card| Spot { card, scope: kAudioObjectPropertyScopeGlobal, plug: kAudioObjectPropertyElementMain }.get(kAudioDevicePropertyTransportType, 0u32));
    match kind.unwrap_or(kAudioDeviceTransportTypeUnknown) {
        kAudioDeviceTransportTypeUSB | kAudioDeviceTransportTypeThunderbolt | kAudioDeviceTransportTypeFireWire | kAudioDeviceTransportTypePCI => Joined::Plugged,
        kAudioDeviceTransportTypeBuiltIn => Joined::Inside,
        kAudioDeviceTransportTypeBluetooth | kAudioDeviceTransportTypeBluetoothLE | kAudioDeviceTransportTypeAirPlay => Joined::Air,
        kAudioDeviceTransportTypeContinuityCaptureWired | kAudioDeviceTransportTypeContinuityCaptureWireless => Joined::Air,
        _ => Joined::Else,
    }
}

/// The rate that it works at. Every program may change it.
pub fn rate(id: &str) -> Option<u32> {
    let spot = Spot { card: card(id).ok()?, scope: kAudioObjectPropertyScopeGlobal, plug: kAudioObjectPropertyElementMain };
    spot.get(kAudioDevicePropertyNominalSampleRate, 0f64).map(|rate| rate.round() as u32)
}

/// How many frames the sound goes between the plugs of a card and the moment that Core Audio tells for it: through the
/// card, and through the part of it that has the first of these plugs. The two are counted together.
pub fn inside(id: &str, input: bool) -> u32 {
    let Ok(card) = card(id) else { return 0 };
    let (side, whole) = (Spot::on(card, KINDS[0].0, input, 0), |card| Spot { card, scope: kAudioObjectPropertyScopeGlobal, plug: kAudioObjectPropertyElementMain });
    let part = side.list(kAudioDevicePropertyStreams).first().and_then(|part| whole(*part).get(kAudioStreamPropertyLatency, 0u32));
    side.get(kAudioDevicePropertyLatency, 0u32).unwrap_or(0).saturating_add(part.unwrap_or(0))
}

/// The service of macOS behind all of this may hang. The studio does not wait for it.
fn soon<T: Send + 'static>(job: impl FnOnce() -> Result<T, &'static str> + Send + 'static) -> Result<T, &'static str> {
    let (sender, answer) = mpsc::channel();
    std::thread::spawn(move || sender.send(job()));
    answer.recv_timeout(Duration::from_secs(3)).unwrap_or(Err("card_busy"))
}

pub fn levels(id: &str) -> Result<Vec<Level>, &'static str> {
    let id = id.to_string();
    soon(move || {
        let (card, mut list) = (card(&id)?, vec![]);
        for input in [true, false] {
            for (kind, volume, switch, sounds) in KINDS.into_iter().filter(|kind| !input || kind.0 != KINDS[2].0) {
                for plug in 0..=PLUGS {
                    let spot = Spot::on(card, kind, input, plug);
                    let on = spot.knob(switch, 0u32).map(|said| (said != 0) == (sounds != 0));
                    let decibels = volume.and_then(|volume| spot.get(volume[1], 0f32));
                    let volume = volume.and_then(|volume| spot.knob(volume[0], 0f32));
                    if volume.is_some() || on.is_some() {
                        list.push(Level { name: title(kind, plug), index: 0, input, volume, decibels: decibels.filter(|_| volume.is_some()), on, choice: None, choices: vec![] });
                    }
                }
            }
            let (spot, chosen) = (Spot::on(card, source(input), input, 0), |spot: Spot| spot.knob(kAudioDevicePropertyDataSource, 0u32));
            let sources = spot.sources();
            if sources.len() > 1 && let Some(now) = chosen(spot) {
                let choices = sources.iter().map(|source| spot.called(*source)).collect();
                list.push(Level { name: source(input).into(), index: 0, input, volume: None, decibels: None, on: None, choice: sources.iter().position(|source| *source == now).map(|at| at as u32), choices });
            }
        }
        list.retain(|level| level.volume.is_some() || level.on.is_some() || level.choice.is_some());
        Ok(list)
    })
}

pub fn set(id: &str, wanted: &Setting) -> Result<(), &'static str> {
    let (id, wanted) = (id.to_string(), wanted.clone());
    soon(move || {
        let card = card(&id)?;
        if let Some(choice) = wanted.choice.filter(|_| wanted.name == source(wanted.input)) {
            let spot = Spot::on(card, &wanted.name, wanted.input, 0);
            return spot.set(kAudioDevicePropertyDataSource, *spot.sources().get(choice as usize).ok_or("bad_request")?);
        }
        let mut places = KINDS.into_iter().flat_map(|kind| (0..=PLUGS).map(move |plug| (kind, plug)));
        let ((kind, volume, switch, sounds), plug) = places.find(|(kind, plug)| title(kind.0, *plug) == wanted.name).ok_or("bad_request")?;
        let spot = Spot::on(card, kind, wanted.input, plug);
        if let (Some([volume, _]), Some(value)) = (volume, wanted.volume.filter(|value| value.is_finite())) {
            spot.set(volume, value.clamp(0.0, 1.0))?;
        }
        wanted.on.map_or(Ok(()), |on| spot.set(switch, u32::from(on == (sounds != 0))))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Macs of GitHub have this one, a card without plugs that Apple gives as an example of a driver.
    const CARD: &str = "coreaudio:NullAudioDevice_UID";

    #[test]
    fn the_volumes_of_a_card_are_read_and_set() {
        assert_eq!((levels("test").err(), levels("coreaudio:nothing").err()), (Some("card_gone"), Some("card_gone")));
        let Ok(before) = levels(CARD) else {
            assert!(std::env::var_os("GITHUB_ACTIONS").is_none(), "this Mac has another card");
            return;
        };
        println!("{before:#?}");
        assert!(joined(CARD) == Joined::Else && joined("coreaudio:nothing") == Joined::Else);
        assert!(matches!(rate(CARD), Some(44100 | 48000)) && rate("coreaudio:nothing").is_none());
        assert!([CARD, "coreaudio:nothing"].iter().all(|card| inside(card, true) == 0 && inside(card, false) == 0));
        // Core Audio may tell for a moment what it was before.
        let becomes = |name: &str, input: bool, right: &dyn Fn(&Level) -> bool| {
            let find = || levels(CARD).unwrap().into_iter().find(|level| (level.name.as_str(), level.input) == (name, input)).unwrap_or_else(|| panic!("{name} {input}"));
            let there = (0..40).any(|_| right(&find()) || { std::thread::sleep(Duration::from_millis(50)); false });
            assert!(there, "{:?}", find());
        };
        let setting = |name: &str, input| Setting { name: name.into(), index: 0, input, volume: None, on: None, choice: None };
        for input in [true, false] {
            for (volume, on) in [(0.25, false), (0.75, true)] {
                set(CARD, &Setting { volume: Some(volume), on: Some(on), ..setting("Volume", input) }).unwrap();
                becomes("Volume", input, &|now| (now.volume.unwrap() - volume).abs() < 0.02 && now.on == Some(on) && now.decibels.is_some());
            }
            for choice in [1, 0] {
                set(CARD, &Setting { choice: Some(choice), ..setting(source(input), input) }).unwrap();
                becomes(source(input), input, &|now| now.choice == Some(choice) && now.choices.len() > 1 && now.choices.iter().all(|name| !name.is_empty()));
            }
            for wrong in ["Volume 2", "65", "Nothing", ""] {
                assert_eq!(set(CARD, &Setting { on: Some(true), ..setting(wrong, input) }), Err("bad_request"), "{wrong}");
            }
            assert_eq!(set(CARD, &Setting { choice: Some(99), ..setting(source(input), input) }), Err("bad_request"));
        }
        for old in before {
            set(CARD, &Setting { name: old.name, index: 0, input: old.input, volume: old.volume, on: old.on, choice: old.choice }).unwrap();
        }
    }
}
