//! Plug-ins of other makers, as the process sees them that runs them. The studio itself never loads one: a plug-in
//! is a program of a stranger, and when it falls it takes its process with it, but not a recording.

use crate::plug::{About, Kind, Knob};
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
    pub gone: bool,  // it is not there any more: macOS ran it in a program of its own, and that one fell
}

/// The half of a plug-in that is spoken to: its settings.
pub trait Desk {
    /// How many frames later the sound comes out.
    fn delay(&self) -> usize;
    fn knobs(&mut self) -> Vec<Knob>;
    /// How it writes such a value.
    fn text(&self, knob: u32, value: f64) -> String;
    /// Somebody turned a knob. Gives back the value that the other half gets for it, with the sound.
    fn turned(&mut self, knob: u32, value: f64) -> f64;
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
#[derive(Clone, Copy)]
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
    #[cfg(target_os = "macos")]
    Au(crate::au::Library),
}

impl Library {
    pub fn open(kind: Kind, path: &Path) -> Result<Self, Trouble> {
        Ok(match kind {
            Kind::Clap => Library::Clap(crate::clap::Library::open(path)?),
            Kind::Vst3 => Library::Vst3(crate::vst3::Library::open(path)?),
            #[cfg(target_os = "macos")]
            Kind::Au => Library::Au(crate::au::Library::open(path)?),
            #[cfg(not(target_os = "macos"))]
            Kind::Au => return trouble("plug_only_mac"),
        })
    }

    pub fn list(&self) -> Vec<About> {
        match self {
            Library::Clap(library) => library.list(),
            Library::Vst3(library) => library.list(),
            #[cfg(target_os = "macos")]
            Library::Au(library) => library.list(),
        }
    }

    /// Makes one of them ready to work. The process that did it ends before its library is closed.
    pub fn make(&self, code: &str, rate: u32, offline: bool) -> Result<Made, Trouble> {
        match self {
            Library::Clap(library) => library.make(code, rate, offline),
            Library::Vst3(library) => library.make(code, rate, offline),
            #[cfg(target_os = "macos")]
            Library::Au(library) => library.make(rate, offline),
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

/// The unit is a text of its own, which some plug-ins write behind the number as well.
pub fn with_unit(text: String, unit: &str) -> String {
    if unit.is_empty() || text.contains(unit) { text } else { format!("{text} {unit}") }
}

// ---------------------------------------------------------------- the file

/// The system that a library was made for, and the number which that system has for the processor.
#[cfg(not(target_os = "macos"))]
fn made_for(file: &mut std::fs::File) -> Option<(&'static str, u16)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut read = |from: u64| {
        let mut bytes = [0; 20];
        file.seek(SeekFrom::Start(from)).and_then(|_| file.read_exact(&mut bytes)).ok().map(|_| bytes)
    };
    let number = |low: u8, high: u8| u16::from_le_bytes([low, high]);
    match read(0)? {
        [0x7F, b'E', b'L', b'F', .., low, high] => Some(("linux", number(low, high))),
        // Those of a Mac begin with one of these two numbers.
        [0xCF, 0xFA, 0xED, 0xFE, ..] | [0xCA, 0xFE, 0xBA, 0xBE, ..] => Some(("macos", 0)),
        // At 60 stands where the second header begins, which says it.
        [b'M', b'Z', ..] => match read(60).and_then(|[a, b, c, d, ..]| read(u32::from_le_bytes([a, b, c, d]).into()))? {
            [b'P', b'E', 0, 0, low, high, ..] => Some(("windows", number(low, high))),
            _ => None,
        },
        _ => None,
    }
}

/// The program part of a plug-in's file, which is never closed again.
pub struct Module(*mut c_void);

impl Module {
    /// Linux and Windows: the library itself.
    #[cfg(not(target_os = "macos"))]
    pub fn open(path: &Path) -> Result<Self, Trouble> {
        let Ok(mut file) = std::fs::File::open(path) else { return trouble("plug_no_file") };
        let ours = match (std::env::consts::OS, std::env::consts::ARCH) {
            ("windows", "aarch64") => ("windows", 0xAA64),
            ("windows", _) => ("windows", 0x8664),
            (system, "aarch64") => (system, 183),
            (system, _) => (system, 62),
        };
        match made_for(&mut file) {
            None => trouble("plug_not_loaded"),
            Some(computer) if computer != ours => trouble("plug_other_computer"),
            Some(_) => Module::load(path),
        }
    }

    #[cfg(target_os = "linux")]
    fn load(path: &Path) -> Result<Self, Trouble> {
        use std::os::unix::ffi::OsStrExt;
        let name = std::ffi::CString::new(path.as_os_str().as_bytes()).map_err(|_| ("plug_no_file", String::new()))?;
        // SAFETY: loading runs the code of the plug-in. That is what this process is for.
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() { Err(("plug_not_loaded", unsafe { text_at(libc::dlerror()) })) } else { Ok(Module(handle)) }
    }

    #[cfg(target_os = "linux")]
    pub fn find(&self, name: &CStr) -> *mut c_void {
        unsafe { libc::dlsym(self.0, name.as_ptr()) }
    }

    #[cfg(windows)]
    fn load(path: &Path) -> Result<Self, Trouble> {
        use std::os::windows::ffi::OsStrExt;
        use windows_sys::Win32::System::LibraryLoader::{LOAD_WITH_ALTERED_SEARCH_PATH, LoadLibraryExW};
        let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: loading runs the code of the plug-in. That is what this process is for. Other libraries that it needs are
        // looked for beside it first, as its maker expects.
        let handle = unsafe { LoadLibraryExW(name.as_ptr(), std::ptr::null_mut(), LOAD_WITH_ALTERED_SEARCH_PATH) };
        if handle.is_null() { Err(("plug_not_loaded", words(&std::io::Error::last_os_error().to_string()))) } else { Ok(Module(handle)) }
    }

    #[cfg(windows)]
    pub fn find(&self, name: &CStr) -> *mut c_void {
        use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
        unsafe { GetProcAddress(self.0, name.as_ptr().cast()) }.map_or(std::ptr::null_mut(), |place| place as *mut c_void)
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

/// The sound of the plug-ins and the clock of the KORG come before other work, but after the sound card's own. A Mac
/// wakes any other thread that waits when it suits it: up to 150 ms late, by what was measured.
pub fn come_first(rate: u32) {
    #[cfg(target_os = "linux")]
    crate::linux::come_first(60);
    #[cfg(target_os = "macos")]
    let _ = audio_thread_priority::promote_current_thread_to_real_time(MOST as u32, rate);
    #[cfg(windows)]
    crate::win::come_first();
    let _ = rate;
}
