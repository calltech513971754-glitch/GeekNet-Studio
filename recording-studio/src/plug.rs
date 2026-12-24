//! Plug-ins of other makers, as the process sees them that runs them. The studio itself never loads one: a plug-in
//! is a program of a stranger, and when it falls it takes its process with it, but not a recording.
//!
//! Two open kinds are known, CLAP and VST3, both under the MIT licence. Nothing is known about what a plug-in costs or
//! who may use it: whoever installs one has to have the right to.

use serde::{Deserialize, Serialize};
use std::ffi::{CStr, c_void};
use std::path::Path;

/// The longest piece that a plug-in gets at once.
pub const MOST: usize = 512;
pub type Block = [[f32; MOST]; 2];
/// What went wrong, in a word that the pages know, and what the computer said about it.
pub type Trouble = (&'static str, String);

pub fn trouble<T>(word: &'static str) -> Result<T, Trouble> {
    Err((word, String::new()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Clap,
    Vst3,
}

/// One plug-in of a file, as it describes itself.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct About {
    pub code: String, // its own number, which stays the same on every computer
    pub name: String,
    pub maker: String,
    pub version: String,
    pub does: Vec<String>, // in the words of its kind: compressor, reverb
}

/// One of its settings.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Knob {
    pub id: u32,
    pub name: String,
    pub group: String,
    pub least: f64,
    pub most: f64,
    pub usual: f64,
    pub value: f64,
    pub text: String,  // the value as the plug-in writes it
    pub steps: u32,    // how many steps there are from the least to the most. 0: everything between them
    pub choices: Vec<String>, // what each step is called, when there are few
    pub shows: bool,   // it only shows something and cannot be turned
}

/// Where in the song a block lies.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Place {
    pub at: Option<i64>, // None: the song stands still
    pub tempo: f64,
    pub beats: u32,
}

/// What a plug-in asked for since the last time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Wants {
    pub again: bool, // to be stopped and started, because its delay changes
    pub fresh: bool, // to have its knobs read again
}

/// The half of a plug-in that is spoken to: its settings.
pub trait Desk {
    /// How many frames later the sound comes out.
    fn delay(&self) -> usize;
    fn knobs(&mut self) -> Vec<Knob>;
    /// How it writes such a value.
    fn text(&self, knob: u32, value: f64) -> String;
    /// Somebody turned a knob. The other half gets it too, with the sound.
    fn turned(&mut self, knob: u32, value: f64);
    /// All of its settings, in its own form.
    fn save(&mut self) -> Option<Vec<u8>>;
    fn load(&mut self, state: &[u8]) -> bool;
    /// Called many times a second.
    fn tick(&mut self) -> Wants;
    /// While the other half stands still.
    fn restart(&mut self) -> Result<(), Trouble>;
}

/// The half that works on the sound.
pub trait Sound: Send {
    /// Works on the block. turns: knobs that were turned since the last one. False: it could not.
    fn run(&mut self, block: &mut Block, frames: usize, place: Place, turns: &[(u32, f64)]) -> bool;
    /// Takes in what was turned, when there is no sound to work on.
    fn turn(&mut self, turns: &[(u32, f64)]);
    fn stop(&mut self);
    fn start(&mut self) -> bool;
}

/// How many channels its main input and output have.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sides {
    pub inputs: u32,
    pub outputs: u32,
}

impl Sides {
    /// It has to take in a sound and give one back, with one side or two.
    pub fn checked(self) -> Result<Self, Trouble> {
        match (self.inputs, self.outputs) {
            (0, _) | (_, 0) => trouble("plug_no_sound"),
            (1 | 2, 1 | 2) => Ok(self),
            _ => trouble("plug_too_many_sides"),
        }
    }
}

pub struct Made {
    pub desk: Box<dyn Desk>,
    pub sound: Box<dyn Sound>,
    pub sides: Sides,
}

/// A file with plug-ins in it.
pub enum Library {
    Clap(crate::clap::Library),
    Vst3(crate::vst3::Library),
}

impl Library {
    pub fn open(kind: Kind, path: &Path) -> Result<Self, Trouble> {
        Ok(match kind {
            Kind::Clap => Library::Clap(crate::clap::Library::open(path)?),
            Kind::Vst3 => Library::Vst3(crate::vst3::Library::open(path)?),
        })
    }

    pub fn list(&self) -> Vec<About> {
        match self {
            Library::Clap(library) => library.list(),
            Library::Vst3(library) => library.list(),
        }
    }

    /// Makes one of them ready to work. The process that did it ends before its library is closed.
    pub fn make(&self, code: &str, rate: u32, offline: bool) -> Result<Made, Trouble> {
        match self {
            Library::Clap(library) => library.make(code, rate, offline),
            Library::Vst3(library) => library.make(code, rate, offline),
        }
    }
}

/// Channels of one input or output, where a plug-in finds them.
pub struct Port {
    samples: Vec<Vec<f32>>,
    pub places: Vec<*mut f32>,
}

// SAFETY: the places are of its own samples, which stay where they are.
unsafe impl Send for Port {}

impl Port {
    pub fn new(channels: usize) -> Self {
        let mut samples = vec![vec![0.0; MOST]; channels];
        let places = samples.iter_mut().map(|channel| channel.as_mut_ptr()).collect();
        Port { samples, places }
    }

    pub fn clear(&mut self) {
        self.samples.iter_mut().for_each(|channel| channel.fill(0.0));
    }

    /// A plug-in with one side gets both as one.
    pub fn put(&mut self, block: &Block, frames: usize) {
        match self.samples.as_mut_slice() {
            [one] => one[..frames].iter_mut().zip(block[0].iter().zip(&block[1])).for_each(|(place, (left, right))| *place = (left + right) * 0.5),
            sides => sides.iter_mut().zip(block).for_each(|(place, side)| place[..frames].copy_from_slice(&side[..frames])),
        }
    }

    pub fn take(&self, block: &mut Block, frames: usize) {
        for (number, side) in block.iter_mut().enumerate() {
            side[..frames].copy_from_slice(&self.samples[number.min(self.samples.len() - 1)][..frames]);
        }
    }
}

/// Text of a plug-in: it may be anything, and too long.
pub fn words(text: &str) -> String {
    text.chars().filter(|letter| !letter.is_control()).take(120).collect::<String>().trim().into()
}

/// # Safety
/// Null, or a text that ends with a zero.
pub unsafe fn text_at(place: *const std::ffi::c_char) -> String {
    if place.is_null() { String::new() } else { words(&unsafe { CStr::from_ptr(place) }.to_string_lossy()) }
}

/// The same for a field of fixed size, which may be full.
pub fn text_in(field: &[std::ffi::c_char]) -> String {
    let bytes: Vec<u8> = field.iter().take_while(|byte| **byte != 0).map(|byte| *byte as u8).collect();
    words(&String::from_utf8_lossy(&bytes))
}

// ---------------------------------------------------------------- the file

/// The program part of a plug-in's file, which is never closed again.
pub struct Module(*mut c_void);

impl Module {
    /// Linux: the library itself.
    #[cfg(not(target_os = "macos"))]
    pub fn open(path: &Path) -> Result<Self, Trouble> {
        use std::io::Read;
        use std::os::unix::ffi::OsStrExt;
        // Made for another kind of processor: bytes 18 and 19 of the file say which.
        let mut head = [0; 20];
        if std::fs::File::open(path).and_then(|mut file| file.read_exact(&mut head)).is_err() || &head[..4] != b"\x7FELF" {
            return trouble("plug_no_file");
        }
        let ours = if cfg!(target_arch = "aarch64") { 183 } else { 62 };
        if u16::from_le_bytes([head[18], head[19]]) != ours {
            return trouble("plug_other_computer");
        }
        let name = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|_| ("plug_no_file", String::new()))?;
        // SAFETY: loading runs the code of the plug-in. That is what this process is for.
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() {
            return Err(("plug_not_loaded", unsafe { text_at(libc::dlerror()) }));
        }
        Ok(Module(handle))
    }

    #[cfg(not(target_os = "macos"))]
    pub fn find(&self, name: &CStr) -> *mut c_void {
        unsafe { libc::dlsym(self.0, name.as_ptr()) }
    }

    /// A Mac: a bundle, a folder that the system itself looks through.
    #[cfg(target_os = "macos")]
    pub fn open(path: &Path) -> Result<Self, Trouble> {
        use std::os::unix::ffi::OsStrExt;
        let bytes = path.as_os_str().as_bytes();
        if !path.exists() {
            return trouble("plug_no_file");
        }
        // SAFETY: loading runs the code of the plug-in. That is what this process is for.
        unsafe {
            let place = mac::CFURLCreateFromFileSystemRepresentation(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize, path.is_dir() as u8);
            let bundle = if place.is_null() { std::ptr::null_mut() } else { mac::CFBundleCreate(std::ptr::null(), place) };
            if bundle.is_null() {
                return trouble("plug_not_loaded");
            }
            let mut error = std::ptr::null_mut();
            if mac::CFBundleLoadExecutableAndReturnError(bundle, &mut error) == 0 {
                // NSExecutableArchitectureMismatchError
                let other = !error.is_null() && mac::CFErrorGetCode(error) == 3585;
                return trouble(if other { "plug_other_computer" } else { "plug_not_loaded" });
            }
            Ok(Module(bundle))
        }
    }

    #[cfg(target_os = "macos")]
    pub fn find(&self, name: &CStr) -> *mut c_void {
        let bytes = name.to_bytes();
        unsafe {
            let name = mac::CFStringCreateWithBytes(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize, 0x0800_0100, 0);
            let function = mac::CFBundleGetFunctionPointerForName(self.0, name);
            if function.is_null() { mac::CFBundleGetDataPointerForName(self.0, name) } else { function }
        }
    }

    /// What the plug-in is given to know itself by.
    pub fn handle(&self) -> *mut c_void {
        self.0
    }
}

/// The few functions of a Mac that are needed here.
#[cfg(target_os = "macos")]
pub mod mac {
    use std::ffi::c_void;
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        pub fn CFURLCreateFromFileSystemRepresentation(allocator: *const c_void, bytes: *const u8, length: isize, folder: u8) -> *const c_void;
        pub fn CFBundleCreate(allocator: *const c_void, place: *const c_void) -> *mut c_void;
        pub fn CFBundleLoadExecutableAndReturnError(bundle: *mut c_void, error: *mut *mut c_void) -> u8;
        pub fn CFErrorGetCode(error: *mut c_void) -> isize;
        pub fn CFStringCreateWithBytes(allocator: *const c_void, bytes: *const u8, length: isize, encoding: u32, external: u8) -> *const c_void;
        pub fn CFBundleGetFunctionPointerForName(bundle: *mut c_void, name: *const c_void) -> *mut c_void;
        pub fn CFBundleGetDataPointerForName(bundle: *mut c_void, name: *const c_void) -> *mut c_void;
        pub fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, after_one: u8) -> i32;
        pub static kCFRunLoopDefaultMode: *const c_void;
    }
}

/// The sound of the plug-ins comes before other work, but after the sound card's own.
pub fn come_first(rate: u32) {
    #[cfg(target_os = "linux")]
    crate::linux::come_first(60);
    #[cfg(target_os = "macos")]
    let _ = audio_thread_priority::promote_current_thread_to_real_time(MOST as u32, rate);
    let _ = rate;
}
