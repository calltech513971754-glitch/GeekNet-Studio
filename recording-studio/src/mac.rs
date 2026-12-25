//! The studio as an application of a Mac. Its pages are in a browser, as on every other computer. What it has of its own
//! is a small window: where the studio is, the code for the first administrator, whether others on the network may open
//! it, and a menu to end it.

use crate::studio::lock;
use crate::{ALREADY, Door, Front};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, NSObjectProtocol, ProtocolObject, Sel};
use objc2::{AnyThread, DefinedClass, MainThreadMarker, MainThreadOnly, class, define_class, msg_send, sel};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, OnceCell, RefCell};
use std::error::Error;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Words {
    begins: &'static str,
    runs: &'static str,
    here: &'static str,
    code: &'static str,
    open: &'static str,
    others: &'static str,
    there: &'static str,
    stays: &'static str,
    deaf: &'static str,
    allow: &'static str,
    records: &'static str,
    records_more: &'static str,
    go_on: &'static str,
    stop: &'static str,
    failed: &'static str,
    stopped: &'static str,
    already: &'static str,
    unchanged: &'static str,
    hide: &'static str,
    quit: &'static str,
    edit: &'static str,
    copy: &'static str,
    window: &'static str,
    show: &'static str,
    close: &'static str,
}

const HEBREW: Words = Words {
    begins: "האולפן עולה…",
    runs: "האולפן פועל",
    here: "עובדים בו בדפדפן, בכתובת הזאת:",
    code: "קוד ההגדרה, ליצירת המנהל הראשון:",
    open: "פתיחת האולפן",
    others: "לפתוח אותו גם למחשבים ולטאבלטים אחרים ברשת",
    there: "מטאבלט או ממחשב אחר:",
    stays: "סגירת החלון לא עוצרת את האולפן. עוצרים אותו ביציאה מהיישום.",
    deaf: "macOS חוסם את המיקרופונים, ולכן האולפן מקליט שקט. מפעילים את GeekNet Recording ברשימה שבהגדרות של macOS, יוצאים מהיישום ופותחים אותו שוב.",
    allow: "פתיחת ההגדרות",
    records: "האולפן מקליט עכשיו",
    records_more: "יציאה עוצרת את ההקלטה. מה שהוקלט עד עכשיו נשמר.",
    go_on: "להמשיך להקליט",
    stop: "לעצור ולצאת",
    failed: "האולפן לא עלה",
    stopped: "האולפן נעצר",
    already: "האולפן כבר פועל במחשב הזה.",
    unchanged: "לא היה אפשר לשנות את זה",
    hide: "הסתרה",
    quit: "יציאה",
    edit: "עריכה",
    copy: "העתקה",
    window: "חלון",
    show: "חלון האולפן",
    close: "סגירת החלון",
};

const ARABIC: Words = Words {
    begins: "الاستوديو يبدأ…",
    runs: "الاستوديو يعمل",
    here: "تعملون فيه في المتصفح، على هذا العنوان:",
    code: "رمز الإعداد، لإنشاء المدير الأول:",
    open: "فتح الاستوديو",
    others: "فتحه أيضًا للحواسيب والأجهزة اللوحية الأخرى في الشبكة",
    there: "من جهاز لوحي أو حاسوب آخر:",
    stays: "إغلاق النافذة لا يوقف الاستوديو. يتوقف عند إنهاء التطبيق.",
    deaf: "يحجب macOS الميكروفونات، ولذلك يسجل الاستوديو صمتًا. فعّلوا GeekNet Recording في القائمة التي في إعدادات macOS، ثم أنهوا التطبيق وافتحوه من جديد.",
    allow: "فتح الإعدادات",
    records: "الاستوديو يسجل الآن",
    records_more: "الخروج يوقف التسجيل. ما سُجل حتى الآن محفوظ.",
    go_on: "متابعة التسجيل",
    stop: "إيقاف وخروج",
    failed: "لم يبدأ الاستوديو",
    stopped: "توقف الاستوديو",
    already: "الاستوديو يعمل بالفعل على هذا الحاسوب.",
    unchanged: "تعذر تغيير هذا",
    hide: "إخفاء",
    quit: "إنهاء",
    edit: "تحرير",
    copy: "نسخ",
    window: "نافذة",
    show: "نافذة الاستوديو",
    close: "إغلاق النافذة",
};

const ENGLISH: Words = Words {
    begins: "The studio is starting…",
    runs: "The studio is running",
    here: "You work in it in a browser, at this address:",
    code: "Setup code, for the first administrator:",
    open: "Open the studio",
    others: "Let other computers and tablets on this network open it",
    there: "From a tablet or another computer:",
    stays: "Closing this window does not stop the studio. Quitting the application does.",
    deaf: "macOS blocks the microphones, so the studio records silence. Turn on GeekNet Recording in the list in the settings of macOS, then quit it and open it again.",
    allow: "Open settings",
    records: "The studio is recording",
    records_more: "Quitting stops the recording. What was recorded until now is kept.",
    go_on: "Go on recording",
    stop: "Stop and quit",
    failed: "The studio did not start",
    stopped: "The studio stopped",
    already: "The studio is running on this computer already.",
    unchanged: "This could not be changed",
    hide: "Hide",
    quit: "Quit",
    edit: "Edit",
    copy: "Copy",
    window: "Window",
    show: "Studio window",
    close: "Close window",
};

/// The language that macOS chose for this application, out of those that Info.plist names.
fn words() -> (&'static Words, bool) {
    let chosen = NSBundle::mainBundle().preferredLocalizations().firstObject().map(|name| name.to_string()).unwrap_or_default();
    match chosen.get(..2) {
        Some("he" | "iw") => (&HEBREW, true),
        Some("ar") => (&ARABIC, true),
        _ => (&ENGLISH, false),
    }
}

/// Whether this program lies in an application, and not somewhere for the command line.
pub fn is_application() -> bool {
    std::env::current_exe().is_ok_and(|program| program.parent().is_some_and(|folder| folder.ends_with("Contents/MacOS")))
}

/// Where others on the network find this Mac. To look for the way to an address, nothing has to be sent.
fn address() -> Option<IpAddr> {
    let out = || {
        let way = UdpSocket::bind("0.0.0.0:0").ok()?;
        way.connect("192.0.2.1:9").ok()?;
        way.local_addr().ok().map(|address| address.ip()).filter(|address| !address.is_loopback() && !address.is_unspecified())
    };
    pick(out(), &in_the_room())
}

/// The way out, but not through a tunnel (VPN), which a tablet in the same room cannot go. Without any way out there may
/// still be a network.
fn pick(out: Option<IpAddr>, room: &[IpAddr]) -> Option<IpAddr> {
    out.filter(|address| room.contains(address)).or(room.first().copied()).or(out)
}

/// The addresses of the cards that reach everybody in the room, by cable or Wi-Fi. One that the Mac gave itself, because
/// nobody else did, comes last.
fn in_the_room() -> Vec<IpAddr> {
    const READY: i32 = libc::IFF_UP | libc::IFF_RUNNING | libc::IFF_BROADCAST;
    let (mut found, mut list): (Vec<Ipv4Addr>, _) = (vec![], std::ptr::null_mut());
    // SAFETY: macOS makes the list, and nothing of it is kept when it is given back. The family says what an address is.
    unsafe {
        if libc::getifaddrs(&mut list) != 0 {
            return vec![];
        }
        let mut next = list;
        while let Some(card) = next.as_ref() {
            next = card.ifa_next;
            if card.ifa_flags as i32 & READY == READY && card.ifa_addr.as_ref().is_some_and(|address| i32::from(address.sa_family) == libc::AF_INET) {
                found.push((*card.ifa_addr.cast::<libc::sockaddr_in>()).sin_addr.s_addr.to_ne_bytes().into());
            }
        }
        libc::freeifaddrs(list);
    }
    found.sort_by_key(Ipv4Addr::is_link_local);
    found.into_iter().map(IpAddr::V4).collect()
}

#[link(name = "AVFoundation", kind = "framework")]
unsafe extern "C" {
    static AVMediaTypeAudio: &'static NSString;
}

/// Whether macOS lets the studio hear the inputs of a card. None: nobody has answered its question yet.
pub fn hears() -> Option<bool> {
    // SAFETY: the class, its method and the name are a part of every macOS that this runs on.
    let answer: isize = unsafe { msg_send![class!(AVCaptureDevice), authorizationStatusForMediaType: AVMediaTypeAudio] };
    (answer != 0).then_some(answer == 3)
}

/// macOS asks whoever sits there, once. The answer is seen by looking for it.
fn ask_to_hear() {
    let answered = RcBlock::new(|_: Bool| {});
    // SAFETY: as above, and the block may be called from any thread, because it does nothing.
    unsafe { msg_send![class!(AVCaptureDevice), requestAccessForMediaType: AVMediaTypeAudio, completionHandler: &*answered] }
}

/// What the window shows, from top to bottom.
struct Face {
    window: Retained<NSWindow>,
    all: Retained<NSStackView>,
    state: Retained<NSTextField>,
    deaf: Retained<NSTextField>,
    allow: Retained<NSButton>,
    here: Retained<NSTextField>,
    address: Retained<NSTextField>,
    code_is: Retained<NSTextField>,
    code: Retained<NSTextField>,
    open: Retained<NSButton>,
    others: Retained<NSButton>,
    there: Retained<NSTextField>,
    far: Retained<NSTextField>,
}

struct Inside {
    icon: Option<Retained<NSImage>>,
    front: Arc<Front>,
    folder: PathBuf,
    ended: Arc<Mutex<Option<Result<(), String>>>>,
    words: &'static Words,
    rtl: bool,
    face: OnceCell<Face>,
    shown: RefCell<Option<(Door, Option<String>)>>,
    looks: Cell<u32>,
    hears: Cell<Option<Option<bool>>>, // as it was told last
    awake: RefCell<Option<Retained<ProtocolObject<dyn NSObjectProtocol>>>>,
}

define_class!(
    // SAFETY: anything may inherit from NSObject, and this does nothing when it goes.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "GeekNetHost"]
    #[ivars = Inside]
    struct Host;

    unsafe impl NSObjectProtocol for Host {}

    unsafe impl NSApplicationDelegate for Host {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn launched(&self, _: &NSNotification) {
            self.show();
        }

        /// It was opened again, or somebody clicked on it in the Dock.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopened(&self, _: &NSApplication, _: bool) -> bool {
            self.show();
            false
        }

        #[unsafe(method(applicationShouldTerminate:))]
        fn leaves(&self, _: &NSApplication) -> NSApplicationTerminateReply {
            if self.may_leave() { NSApplicationTerminateReply::TerminateNow } else { NSApplicationTerminateReply::TerminateCancel }
        }
    }

    impl Host {
        #[unsafe(method(openStudio:))]
        fn open_studio(&self, _: Option<&AnyObject>) {
            if let Some(door) = self.ivars().front.door() {
                open(&door);
            }
        }

        #[unsafe(method(allowMicrophones:))]
        fn allow_microphones(&self, _: Option<&AnyObject>) {
            visit("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone");
        }

        #[unsafe(method(showWindow:))]
        fn show_window(&self, _: Option<&AnyObject>) {
            self.show();
        }

        #[unsafe(method(switchNetwork:))]
        fn switch_network(&self, sender: &NSButton) {
            let (inside, on) = (self.ivars(), sender.state() == NSControlStateValueOn);
            sender.setEnabled(false); // until it answers there
            match crate::change(&inside.folder, |net| net.network = on) {
                Ok(()) => inside.front.again.notify_one(),
                Err(error) => *lock_plain(&inside.front.refused) = Some(error.to_string()),
            }
        }

        /// Several times in a second: what does the studio say?
        #[unsafe(method(look:))]
        fn look(&self, _: &NSTimer) {
            let (inside, words) = (self.ivars(), self.ivars().words);
            let ended = lock_plain(&inside.ended).take();
            match ended {
                Some(Ok(())) => std::process::exit(0), // somebody else asked it to stop
                Some(Err(error)) => {
                    let (what, more) = match error.as_str() {
                        ALREADY => (words.already, ""),
                        error if inside.front.door().is_some() => (words.stopped, error),
                        error => (words.failed, error),
                    };
                    self.say(what, more, &[]);
                    std::process::exit(1);
                }
                None => self.refresh(),
            }
            let refused = lock_plain(&inside.front.refused).take();
            if let Some(error) = refused {
                if let (Some(face), Some(door)) = (inside.face.get(), inside.front.door()) {
                    set_switch(face, &door);
                }
                self.say(words.unchanged, &error, &[]);
            }
            inside.looks.set(inside.looks.get().wrapping_add(1));
            if inside.looks.get() % 4 == 0 {
                self.listen();
                self.stay_awake();
            }
        }
    }
);

fn lock_plain<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|broken| broken.into_inner())
}

fn set_switch(face: &Face, door: &Door) {
    face.others.setState(if door.network { NSControlStateValueOn } else { NSControlStateValueOff });
    face.others.setEnabled(true);
}

/// The browser gets the setup code too, after a #, which is a part of the address that no browser sends anywhere.
fn open(door: &Door) {
    let page = match door.code() {
        Some(code) => format!("{}/#setup={code}", door.here()),
        None => door.here(),
    };
    visit(&page);
}

fn visit(address: &str) {
    if let Some(address) = NSURL::URLWithString(&NSString::from_str(address)) {
        NSWorkspace::sharedWorkspace().openURL(&address);
    }
}

impl Host {
    fn new(mtm: MainThreadMarker, inside: Inside) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(inside);
        // SAFETY: NSObject has this init.
        unsafe { msg_send![super(this), init] }
    }

    fn show(&self) {
        let face = self.ivars().face.get_or_init(|| self.face());
        face.window.makeKeyAndOrderFront(None);
        self.refresh();
    }

    /// Asks something, or only says it. Gives back which button was chosen, from 0.
    fn say(&self, what: &str, more: &str, buttons: &[&str]) -> usize {
        let mtm = self.mtm();
        #[allow(deprecated)] // the new way is only there since macOS 14
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
        let alert = NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(what));
        alert.setInformativeText(&NSString::from_str(more));
        for button in buttons {
            alert.addButtonWithTitle(&NSString::from_str(button));
        }
        (alert.runModal() - NSAlertFirstButtonReturn).max(0) as usize
    }

    /// Before the application ends, the studio does: it stops a recording and keeps everything.
    fn may_leave(&self) -> bool {
        let inside = self.ivars();
        let words = inside.words;
        let records = inside.front.studio.get().is_some_and(|studio| lock(studio).condition().1);
        if records && self.say(words.records, words.records_more, &[words.go_on, words.stop]) == 0 {
            return false;
        }
        if let Some(face) = inside.face.get() {
            face.window.orderOut(None);
        }
        // SAFETY: the studio waits for this signal, as it does everywhere else.
        unsafe { libc::kill(libc::getpid(), libc::SIGTERM) };
        let began = Instant::now();
        while lock_plain(&inside.ended).is_none() && began.elapsed() < Duration::from_secs(15) {
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }

    /// What somebody answers to the question of macOS is seen here. After a change in its settings macOS wants an
    /// application to be opened again.
    fn listen(&self) {
        let (inside, now) = (self.ivars(), hears());
        let (Some(studio), Some(face)) = (inside.front.studio.get(), inside.face.get()) else { return };
        if inside.hears.replace(Some(now)) == Some(now) {
            return;
        }
        let deaf = now == Some(false);
        lock(studio).hears(now);
        face.deaf.setHidden(!deaf);
        face.allow.setHidden(!deaf);
        self.fit(face);
    }

    /// While music plays and while something is recorded, exported or copied the Mac does not go to sleep, although nobody
    /// may touch it for an hour: they work on a tablet.
    fn stay_awake(&self) {
        let inside = self.ivars();
        // Whoever holds the studio now is soon done, and this comes again in a second.
        let Some(Ok(works)) = inside.front.studio.get().map(|studio| studio.try_lock().map(|studio| studio.stays_awake())) else { return };
        let (mut awake, process) = (inside.awake.borrow_mut(), NSProcessInfo::processInfo());
        if works && awake.is_none() {
            *awake = Some(process.beginActivityWithOptions_reason(NSActivityOptions::UserInitiated, &NSString::from_str("The studio is at work")));
        } else if !works && let Some(activity) = awake.take() {
            // SAFETY: it is what the same process gave when it began.
            unsafe { process.endActivity(&activity) };
        }
    }

    /// Shows what is known by now, and opens the page as soon as there is one.
    fn refresh(&self) {
        let inside = self.ivars();
        let (Some(face), Some(door)) = (inside.face.get(), inside.front.door()) else { return };
        // A Mac that is carried to another network has another address there.
        let far = door.network.then(address).flatten().map(|address| format!("https://{address}:{}", door.port));
        let now = Some((door.clone(), far.clone()));
        if *inside.shown.borrow() == now {
            return;
        }
        let before = inside.shown.replace(now);
        let set = |label: &NSTextField, text: Option<String>| {
            label.setHidden(text.is_none());
            label.setStringValue(&NSString::from_str(&text.unwrap_or_default()));
        };
        set(&face.state, Some(inside.words.runs.into()));
        set(&face.address, Some(door.here()));
        set(&face.code, door.code());
        set(&face.far, far.clone());
        face.here.setHidden(false);
        face.code_is.setHidden(door.code.is_none());
        face.there.setHidden(far.is_none());
        set_switch(face, &door);
        face.open.setEnabled(true);
        self.fit(face);
        if before.is_none() {
            open(&door);
        }
    }

    /// Makes the window as large as what is in it.
    fn fit(&self, face: &Face) {
        face.all.layoutSubtreeIfNeeded();
        face.window.setContentSize(face.all.fittingSize());
    }

    fn face(&self) -> Face {
        let (mtm, words, rtl) = (self.mtm(), self.ivars().words, self.ivars().rtl);
        let text = |text: &str, font: Retained<NSFont>| {
            let label = NSTextField::wrappingLabelWithString(&NSString::from_str(text), mtm);
            label.setFont(Some(&font));
            label.setAlignment(NSTextAlignment::Center);
            label.setPreferredMaxLayoutWidth(WIDTH);
            label
        };
        let words_of = |line: &str, font: Retained<NSFont>| {
            let label = text(line, font);
            label.setBaseWritingDirection(if rtl { NSWritingDirection::RightToLeft } else { NSWritingDirection::LeftToRight });
            label.setSelectable(false);
            label
        };
        let plain = || NSFont::systemFontOfSize(NSFont::systemFontSize());
        let small = || NSFont::systemFontOfSize(NSFont::smallSystemFontSize());
        let state = words_of(words.begins, NSFont::boldSystemFontOfSize(17.0));
        let (here, address) = (words_of(words.here, plain()), text("", plain()));
        let (code_is, code) = (words_of(words.code, plain()), text("", NSFont::boldSystemFontOfSize(22.0)));
        let (there, far) = (words_of(words.there, plain()), text("", plain()));
        let stays = words_of(words.stays, small());
        stays.setTextColor(Some(&NSColor::secondaryLabelColor()));
        let deaf = words_of(words.deaf, plain());
        // SAFETY: all are methods of this class, which take whoever sends them.
        let (open, others, allow) = unsafe {
            (
                NSButton::buttonWithTitle_target_action(&NSString::from_str(words.open), Some(self), Some(sel!(openStudio:)), mtm),
                NSButton::checkboxWithTitle_target_action(&NSString::from_str(words.others), Some(self), Some(sel!(switchNetwork:)), mtm),
                NSButton::buttonWithTitle_target_action(&NSString::from_str(words.allow), Some(self), Some(sel!(allowMicrophones:)), mtm),
            )
        };
        open.setKeyEquivalent(&NSString::from_str("\r"));
        open.setControlSize(NSControlSize::Large);
        [&open, &others].iter().for_each(|button| button.setEnabled(false));
        [&here, &address, &code_is, &code, &there, &far, &deaf].iter().for_each(|label| label.setHidden(true));
        allow.setHidden(true);

        let all = NSStackView::new(mtm);
        all.setOrientation(NSUserInterfaceLayoutOrientation::Vertical);
        all.setAlignment(NSLayoutAttribute::CenterX);
        all.setSpacing(4.0);
        all.setEdgeInsets(NSEdgeInsets { top: 20.0, left: 24.0, bottom: 20.0, right: 24.0 });
        if rtl {
            all.setUserInterfaceLayoutDirection(NSUserInterfaceLayoutDirection::RightToLeft);
            others.setUserInterfaceLayoutDirection(NSUserInterfaceLayoutDirection::RightToLeft);
            others.setImagePosition(NSCellImagePosition::ImageRight); // the box itself
        }
        let mut last: Option<Retained<NSView>> = None;
        let mut add = |view: &NSView, room: f64| {
            if let Some(last) = &last {
                all.setCustomSpacing_afterView(room, last);
            }
            all.addArrangedSubview(view);
            last = Some(view.into());
        };
        if let Some(icon) = &self.ivars().icon {
            let icon = NSImageView::imageViewWithImage(icon, mtm);
            for side in [icon.widthAnchor(), icon.heightAnchor()] {
                side.constraintEqualToConstant(64.0).setActive(true);
            }
            add(&icon, 0.0);
        }
        add(&state, 8.0);
        add(&deaf, 12.0);
        add(&allow, 8.0);
        add(&here, 12.0);
        add(&address, 2.0);
        add(&code_is, 16.0);
        add(&code, 2.0);
        add(&open, 16.0);
        add(&others, 20.0);
        add(&there, 8.0);
        add(&far, 2.0);
        add(&stays, 16.0);
        all.widthAnchor().constraintEqualToConstant(WIDTH + 48.0).setActive(true);

        let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable;
        let size = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH + 48.0, 300.0));
        // SAFETY: it is not released when it is closed, because this keeps it.
        let window = unsafe {
            let window = NSWindow::initWithContentRect_styleMask_backing_defer(NSWindow::alloc(mtm), size, style, NSBackingStoreType::Buffered, false);
            window.setReleasedWhenClosed(false);
            window
        };
        window.setTitle(&NSString::from_str("GeekNet Recording"));
        window.setContentView(Some(&all));
        let face = Face { window, all, state, deaf, allow, here, address, code_is, code, open, others, there, far };
        self.fit(&face);
        face.window.center();
        face
    }

    fn menu(&self) -> Retained<NSMenu> {
        let (mtm, words) = (self.mtm(), self.ivars().words);
        let bar = NSMenu::new(mtm);
        let part = |title: &str, items: &[Option<(&str, Sel, &str, bool)>]| {
            let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(title));
            for item in items {
                let Some((name, action, key, own)) = item else {
                    menu.addItem(&NSMenuItem::separatorItem(mtm));
                    continue;
                };
                // SAFETY: each is a method of this class or of the application, which take whoever sends them.
                unsafe {
                    let item = menu.addItemWithTitle_action_keyEquivalent(&NSString::from_str(name), Some(*action), &NSString::from_str(key));
                    if *own {
                        item.setTarget(Some(self));
                    }
                }
            }
            let holder = NSMenuItem::new(mtm);
            holder.setSubmenu(Some(&menu));
            bar.addItem(&holder);
        };
        part("GeekNet Recording", &[
            Some((words.open, sel!(openStudio:), "o", true)),
            None,
            Some((words.hide, sel!(hide:), "h", false)),
            None,
            Some((words.quit, sel!(terminate:), "q", false)),
        ]);
        part(words.edit, &[Some((words.copy, sel!(copy:), "c", false))]);
        part(words.window, &[Some((words.show, sel!(showWindow:), "0", true)), Some((words.close, sel!(performClose:), "w", false))]);
        bar
    }
}

/// How wide the lines in the window are at most.
const WIDTH: f64 = 340.0;

/// Runs the studio beside the window, until one of them ends.
pub fn application(folder: PathBuf) -> Result<(), Box<dyn Error>> {
    let mtm = MainThreadMarker::new().ok_or("This is not the first thread.")?;
    let (front, ended) = (Arc::new(Front::default()), Arc::new(Mutex::new(None)));
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    // The picture comes out of the program, also where macOS shows it in a question. To get the one that macOS keeps of
    // every application can take minutes, and nothing here would move until then.
    let icon = NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(include_bytes!("../web/icon.png")));
    if let Some(icon) = &icon {
        // SAFETY: the name is a part of every macOS that this runs on.
        icon.setName(Some(unsafe { NSImageNameApplicationIcon }));
    }
    let (words, rtl) = words();
    let may = hears();
    if may.is_none() {
        ask_to_hear();
    }
    let host = Host::new(mtm, Inside {
        icon,
        front: front.clone(),
        folder: folder.clone(),
        ended: ended.clone(),
        words,
        rtl,
        face: OnceCell::new(),
        shown: RefCell::new(None),
        looks: Cell::new(0),
        hears: Cell::new((may == Some(true)).then_some(may)), // so that a block from before is said again
        awake: RefCell::new(None),
    });
    app.setDelegate(Some(ProtocolObject::from_ref(&*host)));
    app.setMainMenu(Some(&host.menu()));
    std::thread::spawn(move || {
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&folder, &front)));
        *lock_plain(&ended) = Some(done.unwrap_or_else(|_| Err("Something in the studio broke.".into())));
    });
    // Without this macOS slows down what has no window in front, and the studio is seen in a browser.
    let _awake = NSProcessInfo::processInfo().beginActivityWithOptions_reason(NSActivityOptions::UserInitiatedAllowingIdleSystemSleep, &NSString::from_str("The studio works for a browser"));
    // SAFETY: the method is one of this class, and the class stays as long as the application.
    unsafe {
        let timer = NSTimer::timerWithTimeInterval_target_selector_userInfo_repeats(0.25, &host, sel!(look:), None, true);
        NSRunLoop::currentRunLoop().addTimer_forMode(&timer, NSRunLoopCommonModes);
    }
    app.run();
    Ok(())
}

fn work(folder: &Path, front: &Arc<Front>) -> Result<(), String> {
    crate::run(folder, false, front).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tablet_is_sent_to_the_card_in_the_room() {
        let [card, other, tunnel] = ["192.168.1.20", "10.0.0.7", "100.64.0.9"].map(|address| address.parse().ok());
        let room: Vec<IpAddr> = [card, other].into_iter().flatten().collect();
        assert_eq!((pick(other, &room), pick(tunnel, &room), pick(None, &room)), (other, card, card));
        assert_eq!((pick(tunnel, &[]), pick(None, &[])), (tunnel, None));
        let here = in_the_room();
        println!("{here:?} {:?}", address());
        assert!(here.iter().all(|address| !address.is_loopback()) && (here.is_empty() || address().is_some_and(|address| here.contains(&address))));
    }
}
