//! Plug-ins of the CLAP kind: https://github.com/free-audio/clap.
//!
//! CLAP knows two threads. The settings are only touched by the main one. The sound is worked on by one other at a
//! time, and whoever stops and starts it counts as that one meanwhile.

use crate::foreign::{Block, Desk, MOST, Made, Module, Place, Port, Sides, Sound, Trouble, Wants, text_at, text_in, trouble};
use crate::plug::{About, Knob};
use clap_sys::audio_buffer::clap_audio_buffer;
use clap_sys::entry::clap_plugin_entry;
use clap_sys::events::*;
use clap_sys::ext::audio_ports::{CLAP_EXT_AUDIO_PORTS, clap_audio_port_info, clap_host_audio_ports, clap_plugin_audio_ports};
use clap_sys::ext::latency::{CLAP_EXT_LATENCY, clap_host_latency, clap_plugin_latency};
use clap_sys::ext::log::{CLAP_EXT_LOG, clap_host_log};
use clap_sys::ext::params::*;
use clap_sys::ext::render::{CLAP_EXT_RENDER, CLAP_RENDER_OFFLINE, clap_plugin_render};
use clap_sys::ext::state::{CLAP_EXT_STATE, clap_host_state, clap_plugin_state};
use clap_sys::ext::thread_check::{CLAP_EXT_THREAD_CHECK, clap_host_thread_check};
use clap_sys::factory::plugin_factory::{CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory};
use clap_sys::fixedpoint::{CLAP_BEATTIME_FACTOR, CLAP_SECTIME_FACTOR};
use clap_sys::host::clap_host;
use clap_sys::plugin::{clap_plugin, clap_plugin_descriptor};
use clap_sys::process::{CLAP_PROCESS_ERROR, clap_process};
use clap_sys::stream::{clap_istream, clap_ostream};
use clap_sys::version::{CLAP_VERSION, clap_version_is_compatible};
use std::cell::Cell;
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};
use std::path::Path;
use std::ptr::null;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::thread::ThreadId;

/// Calls a function of the plug-in, if it has one there.
macro_rules! call {
    ($table:expr, $name:ident $(, $given:expr)*) => {
        // SAFETY: the tables are the plug-in's own and stay until the process ends.
        unsafe { (*$table).$name.map(|function| function($($given),*)) }
    };
}

// ---------------------------------------------------------------- what a plug-in may ask of the studio

#[derive(Default)]
struct Asked {
    again: AtomicBool,
    call: AtomicBool,
    fresh: AtomicBool,
}

static MAIN: OnceLock<ThreadId> = OnceLock::new();
thread_local! { static WORKS: Cell<bool> = const { Cell::new(false) } }

/// Whatever is done inside is done as the thread that works on the sound.
fn as_sound<T>(work: impl FnOnce() -> T) -> T {
    let before = WORKS.replace(true);
    let result = work();
    WORKS.set(before);
    result
}

unsafe fn asked<'a>(host: *const clap_host) -> &'a Asked {
    unsafe { &*((*host).host_data as *const Asked) }
}

unsafe extern "C" fn wants_restart(host: *const clap_host) {
    unsafe { asked(host) }.again.store(true, Relaxed);
}
unsafe extern "C" fn wants_process(_: *const clap_host) {} // it is always called
unsafe extern "C" fn wants_call(host: *const clap_host) {
    unsafe { asked(host) }.call.store(true, Relaxed);
}
unsafe extern "C" fn rescan(host: *const clap_host, _: clap_param_rescan_flags) {
    unsafe { asked(host) }.fresh.store(true, Relaxed);
}
unsafe extern "C" fn clear(_: *const clap_host, _: u32, _: clap_param_clear_flags) {}
unsafe extern "C" fn wants_flush(_: *const clap_host) {}
unsafe extern "C" fn dirty(_: *const clap_host) {}
unsafe extern "C" fn delay_changed(host: *const clap_host) {
    // It may only say so while it is being started. One that says so at another time is started again.
    unsafe { asked(host) }.again.store(true, Relaxed);
}
unsafe extern "C" fn log(_: *const clap_host, _: i32, _: *const c_char) {}
unsafe extern "C" fn is_main(_: *const clap_host) -> bool {
    !WORKS.get() && MAIN.get() == Some(&std::thread::current().id())
}
unsafe extern "C" fn is_sound(_: *const clap_host) -> bool {
    WORKS.get()
}
unsafe extern "C" fn can_change(_: *const clap_host, _: u32) -> bool {
    false
}
unsafe extern "C" fn ports_changed(_: *const clap_host, _: u32) {}

static PARAMS: clap_host_params = clap_host_params { rescan: Some(rescan), clear: Some(clear), request_flush: Some(wants_flush) };
static STATE: clap_host_state = clap_host_state { mark_dirty: Some(dirty) };
static LATENCY: clap_host_latency = clap_host_latency { changed: Some(delay_changed) };
static LOG: clap_host_log = clap_host_log { log: Some(log) };
static THREADS: clap_host_thread_check = clap_host_thread_check { is_main_thread: Some(is_main), is_audio_thread: Some(is_sound) };
static PORTS: clap_host_audio_ports = clap_host_audio_ports { is_rescan_flag_supported: Some(can_change), rescan: Some(ports_changed) };

unsafe extern "C" fn extension(_: *const clap_host, id: *const c_char) -> *const c_void {
    let id = unsafe { CStr::from_ptr(id) };
    let known: [(&CStr, *const c_void); 6] = [
        (CLAP_EXT_PARAMS, &raw const PARAMS as _),
        (CLAP_EXT_STATE, &raw const STATE as _),
        (CLAP_EXT_LATENCY, &raw const LATENCY as _),
        (CLAP_EXT_LOG, &raw const LOG as _),
        (CLAP_EXT_THREAD_CHECK, &raw const THREADS as _),
        (CLAP_EXT_AUDIO_PORTS, &raw const PORTS as _),
    ];
    known.iter().find(|(name, _)| *name == id).map_or(null(), |(_, table)| *table)
}

fn host() -> (&'static clap_host, &'static Asked) {
    let asked: &'static Asked = Box::leak(Box::default());
    let host = clap_host {
        clap_version: CLAP_VERSION,
        host_data: asked as *const Asked as *mut c_void,
        name: c"GeekNet Recording Studio".as_ptr(),
        vendor: c"GeekNet".as_ptr(),
        url: c"https://github.com/calltech513971754-glitch/GeekNet-Studio".as_ptr(),
        version: c"1".as_ptr(),
        get_extension: Some(extension),
        request_restart: Some(wants_restart),
        request_process: Some(wants_process),
        request_callback: Some(wants_call),
    };
    (Box::leak(Box::new(host)), asked)
}

// ---------------------------------------------------------------- the file

pub struct Library {
    factory: *const clap_plugin_factory,
}

impl Library {
    pub fn open(path: &Path) -> Result<Self, Trouble> {
        use std::os::unix::ffi::OsStrExt;
        let _ = MAIN.set(std::thread::current().id());
        let module = Module::open(path)?;
        let entry = module.find(c"clap_entry") as *const clap_plugin_entry;
        if entry.is_null() || !clap_version_is_compatible(unsafe { (*entry).clap_version }) {
            return trouble("plug_not_loaded");
        }
        let place = CString::new(path.as_os_str().as_bytes()).map_err(|_| ("plug_no_file", String::new()))?;
        if call!(entry, init, place.as_ptr()) != Some(true) {
            return trouble("plug_not_loaded");
        }
        let factory = call!(entry, get_factory, CLAP_PLUGIN_FACTORY_ID.as_ptr()).unwrap_or(null()) as *const clap_plugin_factory;
        if factory.is_null() { trouble("plug_not_loaded") } else { Ok(Library { factory }) }
    }

    pub fn list(&self) -> Vec<About> {
        let count = call!(self.factory, get_plugin_count, self.factory).unwrap_or(0).min(2000);
        (0..count)
            .filter_map(|index| {
                let about: *const clap_plugin_descriptor = call!(self.factory, get_plugin_descriptor, self.factory, index)?;
                if about.is_null() {
                    return None;
                }
                // SAFETY: the texts belong to the library, and the list of what it does ends with a null.
                unsafe {
                    let (about, mut does) = (&*about, vec![]);
                    while !about.features.is_null() && does.len() < 40 && !(*about.features.add(does.len())).is_null() {
                        does.push(text_at(*about.features.add(does.len())));
                    }
                    let code = text_at(about.id);
                    (!code.is_empty()).then(|| About { code, name: text_at(about.name), maker: text_at(about.vendor), version: text_at(about.version), does })
                }
            })
            .collect()
    }

    pub fn make(&self, code: &str, rate: u32, offline: bool) -> Result<Made, Trouble> {
        let (host, asked) = host();
        let id = CString::new(code).map_err(|_| ("plug_not_there", String::new()))?;
        let plugin = call!(self.factory, create_plugin, self.factory, host, id.as_ptr()).unwrap_or(null());
        if plugin.is_null() {
            return trouble("plug_not_there");
        }
        if call!(plugin, init, plugin) != Some(true) {
            return trouble("plug_not_started");
        }
        let part = |id: &CStr| call!(plugin, get_extension, plugin, id.as_ptr()).unwrap_or(null());
        let (inputs, outputs) = (ports(plugin, part(CLAP_EXT_AUDIO_PORTS) as _, true), ports(plugin, part(CLAP_EXT_AUDIO_PORTS) as _, false));
        let main = |ports: &(Vec<u32>, usize)| ports.0.get(ports.1).copied().unwrap_or(0);
        let sides = Sides { inputs: main(&inputs), outputs: main(&outputs) }.checked()?;
        let render = part(CLAP_EXT_RENDER) as *const clap_plugin_render;
        if offline && !render.is_null() {
            call!(render, set, plugin, CLAP_RENDER_OFFLINE);
        }
        let mut desk = ClapDesk { plugin, asked, rate, params: part(CLAP_EXT_PARAMS) as _, state: part(CLAP_EXT_STATE) as _, latency: part(CLAP_EXT_LATENCY) as _, delay: 0, squeezed: HashMap::new() };
        desk.activate()?;
        asked.again.store(false, Relaxed);
        let port = |ports: &(Vec<u32>, usize)| ports.0.iter().map(|channels| Port::new(*channels as usize)).collect::<Vec<_>>();
        let mut sound = ClapSound { plugin, params: desk.params, rate, time: 0, started: false, inputs: port(&inputs), outputs: port(&outputs), main: [inputs.1, outputs.1], buffers: Default::default(), events: Vec::with_capacity(64) };
        sound.buffers = [&mut sound.inputs, &mut sound.outputs].map(|ports| {
            ports.iter_mut().map(|port| clap_audio_buffer { data32: port.places.as_mut_ptr(), data64: std::ptr::null_mut(), channel_count: port.places.len() as u32, latency: 0, constant_mask: 0 }).collect()
        });
        if !sound.start() {
            return trouble("plug_not_started");
        }
        Ok(Made { desk: Box::new(desk), sound: Box::new(sound), sides })
    }
}

/// The channels of every input or output, and which of them is the main one.
fn ports(plugin: *const clap_plugin, table: *const clap_plugin_audio_ports, input: bool) -> (Vec<u32>, usize) {
    if table.is_null() {
        return (vec![], 0);
    }
    let count = call!(table, count, plugin, input).unwrap_or(0).min(64);
    // SAFETY: numbers and texts, for which zeros are fine.
    let infos: Vec<clap_audio_port_info> = (0..count)
        .map(|index| {
            let mut info = unsafe { std::mem::zeroed() };
            call!(table, get, plugin, index, input, &mut info);
            info
        })
        .collect();
    let main = infos.iter().position(|info| info.flags & clap_sys::ext::audio_ports::CLAP_AUDIO_PORT_IS_MAIN != 0).unwrap_or(0);
    (infos.iter().map(|info| info.channel_count.min(64)).collect(), main)
}

// ---------------------------------------------------------------- its settings

/// The choices of a knob that lie between two whole numbers, and how far above its place each of them is surely meant:
/// whoever rounds down must not come out one too low.
struct Squeezed {
    choices: Vec<String>,
    above: f64,
    most: f64,
}

struct ClapDesk {
    plugin: *const clap_plugin,
    asked: &'static Asked,
    rate: u32,
    params: *const clap_plugin_params,
    state: *const clap_plugin_state,
    latency: *const clap_plugin_latency,
    delay: usize,
    squeezed: HashMap<u32, Squeezed>,
}

impl ClapDesk {
    /// CLAP has a whole number for each choice. Some plug-ins squeeze all of them between 0 and 1 instead, and only what
    /// they write about the places between tells how many there are. None: it is a switch.
    fn squeezed(&self, info: &clap_param_info) -> Option<Squeezed> {
        let (least, most) = (info.min_value, info.max_value);
        let text = |part: f64| self.text(info.id, (least + (most - least) * part).min(most));
        if [text(0.0), text(1.0)].contains(&text(0.5)) {
            return None;
        }
        let mut choices: Vec<String> = (0..=256).map(|step| text(step as f64 / 256.0)).collect();
        choices.dedup();
        let (steps, above) = ((choices.len() - 1) as f64, 0.01 / (choices.len() - 1) as f64);
        if choices.len() > 64 || choices.iter().enumerate().any(|(step, choice)| text(step as f64 / steps + above) != *choice) {
            choices.clear(); // too many to choose from, and it can be turned like any other
        }
        Some(Squeezed { choices, above: above * (most - least), most })
    }

    /// The value for which the plug-in takes the choice that is meant.
    fn surely(&self, knob: u32, value: f64) -> f64 {
        self.squeezed.get(&knob).filter(|squeezed| !squeezed.choices.is_empty()).map_or(value, |squeezed| (value + squeezed.above).min(squeezed.most))
    }

    fn activate(&mut self) -> Result<(), Trouble> {
        if call!(self.plugin, activate, self.plugin, self.rate as f64, 1, MOST as u32) != Some(true) {
            return trouble("plug_not_started");
        }
        self.delay = self.latency();
        Ok(())
    }

    fn latency(&self) -> usize {
        if self.latency.is_null() { 0 } else { call!(self.latency, get, self.plugin).unwrap_or(0) as usize }
    }
}

impl Desk for ClapDesk {
    fn delay(&self) -> usize {
        self.delay
    }

    fn knobs(&mut self) -> Vec<Knob> {
        if self.params.is_null() {
            return vec![];
        }
        let count = call!(self.params, count, self.plugin).unwrap_or(0).min(5000);
        (0..count)
            .filter_map(|index| {
                // SAFETY: numbers and texts, for which zeros are fine.
                let mut info: clap_param_info = unsafe { std::mem::zeroed() };
                let there = call!(self.params, get_info, self.plugin, index, &mut info) == Some(true);
                if !there || info.flags & CLAP_PARAM_IS_HIDDEN != 0 || !(info.min_value..=info.max_value).contains(&info.default_value) {
                    return None;
                }
                let mut steps = if info.flags & (CLAP_PARAM_IS_STEPPED | CLAP_PARAM_IS_ENUM) != 0 { (info.max_value - info.min_value).round().clamp(0.0, 1e6) as u32 } else { 0 };
                if steps == 1 && !self.squeezed.contains_key(&info.id) && let Some(squeezed) = self.squeezed(&info) {
                    self.squeezed.insert(info.id, squeezed);
                }
                let choices = match self.squeezed.get(&info.id) {
                    Some(squeezed) => {
                        steps = squeezed.choices.len().saturating_sub(1) as u32;
                        squeezed.choices.clone()
                    }
                    None if (1..64).contains(&steps) => (0..=steps).map(|step| self.text(info.id, info.min_value + step as f64)).collect(),
                    None => vec![],
                };
                let mut value = 0.0;
                if call!(self.params, get_value, self.plugin, info.id, &mut value) != Some(true) || !value.is_finite() {
                    return None;
                }
                Some(Knob {
                    id: info.id,
                    name: text_in(&info.name),
                    group: text_in(&info.module).trim_matches('/').into(),
                    least: info.min_value,
                    most: info.max_value,
                    usual: info.default_value,
                    value,
                    text: self.text(info.id, self.surely(info.id, value)),
                    steps,
                    choices,
                    shows: info.flags & CLAP_PARAM_IS_READONLY != 0,
                })
            })
            .collect()
    }

    fn text(&self, knob: u32, value: f64) -> String {
        let mut text = [0; 256];
        let there = !self.params.is_null() && call!(self.params, value_to_text, self.plugin, knob, value, text.as_mut_ptr(), text.len() as u32) == Some(true);
        if there { text_in(&text) } else { format!("{value:.2}") }
    }

    fn turned(&mut self, knob: u32, value: f64) -> f64 {
        self.surely(knob, value)
    }

    fn save(&mut self) -> Option<Vec<u8>> {
        unsafe extern "C" fn write(stream: *const clap_ostream, data: *const c_void, size: u64) -> i64 {
            // SAFETY: the plug-in gives back the stream it got, and data of this size.
            unsafe { (*((*stream).ctx as *mut Vec<u8>)).extend_from_slice(std::slice::from_raw_parts(data as *const u8, size as usize)) };
            size as i64
        }
        if self.state.is_null() {
            return None;
        }
        let mut data: Vec<u8> = vec![];
        let stream = clap_ostream { ctx: &raw mut data as *mut c_void, write: Some(write) };
        (call!(self.state, save, self.plugin, &stream) == Some(true)).then_some(data)
    }

    fn load(&mut self, state: &[u8]) -> bool {
        unsafe extern "C" fn read(stream: *const clap_istream, place: *mut c_void, size: u64) -> i64 {
            // SAFETY: the plug-in gives back the stream it got, and a place of this size.
            unsafe {
                let left = &mut *((*stream).ctx as *mut &[u8]);
                let count = left.len().min(size as usize);
                std::ptr::copy_nonoverlapping(left.as_ptr(), place as *mut u8, count);
                *left = &left[count..];
                count as i64
            }
        }
        let mut left = state;
        let stream = clap_istream { ctx: &raw mut left as *mut c_void, read: Some(read) };
        !self.state.is_null() && call!(self.state, load, self.plugin, &stream) == Some(true)
    }

    fn tick(&mut self) -> Wants {
        if self.asked.call.swap(false, Relaxed) {
            call!(self.plugin, on_main_thread, self.plugin);
        }
        // The rule is that it changes only while the plug-in is started. Some have a new one while they work.
        self.delay = self.latency();
        Wants { again: self.asked.again.swap(false, Relaxed), fresh: self.asked.fresh.swap(false, Relaxed), gone: false }
    }

    fn restart(&mut self) -> Result<(), Trouble> {
        call!(self.plugin, deactivate, self.plugin);
        let result = self.activate();
        self.asked.again.store(false, Relaxed);
        result
    }
}

// ---------------------------------------------------------------- the sound

struct ClapSound {
    plugin: *const clap_plugin,
    params: *const clap_plugin_params,
    rate: u32,
    time: i64,
    started: bool,
    inputs: Vec<Port>,
    outputs: Vec<Port>,
    main: [usize; 2],
    buffers: [Vec<clap_audio_buffer>; 2],
    events: Vec<clap_event_param_value>,
}

// SAFETY: this half is only used by one thread at a time, as CLAP wants it.
unsafe impl Send for ClapSound {}

unsafe fn events<'a>(list: *const clap_input_events) -> &'a Vec<clap_event_param_value> {
    unsafe { &*((*list).ctx as *const Vec<clap_event_param_value>) }
}
unsafe extern "C" fn count_events(list: *const clap_input_events) -> u32 {
    unsafe { events(list) }.len() as u32
}
unsafe extern "C" fn get_event(list: *const clap_input_events, index: u32) -> *const clap_event_header {
    unsafe { events(list) }.get(index as usize).map_or(null(), |event| &event.header)
}
unsafe extern "C" fn push_event(_: *const clap_output_events, _: *const clap_event_header) -> bool {
    true // what it plays or shows by itself is not recorded
}
static NOTHING_OUT: clap_output_events = clap_output_events { ctx: std::ptr::null_mut(), try_push: Some(push_event) };

impl ClapSound {
    fn events(&mut self, turns: &[(u32, f64)]) -> clap_input_events {
        self.events.clear();
        self.events.extend(turns.iter().map(|(id, value)| clap_event_param_value {
            header: clap_event_header { size: size_of::<clap_event_param_value>() as u32, time: 0, space_id: CLAP_CORE_EVENT_SPACE_ID, type_: CLAP_EVENT_PARAM_VALUE, flags: 0 },
            param_id: *id,
            cookie: std::ptr::null_mut(),
            note_id: -1,
            port_index: -1,
            channel: -1,
            key: -1,
            value: *value,
        }));
        clap_input_events { ctx: &raw mut self.events as *mut c_void, size: Some(count_events), get: Some(get_event) }
    }
}

impl Sound for ClapSound {
    fn run(&mut self, block: &mut Block, frames: usize, place: Place, turns: &[(u32, f64)]) -> bool {
        if !self.started {
            return false;
        }
        let [input, output] = self.main;
        self.inputs[input].put(block, frames);
        let events = self.events(turns);
        let seconds = place.at.unwrap_or(0) as f64 / self.rate as f64;
        let beats = seconds * place.tempo / 60.0;
        let bar = (beats / place.beats.max(1) as f64).floor();
        let transport = clap_event_transport {
            header: clap_event_header { size: size_of::<clap_event_transport>() as u32, time: 0, space_id: CLAP_CORE_EVENT_SPACE_ID, type_: CLAP_EVENT_TRANSPORT, flags: 0 },
            flags: CLAP_TRANSPORT_HAS_TEMPO | CLAP_TRANSPORT_HAS_BEATS_TIMELINE | CLAP_TRANSPORT_HAS_SECONDS_TIMELINE | CLAP_TRANSPORT_HAS_TIME_SIGNATURE | if place.at.is_some() { CLAP_TRANSPORT_IS_PLAYING } else { 0 },
            song_pos_beats: (beats * CLAP_BEATTIME_FACTOR as f64) as i64,
            song_pos_seconds: (seconds * CLAP_SECTIME_FACTOR as f64) as i64,
            tempo: place.tempo,
            tempo_inc: 0.0,
            loop_start_beats: 0,
            loop_end_beats: 0,
            loop_start_seconds: 0,
            loop_end_seconds: 0,
            bar_start: (bar * place.beats.max(1) as f64 * CLAP_BEATTIME_FACTOR as f64) as i64,
            bar_number: bar as i32,
            tsig_num: place.beats.max(1) as u16,
            tsig_denom: 4,
        };
        let process = clap_process {
            steady_time: self.time,
            frames_count: frames as u32,
            transport: &transport,
            audio_inputs: self.buffers[0].as_ptr(),
            audio_outputs: self.buffers[1].as_mut_ptr(),
            audio_inputs_count: self.buffers[0].len() as u32,
            audio_outputs_count: self.buffers[1].len() as u32,
            in_events: &events,
            out_events: &NOTHING_OUT,
        };
        self.time += frames as i64;
        let said = as_sound(|| call!(self.plugin, process, self.plugin, &process));
        if said.is_none_or(|said| said == CLAP_PROCESS_ERROR) {
            return false;
        }
        self.outputs[output].take(block, frames);
        true
    }

    fn turn(&mut self, turns: &[(u32, f64)]) {
        let events = self.events(turns);
        if !self.params.is_null() {
            as_sound(|| call!(self.params, flush, self.plugin, &events, &NOTHING_OUT));
        }
    }

    fn stop(&mut self) {
        if self.started {
            as_sound(|| call!(self.plugin, stop_processing, self.plugin));
            self.started = false;
        }
    }

    fn start(&mut self) -> bool {
        self.inputs.iter_mut().for_each(Port::clear);
        self.started = self.started || as_sound(|| call!(self.plugin, start_processing, self.plugin)) == Some(true);
        self.started
    }
}
