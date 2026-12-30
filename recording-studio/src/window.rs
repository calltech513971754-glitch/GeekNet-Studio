//! What the small window of the application says and knows, on a Mac and on Windows. How it is shown is in `mac.rs` and in
//! `win.rs`.

use crate::Door;
#[cfg(target_os = "macos")]
use crate::mac::in_the_room;
#[cfg(windows)]
use crate::win::in_the_room;
use std::net::{IpAddr, UdpSocket};

pub struct Words {
    pub begins: &'static str,
    pub runs: &'static str,
    pub here: &'static str,
    pub code: &'static str,
    pub open: &'static str,
    pub others: &'static str,
    pub there: &'static str,
    pub stays: &'static str,
    pub deaf: &'static str,
    pub allow: &'static str,
    pub records: &'static str,
    pub records_more: &'static str,
    pub go_on: &'static str,
    pub stop: &'static str,
    pub failed: &'static str,
    pub stopped: &'static str,
    pub already: &'static str,
    pub unchanged: &'static str,
    pub quit: &'static str,
    pub show: &'static str,
    #[cfg(windows)]
    pub asks: &'static str,
    #[cfg(windows)]
    pub close: &'static str,
}

const WINDOWS: bool = cfg!(windows);

pub const HEBREW: Words = Words {
    begins: "האולפן עולה…",
    runs: "האולפן פועל",
    here: "עובדים בו בדפדפן, בכתובת הזאת:",
    code: "קוד ההגדרה, ליצירת המנהל הראשון:",
    open: "פתיחת האולפן",
    others: "לפתוח אותו גם למחשבים ולטאבלטים אחרים ברשת",
    there: "מטאבלט או ממחשב אחר:",
    stays: if WINDOWS {
        "סגירת החלון לא עוצרת את האולפן. פותחים את החלון שוב מתפריט התחל, או מהסמל שליד השעון."
    } else {
        "סגירת החלון לא עוצרת את האולפן. עוצרים אותו ביציאה מהיישום."
    },
    deaf: if WINDOWS {
        "Windows חוסם את המיקרופונים, ולכן האולפן לא יכול להקליט. בהגדרות של Windows מפעילים את הגישה למיקרופון, גם ליישומי שולחן העבודה."
    } else {
        "macOS חוסם את המיקרופונים, ולכן האולפן מקליט שקט. מפעילים את GeekNet Recording ברשימה שבהגדרות של macOS, יוצאים מהיישום ופותחים אותו שוב."
    },
    allow: "פתיחת ההגדרות",
    records: "האולפן מקליט עכשיו",
    records_more: if WINDOWS { "עצירת האולפן עוצרת גם את ההקלטה. מה שהוקלט עד עכשיו נשמר." } else { "יציאה עוצרת את ההקלטה. מה שהוקלט עד עכשיו נשמר." },
    go_on: "להמשיך להקליט",
    stop: if WINDOWS { "לעצור את האולפן" } else { "לעצור ולצאת" },
    failed: "האולפן לא עלה",
    stopped: "האולפן נעצר",
    already: "האולפן כבר פועל במחשב הזה.",
    unchanged: "לא היה אפשר לשנות את זה",
    quit: if WINDOWS { "עצירת האולפן" } else { "יציאה" },
    show: "חלון האולפן",
    #[cfg(windows)]
    asks: "בפעם הראשונה Windows שואל אם לאפשר גישה מהרשת. בלי אישור, מכשירים אחרים לא נכנסים.",
    #[cfg(windows)]
    close: "סגירה",
};

pub const ARABIC: Words = Words {
    begins: "الاستوديو يبدأ…",
    runs: "الاستوديو يعمل",
    here: "تعملون فيه في المتصفح، على هذا العنوان:",
    code: "رمز الإعداد، لإنشاء المدير الأول:",
    open: "فتح الاستوديو",
    others: "فتحه أيضًا للحواسيب والأجهزة اللوحية الأخرى في الشبكة",
    there: "من جهاز لوحي أو حاسوب آخر:",
    stays: if WINDOWS {
        "إغلاق النافذة لا يوقف الاستوديو. تُفتح النافذة ثانية من قائمة ابدأ، أو من الرمز بجانب الساعة."
    } else {
        "إغلاق النافذة لا يوقف الاستوديو. يتوقف عند إنهاء التطبيق."
    },
    deaf: if WINDOWS {
        "يحجب Windows الميكروفونات، ولذلك لا يستطيع الاستوديو التسجيل. فعّلوا في إعدادات Windows الوصول إلى الميكروفون، ولتطبيقات سطح المكتب أيضًا."
    } else {
        "يحجب macOS الميكروفونات، ولذلك يسجل الاستوديو صمتًا. فعّلوا GeekNet Recording في القائمة التي في إعدادات macOS، ثم أنهوا التطبيق وافتحوه من جديد."
    },
    allow: "فتح الإعدادات",
    records: "الاستوديو يسجل الآن",
    records_more: if WINDOWS { "إيقاف الاستوديو يوقف التسجيل أيضًا. ما سُجل حتى الآن محفوظ." } else { "الخروج يوقف التسجيل. ما سُجل حتى الآن محفوظ." },
    go_on: "متابعة التسجيل",
    stop: if WINDOWS { "إيقاف الاستوديو" } else { "إيقاف وخروج" },
    failed: "لم يبدأ الاستوديو",
    stopped: "توقف الاستوديو",
    already: "الاستوديو يعمل بالفعل على هذا الحاسوب.",
    unchanged: "تعذر تغيير هذا",
    quit: if WINDOWS { "إيقاف الاستوديو" } else { "إنهاء" },
    show: "نافذة الاستوديو",
    #[cfg(windows)]
    asks: "في المرة الأولى يسأل Windows هل يُسمح بالوصول من الشبكة. من دون موافقة لا تدخل الأجهزة الأخرى.",
    #[cfg(windows)]
    close: "إغلاق",
};

pub const ENGLISH: Words = Words {
    begins: "The studio is starting…",
    runs: "The studio is running",
    here: "You work in it in a browser, at this address:",
    code: "Setup code, for the first administrator:",
    open: "Open the studio",
    others: "Let other computers and tablets on this network open it",
    there: "From a tablet or another computer:",
    stays: if WINDOWS {
        "Closing this window does not stop the studio. Open it again from the Start menu, or from the icon beside the clock."
    } else {
        "Closing this window does not stop the studio. Quitting the application does."
    },
    deaf: if WINDOWS {
        "Windows blocks the microphones, so the studio cannot record. Turn on microphone access in the settings of Windows, for desktop apps as well."
    } else {
        "macOS blocks the microphones, so the studio records silence. Turn on GeekNet Recording in the list in the settings of macOS, then quit it and open it again."
    },
    allow: "Open settings",
    records: "The studio is recording",
    records_more: if WINDOWS { "Stopping the studio stops the recording too. What was recorded until now is kept." } else { "Quitting stops the recording. What was recorded until now is kept." },
    go_on: "Go on recording",
    stop: if WINDOWS { "Stop the studio" } else { "Stop and quit" },
    failed: "The studio did not start",
    stopped: "The studio stopped",
    already: "The studio is running on this computer already.",
    unchanged: "This could not be changed",
    quit: if WINDOWS { "Stop the studio" } else { "Quit" },
    show: "Studio window",
    #[cfg(windows)]
    asks: "The first time, Windows asks whether to allow access from the network. Without it no other device gets in.",
    #[cfg(windows)]
    close: "Close",
};

/// The browser gets the setup code too, after a #, which is a part of the address that no browser sends anywhere.
pub fn page(door: &Door) -> String {
    match door.code() {
        Some(code) => format!("{}/#setup={code}", door.here()),
        None => door.here(),
    }
}

/// Where others on the network find this computer. To look for the way to an address, nothing has to be sent.
pub fn address() -> Option<IpAddr> {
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
