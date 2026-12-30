//! Audio Units, the plug-ins of a Mac. macOS itself knows which ones are installed, and brings some of its own: equalizers,
//! compressors, a reverb, a delay. Those of version 3 are spoken to in the way of version 2, which macOS translates.

use crate::foreign::{Block, Desk, MOST, Made, Place, Port, Sides, Sound, Trouble, Wants, text_in, trouble, with_unit, words};
use crate::plug::{About, Knob};
use block2::RcBlock;
use objc2_audio_toolbox::*;
use objc2_core_audio_types::*;
use objc2_core_foundation::*;
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::ptr::{NonNull, null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Apple's AUNetSend. It offers the sound to every computer in the network as soon as it is opened.
const NETWORK: &str = "aufx nsnd appl";
/// The knob for what the maker has set up under a name, such as the halls of a reverb. It is the studio's own, and no
/// plug-in gives this number to one of its knobs.
const PRESETS: u32 = u32::MAX;
/// With this variable every one runs in a program of its own, as those of version 3 do. That is for the tests: Apple's are
/// of version 2.
const APART: &str = "GEEKNET_PLUGS_APART";
const EVERYWHERE: AudioUnitScope = kAudioUnitScope_Global;
const IN: AudioUnitScope = kAudioUnitScope_Input;
const OUT: AudioUnitScope = kAudioUnitScope_Output;

// ---------------------------------------------------------------- what is installed

/// The three numbers that an Audio Unit goes by, as Apple's own tools write them: aufx dely appl.
fn code(about: &AudioComponentDescription) -> String {
    let word = |part: u32| {
        let letters = part.to_be_bytes();
        if letters.iter().all(u8::is_ascii_graphic) { String::from_utf8_lossy(&letters).into_owned() } else { format!("{part:08x}") }
    };
    [about.componentType, about.componentSubType, about.componentManufacturer].map(word).join(" ")
}

fn description(code: &str) -> Option<AudioComponentDescription> {
    let number = |word: &str| match word.len() {
        4 => word.as_bytes().try_into().ok().map(u32::from_be_bytes),
        8 => u32::from_str_radix(word, 16).ok(),
        _ => None,
    };
    // A 0 would be any of them.
    match code.split(' ').map(|word| number(word).filter(|part| *part != 0)).collect::<Option<Vec<u32>>>()?[..] {
        [kind, part, maker] => Some(numbers(kind, part, maker)),
        _ => None,
    }
}

/// 0 stands for any.
fn numbers(kind: u32, part: u32, maker: u32) -> AudioComponentDescription {
    AudioComponentDescription { componentType: kind, componentSubType: part, componentManufacturer: maker, componentFlags: 0, componentFlagsMask: 0 }
}

/// Every effect that macOS knows of, and its version. This loads none of them.
pub fn installed() -> Vec<(String, u32)> {
    let mut list: Vec<(String, u32)> = vec![];
    for kind in [kAudioUnitType_Effect, kAudioUnitType_MusicEffect] {
        let (wanted, mut component) = (numbers(kind, 0, 0), null_mut());
        while list.len() < 5000 {
            // SAFETY: it goes from one of macOS's own entries to the next one, and these stay.
            component = unsafe { AudioComponentFindNext(component, NonNull::from(&wanted)) };
            if component.is_null() {
                break;
            }
            let found = about(component).map(|(about, version)| (code(&about), version));
            // The first one is the one that macOS opens, when there are two of them.
            list.extend(found.filter(|(code, _)| code != NETWORK && !list.iter().any(|(other, _)| other == code)));
        }
    }
    list
}

fn about(component: AudioComponent) -> Option<(AudioComponentDescription, u32)> {
    let (mut about, mut version) = (numbers(0, 0, 0), 0);
    // SAFETY: both only write to these places.
    let fine = unsafe { AudioComponentGetDescription(component, NonNull::from(&mut about)) == 0 && AudioComponentGetVersion(component, NonNull::from(&mut version)) == 0 };
    fine.then_some((about, version))
}

/// What an effect does. Audio Units do not say so, but their names mostly do.
fn does(name: &str) -> Vec<String> {
    const KNOWN: [(&str, &[&str]); 8] = [
        ("reverb", &["verb"]),
        ("delay", &["delay", "echo"]),
        ("equalizer", &["eq", "equalizer", "filter", "bandpass", "hipass", "lowpass", "highpass"]),
        ("compressor", &["compressor", "limiter", "dynamics", "gate", "expander", "deesser", "de-esser", "maximizer"]),
        ("pitch-shifter", &["pitch", "tune", "harmonizer"]),
        ("modulation", &["chorus", "flanger", "phaser", "tremolo", "vibrato"]),
        ("distortion", &["distortion", "saturation", "saturator", "overdrive"]),
        ("analyzer", &["analyzer", "meter", "scope"]),
    ];
    let name = name.to_lowercase();
    let found = KNOWN.iter().find(|(_, signs)| signs.iter().any(|sign| if sign.len() < 3 { name.split(|letter: char| !letter.is_alphanumeric()).any(|word| word.ends_with(sign)) } else { name.contains(sign) }));
    found.map(|(what, _)| vec![what.to_string()]).unwrap_or_default()
}

pub struct Library {
    component: AudioComponent,
    about: About,
}

impl Library {
    /// path: the numbers of one Audio Unit. macOS knows the file.
    pub fn open(path: &Path) -> Result<Self, Trouble> {
        let Some(wanted) = path.to_str().and_then(description) else { return trouble("plug_no_file") };
        // SAFETY: as above.
        let component = unsafe { AudioComponentFindNext(null_mut(), NonNull::from(&wanted)) };
        let Some((numbers, version)) = (!component.is_null()).then(|| about(component)).flatten() else { return trouble("plug_no_file") };
        let mut name = null();
        // SAFETY: it gives a text that is ours from then on.
        let full = if unsafe { AudioComponentCopyName(component, NonNull::from(&mut name)) } == 0 { unsafe { owned_text(name) } } else { String::new() };
        let (maker, name) = full.split_once(':').map_or(("", full.as_str()), |(maker, name)| (maker.trim(), name.trim()));
        let about = About { code: code(&numbers), name: name.into(), maker: maker.into(), version: format!("{}.{}.{}", version >> 16, version >> 8 & 255, version & 255), does: does(name) };
        Ok(Library { component, about })
    }

    pub fn list(&self) -> Vec<About> {
        vec![self.about.clone()]
    }

    pub fn make(&self, rate: u32, offline: bool) -> Result<Made, Trouble> {
        let unit = Unit(instance(self.component)?);
        unit.set(kAudioUnitProperty_MaximumFramesPerSlice, EVERYWHERE, 0, &(MOST as u32));
        if offline {
            unit.set(kAudioUnitProperty_OfflineRender, EVERYWHERE, 0, &1u32);
        }
        let feed: &'static Feed = Box::leak(Box::default());
        let place = feed as *const Feed as *mut c_void;
        unit.set(kAudioUnitProperty_HostCallbacks, EVERYWHERE, 0, &HostCallbackInfo { hostUserData: place, beatAndTempoProc: Some(tell_beat), musicalTimeLocationProc: Some(tell_bar), transportStateProc: Some(tell_state), transportStateProc2: Some(tell_more) });
        let sides = started(unit, rate, place)?;
        for property in [kAudioUnitProperty_ParameterList, kAudioUnitProperty_ParameterInfo] {
            // SAFETY: the place that it is given stays for as long as this process.
            unsafe { AudioUnitAddPropertyListener(unit.0, property, Some(changed), place) };
        }
        // SAFETY: the array holds places of presets.
        let presets = unit.array(kAudioUnitProperty_FactoryPresets, 0, |place| unsafe { place.cast::<AUPreset>().as_ref().map_or((-1, String::new()), |preset| (preset.presetNumber, text(preset.presetName))) });
        let presets = presets.into_iter().filter(|preset| !preset.1.is_empty()).collect();
        let mut desk = UnitDesk { unit, feed, rate, delay: 0, dials: HashMap::new(), presets };
        desk.delay = desk.latency();
        let sound = UnitSound { unit, feed, input: Port::new(sides.inputs as usize), output: Port::new(sides.outputs as usize), rate, time: 0 };
        Ok(Made { desk: Box::new(desk), sound: Box::new(sound), sides })
    }
}

/// Those of version 3 run in a program of their own. macOS starts it while this thread goes on.
fn instance(component: AudioComponent) -> Result<AudioUnit, Trouble> {
    let failed = |said: i32| Err(("plug_not_loaded", format!("OSStatus {said}")));
    let apart = about(component).is_some_and(|(about, _)| AudioComponentFlags(about.componentFlags).contains(AudioComponentFlags::RequiresAsyncInstantiation));
    if !apart && std::env::var_os(APART).is_none() {
        let mut unit = null_mut();
        // SAFETY: loading runs the code of the plug-in. That is what this process is for.
        let said = unsafe { AudioComponentInstanceNew(component, NonNull::from(&mut unit)) };
        return if said == 0 && !unit.is_null() { Ok(unit) } else { failed(said) };
    }
    let (sender, answer) = mpsc::channel();
    let done = RcBlock::new(move |unit: AudioComponentInstance, said: i32| {
        let _ = sender.send((unit as usize, said));
    });
    // SAFETY: as above, and the block lives until it was called.
    unsafe { AudioComponentInstantiate(component, AudioComponentInstantiationOptions::LoadOutOfProcess, &done) };
    let began = Instant::now();
    while began.elapsed() < Duration::from_secs(20) {
        match answer.recv_timeout(Duration::from_millis(5)) {
            Ok((unit, 0)) if unit != 0 => return Ok(unit as AudioUnit),
            Ok((_, said)) => return failed(said),
            Err(_) => crate::chain::run_loop(),
        }
    }
    trouble("plug_hangs")
}

/// Ready to work, with two sides when it can.
fn started(unit: Unit, rate: u32, feed: *mut c_void) -> Result<Sides, Trouble> {
    if unit.get(kAudioUnitProperty_ElementCount, IN, 0, 0u32) == Some(0) {
        return trouble("plug_no_sound");
    }
    let able: Vec<AUChannelInfo> = unit.list(kAudioUnitProperty_SupportedNumChannels, EVERYWHERE, 0, AUChannelInfo { inChannels: 0, outChannels: 0 });
    let mut said = 0;
    for (inputs, outputs) in [(2, 2), (1, 2), (1, 1), (2, 1)] {
        if !can(&able, inputs, outputs) {
            continue;
        }
        said = [(IN, inputs), (OUT, outputs)].into_iter().map(|(scope, sides)| unit.set(kAudioUnitProperty_StreamFormat, scope, 0, &form(rate, sides as u32))).find(|said| *said != 0).unwrap_or(0);
        if said == 0 {
            said = unit.set(kAudioUnitProperty_SetRenderCallback, IN, 0, &AURenderCallbackStruct { inputProc: Some(give), inputProcRefCon: feed });
        }
        if said == 0 {
            // SAFETY: one that is not started yet.
            said = unsafe { AudioUnitInitialize(unit.0) };
        }
        if said == 0 {
            return Ok(Sides { inputs: inputs as u32, outputs: outputs as u32 });
        }
    }
    // Nothing was tried: it works with more sides only.
    if said == 0 { trouble("plug_too_many_sides") } else { Err(("plug_not_started", format!("OSStatus {said}"))) }
}

/// Whether so many sides go in and so many come out. One that does not say takes any number, and gives back as many. -1
/// stands for any number: the same on both ends when both say -1, and otherwise each as one likes.
fn can(able: &[AUChannelInfo], inputs: i16, outputs: i16) -> bool {
    if able.is_empty() {
        return inputs == outputs;
    }
    able.iter().any(|info| match (info.inChannels, info.outChannels) {
        (-1, -1) => inputs == outputs,
        (-1, -2) | (-2, -1) => true,
        // Below -2: any number, up to so many over all of its inputs or outputs.
        (into, out) => (into == inputs || into == -1 || into < -2 && inputs <= -into) && (out == outputs || out == -1 || out < -2 && outputs <= -out),
    })
}

fn form(rate: u32, sides: u32) -> AudioStreamBasicDescription {
    AudioStreamBasicDescription {
        mSampleRate: rate as f64,
        mFormatID: kAudioFormatLinearPCM,
        mFormatFlags: kAudioFormatFlagsNativeFloatPacked | kAudioFormatFlagIsNonInterleaved,
        mBytesPerPacket: 4,
        mFramesPerPacket: 1,
        mBytesPerFrame: 4,
        mChannelsPerFrame: sides,
        mBitsPerChannel: 32,
        mReserved: 0,
    }
}

#[derive(Clone, Copy)]
struct Unit(AudioUnit);

// SAFETY: hosts turn the knobs of an Audio Unit on one thread while another one works on its sound.
unsafe impl Send for Unit {}

impl Unit {
    /// Gives back what macOS says, too.
    fn ask<T: Copy>(self, property: AudioUnitPropertyID, scope: AudioUnitScope, element: u32, mut value: T) -> (i32, Option<T>) {
        let mut size = size_of::<T>() as u32;
        // SAFETY: it writes no more than the size that it is told.
        let said = unsafe { AudioUnitGetProperty(self.0, property, scope, element, NonNull::from(&mut value).cast(), NonNull::from(&mut size)) };
        (said, (said == 0 && size as usize == size_of::<T>()).then_some(value))
    }

    fn get<T: Copy>(self, property: AudioUnitPropertyID, scope: AudioUnitScope, element: u32, value: T) -> Option<T> {
        self.ask(property, scope, element, value).1
    }

    fn list<T: Copy>(self, property: AudioUnitPropertyID, scope: AudioUnitScope, element: u32, empty: T) -> Vec<T> {
        let mut size = 0;
        // SAFETY: as above.
        if unsafe { AudioUnitGetPropertyInfo(self.0, property, scope, element, &mut size, null_mut()) } != 0 || size > 1 << 20 {
            return vec![];
        }
        let mut list = vec![empty; size as usize / size_of::<T>()];
        let Some(place) = NonNull::new(list.as_mut_ptr()).filter(|_| !list.is_empty()) else { return vec![] };
        size = (list.len() * size_of::<T>()) as u32;
        let said = unsafe { AudioUnitGetProperty(self.0, property, scope, element, place.cast(), NonNull::from(&mut size)) };
        list.truncate(if said == 0 { size as usize / size_of::<T>() } else { 0 });
        list
    }

    /// What there is in a list of macOS's own kind.
    fn array<T>(self, property: AudioUnitPropertyID, element: u32, each: impl Fn(*const c_void) -> T) -> Vec<T> {
        let list: *mut CFArray = self.get(property, EVERYWHERE, element, null_mut()).unwrap_or(null_mut());
        let Some(list) = NonNull::new(list) else { return vec![] };
        // SAFETY: the array is ours from then on, and what is in it stays for as long as it does.
        unsafe {
            let list = CFRetained::from_raw(list);
            (0..list.count().min(1000)).map(|index| each(list.value_at_index(index))).collect()
        }
    }

    fn set<T>(self, property: AudioUnitPropertyID, scope: AudioUnitScope, element: u32, value: &T) -> i32 {
        // SAFETY: it reads no more than the size that it is told.
        unsafe { AudioUnitSetProperty(self.0, property, scope, element, value as *const T as *const c_void, size_of::<T>() as u32) }
    }
}

/// # Safety
/// Null, or a text of macOS.
unsafe fn text(text: *const CFString) -> String {
    unsafe { text.as_ref() }.map(|text| words(&text.to_string())).unwrap_or_default()
}

/// # Safety
/// Null, or a text of macOS that whoever asked for it has to let go of.
unsafe fn owned_text(text: *const CFString) -> String {
    NonNull::new(text.cast_mut()).map(|text| words(&unsafe { CFRetained::from_raw(text) }.to_string())).unwrap_or_default()
}

// ---------------------------------------------------------------- its settings

/// What is known about a knob, to write its values.
struct Dial {
    least: f64,
    most: f64,
    bent: bool, // its values do not lie evenly: high tones lie closer together. It is turned from 0 to 1, and macOS knows the way
    unit: String,
    whole: bool, // it goes in steps
    choices: Vec<String>,
    speaks: bool, // it writes its values itself
}

impl Dial {
    fn write(&self, value: f64) -> String {
        if let Some(choice) = self.choices.get((value - self.least).round() as usize) {
            return choice.clone();
        }
        // A room of 0.015 seconds is one of 15 milliseconds.
        let (value, unit) = if self.unit == "s" && value.abs() < 1.0 { (value * 1000.0, "ms") } else { (value, self.unit.as_str()) };
        let digits = if self.whole { 0 } else { [100.0, 10.0].iter().filter(|size| value.abs() < **size).count() };
        let number = format!("{value:.digits$}");
        let number = if number.bytes().any(|digit| (b'1'..=b'9').contains(&digit)) { number } else { "0".into() };
        with_unit(number, unit)
    }
}

/// How such a unit is written. The others are numbers without one.
fn unit_name(unit: AudioUnitParameterUnit) -> &'static str {
    match unit {
        AudioUnitParameterUnit::Percent | AudioUnitParameterUnit::EqualPowerCrossfade => "%",
        AudioUnitParameterUnit::Seconds => "s",
        AudioUnitParameterUnit::Milliseconds => "ms",
        AudioUnitParameterUnit::Hertz => "Hz",
        AudioUnitParameterUnit::Cents | AudioUnitParameterUnit::AbsoluteCents => "cents",
        AudioUnitParameterUnit::RelativeSemiTones => "semitones",
        AudioUnitParameterUnit::Octaves => "octaves",
        AudioUnitParameterUnit::Decibels => "dB",
        AudioUnitParameterUnit::Degrees | AudioUnitParameterUnit::Phase => "°",
        AudioUnitParameterUnit::Meters => "m",
        AudioUnitParameterUnit::BPM => "BPM",
        AudioUnitParameterUnit::Beats => "beats",
        AudioUnitParameterUnit::Ratio => ":1",
        _ => "",
    }
}

struct UnitDesk {
    unit: Unit,
    feed: &'static Feed,
    rate: u32,
    delay: usize,
    dials: HashMap<u32, Dial>,
    presets: Vec<(i32, String)>,
}

unsafe extern "C-unwind" fn changed(feed: NonNull<c_void>, _: AudioUnit, _: AudioUnitPropertyID, _: AudioUnitScope, _: AudioUnitElement) {
    unsafe { feed.cast::<Feed>().as_ref() }.fresh.store(true, Relaxed);
}

impl UnitDesk {
    fn latency(&self) -> usize {
        let (said, seconds) = self.unit.ask(kAudioUnitProperty_Latency, EVERYWHERE, 0, 0f64);
        self.feed.hears(said);
        seconds.filter(|seconds| (0.0..60.0).contains(seconds)).map_or(0, |seconds| (seconds * self.rate as f64).round() as usize)
    }

    /// Where a value lies on its way, from 0 to 1.
    fn place(&self, id: u32, value: f64) -> f64 {
        let at = AudioUnitParameter { mAudioUnit: self.unit.0, mParameterID: id, mScope: EVERYWHERE, mElement: 0 };
        // SAFETY: macOS asks the plug-in about the knob, and only calculates.
        unsafe { AUParameterValueToLinear(value as f32, NonNull::from(&at)) as f64 }
    }

    fn value(&self, id: u32, place: f64) -> f64 {
        let at = AudioUnitParameter { mAudioUnit: self.unit.0, mParameterID: id, mScope: EVERYWHERE, mElement: 0 };
        // SAFETY: as above.
        unsafe { AUParameterValueFromLinear(place as f32, NonNull::from(&at)) as f64 }
    }

    /// What it says about a knob. None: it is not to be shown.
    fn knob(&mut self, id: u32, groups: &mut HashMap<u32, String>) -> Option<Knob> {
        let empty = AudioUnitParameterInfo { name: [0; 52], unitName: null(), clumpID: 0, cfNameString: null(), unit: AudioUnitParameterUnit::Generic, minValue: 0.0, maxValue: 0.0, defaultValue: 0.0, flags: AudioUnitParameterOptions(0) };
        let info = self.unit.get(kAudioUnitProperty_ParameterInfo, EVERYWHERE, id, empty)?;
        let has = |flag| info.flags.contains(flag);
        // SAFETY: the texts are its own, or ours when it says so.
        let name = match (has(AudioUnitParameterOptions::Flag_HasCFNameString), has(AudioUnitParameterOptions::Flag_CFNameRelease)) {
            (true, true) => unsafe { owned_text(info.cfNameString) },
            (true, false) => unsafe { text(info.cfNameString) },
            _ => text_in(&info.name),
        };
        let (least, most, mut value) = (info.minValue as f64, info.maxValue as f64, 0f32);
        // SAFETY: it writes one number.
        let there = has(AudioUnitParameterOptions::Flag_IsReadable) && unsafe { AudioUnitGetParameter(self.unit.0, id, EVERYWHERE, 0, NonNull::from(&mut value)) } == 0;
        if !there || !(least.is_finite() && most.is_finite() && least < most) {
            return None;
        }
        let kept = |value: f32| if value.is_finite() { (value as f64).clamp(least, most) } else { least };
        let steps = match info.unit {
            AudioUnitParameterUnit::Boolean => 1,
            AudioUnitParameterUnit::Indexed => (most - least).round().clamp(1.0, 1e6) as u32,
            _ => 0,
        };
        if !self.dials.contains_key(&id) {
            let bent = steps == 0 && info.flags.0 & AudioUnitParameterOptions::Flag_DisplayMask.0 != 0 && self.place(id, least).abs() < 0.01 && (self.place(id, most) - 1.0).abs() < 0.01;
            // SAFETY: a text of its own.
            let unit = if info.unit == AudioUnitParameterUnit::CustomUnit { unsafe { text(info.unitName) } } else { unit_name(info.unit).into() };
            let mut choices = if steps > 0 { self.choices(id) } else { vec![] };
            if choices.is_empty() && info.unit == AudioUnitParameterUnit::Boolean {
                choices = ["Off", "On"].map(String::from).to_vec();
            }
            self.dials.insert(id, Dial { least, most, bent, unit, whole: steps > 0, choices, speaks: steps > 0 || has(AudioUnitParameterOptions::Flag_ValuesHaveStrings) });
        }
        let on_its_way = |value: f64| if self.dials[&id].bent { self.place(id, value).clamp(0.0, 1.0) } else { value };
        let (value, usual) = (kept(value), kept(info.defaultValue));
        let choices = if (1..64).contains(&steps) { (0..=steps).map(|step| self.text(id, least + step as f64)).collect() } else { vec![] };
        let group = if has(AudioUnitParameterOptions::Flag_HasClump) { groups.entry(info.clumpID).or_insert_with(|| self.group(info.clumpID)).clone() } else { String::new() };
        let shows = has(AudioUnitParameterOptions::Flag_MeterReadOnly) || !has(AudioUnitParameterOptions::Flag_IsWritable);
        Some(Knob { id, name, group, least: on_its_way(least), most: on_its_way(most), usual: on_its_way(usual), value: on_its_way(value), text: self.text(id, value), steps, choices, shows })
    }

    /// What its steps are called.
    fn choices(&self, id: u32) -> Vec<String> {
        // SAFETY: the array holds texts.
        self.unit.array(kAudioUnitProperty_ParameterValueStrings, id, |place| unsafe { text(place.cast()) })
    }

    /// The knob for the maker's own settings. The first choice is none of them.
    fn preset(&mut self) -> Option<Knob> {
        if self.presets.is_empty() {
            return None;
        }
        let now = self.unit.get(kAudioUnitProperty_PresentPreset, EVERYWHERE, 0, AUPreset { presetNumber: -1, presetName: null() });
        // SAFETY: the name is ours.
        let (number, name) = now.map(|now| (now.presetNumber, unsafe { owned_text(now.presetName) })).unwrap_or((-1, String::new()));
        // After a song was opened some only know the name.
        let value = self.presets.iter().position(|preset| preset.0 == number).or_else(|| self.presets.iter().position(|preset| preset.1 == name)).map_or(0, |at| at + 1);
        let choices: Vec<String> = std::iter::once("–".to_string()).chain(self.presets.iter().map(|preset| preset.1.clone())).collect();
        let (steps, text) = (self.presets.len() as u32, choices[value].clone());
        self.dials.insert(PRESETS, Dial { least: 0.0, most: steps as f64, bent: false, unit: String::new(), whole: true, choices: choices.clone(), speaks: true });
        Some(Knob { id: PRESETS, name: "Preset".into(), least: 0.0, most: steps as f64, value: value as f64, text, steps, choices, ..Knob::default() })
    }

    fn group(&self, id: u32) -> String {
        let asked = AudioUnitParameterNameInfo { inID: id, inDesiredLength: -1, outName: null() };
        self.unit.get(kAudioUnitProperty_ParameterClumpName, EVERYWHERE, 0, asked).map(|found| unsafe { owned_text(found.outName) }).unwrap_or_default()
    }
}

impl Desk for UnitDesk {
    fn delay(&self) -> usize {
        self.delay
    }

    fn knobs(&mut self) -> Vec<Knob> {
        let mut groups = HashMap::new();
        let knobs = self.unit.list(kAudioUnitProperty_ParameterList, EVERYWHERE, 0, 0u32);
        self.preset().into_iter().chain(knobs.into_iter().take(5000).filter_map(|id| self.knob(id, &mut groups))).collect()
    }

    fn text(&self, knob: u32, value: f64) -> String {
        let Some(dial) = self.dials.get(&knob) else { return format!("{value:.2}") };
        if dial.speaks && dial.choices.is_empty() {
            let mut value = value as f32;
            let asked = AudioUnitParameterStringFromValue { inParamID: knob, inValue: NonNull::from(&mut value), outString: null() };
            let said = self.unit.get(kAudioUnitProperty_ParameterStringFromValue, EVERYWHERE, 0, asked).map(|found| unsafe { owned_text(found.outString) });
            if let Some(said) = said.filter(|said| !said.is_empty()) {
                return said;
            }
        }
        dial.write(value)
    }

    fn turned(&mut self, knob: u32, value: f64) -> f64 {
        if knob == PRESETS && let Some((number, name)) = self.presets.get((value.round() as usize).wrapping_sub(1)) {
            let name = CFString::from_str(name);
            self.unit.set(kAudioUnitProperty_PresentPreset, EVERYWHERE, 0, &AUPreset { presetNumber: *number, presetName: CFRetained::as_ptr(&name).as_ptr() });
        }
        let Some(dial) = self.dials.get(&knob) else { return value };
        if dial.bent { self.value(knob, value.clamp(0.0, 1.0)) } else { value }.clamp(dial.least, dial.most)
    }

    /// In the form of a property list, as every program keeps them.
    fn save(&mut self) -> Option<Vec<u8>> {
        let settings: *mut CFPropertyList = self.unit.get(kAudioUnitProperty_ClassInfo, EVERYWHERE, 0, null_mut())?;
        // SAFETY: it is ours from then on.
        unsafe {
            let settings = CFRetained::from_raw(NonNull::new(settings)?);
            CFPropertyListCreateData(None, Some(&settings), CFPropertyListFormat::BinaryFormat_v1_0, 0, null_mut()).map(|data| data.to_vec())
        }
    }

    fn load(&mut self, state: &[u8]) -> bool {
        let data = CFData::from_bytes(state);
        // SAFETY: a property list is only read here, and the plug-in keeps what it wants of it.
        let settings = unsafe { CFPropertyListCreateWithData(None, Some(&data), 0, null_mut(), null_mut()) };
        settings.is_some_and(|settings| settings.downcast_ref::<CFDictionary>().is_some() && self.unit.set(kAudioUnitProperty_ClassInfo, EVERYWHERE, 0, &CFRetained::as_ptr(&settings)) == 0)
    }

    fn tick(&mut self) -> Wants {
        self.delay = self.latency();
        let fresh = self.feed.fresh.swap(false, Relaxed);
        if fresh {
            self.dials.clear();
        }
        Wants { again: false, fresh, gone: self.feed.gone.load(Relaxed) }
    }

    fn restart(&mut self) -> Result<(), Trouble> {
        // SAFETY: the other half stands still meanwhile.
        let said = unsafe {
            AudioUnitUninitialize(self.unit.0);
            AudioUnitInitialize(self.unit.0)
        };
        self.delay = self.latency();
        if said == 0 { Ok(()) } else { Err(("plug_not_started", format!("OSStatus {said}"))) }
    }
}

// ---------------------------------------------------------------- the sound

/// What a plug-in comes for while it works: the sound that goes in, and the place in the song. And what is known of it.
#[derive(Default)]
struct Feed {
    sides: [AtomicPtr<f32>; 2],
    frames: AtomicU32, // how many frames are there
    taken: AtomicU32,  // and how many of them it has
    beats: AtomicU64,  // these three are kept as the bits of a number
    tempo: AtomicU64,
    rate: AtomicU64,
    bar: AtomicU32,
    plays: AtomicBool,
    fresh: AtomicBool, // its knobs are others now
    gone: AtomicBool,  // the program that macOS ran it in fell
}

impl Feed {
    fn hears(&self, said: i32) {
        if said == kAudioComponentErr_InstanceInvalidated {
            self.gone.store(true, Relaxed);
        }
    }
}

fn number(place: &AtomicU64) -> f64 {
    f64::from_bits(place.load(Relaxed))
}

/// # Safety
/// Null, or a place for such a value.
unsafe fn put<T>(place: *mut T, value: T) {
    if !place.is_null() {
        unsafe { place.write(value) };
    }
}

unsafe extern "C-unwind" fn give(feed: NonNull<c_void>, _: NonNull<AudioUnitRenderActionFlags>, _: NonNull<AudioTimeStamp>, _: u32, frames: u32, into: *mut AudioBufferList) -> i32 {
    const NOTHING: i32 = -50; // paramErr
    if into.is_null() {
        return NOTHING;
    }
    // SAFETY: the feed stays for as long as this process, and the list has as many entries as it says.
    unsafe {
        let feed = feed.cast::<Feed>().as_ref();
        // It may come more than once for the same piece, and every time for the next part of it.
        let (from, there, wanted) = (feed.taken.fetch_add(frames, Relaxed) as usize, feed.frames.load(Relaxed) as usize, frames as usize);
        let (from, count) = (from.min(there), there.saturating_sub(from).min(wanted));
        let first = (&raw mut (*into).mBuffers).cast::<AudioBuffer>();
        for index in 0..(*into).mNumberBuffers.min(64) as usize {
            let (buffer, sound) = (&mut *first.add(index), feed.sides[index.min(1)].load(Relaxed));
            if sound.is_null() || buffer.mData.is_null() && count < wanted {
                return NOTHING;
            }
            let sound = sound.add(from);
            if buffer.mData.is_null() {
                buffer.mData = sound.cast(); // it looks at ours
            } else {
                let place = buffer.mData.cast::<f32>();
                std::ptr::copy(sound, place, count);
                std::ptr::write_bytes(place.add(count), 0, wanted - count);
            }
            buffer.mDataByteSize = frames * 4;
        }
    }
    0
}

unsafe extern "C-unwind" fn tell_beat(feed: *mut c_void, beat: *mut f64, tempo: *mut f64) -> i32 {
    unsafe {
        let feed = &*(feed as *const Feed);
        put(beat, number(&feed.beats));
        put(tempo, number(&feed.tempo));
    }
    0
}

unsafe extern "C-unwind" fn tell_bar(feed: *mut c_void, next: *mut u32, beats: *mut f32, of: *mut u32, bar: *mut f64) -> i32 {
    unsafe {
        let feed = &*(feed as *const Feed);
        let (now, long) = (number(&feed.beats), feed.bar.load(Relaxed).max(1) as f64);
        let rest = (now.ceil() - now) * 60.0 / number(&feed.tempo).max(1.0);
        put(next, (rest * number(&feed.rate)) as u32);
        put(beats, long as f32);
        put(of, 4);
        put(bar, (now / long).floor() * long);
    }
    0
}

unsafe extern "C-unwind" fn tell_state(feed: *mut c_void, plays: *mut u8, changed: *mut u8, at: *mut f64, loops: *mut u8, from: *mut f64, to: *mut f64) -> i32 {
    unsafe { tell_more(feed, plays, null_mut(), changed, at, loops, from, to) }
}

unsafe extern "C-unwind" fn tell_more(feed: *mut c_void, plays: *mut u8, records: *mut u8, changed: *mut u8, at: *mut f64, loops: *mut u8, from: *mut f64, to: *mut f64) -> i32 {
    unsafe {
        let feed = &*(feed as *const Feed);
        put(plays, feed.plays.load(Relaxed) as u8);
        put(at, (number(&feed.beats) * 60.0 / number(&feed.tempo).max(1.0) * number(&feed.rate)).round());
        [records, changed, loops].into_iter().for_each(|place| put(place, 0));
        [from, to].into_iter().for_each(|place| put(place, 0.0));
    }
    0
}

/// The list of the sides, as Core Audio wants it, with room for two.
#[repr(C)]
struct Sheet {
    count: u32,
    sides: [AudioBuffer; 2],
}

struct UnitSound {
    unit: Unit,
    feed: &'static Feed,
    input: Port,
    output: Port,
    rate: u32,
    time: u64,
}

impl Sound for UnitSound {
    fn run(&mut self, block: &mut Block, frames: usize, place: Place, turns: &[(u32, f64)]) -> bool {
        self.turn(turns);
        self.input.put(block, frames);
        let feed = self.feed;
        for (index, side) in feed.sides.iter().enumerate() {
            side.store(self.input.places[index.min(self.input.places.len() - 1)], Relaxed);
        }
        feed.frames.store(frames as u32, Relaxed);
        feed.taken.store(0, Relaxed);
        let beats = place.at.unwrap_or(0) as f64 / self.rate as f64 * place.tempo / 60.0;
        for (kept, value) in [(&feed.beats, beats), (&feed.tempo, place.tempo), (&feed.rate, self.rate as f64)] {
            kept.store(value.to_bits(), Relaxed);
        }
        feed.bar.store(place.beats, Relaxed);
        feed.plays.store(place.at.is_some(), Relaxed);
        let side = |index: usize| AudioBuffer { mNumberChannels: 1, mDataByteSize: frames as u32 * 4, mData: self.output.places.get(index).map_or(null_mut(), |place| place.cast()) };
        let mut sheet = Sheet { count: self.output.places.len() as u32, sides: [side(0), side(1)] };
        // SAFETY: numbers, for which zeros are fine.
        let mut time: AudioTimeStamp = unsafe { std::mem::zeroed() };
        (time.mSampleTime, time.mFlags) = (self.time as f64, AudioTimeStampFlags::SampleTimeValid);
        self.time += frames as u64;
        let mut flags = AudioUnitRenderActionFlags(0);
        // SAFETY: the sheet and what it points to have room for so many frames.
        let said = unsafe { AudioUnitRender(self.unit.0, &mut flags, NonNull::from(&time), 0, frames as u32, NonNull::from(&mut sheet).cast()) };
        if said != 0 {
            feed.hears(said);
            return false;
        }
        for (index, side) in block.iter_mut().enumerate() {
            // It may have put its sound somewhere else and only say where.
            let sound = sheet.sides[index.min(self.output.places.len() - 1)].mData as *const f32;
            if sound.is_null() {
                return false;
            }
            side[..frames].copy_from_slice(unsafe { std::slice::from_raw_parts(sound, frames) });
        }
        true
    }

    fn turn(&mut self, turns: &[(u32, f64)]) {
        for (knob, value) in turns {
            // SAFETY: a knob that it does not have is refused.
            unsafe { AudioUnitSetParameter(self.unit.0, *knob, EVERYWHERE, 0, *value as f32, 0) };
        }
    }

    fn stop(&mut self) {}

    fn start(&mut self) -> bool {
        self.input.clear();
        // SAFETY: it forgets the sound that it still had, such as an echo.
        unsafe { AudioUnitReset(self.unit.0, EVERYWHERE, 0) == 0 }
    }
}

#[cfg(test)]
mod tests {
    //! With the ones that come with macOS.
    use super::*;
    use std::f32::consts::TAU;

    const RATE: u32 = 48000;
    const LOW: &str = "aufx lpas appl";

    fn made(code: &str) -> Made {
        Library::open(Path::new(code)).and_then(|library| library.make(RATE, true)).unwrap_or_else(|error| panic!("{code}: {error:?}"))
    }

    fn tone(pitch: f32) -> Vec<f32> {
        (0..RATE).map(|frame| (frame as f32 * pitch / RATE as f32 * TAU).sin() * 0.5).collect()
    }

    /// What becomes of a sound, in pieces of any length, as a loop in the song cuts them.
    fn through(sound: &mut Box<dyn Sound>, input: &[f32], turns: &[(u32, f64)]) -> Vec<f32> {
        let mut out: Vec<f32> = vec![];
        for count in [MOST, 77, 300, MOST, 1].into_iter().cycle() {
            let (at, mut block) = (out.len(), [[0.0; MOST]; 2]);
            let piece = &input[at..input.len().min(at + count)];
            if piece.is_empty() {
                return out;
            }
            block.iter_mut().for_each(|side| side[..piece.len()].copy_from_slice(piece));
            assert!(sound.run(&mut block, piece.len(), Place { at: Some(at as i64), tempo: 120.0, beats: 4 }, if at == 0 { turns } else { &[] }));
            assert_eq!(block[0][..piece.len()], block[1][..piece.len()]);
            out.extend_from_slice(&block[0][..piece.len()]);
        }
        out
    }

    /// The knob for a frequency.
    fn pitch(desk: &mut Box<dyn Desk>) -> Knob {
        desk.knobs().into_iter().find(|knob| knob.text.ends_with(" Hz")).expect("a knob for the frequency")
    }

    /// How loud the second half is, when everything has settled.
    fn loud(sound: &[f32]) -> f32 {
        sound[sound.len() / 2..].iter().fold(0.0, |most, sample| most.max(sample.abs()))
    }

    #[test]
    fn those_of_apple_are_known_by_their_numbers() {
        let list = installed();
        println!("{list:?}");
        for wanted in [LOW, "aufx dely appl", "aufx greq appl", "aufx mrev appl"] {
            assert!(list.iter().any(|(code, _)| code == wanted), "{wanted}");
        }
        assert!(!list.iter().any(|(code, _)| code == NETWORK));
        let about = Library::open(Path::new(LOW)).ok().and_then(|library| library.list().pop()).expect("the low-pass");
        assert_eq!((about.code.as_str(), about.name.as_str(), about.maker.as_str(), about.does), (LOW, "AULowpass", "Apple", vec!["equalizer".to_string()]));
        for wrong in ["", "aufx", "aufx none nobd", "aufx lpas appl more", "aufx lpas שלוםםם", "aufx 00000000 00000000", "/tmp/x.component"] {
            assert_eq!(Library::open(Path::new(wrong)).err().map(|error| error.0), Some("plug_no_file"), "{wrong}");
        }
        // One whose numbers are not letters is written in another way, and found again.
        let odd = numbers(kAudioUnitType_Effect, 7, 0x2020_2020);
        assert_eq!(code(&odd), "aufx 00000007 20202020");
        assert_eq!(description(&code(&odd)).map(|about| code(&about)), Some(code(&odd)));
    }

    #[test]
    fn a_low_pass_does_what_its_knob_says() {
        let Made { mut desk, mut sound, sides } = made(LOW);
        println!("{:#?}", desk.knobs());
        assert_eq!((sides.inputs, sides.outputs, desk.delay()), (2, 2, 0));
        let knob = pitch(&mut desk);
        // Its way goes from the lowest to the highest, and low tones have as much room on it as high ones.
        assert_eq!((knob.least, knob.most, knob.steps, knob.shows), (0.0, 1.0, 0, false));
        let way: Vec<f64> = (0..=10).map(|step| desk.turned(knob.id, step as f64 / 10.0)).collect();
        println!("{way:?}");
        assert!(way.windows(2).all(|two| two[0] < two[1]) && way[0] < 20.0 && way[5] < 2000.0 && way[10] > 20000.0);
        assert!((0..=10).all(|step| desk.text(knob.id, way[step]).ends_with(" Hz")));
        let (low, high) = (tone(60.0), tone(5000.0));
        let at = desk.turned(knob.id, 0.5);
        for (input, least, most) in [(&low, 0.45, 0.55), (&high, 0.0, 0.05)] {
            let heard = loud(&through(&mut sound, input, &[(knob.id, at)]));
            assert!((least..most).contains(&heard), "{heard}");
        }
        sound.turn(&[(knob.id, way[10])]);
        let open = loud(&through(&mut sound, &high, &[]));
        assert!((0.45..0.55).contains(&open), "{open}");
        // Whoever turns it past its end comes to the end.
        assert_eq!((desk.turned(knob.id, -5.0), desk.turned(knob.id, 5.0)), (way[0], way[10]));
    }

    #[test]
    fn its_settings_go_out_and_come_back() {
        let Made { mut desk, mut sound, .. } = made(LOW);
        let knob = pitch(&mut desk);
        sound.turn(&[(knob.id, desk.turned(knob.id, 0.25))]);
        let turned = pitch(&mut desk);
        assert!((turned.value - 0.25).abs() < 1e-3 && turned.text != knob.text, "{turned:?}");
        let state = desk.save().expect("its settings");
        assert!(state.starts_with(b"bplist"));
        let Made { desk: mut other, .. } = made(LOW);
        assert!(other.load(&state));
        assert_eq!(other.knobs(), desk.knobs());
        for wrong in [&b""[..], b"no list of anything", &state[..state.len() / 2]] {
            assert!(!other.load(wrong));
        }
        assert_eq!(pitch(&mut other).text, turned.text);
        // Made for another plug-in.
        let _ = made("aufx dely appl").desk.save().map(|state| other.load(&state));
        assert_eq!(other.knobs().len(), desk.knobs().len());
    }

    #[test]
    fn every_piece_of_the_sound_comes_through() {
        // It leaves the sound as it is for as long as nobody turns anything.
        let Made { desk, mut sound, .. } = made("aufx pmeq appl");
        let input = tone(440.0);
        let out = through(&mut sound, &input, &[]);
        let wrong = input.iter().zip(&out[desk.delay()..]).map(|(one, two)| (one - two).abs()).fold(0.0, f32::max);
        assert!(wrong < 1e-3, "{wrong}");
        // After a new start nothing is left of what was before.
        let Made { mut sound, .. } = made("aufx dely appl");
        through(&mut sound, &input, &[]);
        sound.stop();
        assert!(sound.start());
        assert_eq!(loud(&through(&mut sound, &vec![0.0; RATE as usize], &[])), 0.0);
    }

    #[test]
    fn one_with_steps_names_them() {
        let Made { mut desk, .. } = made("aufx nbeq appl");
        let knobs = desk.knobs();
        println!("{:#?}", knobs.iter().take(24).collect::<Vec<_>>());
        let kind = knobs.iter().find(|knob| knob.id != PRESETS && knob.choices.len() > 3).expect("the kinds of filters");
        assert_eq!(kind.choices.len() as u32, kind.steps + 1);
        assert!(kind.choices.iter().all(|choice| choice.len() > 2), "{:?}", kind.choices);
        assert_eq!(kind.text, kind.choices[(kind.value - kind.least) as usize]);
        let switch = knobs.iter().find(|knob| knob.steps == 1).expect("a switch");
        assert_eq!((&switch.choices, switch.text == switch.choices[(switch.value - switch.least) as usize]), (&vec!["Off".to_string(), "On".into()], true));
    }

    #[test]
    fn the_settings_of_its_maker_are_chosen_by_name() {
        let Made { mut desk, .. } = made("aufx mrev appl");
        let knobs = desk.knobs();
        println!("{knobs:#?}");
        let (first, hall) = (&knobs[0], knobs[0].choices.iter().position(|name| name == "Large Hall").expect("a large hall"));
        assert_eq!((first.id, first.steps as usize, first.choices[0].as_str()), (PRESETS, first.choices.len() - 1, "–"));
        assert_eq!((desk.turned(PRESETS, hall as f64), desk.text(PRESETS, hall as f64).as_str()), (hall as f64, "Large Hall"));
        let after = desk.knobs();
        assert_eq!((after[0].value, after[0].text.as_str()), (hall as f64, "Large Hall"));
        assert!(after[1..].iter().zip(&knobs[1..]).any(|(one, two)| one.value != two.value));
        assert!(after.iter().any(|knob| knob.text.ends_with(" ms")) && !after.iter().any(|knob| knob.text == "0 s"));
        // The song keeps it. Whoever turns it to none, or to one that is not there, changes nothing.
        let Made { desk: mut other, .. } = made("aufx mrev appl");
        assert!(other.load(&desk.save().expect("its settings")));
        assert_eq!(other.knobs(), after);
        for nothing in [0.0, -3.0, 1000.0] {
            desk.turned(PRESETS, nothing);
        }
        assert_eq!(desk.knobs(), after);
    }

    #[test]
    fn the_sides_that_a_plug_in_can_work_with() {
        let able = |list: &[(i16, i16)], sides: (i16, i16)| can(&list.iter().map(|(into, out)| AUChannelInfo { inChannels: *into, outChannels: *out }).collect::<Vec<_>>(), sides.0, sides.1);
        for (list, fine, wrong) in [
            (&[][..], &[(1, 1), (2, 2)][..], &[(1, 2)][..]),
            (&[(-1, -1)], &[(1, 1), (2, 2)], &[(1, 2)]),
            (&[(-1, -2)], &[(1, 2), (2, 1), (2, 2)], &[]),
            (&[(1, 1), (1, 2)], &[(1, 1), (1, 2)], &[(2, 2), (2, 1)]),
            (&[(-1, 2)], &[(1, 2), (2, 2)], &[(1, 1)]),
            (&[(-8, 2)], &[(1, 2), (2, 2)], &[(2, 1)]),
            (&[(4, 4)], &[], &[(1, 1), (2, 2)]),
        ] {
            assert!(fine.iter().all(|sides| able(list, *sides)) && !wrong.iter().any(|sides| able(list, *sides)), "{list:?}");
        }
    }
}
