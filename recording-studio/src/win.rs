//! The studio as an application of Windows. Its pages are in a browser, as on every other computer. What it has of its own
//! is a small window, as on a Mac: where the studio is, the code for the first administrator, whether others on the network
//! may open it, and a button to end it. When the window is closed the studio goes on, as an icon beside the clock.

use crate::studio::lock;
use crate::window::{ARABIC, ENGLISH, HEBREW, Words, address, page};
use crate::{ALREADY, Door, Front};
use std::cell::{Cell, OnceCell, RefCell};
use std::error::Error;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::ptr::{from_ref, null, null_mut};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::NetworkManagement::IpHelper::*;
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SEM_NOOPENFILEERRORBOX, SetErrorMode};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, SetDllDirectoryW};
use windows_sys::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
use windows_sys::Win32::System::Registry::*;
use windows_sys::Win32::System::Shutdown::{ShutdownBlockReasonCreate, ShutdownBlockReasonDestroy};
use windows_sys::Win32::System::SystemServices::{SS_CENTER, SS_ICON, SS_NOPREFIX, SS_REALSIZECONTROL};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::WindowsProgramming::SHUTDOWN_NORETRY;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

const NAME: &str = "GeekNet Recording";
/// How the window is found by another start of the application, by the installer and by the tests.
const CLASS: &str = "GeekNetRecording";
const SHOW: u32 = WM_APP; // the application was opened again
const LEAVE: u32 = WM_APP + 1; // the installer asks it to end. The answer is 1 when it does
const CLOCK: u32 = WM_APP + 2; // from the icon beside the clock
const END: u32 = WM_APP + 3; // the last thing that the window hears
const CHOSEN: u32 = NIN_SELECT | NINF_KEY; // the icon beside the clock, with the keyboard
/// How wide the lines in the window are at most, in the dots of a screen that has 96 to an inch.
const WIDTH: i32 = 340;
const EDGE: i32 = 24;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn last_error() -> Box<dyn Error> {
    std::io::Error::last_os_error().into()
}

/// A text that somebody has set in Windows.
fn written(root: HKEY, place: &str, name: &str) -> Option<String> {
    let (place, name, mut text) = (wide(place), wide(name), [0u16; 64]);
    let mut size = size_of_val(&text) as u32;
    // SAFETY: the names end with a zero, and Windows writes no more than the size says.
    let answer = unsafe { RegGetValueW(root, place.as_ptr(), name.as_ptr(), RRF_RT_REG_SZ, null_mut(), text.as_mut_ptr().cast(), &mut size) };
    (answer == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&text[..(size as usize / 2).saturating_sub(1)]))
}

/// Whether Windows lets the studio hear the inputs of a card. There are three switches for that: for the computer, for the
/// person, and for programs that did not come from Microsoft's store.
pub fn hears() -> bool {
    const PLACE: &str = r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone";
    let others = format!(r"{PLACE}\NonPackaged");
    ![(HKEY_LOCAL_MACHINE, PLACE), (HKEY_CURRENT_USER, PLACE), (HKEY_CURRENT_USER, &others)].into_iter().any(|(root, place)| written(root, place, "Value").as_deref() == Some("Deny"))
}

/// The language that was chosen when it was installed, or else that of Windows.
fn words() -> (&'static Words, bool) {
    let chosen = written(HKEY_CURRENT_USER, r"Software\GeekNet Recording", "Language").and_then(|number| number.parse().ok());
    // SAFETY: it only asks.
    let language: u16 = chosen.unwrap_or_else(|| unsafe { GetUserDefaultUILanguage() });
    match language & 0x3ff {
        0x0d => (&HEBREW, true),
        0x01 => (&ARABIC, true),
        _ => (&ENGLISH, false),
    }
}

/// Whether this is the program with the window. `windows/bundle.py` makes it of the other one. They differ only in the
/// number by which Windows knows whether a program wants a console.
pub fn is_application() -> bool {
    // SAFETY: every program begins with a header, which says where the second one is. Both are there as long as it runs.
    unsafe {
        let start = GetModuleHandleW(null()).cast::<u8>();
        let second = start.add(start.add(0x3c).cast::<u32>().read_unaligned() as usize);
        second.add(0x5c).cast::<u16>().read_unaligned() == 2
    }
}

/// For the engine. When somebody signs out it ends after the studio, which has to put a recording away first.
pub fn ends_last() {
    // SAFETY: it takes numbers only.
    unsafe { SetProcessShutdownParameters(0x180, SHUTDOWN_NORETRY) };
}

/// Windows saves power with programs that have no window in front, and the studio is seen in a browser.
pub fn full_speed() {
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
        StateMask: 0,
    };
    // SAFETY: Windows only reads it. An older one does not know the last of these switches, and changes nothing.
    unsafe { SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, from_ref(&state).cast(), size_of_val(&state) as u32) };
}

/// For another process of the studio: without a window, and without a console that flashes up.
pub const NO_WINDOW: u32 = CREATE_NO_WINDOW;
/// And less important than everything else.
pub const LESS: u32 = BELOW_NORMAL_PRIORITY_CLASS;

/// For the main thread of a process with plug-ins: as they know it from other programs. When one of them falls, or lacks
/// something that it needs, nothing asks a person about it. The process ends, and the studio sees that. The libraries of a
/// plug-in are looked for beside it and in Windows, but not in the folder where the studio works, which is the person's own.
pub fn for_plugs() {
    // SAFETY: they only change how Windows treats this process and this thread. The empty name ends with a zero.
    unsafe {
        SetErrorMode(SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX | SEM_NOOPENFILEERRORBOX);
        SetDllDirectoryW(wide("").as_ptr());
        CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32);
    }
}

/// What waits for this thread is done now. One that never comes to an end does not hold it up.
pub fn run_loop() {
    // SAFETY: a message of zeros, which Windows fills in.
    unsafe {
        let mut message = std::mem::zeroed();
        for _ in 0..200 {
            if PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) == 0 {
                return;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// Puts this thread before other work, but after the sound card's own.
pub fn come_first() {
    // SAFETY: the name ends with a zero. What is given back is not needed: it is so for as long as the thread is there.
    unsafe {
        if AvSetMmThreadCharacteristicsW(windows_sys::core::w!("Pro Audio"), &mut 0).is_null() {
            SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL);
        }
    }
}

/// Ends this process at once, and nothing in it hears of it.
pub fn leave() -> ! {
    unsafe { TerminateProcess(GetCurrentProcess(), 0) };
    std::process::abort()
}

/// The addresses of the cards that reach everybody in the room, by cable or Wi-Fi: those with a way out of the room, or all
/// when none has one. A network that is only inside this computer has none, and most tunnels say so too.
pub fn in_the_room() -> Vec<IpAddr> {
    let mut size = 16 << 10;
    let mut found: Vec<(bool, Ipv4Addr)> = vec![];
    for _ in 0..3 {
        let mut place = vec![0u64; size as usize / 8 + 1]; // as the list wants to lie
        let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
        // SAFETY: Windows writes no more than the size says, or says how much it needs.
        let answer = unsafe { GetAdaptersAddresses(AF_INET.into(), flags, null(), place.as_mut_ptr().cast(), &mut size) };
        if answer == ERROR_BUFFER_OVERFLOW {
            continue;
        }
        if answer != ERROR_SUCCESS {
            return vec![];
        }
        let mut next = place.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: every part of the list lies in `place` and says where the next one is. The family says what an address is.
        while let Some(card) = unsafe { next.as_ref() } {
            next = card.Next;
            if card.OperStatus != IfOperStatusUp || !matches!(card.IfType, IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211) {
                continue;
            }
            let mut one = card.FirstUnicastAddress;
            // SAFETY: as above.
            while let Some(address) = unsafe { one.as_ref() } {
                one = address.Next;
                let to = address.Address.lpSockaddr;
                // SAFETY: as above.
                if unsafe { to.as_ref() }.is_some_and(|to| to.sa_family == AF_INET) {
                    // SAFETY: as above.
                    let number = unsafe { (*to.cast::<SOCKADDR_IN>()).sin_addr.S_un.S_addr };
                    found.push((!card.FirstGatewayAddress.is_null(), number.to_ne_bytes().into()));
                }
            }
        }
        break;
    }
    let out = found.iter().any(|(out, _)| *out);
    found.retain(|(leads, _)| *leads == out);
    found.sort_by_key(|(_, address)| address.is_link_local());
    found.into_iter().map(|(_, address)| IpAddr::V4(address)).collect()
}

fn lock_plain<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|broken| broken.into_inner())
}

/// Opens a page in the browser, or the settings of Windows. Until those have begun the window would not answer anybody, so
/// it does not wait for them itself.
fn visit(address: &str) {
    let address = wide(address);
    std::thread::spawn(move || {
        let mut what = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOASYNC, lpFile: address.as_ptr(), nShow: SW_SHOWNORMAL, ..Default::default() };
        // SAFETY: the address ends with a zero and stays until Windows is done with it, and all of COM is of this thread.
        unsafe {
            CoInitializeEx(null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32);
            ShellExecuteExW(&mut what);
            CoUninitialize();
        }
    });
}

/// What the window shows, from top to bottom.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    Icon,
    State,
    Deaf,
    Allow,
    Here,
    Address,
    CodeIs,
    Code,
    Open,
    Others,
    There,
    Far,
    Asks,
    Stays,
    Quit,
}
use Part::*;

/// And how far each is from what is above it.
const PARTS: [(Part, i32); 15] =
    [(Icon, 0), (State, 8), (Deaf, 12), (Allow, 8), (Here, 12), (Address, 2), (CodeIs, 16), (Code, 2), (Open, 16), (Others, 20), (There, 8), (Far, 2), (Asks, 8), (Stays, 16), (Quit, 12)];

impl Part {
    /// The number by which Windows says what was pressed. The one of the first button is what Enter presses.
    fn number(self) -> usize {
        if self == Open { IDOK as usize } else { 100 + self as usize }
    }
}

/// What is made anew when the window comes to a screen whose dots are closer or farther.
struct Look {
    dpi: u32,
    fonts: [HFONT; 4], // text, small, title, code
    icons: [HICON; 3], // in the window, and for Windows a large and a small one
}

impl Look {
    fn new(dpi: u32) -> Self {
        let mut all = NONCLIENTMETRICSW { cbSize: size_of::<NONCLIENTMETRICSW>() as u32, ..Default::default() };
        // SAFETY: Windows writes what the size says.
        unsafe { SystemParametersInfoForDpi(SPI_GETNONCLIENTMETRICS, all.cbSize, (&raw mut all).cast(), 0, dpi) };
        // The font that Windows uses for its own messages, in the size that somebody chose there. It is meant for 12 dots.
        let font = |dots: i32, weight: u32| {
            let font = LOGFONTW { lfHeight: all.lfMessageFont.lfHeight * dots / 12, lfWeight: weight as i32, ..all.lfMessageFont };
            // SAFETY: Windows reads it.
            unsafe { CreateFontIndirectW(&font) }
        };
        let icon = |size: i32| {
            let mut icon = null_mut();
            // SAFETY: 1 is the number of the picture in windows/app.rc.
            unsafe { LoadIconWithScaleDown(GetModuleHandleW(null()), 1 as *const u16, size, size, &mut icon) };
            icon
        };
        // SAFETY: it takes numbers only.
        let of_windows = |what| unsafe { GetSystemMetricsForDpi(what, dpi) };
        Self {
            dpi,
            fonts: [font(14, FW_NORMAL), font(12, FW_NORMAL), font(20, FW_SEMIBOLD), font(28, FW_SEMIBOLD)],
            icons: [icon(64 * dpi as i32 / 96), icon(of_windows(SM_CXICON)), icon(of_windows(SM_CXSMICON))],
        }
    }

    fn dots(&self, dots: i32) -> i32 {
        dots * self.dpi as i32 / 96
    }

    fn font(&self, part: Part) -> HFONT {
        self.fonts[match part {
            State => 2,
            Code => 3,
            Asks | Stays => 1,
            _ => 0,
        }]
    }
}

impl Drop for Look {
    fn drop(&mut self) {
        // SAFETY: they were made here, and nothing of the window uses them any more.
        unsafe {
            for font in self.fonts {
                DeleteObject(font);
            }
            for icon in self.icons {
                DestroyIcon(icon);
            }
        }
    }
}

struct Host {
    front: Arc<Front>,
    folder: PathBuf,
    ended: Arc<Mutex<Option<Result<(), String>>>>,
    words: &'static Words,
    rtl: bool,
    window: Cell<HWND>,
    parts: OnceCell<[HWND; PARTS.len()]>,
    look: RefCell<Option<Rc<Look>>>,
    focus: Cell<HWND>,
    taskbar: u32, // what Windows says when the place beside the clock is new
    shown: RefCell<Option<(Door, Option<String>)>>,
    looks: Cell<u32>,
    hears: Cell<bool>, // as it is shown
    awake: Cell<bool>,
    records: Cell<bool>,
    question: Cell<bool>, // one is open
}

/// Everything that Windows says to the window.
unsafe extern "system" fn told(window: HWND, message: u32, more: WPARAM, most: LPARAM) -> LRESULT {
    if message == WM_NCCREATE {
        // SAFETY: Windows hands over what `application` gave it for this, the host.
        unsafe { SetWindowLongPtrW(window, GWLP_USERDATA, (*(most as *const CREATESTRUCTW)).lpCreateParams as isize) };
    }
    // SAFETY: it is there until the window is gone, or nothing before the first message.
    let host = unsafe { (GetWindowLongPtrW(window, GWLP_USERDATA) as *const Host).as_ref() };
    // SAFETY: this is what Windows does with everything else.
    host.and_then(|host| host.hear(message, more, most)).unwrap_or_else(|| unsafe { DefWindowProcW(window, message, more, most) })
}

impl Host {
    /// None: Windows does what it always does then.
    fn hear(&self, message: u32, more: WPARAM, most: LPARAM) -> Option<LRESULT> {
        let window = self.window.get();
        match message {
            WM_TIMER => self.look(),
            WM_COMMAND if more >> 16 == 0 => self.press(more & 0xffff),
            WM_CLOSE => self.show(false),
            WM_CTLCOLORSTATIC | WM_CTLCOLORBTN => {
                let quiet = self.parts.get().is_some_and(|parts| [Asks, Stays].iter().any(|part| parts[*part as usize] == most as HWND));
                // SAFETY: Windows hands over where it draws.
                return Some(unsafe {
                    SetTextColor(more as HDC, GetSysColor(if quiet { COLOR_GRAYTEXT } else { COLOR_WINDOWTEXT }));
                    SetBkColor(more as HDC, GetSysColor(COLOR_WINDOW));
                    GetSysColorBrush(COLOR_WINDOW) as isize
                });
            }
            WM_DPICHANGED => {
                // SAFETY: Windows hands over where it wants to have the window.
                let place = unsafe { *(most as *const RECT) };
                self.dress((more & 0xffff) as u32);
                self.fit(Some((place.left, place.top)));
            }
            // Whoever comes back to the window finds it as they left it.
            WM_ACTIVATE if more & 0xffff == WA_INACTIVE as usize => {
                // SAFETY: it only asks.
                self.focus.set(unsafe { GetFocus() });
                return None;
            }
            WM_SETFOCUS => {
                // SAFETY: it is a part of the window, or nothing.
                unsafe { SetFocus(self.focus.get()) };
            }
            WM_QUERYENDSESSION => return Some(isize::from(!self.records())),
            WM_ENDSESSION if more != 0 => self.end(),
            WM_DESTROY => {
                self.beside_the_clock(NIM_DELETE);
                // SAFETY: it takes a number only.
                unsafe { PostQuitMessage(0) };
            }
            SHOW => self.show(true),
            LEAVE => {
                let leaves = self.may_leave();
                if leaves {
                    self.leave();
                }
                return Some(isize::from(leaves));
            }
            CLOCK => match most as u32 & 0xffff {
                NIN_SELECT | CHOSEN => self.show(true),
                WM_CONTEXTMENU => self.menu((more & 0xffff) as i16, (more >> 16) as i16),
                _ => {}
            },
            // SAFETY: the host stays until the loop of messages is over, which this ends.
            END => drop(unsafe { DestroyWindow(window) }),
            _ if message == self.taskbar && !window.is_null() => self.beside_the_clock(NIM_ADD),
            _ => return None,
        }
        Some(0)
    }

    fn press(&self, number: usize) {
        match PARTS.iter().find(|(part, _)| part.number() == number).map(|(part, _)| part) {
            Some(Open) => self.front.door().iter().for_each(|door| visit(&page(door))),
            Some(Allow) => visit("ms-settings:privacy-microphone"),
            Some(Others) => self.switch_network(),
            Some(Quit) if self.may_leave() => self.leave(),
            _ => {}
        }
    }

    fn part(&self, part: Part) -> HWND {
        self.parts.get().map_or(null_mut(), |parts| parts[part as usize])
    }

    fn say_to(&self, part: Part, message: u32, more: usize, most: isize) -> isize {
        // SAFETY: only what the parts of Windows themselves understand is said to them, and they take nothing that is kept.
        unsafe { SendMessageW(self.part(part), message, more, most) }
    }

    fn text(&self, part: Part) -> Vec<u16> {
        let mut text = [0; 512];
        // SAFETY: Windows writes no more than fits.
        let length = unsafe { GetWindowTextW(self.part(part), text.as_mut_ptr(), text.len() as i32) };
        text[..length.max(0) as usize].to_vec()
    }

    /// Shows a line with a text, or hides it.
    fn set(&self, part: Part, text: Option<&str>) {
        // SAFETY: the text ends with a zero.
        unsafe {
            if let Some(text) = text.map(wide).filter(|text| text[..text.len() - 1] != self.text(part)) {
                SetWindowTextW(self.part(part), text.as_ptr());
            }
            ShowWindow(self.part(part), if text.is_some() { SW_SHOWNA } else { SW_HIDE });
        }
    }

    fn enable(&self, part: Part, on: bool) {
        // SAFETY: it is a part of the window.
        unsafe { EnableWindow(self.part(part), on.into()) };
    }

    fn switch_network(&self) {
        let on = self.say_to(Others, BM_GETCHECK, 0, 0) == BST_CHECKED as isize;
        self.enable(Others, false); // until it answers there
        match crate::change(&self.folder, |net| net.network = on) {
            Ok(()) => self.front.again.notify_one(),
            Err(error) => *lock_plain(&self.front.refused) = Some(error.to_string()),
        }
    }

    fn set_switch(&self, door: &Door) {
        self.say_to(Others, BM_SETCHECK, if door.network { BST_CHECKED as usize } else { BST_UNCHECKED as usize }, 0);
        self.enable(Others, true);
    }

    /// Several times in a second: what does the studio say?
    fn look(&self) {
        let words = self.words;
        let ended = lock_plain(&self.ended).take();
        match ended {
            Some(Ok(())) => return self.leave(), // somebody else asked it to stop
            Some(Err(error)) => {
                // Two that were opened at the same moment: the other one has the studio, and a window.
                if error != ALREADY || !call_other(SHOW) {
                    let (what, more) = match error.as_str() {
                        ALREADY => (words.already, ""),
                        error if self.front.door().is_some() => (words.stopped, error),
                        error => (words.failed, error),
                    };
                    self.say(what, more, &[words.close]);
                }
                return self.leave();
            }
            None => self.refresh(),
        }
        let refused = lock_plain(&self.front.refused).take();
        if let (Some(error), Some(door)) = (refused, self.front.door()) {
            self.set_switch(&door);
            self.say(words.unchanged, &error, &[words.close]);
        }
        self.looks.set(self.looks.get().wrapping_add(1));
        if self.looks.get() % 4 == 0 {
            self.listen();
            self.stay_awake();
        }
    }

    /// Shows what is known by now, and opens the page as soon as there is one.
    fn refresh(&self) {
        let Some(door) = self.front.door() else { return };
        // A computer that is carried to another network has another address there.
        let far = door.network.then(address).flatten().map(|address| format!("https://{address}:{}", door.port));
        let now = Some((door.clone(), far.clone()));
        if *self.shown.borrow() == now {
            return;
        }
        let (before, words) = (self.shown.replace(now), self.words);
        self.set(State, Some(words.runs));
        self.set(Here, Some(words.here));
        self.set(Address, Some(&door.here()));
        self.set(CodeIs, door.code.as_ref().map(|_| words.code));
        self.set(Code, door.code().as_deref());
        self.set(There, far.as_ref().map(|_| words.there));
        self.set(Far, far.as_deref());
        self.set(Asks, far.as_ref().map(|_| words.asks));
        self.set_switch(&door);
        self.enable(Open, true);
        self.fit(None);
        if before.is_none() {
            // SAFETY: it is a part of the window.
            unsafe { SetFocus(self.part(Open)) };
            visit(&page(&door));
        }
    }

    /// Somebody may change it in the settings of Windows at any time, and it counts at once.
    fn listen(&self) {
        let now = hears();
        if self.hears.replace(now) == now {
            return;
        }
        self.set(Deaf, (!now).then_some(self.words.deaf));
        self.set(Allow, (!now).then_some(self.words.allow));
        self.fit(None);
    }

    /// While music plays and while something is recorded, exported or copied the computer does not go to sleep, although
    /// nobody may touch it for an hour: they work on a tablet. And as long as it records, Windows asks before it ends.
    fn stay_awake(&self) {
        // Whoever holds the studio now is soon done, and this comes again in a second.
        let Some(Ok((works, records))) = self.front.studio.get().map(|studio| studio.try_lock().map(|studio| (studio.stays_awake(), studio.condition().1))) else { return };
        if self.awake.replace(works) != works {
            // SAFETY: it takes numbers only, and is about this thread, which stays as long as the application.
            unsafe { SetThreadExecutionState(if works { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS }) };
        }
        if self.records.replace(records) != records {
            let why = wide(self.words.records);
            // SAFETY: the window is of this thread, and the text ends with a zero.
            unsafe { if records { ShutdownBlockReasonCreate(self.window.get(), why.as_ptr()) } else { ShutdownBlockReasonDestroy(self.window.get()) } };
            self.beside_the_clock(NIM_MODIFY);
        }
    }

    fn records(&self) -> bool {
        self.front.studio.get().is_some_and(|studio| lock(studio).condition().1)
    }

    /// Asks something, or only says it. Gives back which button was chosen, from 0. Whoever closes the question chose the first.
    fn say(&self, what: &str, more: &str, buttons: &[&str]) -> usize {
        const FIRST: i32 = 200;
        let (window, title, what, more) = (self.window.get(), wide(NAME), wide(what), wide(more));
        let texts: Vec<Vec<u16>> = buttons.iter().map(|text| wide(text)).collect();
        let buttons: Vec<TASKDIALOG_BUTTON> = texts.iter().zip(FIRST..).map(|(text, number)| TASKDIALOG_BUTTON { nButtonID: number, pszButtonText: text.as_ptr() }).collect();
        let look = self.dressed();
        let icon = look.as_ref().map_or(null_mut(), |look| look.icons[1]);
        let mut chosen = 0;
        self.question.set(true);
        // SAFETY: all of it stays until the question is answered, and every text ends with a zero.
        unsafe {
            let config = TASKDIALOGCONFIG {
                cbSize: size_of::<TASKDIALOGCONFIG>() as u32,
                hwndParent: if IsWindowVisible(window) != 0 { window } else { null_mut() },
                dwFlags: TDF_ALLOW_DIALOG_CANCELLATION | TDF_POSITION_RELATIVE_TO_WINDOW | TDF_USE_HICON_MAIN | if self.rtl { TDF_RTL_LAYOUT } else { 0 },
                pszWindowTitle: title.as_ptr(),
                Anonymous1: TASKDIALOGCONFIG_0 { hMainIcon: icon },
                pszMainInstruction: what.as_ptr(),
                pszContent: more.as_ptr(),
                cButtons: buttons.len() as u32,
                pButtons: buttons.as_ptr(),
                nDefaultButton: FIRST,
                ..Default::default()
            };
            SetForegroundWindow(window);
            TaskDialogIndirect(&config, &mut chosen, null_mut(), null_mut());
        }
        self.question.set(false);
        (chosen - FIRST).max(0) as usize
    }

    /// Before the application ends, the studio does: it stops a recording and keeps everything.
    fn may_leave(&self) -> bool {
        let words = self.words;
        if self.question.get() || self.records() && self.say(words.records, words.records_more, &[words.go_on, words.stop]) == 0 {
            return false;
        }
        self.show(false);
        self.end();
        true
    }

    fn end(&self) {
        self.front.leave.notify_one();
        let began = Instant::now();
        while lock_plain(&self.ended).is_none() && began.elapsed() < Duration::from_secs(15) {
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The window goes, and with it the application.
    fn leave(&self) {
        // SAFETY: it is said to the window later, when nothing of it is at work any more.
        unsafe {
            KillTimer(self.window.get(), 1);
            PostMessageW(self.window.get(), END, 0, 0);
        }
    }

    fn show(&self, on: bool) {
        let window = self.window.get();
        // SAFETY: it is the window of this thread.
        unsafe {
            ShowWindow(window, if !on { SW_HIDE } else if IsIconic(window) != 0 { SW_RESTORE } else { SW_SHOW });
            if on {
                SetForegroundWindow(window);
            }
        }
    }

    /// The icon beside the clock, which stays when the window is closed.
    fn beside_the_clock(&self, what: NOTIFY_ICON_MESSAGE) {
        let Some(look) = self.dressed() else { return };
        let mut icon = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.window.get(),
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: CLOCK,
            hIcon: look.icons[2],
            ..Default::default()
        };
        icon.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        let tip = if self.records.get() { format!("{NAME}: {}", self.words.records) } else { NAME.into() };
        icon.szTip.iter_mut().zip(tip.encode_utf16().take(127)).for_each(|(to, letter)| *to = letter);
        // SAFETY: Windows reads it, and it says how long it is.
        unsafe {
            Shell_NotifyIconW(what, &icon);
            if what == NIM_ADD {
                Shell_NotifyIconW(NIM_SETVERSION, &icon);
            }
        }
    }

    fn menu(&self, x: i16, y: i16) {
        let (window, words) = (self.window.get(), self.words);
        let entries = [(1, words.open), (2, words.show), (0, ""), (3, words.quit)];
        let flags = TPM_RETURNCMD | TPM_RIGHTBUTTON | if self.rtl { TPM_LAYOUTRTL | TPM_RIGHTALIGN } else { 0 };
        // SAFETY: the texts end with a zero, Windows copies them, and the menu is taken away again.
        let chosen = unsafe {
            let menu = CreatePopupMenu();
            for (number, text) in entries {
                AppendMenuW(menu, if number == 0 { MF_SEPARATOR } else { MF_STRING }, number, wide(text).as_ptr());
            }
            SetMenuDefaultItem(menu, 1, 0);
            SetForegroundWindow(window); // or it would stay open when somebody presses beside it
            let chosen = TrackPopupMenuEx(menu, flags, x.into(), y.into(), window, null());
            DestroyMenu(menu);
            chosen
        };
        match chosen {
            1 => self.press(Open.number()),
            2 => self.show(true),
            3 => self.press(Quit.number()),
            _ => {}
        }
    }

    /// The fonts and pictures of now. Whoever has them keeps them until it is done, also when Windows wants others meanwhile:
    /// moving the window can bring it to another screen, and that is said before the moving is over.
    fn dressed(&self) -> Option<Rc<Look>> {
        self.look.borrow().clone()
    }

    /// Fonts and pictures for a screen with so many dots to an inch.
    fn dress(&self, dpi: u32) {
        let look = Look::new(dpi);
        for (part, _) in PARTS {
            self.say_to(part, WM_SETFONT, look.font(part) as usize, 1);
        }
        self.say_to(Icon, STM_SETICON, look.icons[0] as usize, 0);
        for (which, icon) in [(ICON_BIG, look.icons[1]), (ICON_SMALL, look.icons[2])] {
            // SAFETY: the pictures stay until there are others.
            unsafe { SendMessageW(self.window.get(), WM_SETICON, which as usize, icon as isize) };
        }
        let before = self.look.replace(Some(Rc::new(look)));
        if before.is_some() {
            self.beside_the_clock(NIM_MODIFY);
        }
    }

    /// How large a part has to be for what it says.
    fn size(&self, part: Part, look: &Look) -> (i32, i32) {
        let (wide, box_and_gap) = (look.dots(WIDTH), look.dots(20));
        let room = match part {
            Icon => return (look.dots(64), look.dots(64)),
            Others => wide - box_and_gap,
            _ => wide,
        };
        let (mut text, mut size) = (self.text(part), RECT { right: room, ..Default::default() });
        text.push(0);
        let flags = DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | if self.rtl { DT_RTLREADING } else { 0 };
        // SAFETY: the text ends with a zero, and what was taken from Windows is given back.
        unsafe {
            let window = self.window.get();
            let place = GetDC(window);
            let before = SelectObject(place, look.font(part));
            DrawTextW(place, text.as_ptr(), -1, &mut size, flags);
            SelectObject(place, before);
            ReleaseDC(window, place);
        }
        match part {
            Open | Allow | Quit => ((size.right + look.dots(48)).clamp(look.dots(160), wide), size.bottom + look.dots(if part == Open { 18 } else { 12 })),
            Others => (size.right + box_and_gap, size.bottom.max(look.dots(16)) + look.dots(4)),
            Address | Code | Far => (wide, size.bottom + look.dots(2)),
            _ => (wide, size.bottom + 1),
        }
    }

    /// Puts everything under each other, and makes the window as large as what is in it.
    fn fit(&self, place: Option<(i32, i32)>) {
        let Some(look) = self.dressed() else { return };
        let (window, wide, edge) = (self.window.get(), look.dots(WIDTH), look.dots(EDGE));
        // SAFETY: all of it is about this window and its parts, and the places that are written to are there.
        unsafe {
            let (mut now, mut screen) = (RECT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
            GetWindowRect(window, &mut now);
            GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut screen);
            let work = screen.rcWork;
            let mut frame = RECT { left: 0, top: 0, right: wide + 2 * edge, bottom: 2 * look.dots(20) };
            AdjustWindowRectExForDpi(&mut frame, STYLE, 0, GetWindowLongW(window, GWL_EXSTYLE) as u32, look.dpi);
            let seen = |part: Part| part == Icon || GetWindowLongW(self.part(part), GWL_STYLE) as u32 & WS_VISIBLE != 0;
            let mut parts: Vec<_> = PARTS.into_iter().filter(|(part, _)| seen(*part)).map(|(part, room)| (part, look.dots(room), self.size(part, &look))).collect();
            let high = |parts: &[(Part, i32, (i32, i32))]| frame.bottom - frame.top + parts.iter().map(|(_, room, (_, height))| room + height).sum::<i32>();
            // On a small screen with large letters the picture is what can be missed, and not the last button.
            let fits = high(&parts) <= work.bottom - work.top;
            ShowWindow(self.part(Icon), if fits { SW_SHOWNA } else { SW_HIDE });
            if !fits {
                parts.remove(0);
            }
            let (width, height) = (frame.right - frame.left, high(&parts));
            let mut top = look.dots(20);
            for (part, room, (width, height)) in parts {
                top += room;
                SetWindowPos(self.part(part), null_mut(), edge + (wide - width) / 2, top, width, height, SWP_NOZORDER | SWP_NOACTIVATE);
                top += height;
            }
            // Where it is, or in the middle at first, and always as a whole on the screen.
            let middle = || (work.left + (work.right - work.left - width) / 2, work.top + (work.bottom - work.top - height) / 2);
            let (left, top) = place.unwrap_or_else(|| if IsWindowVisible(window) != 0 { (now.left, now.top) } else { middle() });
            SetWindowPos(window, null_mut(), left.min(work.right - width).max(work.left), top.min(work.bottom - height).max(work.top), width, height, SWP_NOZORDER | SWP_NOACTIVATE);
            RedrawWindow(window, null(), null_mut(), RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN); // nothing is where it was
        }
    }

    /// What is in the window. Everything is there from the beginning, and only what has something to say is seen.
    fn furnish(&self) {
        let (words, window) = (self.words, self.window.get());
        let reading = if self.rtl { WS_EX_RTLREADING } else { 0 };
        let mirrored = if self.rtl { WS_EX_LAYOUTRTL } else { 0 };
        let [line, field, button] = ["STATIC", "EDIT", "BUTTON"];
        let parts = PARTS.map(|(part, _)| {
            let text = SS_CENTER | SS_NOPREFIX;
            let known = ES_CENTER as u32 | ES_READONLY as u32 | ES_AUTOHSCROLL as u32 | WS_TABSTOP; // to be copied
            let (class, says, style, extended) = match part {
                Icon => (line, "", SS_ICON | SS_REALSIZECONTROL | WS_VISIBLE, 0),
                State => (line, words.begins, text | WS_VISIBLE, reading),
                Stays => (line, words.stays, text | WS_VISIBLE, reading),
                Deaf | Here | CodeIs | There | Asks => (line, "", text, reading),
                Address | Code | Far => (field, "", known, 0),
                Open => (button, words.open, BS_DEFPUSHBUTTON as u32 | WS_TABSTOP | WS_DISABLED | WS_VISIBLE, reading),
                Quit => (button, words.quit, BS_PUSHBUTTON as u32 | WS_TABSTOP | WS_VISIBLE, reading),
                Allow => (button, "", BS_PUSHBUTTON as u32 | WS_TABSTOP, reading),
                Others => (button, words.others, BS_AUTOCHECKBOX as u32 | BS_MULTILINE as u32 | WS_TABSTOP | WS_DISABLED | WS_VISIBLE, mirrored),
            };
            let (class, says) = (wide(class), wide(says));
            // SAFETY: both end with a zero, and the window is there.
            unsafe { CreateWindowExW(extended, class.as_ptr(), says.as_ptr(), WS_CHILD | style, 0, 0, 0, 0, window, part.number() as HMENU, GetModuleHandleW(null()), null()) }
        });
        let _ = self.parts.set(parts);
        self.focus.set(self.part(Open));
        // SAFETY: it only asks.
        self.dress(unsafe { GetDpiForWindow(window) }.max(96));
        self.fit(None);
    }
}

const STYLE: WINDOW_STYLE = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;

/// The window of an application that runs already, and its process.
fn other() -> Option<(HWND, u32)> {
    let (class, mut window, mut process) = (wide(CLASS), null_mut(), 0);
    loop {
        // SAFETY: the name ends with a zero, and the number is written into its place.
        unsafe {
            window = FindWindowExW(null_mut(), window, class.as_ptr(), null());
            if window.is_null() {
                return None;
            }
            GetWindowThreadProcessId(window, &mut process);
            if process != GetCurrentProcessId() {
                return Some((window, process));
            }
        }
    }
}

/// Says something to it, and lets it come to the front.
fn call_other(message: u32) -> bool {
    let Some((window, process)) = other() else { return false };
    // SAFETY: it takes numbers only.
    unsafe {
        AllowSetForegroundWindow(process);
        PostMessageW(window, message, 0, 0) != 0
    }
}

/// For the installer: asks the application that runs to end, and waits until it has. Whoever records may say no to that.
pub fn quit(folder: &Path) -> Result<(), Box<dyn Error>> {
    if let Some((window, process)) = other() {
        // SAFETY: it takes numbers only, and what was opened is closed.
        unsafe {
            let (running, mut leaves) = (OpenProcess(PROCESS_SYNCHRONIZE, 0, process), 0);
            AllowSetForegroundWindow(process);
            SendMessageTimeoutW(window, LEAVE, 0, 0, SMTO_NOTIMEOUTIFNOTHUNG, 30_000, &mut leaves);
            let gone = leaves == 1 && WaitForSingleObject(running, 20_000) == WAIT_OBJECT_0;
            CloseHandle(running);
            if !gone {
                return Err("The studio goes on.".into());
            }
        }
    }
    if folder.join("running").exists() && crate::alone(folder).is_err() {
        return Err("The studio was started in a terminal. It is stopped there, with Ctrl+C.".into());
    }
    Ok(())
}

/// Runs the studio beside the window, until one of them ends.
pub fn application(folder: PathBuf) -> Result<(), Box<dyn Error>> {
    if call_other(SHOW) {
        return Ok(());
    }
    // A browser that is opened from here works in the same folder and stays open. In the program's own folder it would keep
    // Windows from removing that.
    let folder = std::path::absolute(folder)?;
    let _ = std::env::set_current_dir(std::env::var_os("USERPROFILE").unwrap_or_default());
    let (front, ended) = (Arc::new(Front::default()), Arc::new(Mutex::new(None)));
    let ((words, rtl), class, name) = (words(), wide(CLASS), wide(NAME));
    let host = Host {
        front: front.clone(),
        folder: folder.clone(),
        ended: ended.clone(),
        words,
        rtl,
        window: Cell::new(null_mut()),
        parts: OnceCell::new(),
        look: RefCell::new(None),
        focus: Cell::new(null_mut()),
        // SAFETY: the name ends with a zero.
        taskbar: unsafe { RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()) },
        shown: RefCell::new(None),
        looks: Cell::new(0),
        hears: Cell::new(true),
        awake: Cell::new(false),
        records: Cell::new(false),
        question: Cell::new(false),
    };
    // SAFETY: the names end with a zero, and the host stays until the window is gone.
    unsafe {
        let instance = GetModuleHandleW(null());
        let about = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(told),
            hInstance: instance,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        if RegisterClassExW(&about) == 0 {
            return Err(last_error());
        }
        // The parts are turned around each by itself, or addresses and the picture would be too.
        let extended = if rtl { WS_EX_LAYOUTRTL | WS_EX_NOINHERITLAYOUT } else { 0 };
        let window = CreateWindowExW(extended, class.as_ptr(), name.as_ptr(), STYLE, CW_USEDEFAULT, CW_USEDEFAULT, 100, 100, null_mut(), null_mut(), instance, from_ref(&host).cast());
        if window.is_null() {
            return Err(last_error());
        }
        host.window.set(window);
        host.furnish();
        host.show(true);
        host.beside_the_clock(NIM_ADD);
        SetTimer(window, 1, 250, None);
    }
    std::thread::spawn(move || {
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| crate::run(&folder, false, &front).map_err(|error| error.to_string())));
        *lock_plain(&ended) = Some(done.unwrap_or_else(|_| Err("Something in the studio broke.".into())));
    });
    let mut message = MSG::default();
    // SAFETY: Windows writes the message into its place, and calls the window with it.
    unsafe {
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            if IsDialogMessageW(host.window.get(), &message) == 0 {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
    Ok(())
}
