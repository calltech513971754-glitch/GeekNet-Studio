//! What is different on Linux. A studio computer there has no desktop, so nothing stands between this program and
//! the sound card: what a card can do is asked of the hardware itself, because cpal also lists cards that exist
//! only in software and claim to have 64 channels; the card's own volumes are set here; and the sound comes
//! before everything else that the computer does.

use crate::card::{Found, Level, RATES, Setting, Want};
use alsa::ctl::{Ctl, DeviceIter};
use alsa::mixer::{Mixer, Selem, SelemChannelId};
use alsa::pcm::{Access, Format, HwParams, PCM};
use alsa::{Direction, ValueOr};
use cpal::SampleFormat;
use std::collections::BTreeMap;
use std::ffi::CString;
use std::sync::Mutex;

/// The kinds of samples, the best first, and their names in cpal. The one without a name needs ALSA's conversion.
const FORMATS: [(Format, Option<SampleFormat>); 5] = [
    (Format::S32LE, Some(SampleFormat::I32)),
    (Format::FloatLE, Some(SampleFormat::F32)),
    (Format::S24LE, Some(SampleFormat::I24)),
    (Format::S243LE, None),
    (Format::S16LE, Some(SampleFormat::I16)),
];

fn code(error: alsa::Error) -> &'static str {
    match error.errno() {
        libc::EBUSY | libc::EAGAIN => "card_busy",
        libc::EACCES | libc::EPERM => "card_permission",
        libc::ENODEV | libc::ENOENT | libc::ENXIO => "card_gone",
        libc::EINVAL => "card_settings",
        _ => "card_failed",
    }
}

/// Leaves only one way to use the card: this rate, the channels that are wanted, and the best samples.
fn narrow<'a>(pcm: &'a PCM, rate: u32, want: Want) -> alsa::Result<(HwParams<'a>, u16, Option<SampleFormat>)> {
    let can = HwParams::any(pcm)?;
    can.set_rate(rate, ValueOr::Nearest)?;
    let (least, most) = (can.get_channels_min()?, can.get_channels_max()?.min(64));
    let can_be = |count: &u32| can.test_channels(*count).is_ok();
    let channels = match want {
        Want::Inputs(enough) => (least..=most.min(enough.into())).rev().find(can_be),
        Want::Outputs(enough) => (enough.into()..=most).find(can_be).or_else(|| (least..=most).rev().find(can_be)),
    };
    let channels = channels.unwrap_or(least);
    can.set_channels(channels)?;
    let format = FORMATS.iter().find(|(format, _)| can.test_format(*format).is_ok());
    if let Some((format, _)) = format {
        can.set_format(*format)?;
    }
    // Some cards of professionals keep every channel apart, which cpal cannot do either.
    let together = can.test_access(Access::RWInterleaved).is_ok();
    Ok((can, channels as u16, format.and_then(|(_, name)| *name).filter(|_| together)))
}

/// How a card is opened with cpal: its names there, the channels and the samples.
pub fn way(id: &str, rate: u32, want: Want) -> Result<([String; 2], u16, SampleFormat), &'static str> {
    let place = id.strip_prefix("alsa:hw:CARD=").ok_or("card_gone")?;
    let pcm = PCM::new(&format!("hw:CARD={place}"), if matches!(want, Want::Inputs(_)) { Direction::Capture } else { Direction::Playback }, true).map_err(code)?;
    let (_, channels, format) = narrow(&pcm, rate, want).map_err(code)?;
    let kind = if format.is_some() { "hw" } else { "plughw" };
    // Not every card is listed by its name.
    let (name, device) = place.split_once(",DEV=").ok_or("card_gone")?;
    let number = CString::new(name).ok().and_then(|name| alsa::card::Card::from_str(&name).ok()).ok_or("card_gone")?.get_index();
    Ok(([format!("alsa:{kind}:CARD={place}"), format!("alsa:{kind}:CARD={number},DEV={device}")], channels, format.unwrap_or(SampleFormat::I32)))
}

/// What the inputs or the outputs of a card can do.
#[derive(Clone, Debug)]
struct Side {
    channels: u16,
    rates: Vec<u32>,
    least: u32,
    most: u32,
}

/// A card that is in use does not say what it can do, but it did before.
static KNOWN: Mutex<BTreeMap<(String, bool), Side>> = Mutex::new(BTreeMap::new());

fn side(place: &str, input: bool) -> Option<Side> {
    let ask = || -> alsa::Result<Side> {
        let pcm = PCM::new(place, if input { Direction::Capture } else { Direction::Playback }, true)?;
        let every = if input { Want::Inputs(64) } else { Want::Outputs(64) };
        let rates: Vec<u32> = RATES.into_iter().filter(|rate| narrow(&pcm, *rate, every).is_ok()).collect();
        let usual = rates.iter().copied().find(|rate| *rate == 48000).or(rates.first().copied()).unwrap_or(48000);
        let (can, channels, _) = narrow(&pcm, usual, every)?;
        let most = can.get_period_size_max()?.min(can.get_buffer_size_max()? / 2);
        Ok(Side { channels, rates, least: can.get_period_size_min()?.clamp(32, 8192) as u32, most: most.clamp(32, 8192) as u32 })
    };
    let (key, mut known) = ((place.to_string(), input), KNOWN.lock().unwrap_or_else(|broken| broken.into_inner()));
    match ask() {
        Ok(side) => {
            known.insert(key, side.clone());
            Some(side)
        }
        Err(error) if error.errno() == libc::EBUSY => known.get(&key).cloned(),
        Err(_) => None,
    }
}

/// Cards that are made for this come first: they were plugged in, or they play and record, or have more inputs.
/// The loudspeakers of a screen come last.
fn rank(found: &Found, usb: bool) -> (bool, bool, bool, u16) {
    let screen = ["HDMI", "DisplayPort"].iter().any(|word| found.name.contains(word));
    (!screen, found.inputs > 0 && found.outputs > 0, usb, found.inputs)
}

fn title(card: &str, device: &str) -> String {
    if device.is_empty() || device == "USB Audio" { card.to_string() } else { format!("{card}, {device}") }
}

pub fn cards() -> Vec<Found> {
    let (mut found, mut plugged): (Vec<Found>, Vec<bool>) = (vec![], vec![]);
    for card in alsa::card::Iter::new().flatten() {
        let Ok(control) = Ctl::from_card(&card, true) else { continue };
        let Ok(about) = control.card_info() else { continue };
        let (Ok(id), Ok(name)) = (about.get_id(), about.get_name()) else { continue };
        for device in DeviceIter::new(&control) {
            let there = |direction| control.pcm_info(device as u32, 0, direction).ok();
            let (plays, records) = (there(Direction::Playback), there(Direction::Capture));
            let own = plays.as_ref().or(records.as_ref()).and_then(|info| info.get_name().ok()).unwrap_or("").to_string();
            let place = format!("hw:CARD={id},DEV={device}");
            let (outputs, inputs) = (plays.and_then(|_| side(&place, false)), records.and_then(|_| side(&place, true)));
            let sides: Vec<&Side> = outputs.iter().chain(&inputs).collect();
            let rates: Vec<u32> = RATES.into_iter().filter(|rate| sides.iter().all(|side| side.rates.contains(rate))).collect();
            if sides.is_empty() || rates.is_empty() {
                continue;
            }
            found.push(Found {
                id: format!("alsa:{place}"),
                name: title(name, &own),
                inputs: inputs.as_ref().map_or(0, |side| side.channels),
                outputs: outputs.as_ref().map_or(0, |side| side.channels),
                rates,
                least: sides.iter().map(|side| side.least).max().unwrap_or(32),
                most: sides.iter().map(|side| side.most).min().unwrap_or(8192),
                first_input: false,
                first_output: false,
            });
            plugged.push(about.get_driver().is_ok_and(|driver| driver == "USB-Audio"));
        }
    }
    let best = |can: fn(&Found) -> bool| (0..found.len()).rev().filter(|at| can(&found[*at])).max_by_key(|at| rank(&found[*at], plugged[*at]));
    let (output, input) = (best(|card| card.outputs > 0), best(|card| card.inputs > 0));
    output.into_iter().for_each(|at| found[at].first_output = true);
    input.into_iter().for_each(|at| found[at].first_input = true);
    found
}

// ---------------------------------------------------------------- the card's own volumes

const ANY: SelemChannelId = SelemChannelId::FrontLeft;

fn mixer(id: &str) -> Result<Mixer, &'static str> {
    let place = id.strip_prefix("alsa:hw:CARD=").and_then(|place| place.split(',').next()).ok_or("card_gone")?;
    Mixer::new(&format!("hw:CARD={place}"), true).map_err(code)
}

fn level(control: &Selem, input: bool) -> Option<Level> {
    let id = control.get_id();
    let (volume, switch) = if input { (control.has_capture_volume(), control.has_capture_switch()) } else { (control.has_playback_volume(), control.has_playback_switch()) };
    let part = |range: (i64, i64), value: i64| (range.1 > range.0).then(|| (value - range.0) as f32 / (range.1 - range.0) as f32);
    let mut level = Level { name: id.get_name().ok()?.to_string(), index: id.get_index(), input, volume: None, decibels: None, on: None, choice: None, choices: vec![] };
    if control.is_enumerated() {
        // One that belongs to neither side is shown with the outputs.
        if input != control.is_enum_capture() {
            return None;
        }
        level.choices = control.iter_enum().ok()?.flatten().collect();
        level.choice = control.get_enum_item(ANY).ok();
    }
    if volume && input {
        level.volume = part(control.get_capture_volume_range(), control.get_capture_volume(ANY).ok()?);
        level.decibels = control.get_capture_vol_db(ANY).ok().map(|value| value.to_db());
    } else if volume {
        level.volume = part(control.get_playback_volume_range(), control.get_playback_volume(ANY).ok()?);
        level.decibels = control.get_playback_vol_db(ANY).ok().map(|value| value.to_db());
    }
    if switch {
        level.on = if input { control.get_capture_switch(ANY) } else { control.get_playback_switch(ANY) }.ok().map(|on| on != 0);
    }
    (level.volume.is_some() || level.on.is_some() || level.choice.is_some()).then_some(level)
}

pub fn levels(id: &str) -> Result<Vec<Level>, &'static str> {
    let mixer = mixer(id)?;
    let controls: Vec<Selem> = mixer.iter().filter_map(Selem::new).collect();
    Ok([true, false].into_iter().flat_map(|input| controls.iter().filter_map(move |control| level(control, input))).take(200).collect())
}

pub fn set(id: &str, wanted: &Setting) -> Result<(), &'static str> {
    let mixer = mixer(id)?;
    let same = |control: &Selem| (control.get_id().get_name(), control.get_id().get_index()) == (Ok(wanted.name.as_str()), wanted.index);
    let control = mixer.iter().filter_map(Selem::new).find(same).ok_or("bad_request")?;
    let place = |range: (i64, i64), part: f32| range.0 + ((range.1 - range.0) as f32 * part.clamp(0.0, 1.0)).round() as i64;
    if let Some(volume) = wanted.volume.filter(|volume| volume.is_finite()) {
        if wanted.input && control.has_capture_volume() {
            control.set_capture_volume_all(place(control.get_capture_volume_range(), volume)).map_err(code)?;
        } else if !wanted.input && control.has_playback_volume() {
            control.set_playback_volume_all(place(control.get_playback_volume_range(), volume)).map_err(code)?;
        }
    }
    if let Some(on) = wanted.on {
        if wanted.input && control.has_capture_switch() {
            control.set_capture_switch_all(on as i32).map_err(code)?;
        } else if !wanted.input && control.has_playback_switch() {
            control.set_playback_switch_all(on as i32).map_err(code)?;
        }
    }
    if let Some(choice) = wanted.choice
        && control.is_enumerated()
        && control.get_enum_items().is_ok_and(|count| choice < count)
    {
        for channel in SelemChannelId::all() {
            let _ = control.set_enum_item(*channel, choice); // not every channel is there
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- before everything else

/// From now on, this thread comes before everything that is not sound.
pub fn come_first(priority: i32) {
    let wanted = libc::sched_param { sched_priority: priority };
    // SAFETY: it asks for this thread alone, and a refusal changes nothing.
    if unsafe { libc::pthread_setschedparam(libc::pthread_self(), libc::SCHED_FIFO, &wanted) } != 0 {
        eprintln!("The sound does not come before other work on this computer: no permission.");
    }
}

/// What the engine uses is never moved from memory to the disk.
pub fn stay_in_memory() {
    // SAFETY: it only marks this program's own memory, and a refusal changes nothing.
    unsafe { libc::mlockall(libc::MCL_CURRENT | libc::MCL_FUTURE | libc::MCL_ONFAULT) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_that_was_plugged_in_is_chosen_and_a_screen_last() {
        let card = |name: &str, inputs, outputs| Found { id: String::new(), name: name.into(), inputs, outputs, rates: vec![48000], least: 32, most: 8192, first_input: false, first_output: false };
        let (screen, built_in, microphone, interface) = (card("HDA NVidia, HDMI 0", 0, 8), card("HDA Intel PCH, ALC892 Analog", 2, 2), card("USB Microphone", 1, 0), card("Scarlett 18i20", 18, 20));
        assert!(rank(&interface, true) > rank(&built_in, false));
        assert!(rank(&built_in, false) > rank(&microphone, true));
        assert!(rank(&microphone, true) > rank(&screen, false));
        assert_eq!((title("Scarlett 2i2 USB", "USB Audio"), title("HDA Intel PCH", "ALC892 Analog")), ("Scarlett 2i2 USB".into(), "HDA Intel PCH, ALC892 Analog".into()));
        cards(); // a computer without any card is no reason to fall
        assert!(levels("alsa:hw:CARD=Nothing,DEV=0").is_err() && way("alsa:hw:CARD=Nothing,DEV=0", 48000, Want::Inputs(64)).is_err() && way("test", 48000, Want::Outputs(2)).is_err());
    }
}
