//! Plug-ins for the tests of the studio, of the CLAP kind. They do what no plug-in should do, whenever a test wants it:
//! one changes its delay, falls, hangs or gives back nonsense when a knob is turned, one falls as soon as it is made, and
//! one has its delay only after it has worked for a moment, and tells nobody.
//! Nothing of this is a part of the studio.

use clap_sys::events::{CLAP_CORE_EVENT_SPACE_ID, CLAP_EVENT_PARAM_VALUE, clap_event_param_value, clap_input_events};
use clap_sys::ext::audio_ports::{CLAP_AUDIO_PORT_IS_MAIN, CLAP_EXT_AUDIO_PORTS, clap_audio_port_info, clap_plugin_audio_ports};
use clap_sys::ext::latency::{CLAP_EXT_LATENCY, clap_plugin_latency};
use clap_sys::ext::params::{CLAP_EXT_PARAMS, CLAP_PARAM_IS_ENUM, CLAP_PARAM_IS_STEPPED, clap_param_info, clap_plugin_params};
use clap_sys::ext::state::{CLAP_EXT_STATE, clap_plugin_state};
use clap_sys::entry::clap_plugin_entry;
use clap_sys::factory::plugin_factory::{CLAP_PLUGIN_FACTORY_ID, clap_plugin_factory};
use clap_sys::host::clap_host;
use clap_sys::plugin::{clap_plugin, clap_plugin_descriptor};
use clap_sys::process::{CLAP_PROCESS_CONTINUE, clap_process, clap_process_status};
use clap_sys::stream::{clap_istream, clap_ostream};
use clap_sys::version::CLAP_VERSION;
use std::ffi::{CStr, c_char, c_void};
use std::ptr::{null, null_mut};

/// Name, least, most and usual value. The ones with whole numbers have steps.
const KNOBS: [(&str, f64, f64, f64, bool); 6] =
    [("Gain", -60.0, 12.0, 0.0, false), ("Delay", 0.0, 9600.0, 0.0, true), ("Trouble", 0.0, 5.0, 0.0, true), ("Follow", 0.0, 1.0, 0.0, true), ("Twice", -60.0, 12.0, 0.0, false), ("Shape", 0.0, 1.0, 0.0, true)];
/// So many shapes lie between 0 and 1, as in some real ones, although each should have a whole number.
const SHAPES: f32 = 23.0;
fn shape(value: f64) -> f32 {
    (value as f32 * (SHAPES - 1.0)).trunc()
}
const TROUBLES: [&str; 6] = ["None", "Falls", "Hangs", "Nonsense", "Falls later", "Slow at first"];

struct Gain {
    host: *const clap_host,
    channels: usize,
    values: [f64; 6],
    line: Vec<Vec<f32>>,
    at: usize,
    worked: usize, // frames, since it was made
    late: bool,    // its delay comes while it works
}

unsafe fn gain<'a>(plugin: *const clap_plugin) -> &'a mut Gain {
    unsafe { &mut *((*plugin).plugin_data as *mut Gain) }
}

impl Gain {
    fn set(&mut self, id: u32, value: f64) {
        let Some(place) = self.values.get_mut(id as usize) else { return };
        *place = if id == 5 { (shape(value) / (SHAPES - 1.0)) as f64 } else { value };
        if id == 1 {
            // The delay changes only when it is started again.
            unsafe { (*self.host).request_restart.expect("every host has it")(self.host) };
        }
        if id == 0 {
            self.values[4] = (value * 2.0).clamp(-60.0, 12.0); // one knob moves another
        }
    }

    unsafe fn hear(&mut self, events: *const clap_input_events) {
        unsafe {
            for index in 0..(*events).size.expect("it has a size")(events) {
                let event = (*events).get.expect("it has events")(events, index);
                if ((*event).space_id, (*event).type_) == (CLAP_CORE_EVENT_SPACE_ID, CLAP_EVENT_PARAM_VALUE) {
                    let event = event as *const clap_event_param_value;
                    self.set((*event).param_id, (*event).value);
                }
            }
        }
    }
}

unsafe extern "C" {
    fn puts(text: *const c_char) -> i32;
    fn perror(text: *const c_char);
    fn fflush(file: *mut c_void) -> i32;
}

/// It prints as real ones do, which are written in C.
unsafe extern "C" fn init(_: *const clap_plugin) -> bool {
    unsafe {
        puts(c"a plug-in that talks to a screen nobody sees".as_ptr());
        perror(c"and complains there too".as_ptr());
        fflush(null_mut());
    }
    true
}

unsafe extern "C" fn destroy(plugin: *const clap_plugin) {
    unsafe {
        drop(Box::from_raw((*plugin).plugin_data as *mut Gain));
        drop(Box::from_raw(plugin as *mut clap_plugin));
    }
}

unsafe extern "C" fn activate(plugin: *const clap_plugin, _: f64, _: u32, _: u32) -> bool {
    let gain = unsafe { gain(plugin) };
    (gain.line, gain.at) = (vec![vec![0.0; if gain.late { 0 } else { gain.values[1] as usize }]; gain.channels], 0);
    true
}

unsafe extern "C" fn nothing(_: *const clap_plugin) {}
unsafe extern "C" fn yes(_: *const clap_plugin) -> bool {
    true
}

unsafe extern "C" fn process(plugin: *const clap_plugin, process: *const clap_process) -> clap_process_status {
    unsafe {
        let (gain, process) = (gain(plugin), &*process);
        gain.hear(process.in_events);
        gain.worked += process.frames_count as usize;
        if gain.late && gain.worked >= 1500 && gain.line[0].len() != gain.values[1] as usize {
            (gain.line, gain.at) = (vec![vec![0.0; gain.values[1] as usize]; gain.channels], 0);
        }
        match gain.values[2] as u32 {
            1 => std::process::abort(),
            4 if gain.worked > 24000 => std::process::abort(),
            2 => loop {
                std::hint::spin_loop();
            },
            5 if gain.worked < 1500 => std::thread::sleep(std::time::Duration::from_millis(200)),
            _ => {}
        }
        let amplitude = if gain.values[2] == 3.0 { f32::NAN } else { 10f32.powf(gain.values[0] as f32 / 20.0) };
        let (input, output) = (&*process.audio_inputs, &*process.audio_outputs);
        for index in 0..process.frames_count as usize {
            for channel in 0..gain.channels {
                let mut sample = *(*input.data32.add(channel)).add(index);
                if gain.values[3] >= 1.0 && !process.transport.is_null() {
                    // The place in the song, as a sound.
                    let transport = &*process.transport;
                    let plays = transport.flags & clap_sys::events::CLAP_TRANSPORT_IS_PLAYING != 0;
                    sample = if plays { (transport.song_pos_seconds as f64 / clap_sys::fixedpoint::CLAP_SECTIME_FACTOR as f64) as f32 / 100.0 + index as f32 / 4_800_000.0 } else { -0.5 };
                }
                if let Some(line) = gain.line.get_mut(channel).filter(|line| !line.is_empty()) {
                    std::mem::swap(&mut line[gain.at], &mut sample);
                }
                *(*output.data32.add(channel)).add(index) = sample * amplitude;
            }
            gain.at = (gain.at + 1) % gain.line[0].len().max(1);
        }
    }
    CLAP_PROCESS_CONTINUE
}

fn write(text: &str, place: *mut c_char, most: usize) {
    for (index, byte) in text.bytes().take(most - 1).chain([0]).enumerate() {
        unsafe { *place.add(index) = byte as c_char };
    }
}

unsafe extern "C" fn one(_: *const clap_plugin, _: bool) -> u32 {
    1
}
unsafe extern "C" fn port(plugin: *const clap_plugin, _: u32, _: bool, info: *mut clap_audio_port_info) -> bool {
    unsafe {
        let channels = gain(plugin).channels as u32;
        *info = clap_audio_port_info { id: 0, name: [0; 256], flags: CLAP_AUDIO_PORT_IS_MAIN, channel_count: channels, port_type: null(), in_place_pair: clap_sys::id::CLAP_INVALID_ID };
    }
    true
}

unsafe extern "C" fn latency(plugin: *const clap_plugin) -> u32 {
    unsafe { gain(plugin) }.line[0].len() as u32
}

unsafe extern "C" fn count(_: *const clap_plugin) -> u32 {
    KNOBS.len() as u32
}
unsafe extern "C" fn info(_: *const clap_plugin, index: u32, info: *mut clap_param_info) -> bool {
    let (name, least, most, usual, steps) = KNOBS[index as usize];
    unsafe {
        *info = std::mem::zeroed();
        ((*info).id, (*info).min_value, (*info).max_value, (*info).default_value) = (index, least, most, usual);
        (*info).flags = if name == "Trouble" { CLAP_PARAM_IS_STEPPED | CLAP_PARAM_IS_ENUM } else if steps { CLAP_PARAM_IS_STEPPED } else { 0 };
        write(name, (*info).name.as_mut_ptr(), 256);
        write(if index < 2 { "Sound" } else { "Tests/More" }, (*info).module.as_mut_ptr(), 1024);
    }
    true
}
unsafe extern "C" fn value(plugin: *const clap_plugin, id: u32, out: *mut f64) -> bool {
    unsafe { *out = gain(plugin).values[id as usize] };
    true
}
unsafe extern "C" fn as_text(_: *const clap_plugin, id: u32, value: f64, out: *mut c_char, most: u32) -> bool {
    let text = match id {
        0 | 4 => format!("{value:.1} dB"),
        1 => format!("{value:.0} samples"),
        2 => TROUBLES[value as usize % TROUBLES.len()].into(),
        5 => format!("Shape {}", shape(value)),
        _ => if value >= 1.0 { "On" } else { "Off" }.into(),
    };
    write(&text, out, most as usize);
    true
}
unsafe extern "C" fn from_text(_: *const clap_plugin, _: u32, _: *const c_char, _: *mut f64) -> bool {
    false
}
unsafe extern "C" fn flush(plugin: *const clap_plugin, events: *const clap_input_events, _: *const clap_sys::events::clap_output_events) {
    unsafe { gain(plugin).hear(events) };
}

unsafe extern "C" fn save(plugin: *const clap_plugin, stream: *const clap_ostream) -> bool {
    let bytes: Vec<u8> = unsafe { gain(plugin) }.values.iter().flat_map(|value| value.to_le_bytes()).collect();
    bytes.iter().all(|byte| unsafe { (*stream).write.expect("it can be written")(stream, byte as *const u8 as *const c_void, 1) } == 1)
}
unsafe extern "C" fn load(plugin: *const clap_plugin, stream: *const clap_istream) -> bool {
    let mut bytes = [0u8; 8 * KNOBS.len()];
    for byte in &mut bytes {
        if unsafe { (*stream).read.expect("it can be read")(stream, byte as *mut u8 as *mut c_void, 1) } != 1 {
            return false;
        }
    }
    let gain = unsafe { gain(plugin) };
    let before = gain.values[1];
    for (value, bytes) in gain.values.iter_mut().zip(bytes.chunks_exact(8)) {
        *value = f64::from_le_bytes(bytes.try_into().expect("eight of them"));
    }
    if gain.values[1] != before {
        unsafe { (*gain.host).request_restart.expect("every host has it")(gain.host) };
    }
    true
}

static PORTS: clap_plugin_audio_ports = clap_plugin_audio_ports { count: Some(one), get: Some(port) };
static LATENCY: clap_plugin_latency = clap_plugin_latency { get: Some(latency) };
static PARAMS: clap_plugin_params = clap_plugin_params { count: Some(count), get_info: Some(info), get_value: Some(value), value_to_text: Some(as_text), text_to_value: Some(from_text), flush: Some(flush) };
static STATE: clap_plugin_state = clap_plugin_state { save: Some(save), load: Some(load) };

unsafe extern "C" fn extension(_: *const clap_plugin, id: *const c_char) -> *const c_void {
    let id = unsafe { CStr::from_ptr(id) };
    if id == CLAP_EXT_AUDIO_PORTS {
        &raw const PORTS as *const c_void
    } else if id == CLAP_EXT_LATENCY {
        &raw const LATENCY as *const c_void
    } else if id == CLAP_EXT_PARAMS {
        &raw const PARAMS as *const c_void
    } else if id == CLAP_EXT_STATE {
        &raw const STATE as *const c_void
    } else {
        null()
    }
}

struct Shared<T>(T);
// SAFETY: nothing in them changes.
unsafe impl<T> Sync for Shared<T> {}

const fn about(id: &'static CStr, name: &'static CStr) -> clap_plugin_descriptor {
    let none = c"".as_ptr();
    clap_plugin_descriptor { clap_version: CLAP_VERSION, id: id.as_ptr(), name: name.as_ptr(), vendor: c"GeekNet tests".as_ptr(), url: none, manual_url: none, support_url: none, version: c"1.0".as_ptr(), description: none, features: &raw const FEATURES.0 as *const *const c_char }
}
static FEATURES: Shared<[*const c_char; 3]> = Shared([c"audio-effect".as_ptr(), c"utility".as_ptr(), null()]);
static ABOUT: Shared<[clap_plugin_descriptor; 4]> =
    Shared([about(c"geeknet.test.gain", c"Test gain"), about(c"geeknet.test.falls", c"Test that falls"), about(c"geeknet.test.mono", c"Test with one side"), about(c"geeknet.test.late", c"Test that is late")]);

unsafe extern "C" fn how_many(_: *const clap_plugin_factory) -> u32 {
    ABOUT.0.len() as u32
}
unsafe extern "C" fn which(_: *const clap_plugin_factory, index: u32) -> *const clap_plugin_descriptor {
    &raw const ABOUT.0[index as usize]
}
unsafe extern "C" fn create(_: *const clap_plugin_factory, host: *const clap_host, id: *const c_char) -> *const clap_plugin {
    let Some(at) = ABOUT.0.iter().position(|about| unsafe { CStr::from_ptr(about.id) == CStr::from_ptr(id) }) else { return null() };
    if at == 1 {
        std::process::abort();
    }
    let data = Box::new(Gain { host, channels: if at == 2 { 1 } else { 2 }, values: KNOBS.map(|knob| knob.3), line: vec![vec![]; 2], at: 0, worked: 0, late: at == 3 });
    Box::into_raw(Box::new(clap_plugin {
        desc: &raw const ABOUT.0[at],
        plugin_data: Box::into_raw(data) as *mut c_void,
        init: Some(init),
        destroy: Some(destroy),
        activate: Some(activate),
        deactivate: Some(nothing),
        start_processing: Some(yes),
        stop_processing: Some(nothing),
        reset: Some(nothing),
        process: Some(process),
        get_extension: Some(extension),
        on_main_thread: Some(nothing),
    }))
}
static FACTORY: clap_plugin_factory = clap_plugin_factory { get_plugin_count: Some(how_many), get_plugin_descriptor: Some(which), create_plugin: Some(create) };

unsafe extern "C" fn begin(_: *const c_char) -> bool {
    true
}
unsafe extern "C" fn end() {}
unsafe extern "C" fn factory(id: *const c_char) -> *const c_void {
    if unsafe { CStr::from_ptr(id) } == CLAP_PLUGIN_FACTORY_ID { &raw const FACTORY as *const c_void } else { null_mut::<c_void>() }
}

#[unsafe(no_mangle)]
#[allow(non_upper_case_globals)]
pub static clap_entry: clap_plugin_entry = clap_plugin_entry { clap_version: CLAP_VERSION, init: Some(begin), deinit: Some(end), get_factory: Some(factory) };
