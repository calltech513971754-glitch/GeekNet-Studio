//! Plug-ins of the VST3 kind: https://steinbergmedia.github.io/vst3_dev_portal. VST is a registered trademark of
//! Steinberg Media Technologies GmbH.
//!
//! Such a plug-in has two parts, one that works on the sound and one that knows the settings, and sometimes both are
//! one. The studio carries between them what they have to tell each other.

use crate::disk::hex;
use crate::foreign::{Block, Desk, MOST, Made, Module, Place, Port, Sides, Sound, Trouble, Wants, text_in, trouble, with_unit, words};
use crate::plug::{About, Knob};
use ::vst3::Steinberg::Vst::IAttributeList_::AttrID;
use ::vst3::Steinberg::Vst::BusDirections_::{kInput, kOutput};
use ::vst3::Steinberg::Vst::MediaTypes_::{kAudio, kEvent};
use ::vst3::Steinberg::Vst::ParameterInfo_::ParameterFlags_::{kIsBypass, kIsHidden, kIsReadOnly};
use ::vst3::Steinberg::Vst::ProcessContext_::StatesAndFlags_::*;
use ::vst3::Steinberg::Vst::ProcessModes_::{kOffline, kRealtime};
use ::vst3::Steinberg::Vst::RestartFlags_::{kIoChanged, kLatencyChanged, kReloadComponent};
use ::vst3::Steinberg::Vst::SymbolicSampleSizes_::kSample32;
use ::vst3::Steinberg::Vst::*;
use ::vst3::Steinberg::*;
use ::vst3::{Class, ComPtr, ComWrapper, Interface};
use std::cell::{Cell, RefCell, UnsafeCell};
use std::collections::HashMap;
use std::ffi::{CStr, c_void};
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::atomic::{AtomicI32, Ordering::Relaxed};

fn fine(result: tresult) -> bool {
    result == kResultOk
}

/// Texts are UTF-16, at most 128 of them.
fn wide(text: &[TChar]) -> String {
    let end = text.iter().position(|unit| *unit == 0).unwrap_or(text.len());
    words(&String::from_utf16_lossy(&text[..end].iter().map(|unit| *unit as u16).collect::<Vec<_>>()))
}

// ---------------------------------------------------------------- what a plug-in may ask of the studio

struct Host;

impl Class for Host {
    type Interfaces = (IHostApplication,);
}

impl IHostApplicationTrait for Host {
    unsafe fn getName(&self, name: *mut String128) -> tresult {
        let mut text = [0 as TChar; 128];
        text.iter_mut().zip("GeekNet Recording Studio".encode_utf16()).for_each(|(place, unit)| *place = unit as TChar);
        unsafe { *name = text };
        kResultOk
    }

    /// The two parts of a plug-in talk to each other with messages, which the studio makes.
    unsafe fn createInstance(&self, _: *mut TUID, kind: *mut TUID, made: *mut *mut c_void) -> tresult {
        let kind = ::vst3::com_scrape_types::Guid::from(unsafe { *kind }.map(|byte| byte as u8));
        unsafe {
            if kind == IMessage::IID {
                let message = Message { id: RefCell::default(), attributes: ComWrapper::new(Attributes::default()) };
                *made = ComWrapper::new(message).to_com_ptr::<IMessage>().map_or(null_mut(), |pointer| pointer.into_raw() as *mut c_void);
            } else if kind == IAttributeList::IID {
                *made = ComWrapper::new(Attributes::default()).to_com_ptr::<IAttributeList>().map_or(null_mut(), |pointer| pointer.into_raw() as *mut c_void);
            } else {
                *made = null_mut();
                return kNoInterface;
            }
        }
        kResultOk
    }
}

struct Message {
    id: RefCell<std::ffi::CString>,
    attributes: ComWrapper<Attributes>,
}

impl Class for Message {
    type Interfaces = (IMessage,);
}

impl IMessageTrait for Message {
    unsafe fn getMessageID(&self) -> FIDString {
        self.id.borrow().as_ptr()
    }

    unsafe fn setMessageID(&self, id: FIDString) {
        if !id.is_null() {
            *self.id.borrow_mut() = unsafe { CStr::from_ptr(id) }.to_owned();
        }
    }

    /// It belongs to the message, so it is not counted.
    unsafe fn getAttributes(&self) -> *mut IAttributeList {
        self.attributes.as_com_ref::<IAttributeList>().map_or(null_mut(), |list| list.as_ptr())
    }
}

enum Value {
    Whole(i64),
    Real(f64),
    Text(Vec<TChar>),
    Data(Box<[u8]>),
}

#[derive(Default)]
struct Attributes(RefCell<HashMap<Vec<u8>, Value>>);

impl Class for Attributes {
    type Interfaces = (IAttributeList,);
}

impl Attributes {
    fn set(&self, id: AttrID, value: Value) -> tresult {
        if id.is_null() {
            return kInvalidArgument;
        }
        self.0.borrow_mut().insert(unsafe { CStr::from_ptr(id) }.to_bytes().to_vec(), value);
        kResultOk
    }

    fn get(&self, id: AttrID, give: impl FnOnce(&Value) -> bool) -> tresult {
        if id.is_null() {
            return kInvalidArgument;
        }
        let values = self.0.borrow();
        let there = values.get(unsafe { CStr::from_ptr(id) }.to_bytes()).is_some_and(give);
        if there { kResultOk } else { kResultFalse }
    }
}

// SAFETY: the plug-in gives places that are as large as it says.
impl IAttributeListTrait for Attributes {
    unsafe fn setInt(&self, id: AttrID, value: int64) -> tresult {
        self.set(id, Value::Whole(value))
    }
    unsafe fn getInt(&self, id: AttrID, value: *mut int64) -> tresult {
        self.get(id, |known| if let Value::Whole(number) = known { unsafe { *value = *number }; true } else { false })
    }
    unsafe fn setFloat(&self, id: AttrID, value: f64) -> tresult {
        self.set(id, Value::Real(value))
    }
    unsafe fn getFloat(&self, id: AttrID, value: *mut f64) -> tresult {
        self.get(id, |known| if let Value::Real(number) = known { unsafe { *value = *number }; true } else { false })
    }
    unsafe fn setString(&self, id: AttrID, string: *const TChar) -> tresult {
        let mut text = vec![];
        while !string.is_null() && text.len() < 1 << 20 {
            match unsafe { *string.add(text.len()) } {
                0 => break,
                unit => text.push(unit),
            }
        }
        text.push(0);
        self.set(id, Value::Text(text))
    }
    unsafe fn getString(&self, id: AttrID, string: *mut TChar, size: uint32) -> tresult {
        self.get(id, |known| {
            let Value::Text(text) = known else { return false };
            let count = text.len().min(size as usize / size_of::<TChar>());
            if count > 0 {
                unsafe {
                    std::ptr::copy_nonoverlapping(text.as_ptr(), string, count);
                    *string.add(count - 1) = 0;
                }
            }
            true
        })
    }
    unsafe fn setBinary(&self, id: AttrID, data: *const c_void, size: uint32) -> tresult {
        let data: Box<[u8]> = if data.is_null() || size == 0 { Box::default() } else { unsafe { std::slice::from_raw_parts(data as *const u8, size as usize) }.into() };
        self.set(id, Value::Data(data))
    }
    unsafe fn getBinary(&self, id: AttrID, data: *mut *const c_void, size: *mut uint32) -> tresult {
        self.get(id, |known| {
            let Value::Data(bytes) = known else { return false };
            unsafe { (*data, *size) = (bytes.as_ptr() as *const c_void, bytes.len() as u32) };
            true
        })
    }
}

/// What the part with the settings says while it runs.
#[derive(Default)]
struct Handler {
    flags: AtomicI32,
    edits: RefCell<Vec<(u32, f64)>>,
}

impl Class for Handler {
    type Interfaces = (IComponentHandler,);
}

impl IComponentHandlerTrait for Handler {
    unsafe fn beginEdit(&self, _: ParamID) -> tresult {
        kResultOk
    }
    /// One setting changed another one: the part with the sound has to know.
    unsafe fn performEdit(&self, id: ParamID, value: ParamValue) -> tresult {
        if let Ok(mut edits) = self.edits.try_borrow_mut() && edits.len() < 10_000 {
            edits.push((id, value));
        }
        kResultOk
    }
    unsafe fn endEdit(&self, _: ParamID) -> tresult {
        kResultOk
    }
    unsafe fn restartComponent(&self, flags: int32) -> tresult {
        self.flags.fetch_or(flags, Relaxed);
        kResultOk
    }
}

/// Settings on their way out or in.
#[derive(Default)]
struct Stream {
    data: RefCell<Vec<u8>>,
    at: Cell<usize>,
}

impl Class for Stream {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for Stream {
    unsafe fn read(&self, buffer: *mut c_void, size: int32, went: *mut int32) -> tresult {
        let (data, at) = (self.data.borrow(), self.at.get());
        let count = data.len().saturating_sub(at).min(size.max(0) as usize);
        unsafe {
            if count > 0 {
                std::ptr::copy_nonoverlapping(data.as_ptr().add(at), buffer as *mut u8, count);
            }
            if !went.is_null() {
                *went = count as i32;
            }
        }
        self.at.set(at + count);
        kResultOk
    }
    unsafe fn write(&self, buffer: *mut c_void, size: int32, went: *mut int32) -> tresult {
        let (mut data, at, size) = (self.data.borrow_mut(), self.at.get(), size.max(0) as usize);
        if at + size > 64 << 20 {
            return kOutOfMemory;
        }
        if data.len() < at + size {
            data.resize(at + size, 0);
        }
        unsafe {
            if size > 0 {
                data[at..at + size].copy_from_slice(std::slice::from_raw_parts(buffer as *const u8, size));
            }
            if !went.is_null() {
                *went = size as i32;
            }
        }
        self.at.set(at + size);
        kResultOk
    }
    unsafe fn seek(&self, place: int64, mode: int32, result: *mut int64) -> tresult {
        let from = match mode {
            0 => 0,
            1 => self.at.get() as i64,
            _ => self.data.borrow().len() as i64,
        };
        self.at.set((from + place).clamp(0, 64 << 20) as usize);
        if !result.is_null() {
            unsafe { *result = self.at.get() as i64 };
        }
        kResultOk
    }
    unsafe fn tell(&self, place: *mut int64) -> tresult {
        unsafe { *place = self.at.get() as i64 };
        kResultOk
    }
}

/// Runs something with a stream of these bytes, and gives back what is in it afterwards.
fn stream(data: &[u8], work: impl FnOnce(*mut IBStream) -> tresult) -> Option<Vec<u8>> {
    let stream = ComWrapper::new(Stream { data: RefCell::new(data.to_vec()), at: Cell::new(0) });
    let result = work(stream.as_com_ref::<IBStream>()?.as_ptr());
    fine(result).then(|| stream.data.take())
}

/// The knobs that were turned, as one part of the plug-in gets them from the studio, or the studio from the plug-in.
struct Queue {
    id: Cell<u32>,
    value: Cell<f64>,
}

impl Class for Queue {
    type Interfaces = (IParamValueQueue,);
}

impl IParamValueQueueTrait for Queue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.id.get()
    }
    unsafe fn getPointCount(&self) -> int32 {
        1
    }
    unsafe fn getPoint(&self, index: int32, at: *mut int32, value: *mut ParamValue) -> tresult {
        if index != 0 {
            return kInvalidArgument;
        }
        unsafe { (*at, *value) = (0, self.value.get()) };
        kResultOk
    }
    unsafe fn addPoint(&self, _: int32, value: ParamValue, index: *mut int32) -> tresult {
        self.value.set(value);
        if !index.is_null() {
            unsafe { *index = 0 };
        }
        kResultOk
    }
}

const TURNS: usize = 64;

struct Changes {
    queues: Vec<ComWrapper<Queue>>,
    count: Cell<usize>,
}

impl Class for Changes {
    type Interfaces = (IParameterChanges,);
}

impl Changes {
    fn new() -> Self {
        Changes { queues: (0..TURNS).map(|_| ComWrapper::new(Queue { id: Cell::new(0), value: Cell::new(0.0) })).collect(), count: Cell::new(0) }
    }
}

impl IParameterChangesTrait for Changes {
    unsafe fn getParameterCount(&self) -> int32 {
        self.count.get() as i32
    }
    unsafe fn getParameterData(&self, index: int32) -> *mut IParamValueQueue {
        let queue = self.queues.get(index as usize).filter(|_| (index as usize) < self.count.get());
        queue.and_then(|queue| queue.as_com_ref::<IParamValueQueue>()).map_or(null_mut(), |queue| queue.as_ptr())
    }
    unsafe fn addParameterData(&self, id: *const ParamID, index: *mut int32) -> *mut IParamValueQueue {
        let id = unsafe { *id };
        let at = (0..self.count.get()).find(|at| self.queues[*at].id.get() == id).unwrap_or(self.count.get()).min(TURNS - 1);
        self.queues[at].id.set(id);
        self.count.set(self.count.get().max(at + 1));
        if !index.is_null() {
            unsafe { *index = at as i32 };
        }
        self.queues[at].as_com_ref::<IParamValueQueue>().map_or(null_mut(), |queue| queue.as_ptr())
    }
}

/// Notes: there are none.
struct Events;

impl Class for Events {
    type Interfaces = (IEventList,);
}

impl IEventListTrait for Events {
    unsafe fn getEventCount(&self) -> int32 {
        0
    }
    unsafe fn getEvent(&self, _: int32, _: *mut Event) -> tresult {
        kInvalidArgument
    }
    unsafe fn addEvent(&self, _: *mut Event) -> tresult {
        kResultOk
    }
}

// ---------------------------------------------------------------- the file

pub struct Library {
    factory: ComPtr<IPluginFactory>,
}

/// On Linux and on Windows the program lies in a folder of the bundle that is named after both, the processor and the
/// system. On Windows it is often a file without a bundle. A Mac finds it by itself.
fn program(path: &Path) -> Result<PathBuf, Trouble> {
    if cfg!(target_os = "macos") || path.is_file() {
        return Ok(path.into());
    }
    let stem = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or("");
    let (folder, ending) = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "aarch64") => ("arm64-win".into(), "vst3"),
        ("windows", processor) => (format!("{processor}-win"), "vst3"),
        (_, processor) => (format!("{processor}-linux"), "so"),
    };
    let inside = path.join("Contents").join(folder).join(format!("{stem}.{ending}"));
    if inside.is_file() {
        return Ok(inside);
    }
    trouble(if path.join("Contents").is_dir() { "plug_other_computer" } else { "plug_no_file" })
}

/// The number of a plug-in in the order in which its maker writes it, and back. Windows keeps the first half of it in
/// another one, and a song has to find its plug-ins on every computer.
fn as_written(mut number: [u8; 16]) -> [u8; 16] {
    if cfg!(windows) {
        number[..4].reverse();
        number[4..6].reverse();
        number[6..8].reverse();
    }
    number
}

impl Library {
    pub fn open(path: &Path) -> Result<Self, Trouble> {
        let module = Module::open(&program(path)?)?;
        let enter = module.find(if cfg!(windows) { c"InitDll" } else if cfg!(target_os = "macos") { c"bundleEntry" } else { c"ModuleEntry" });
        if !enter.is_null() {
            // SAFETY: this is how these functions are declared, and they get what they ask for. The one of Windows asks for
            // nothing, and never sees that there is something.
            let enter: unsafe extern "C" fn(*mut c_void) -> bool = unsafe { std::mem::transmute(enter) };
            if !unsafe { enter(module.handle()) } {
                return trouble("plug_not_loaded");
            }
        }
        let get = module.find(c"GetPluginFactory");
        if get.is_null() {
            return trouble("plug_not_loaded");
        }
        let get: unsafe extern "system" fn() -> *mut IPluginFactory = unsafe { std::mem::transmute(get) };
        match unsafe { ComPtr::from_raw(get()) } {
            Some(factory) => Ok(Library { factory }),
            None => trouble("plug_not_loaded"),
        }
    }

    pub fn list(&self) -> Vec<About> {
        let (mut maker, second) = (String::new(), self.factory.cast::<IPluginFactory2>());
        // SAFETY: the plug-in fills in structures of numbers and texts, for which zeros are fine.
        unsafe {
            let mut info: PFactoryInfo = std::mem::zeroed();
            if fine(self.factory.getFactoryInfo(&mut info)) {
                maker = text_in(&info.vendor);
            }
            (0..self.factory.countClasses().clamp(0, 2000))
                .filter_map(|index| {
                    let mut info: PClassInfo = std::mem::zeroed();
                    if !fine(self.factory.getClassInfo(index, &mut info)) || text_in(&info.category) != "Audio Module Class" {
                        return None;
                    }
                    let mut about = About { code: hex(&as_written(info.cid.map(|byte| byte as u8))), name: text_in(&info.name), maker: maker.clone(), ..About::default() };
                    let mut more: PClassInfo2 = std::mem::zeroed();
                    if let Some(second) = &second && fine(second.getClassInfo2(index, &mut more)) {
                        about.version = text_in(&more.version);
                        about.does = text_in(&more.subCategories).split('|').map(str::to_lowercase).filter(|word| !word.is_empty()).collect();
                        if !text_in(&more.vendor).is_empty() {
                            about.maker = text_in(&more.vendor);
                        }
                    }
                    Some(about)
                })
                .collect()
        }
    }

    fn create<I: Interface>(&self, code: &TUID) -> Option<ComPtr<I>> {
        let mut made = null_mut();
        // SAFETY: when it says that it made one, it is one of this kind.
        unsafe {
            let result = self.factory.createInstance(code.as_ptr() as FIDString, I::IID.as_ptr() as FIDString, &mut made);
            if fine(result) { ComPtr::from_raw(made as *mut I) } else { None }
        }
    }

    pub fn make(&self, code: &str, rate: u32, offline: bool) -> Result<Made, Trouble> {
        let bytes: Vec<u8> = (0..code.len() / 2).filter_map(|at| u8::from_str_radix(code.get(at * 2..at * 2 + 2)?, 16).ok()).collect();
        let Ok(code) = <[u8; 16]>::try_from(bytes).map(as_written) else { return trouble("plug_not_there") };
        let host = ComWrapper::new(Host);
        let context = host.to_com_ptr::<IHostApplication>().and_then(|host| host.cast::<FUnknown>()).ok_or(("plug_not_started", String::new()))?;
        let Some(component) = self.create::<IComponent>(&code.map(|byte| byte as std::ffi::c_char)) else { return trouble("plug_not_there") };
        // SAFETY: everything is called in the order that VST3 lays down, and what it gets lives as long as the process.
        unsafe {
            if !fine(component.initialize(context.as_ptr())) {
                return trouble("plug_not_started");
            }
            let Some(processor) = component.cast::<IAudioProcessor>() else { return trouble("plug_no_sound") };
            let mut controller = component.cast::<IEditController>();
            let apart = controller.is_none();
            if apart {
                let mut id: TUID = [0; 16];
                if fine(component.getControllerClassId(&mut id)) {
                    controller = self.create::<IEditController>(&id).filter(|controller| fine(controller.initialize(context.as_ptr())));
                }
            }
            let handler = ComWrapper::new(Handler::default());
            if let Some(controller) = &controller {
                let to = handler.to_com_ptr::<IComponentHandler>().ok_or(("plug_not_started", String::new()))?;
                controller.setComponentHandler(to.into_raw());
                if apart && let (Some(one), Some(other)) = (component.cast::<IConnectionPoint>(), controller.cast::<IConnectionPoint>()) {
                    one.connect(other.as_ptr());
                    other.connect(one.as_ptr());
                }
                stream(&[], |empty| component.getState(empty)).and_then(|state| stream(&state, |state| controller.setComponentState(state)));
            }

            let count = |direction| component.getBusCount(kAudio as MediaType, direction as BusDirection).clamp(0, 64) as usize;
            let channels = |direction, index: usize| {
                let mut info: BusInfo = std::mem::zeroed();
                let there = fine(component.getBusInfo(kAudio as MediaType, direction as BusDirection, index as i32, &mut info));
                if there { info.channelCount.clamp(0, 64) as usize } else { 0 }
            };
            let layout = |direction| {
                (0..count(direction)).map(|index| {
                    let mut speakers = 0;
                    processor.getBusArrangement(direction as BusDirection, index as i32, &mut speakers);
                    if index == 0 { SpeakerArr::kStereo } else { speakers }
                }).collect::<Vec<SpeakerArrangement>>()
            };
            let (mut ins, mut outs) = (layout(kInput), layout(kOutput));
            // It may refuse, and is then used as it is.
            processor.setBusArrangements(ins.as_mut_ptr(), ins.len() as i32, outs.as_mut_ptr(), outs.len() as i32);
            let main = |direction| if count(direction) > 0 { channels(direction, 0) as u32 } else { 0 };
            let sides = Sides { inputs: main(kInput), outputs: main(kOutput) }.checked()?;
            if !fine(processor.canProcessSampleSize(kSample32 as i32)) {
                return trouble("plug_not_started");
            }
            let mode = if offline { kOffline } else { kRealtime } as i32;
            let mut setup = ProcessSetup { processMode: mode, symbolicSampleSize: kSample32 as i32, maxSamplesPerBlock: MOST as i32, sampleRate: rate as f64 };
            if !fine(processor.setupProcessing(&mut setup)) {
                return trouble("plug_not_started");
            }
            for direction in [kInput, kOutput] {
                for index in 0..count(direction) {
                    component.activateBus(kAudio as MediaType, direction as BusDirection, index as i32, (index == 0) as TBool);
                }
                for index in 0..component.getBusCount(kEvent as MediaType, direction as BusDirection) {
                    component.activateBus(kEvent as MediaType, direction as BusDirection, index, 1);
                }
            }
            let port = |direction| (0..count(direction)).map(|index| Port::new(channels(direction, index))).collect::<Vec<_>>();
            let (inputs, outputs) = (port(kInput), port(kOutput));
            let mut desk = Vst3Desk { component, processor: processor.clone(), controller, handler, delay: 0, told: false, vain: false, apart, units: HashMap::new() };
            desk.activate()?;
            let changes = [Changes::new(), Changes::new()].map(ComWrapper::new);
            let mut sound = Vst3Sound { processor, mode, rate, started: false, time: 0, inputs, outputs, buses: Default::default(), changes, events: ComWrapper::new(Events), context: Box::new(UnsafeCell::new(std::mem::zeroed())) };
            sound.buses = [&mut sound.inputs, &mut sound.outputs].map(|ports| {
                ports.iter_mut().map(|port| AudioBusBuffers { numChannels: port.places.len() as i32, silenceFlags: 0, __field0: AudioBusBuffers__type0 { channelBuffers32: port.places.as_mut_ptr() } }).collect()
            });
            sound.start();
            Ok(Made { desk: Box::new(desk), sound: Box::new(sound), sides })
        }
    }
}

// ---------------------------------------------------------------- its settings

struct Vst3Desk {
    component: ComPtr<IComponent>,
    processor: ComPtr<IAudioProcessor>,
    controller: Option<ComPtr<IEditController>>,
    handler: ComWrapper<Handler>,
    delay: usize,
    told: bool, // it says that its delay changed
    vain: bool, // it had the new delay before it was started again for that
    apart: bool,
    units: HashMap<u32, String>,
}

impl Vst3Desk {
    fn activate(&mut self) -> Result<(), Trouble> {
        if !fine(unsafe { self.component.setActive(1) }) {
            return trouble("plug_not_started");
        }
        self.delay = self.latency();
        Ok(())
    }

    fn latency(&self) -> usize {
        unsafe { self.processor.getLatencySamples() as usize }
    }

    fn plain(&self, id: u32, value: f64) -> String {
        let mut text = [0 as TChar; 128];
        let Some(controller) = &self.controller else { return String::new() };
        if fine(unsafe { controller.getParamStringByValue(id, value, &mut text) }) { wide(&text) } else { format!("{value:.2}") }
    }
}

/// Every value goes from 0 to 1, and the plug-in knows what it means.
impl Desk for Vst3Desk {
    fn delay(&self) -> usize {
        self.delay
    }

    fn knobs(&mut self) -> Vec<Knob> {
        let Some(controller) = self.controller.clone() else { return vec![] };
        let mut groups = HashMap::new();
        // SAFETY: the plug-in fills in structures of numbers and texts, for which zeros are fine.
        unsafe {
            if let Some(units) = controller.cast::<IUnitInfo>() {
                for index in 0..units.getUnitCount().clamp(0, 1000) {
                    let mut info: UnitInfo = std::mem::zeroed();
                    if fine(units.getUnitInfo(index, &mut info)) && info.id != 0 {
                        groups.insert(info.id, wide(&info.name));
                    }
                }
            }
            (0..controller.getParameterCount().clamp(0, 5000))
                .filter_map(|index| {
                    let mut info: ParameterInfo = std::mem::zeroed();
                    let there = fine(controller.getParameterInfo(index, &mut info));
                    // The studio has a switch of its own to hear the sound without the plug-in.
                    if !there || info.flags & (kIsHidden | kIsBypass) as i32 != 0 {
                        return None;
                    }
                    let (steps, name, value) = (info.stepCount.max(0) as u32, wide(&info.title), controller.getParamNormalized(info.id));
                    if !value.is_finite() {
                        return None;
                    }
                    self.units.insert(info.id, wide(&info.units));
                    Some(Knob {
                        id: info.id,
                        name: if name.is_empty() { wide(&info.shortTitle) } else { name },
                        group: groups.get(&info.unitId).cloned().unwrap_or_default(),
                        least: 0.0,
                        most: 1.0,
                        usual: info.defaultNormalizedValue.clamp(0.0, 1.0),
                        value,
                        text: self.text(info.id, value),
                        steps,
                        choices: if (1..64).contains(&steps) { (0..=steps).map(|step| self.text(info.id, step as f64 / steps as f64)).collect() } else { vec![] },
                        shows: info.flags & kIsReadOnly as i32 != 0,
                    })
                })
                .collect()
        }
    }

    fn text(&self, knob: u32, value: f64) -> String {
        with_unit(self.plain(knob, value), self.units.get(&knob).map_or("", String::as_str))
    }

    fn turned(&mut self, knob: u32, value: f64) -> f64 {
        if let Some(controller) = &self.controller {
            unsafe { controller.setParamNormalized(knob, value) };
        }
        value
    }

    /// How long the first part is, the first part, and then the other.
    fn save(&mut self) -> Option<Vec<u8>> {
        let first = stream(&[], |empty| unsafe { self.component.getState(empty) })?;
        let second = self.controller.as_ref().filter(|_| self.apart).and_then(|controller| stream(&[], |empty| unsafe { controller.getState(empty) })).unwrap_or_default();
        Some([&(first.len() as u64).to_le_bytes(), &first[..], &second[..]].concat())
    }

    fn load(&mut self, state: &[u8]) -> bool {
        let Some((length, rest)) = state.split_first_chunk::<8>() else { return false };
        let Some((first, second)) = rest.split_at_checked(u64::from_le_bytes(*length) as usize) else { return false };
        let done = stream(first, |state| unsafe { self.component.setState(state) }).is_some();
        if let Some(controller) = &self.controller {
            stream(first, |state| unsafe { controller.setComponentState(state) });
            if self.apart && !second.is_empty() {
                stream(second, |state| unsafe { controller.setState(state) });
            }
        }
        done
    }

    fn tick(&mut self) -> Wants {
        let flags = self.handler.flags.swap(0, Relaxed);
        self.told = flags & kLatencyChanged as i32 != 0;
        // The rule is that it says so, is started again, and has the new delay from then on. Many have it at once, say so
        // some time later, and also say so whenever a knob is turned. For those the sound does not stop every time.
        self.delay = self.latency();
        Wants { again: self.told && !self.vain || flags & (kReloadComponent | kIoChanged) as i32 != 0, fresh: flags != 0, gone: false }
    }

    fn restart(&mut self) -> Result<(), Trouble> {
        let before = self.latency();
        unsafe { self.component.setActive(0) };
        self.activate()?;
        if self.told {
            self.vain = self.delay == before;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- the sound

struct Vst3Sound {
    processor: ComPtr<IAudioProcessor>,
    mode: i32,
    rate: u32,
    started: bool,
    time: i64,
    inputs: Vec<Port>,
    outputs: Vec<Port>,
    buses: [Vec<AudioBusBuffers>; 2],
    changes: [ComWrapper<Changes>; 2],
    events: ComWrapper<Events>,
    context: Box<UnsafeCell<ProcessContext>>,
}

// SAFETY: this half is only used by one thread at a time.
unsafe impl Send for Vst3Sound {}

impl Vst3Sound {
    fn process(&mut self, frames: usize, turns: &[(u32, f64)]) -> bool {
        let [ins, outs] = &self.changes;
        for (queue, (id, value)) in ins.queues.iter().zip(turns) {
            (queue.id.set(*id), queue.value.set(*value));
        }
        ins.count.set(turns.len().min(TURNS));
        outs.count.set(0);
        let place = |changes: &ComWrapper<Changes>| changes.as_com_ref::<IParameterChanges>().map_or(null_mut(), |changes| changes.as_ptr());
        let events = self.events.as_com_ref::<IEventList>().map_or(null_mut(), |events| events.as_ptr());
        let mut data = ProcessData {
            processMode: self.mode,
            symbolicSampleSize: kSample32 as i32,
            numSamples: frames as i32,
            numInputs: if frames > 0 { self.buses[0].len() as i32 } else { 0 },
            numOutputs: if frames > 0 { self.buses[1].len() as i32 } else { 0 },
            inputs: self.buses[0].as_mut_ptr(),
            outputs: self.buses[1].as_mut_ptr(),
            inputParameterChanges: place(ins),
            outputParameterChanges: place(outs),
            inputEvents: events,
            outputEvents: events,
            processContext: self.context.get(),
        };
        self.buses.iter_mut().flatten().for_each(|bus| bus.silenceFlags = 0);
        fine(unsafe { self.processor.process(&mut data) })
    }
}

impl Sound for Vst3Sound {
    fn run(&mut self, block: &mut Block, frames: usize, place: Place, turns: &[(u32, f64)]) -> bool {
        if !self.started {
            return false;
        }
        self.inputs[0].put(block, frames);
        let context = self.context.get_mut();
        let beats = place.at.unwrap_or(0) as f64 / self.rate as f64 * place.tempo / 60.0;
        let bar = place.beats.max(1) as f64;
        context.state = (kTempoValid | kTimeSigValid | kProjectTimeMusicValid | kBarPositionValid | kContTimeValid) as u32 | if place.at.is_some() { kPlaying as u32 } else { 0 };
        (context.sampleRate, context.projectTimeSamples, context.continousTimeSamples) = (self.rate as f64, place.at.unwrap_or(0), self.time);
        (context.projectTimeMusic, context.barPositionMusic, context.tempo) = (beats, (beats / bar).floor() * bar, place.tempo);
        (context.timeSigNumerator, context.timeSigDenominator) = (place.beats.max(1) as i32, 4);
        self.time += frames as i64;
        if !self.process(frames, turns) {
            return false;
        }
        self.outputs[0].take(block, frames);
        true
    }

    fn turn(&mut self, turns: &[(u32, f64)]) {
        for turns in turns.chunks(TURNS) {
            self.process(0, turns);
        }
    }

    fn stop(&mut self) {
        if std::mem::take(&mut self.started) {
            unsafe { self.processor.setProcessing(0) };
        }
    }

    /// Many do not know this call and work all the same.
    fn start(&mut self) -> bool {
        self.inputs.iter_mut().for_each(Port::clear);
        if !std::mem::replace(&mut self.started, true) {
            unsafe { self.processor.setProcessing(1) };
        }
        true
    }
}
