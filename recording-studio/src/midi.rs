//! MIDI: a keyboard that plays the studio's sounds, and the KORG that is looked after.
//!
//! Ports come and go with their plugs, so they are remembered by name and connected again when they are back.
//! Only ordinary, documented messages are sent: choosing a sound or a style, asking what the instrument is, and
//! the clock. Nothing that changes what is stored in an instrument.

use crate::card;
use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use rtrb::Consumer;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const NAME: &str = "GeekNet Recording";
const LONGEST: usize = 256;

/// Which devices are used for what.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wish {
    pub keyboard: Option<String>, // plays the sounds of the studio
    pub channel: Option<u8>,      // only this one, 1 to 16
    pub korg_in: Option<String>,
    pub korg_out: Option<String>,
    pub clock: bool, // the KORG follows the tempo of the song
}

impl Wish {
    pub fn valid(&self) -> bool {
        self.channel.is_none_or(|channel| (1..=16).contains(&channel)) && [&self.keyboard, &self.korg_in, &self.korg_out].iter().all(|name| name.as_ref().is_none_or(|name| name.len() <= 200))
    }
}

/// When a tick is due, by the clock of the sound cards, and its number in the song. None: the music stopped.
pub type Tick = (u64, Option<i64>);

/// A port, and what tells it from the one that had its name before. After a loose cable everything looks as it was, but
/// who holds on to the port of before hears nothing any more and is not heard.
#[derive(Clone, PartialEq)]
struct Port {
    name: String,
    mark: String,
}

struct Line {
    port: Port,
    to: MidiOutputConnection,
    fresh: bool, // whoever keeps the time does not know yet that it is a new one
}

type Out = Arc<Mutex<Option<Line>>>;

/// From which port, what, and when, by the clock of the sound cards.
pub type Heard = (String, Vec<u8>, u64);

pub struct Wires {
    wish: Wish,
    heard: Sender<Heard>,
    ins: Vec<(Port, MidiInputConnection<()>)>,
    out: Out,
    said: Value, // what is plugged in and connected, as it was told last
    looked: Option<Instant>,
    refused: u32, // how often macOS did not give it its MIDI
    clock: Arc<AtomicBool>,
    cards: Sender<Consumer<Tick>>,
}

/// The name without the numbers that ALSA gives anew every time.
fn plain(name: &str) -> String {
    match name.rsplit_once(' ') {
        Some((name, numbers)) if numbers.split_once(':').is_some_and(|(a, b)| [a, b].iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))) => name.into(),
        _ => name.into(),
    }
}

/// On Linux a card that is back has the same numbers as before, but it is a new one among the devices of the kernel. The
/// first sixteen clients of its MIDI belong to no card, and every card has four after them.
#[cfg(target_os = "linux")]
fn mark(id: String) -> String {
    use std::os::unix::fs::MetadataExt;
    let client = id.split(':').next().and_then(|client| client.parse::<u32>().ok()).filter(|client| (16..128).contains(client));
    let card = client.and_then(|client| std::fs::metadata(format!("/sys/class/sound/card{}", (client - 16) / 4)).ok());
    card.map_or(id.clone(), |card| format!("{id} {}", card.ino()))
}

#[cfg(target_os = "macos")]
use news::mark;

#[cfg(windows)]
fn mark(id: String) -> String {
    id
}

/// macOS tells a program what was plugged in and pulled out only while the thread that asked first listens to it, piece by
/// piece. So one thread does nothing else. A device that is back has the number that it had before, so this counts how
/// often every port came.
#[cfg(target_os = "macos")]
mod news {
    use crate::foreign::mac::{CFRunLoopRunInMode, kCFRunLoopDefaultMode};
    use coremidi_sys::*;
    use objc2_core_foundation::CFString;
    use std::collections::BTreeMap;
    use std::ffi::c_void;
    use std::ptr::{from_ref, null_mut};
    use std::sync::atomic::{AtomicU8, Ordering::{Acquire, Release}};
    use std::sync::{Mutex, Once};
    use std::time::Duration;

    static CAME: Mutex<BTreeMap<String, u32>> = Mutex::new(BTreeMap::new());

    unsafe extern "C" fn told(news: *const MIDINotification, _: *mut c_void) {
        let mut number = 0;
        // SAFETY: Core MIDI hands over a whole message, of the kind that its number says.
        let known = unsafe { (*news).messageID as u32 == kMIDIMsgObjectAdded as u32 && MIDIObjectGetIntegerProperty((*news.cast::<MIDIObjectAddRemoveNotification>()).child, kMIDIPropertyUniqueID, &mut number) == 0 };
        if known && let Ok(mut came) = CAME.lock() {
            *came.entry((number as u32).to_string()).or_default() += 1;
        }
    }

    /// Whether it listens, once macOS has answered. The service that knows all plugs begins with the first program that asks,
    /// and takes its time for that. Nobody else may ask before, or macOS would tell it to that one's thread.
    pub fn listens() -> Option<bool> {
        const REFUSED: u8 = 1;
        const LISTENS: u8 = 2;
        static ANSWER: AtomicU8 = AtomicU8::new(0);
        static ASKED: Once = Once::new();
        ASKED.call_once(|| {
            std::thread::spawn(|| {
                let (name, mut client) = (CFString::from_static_str("GeekNet Recording"), 0);
                // SAFETY: it is there for as long as the program, and what it calls needs nothing else.
                while unsafe { MIDIClientCreate(from_ref(&*name).cast(), Some(told), null_mut(), &mut client) } != 0 {
                    ANSWER.store(REFUSED, Release);
                    std::thread::sleep(Duration::from_secs(2));
                }
                ANSWER.store(LISTENS, Release);
                loop {
                    // SAFETY: this thread does what comes in, and has nothing else to do.
                    unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, 3600.0, 0) };
                    std::thread::sleep(Duration::from_millis(100)); // it comes back at once while there is nothing to listen to
                }
            });
        });
        Some(ANSWER.load(Acquire)).filter(|answer| *answer > 0).map(|answer| answer == LISTENS)
    }

    pub fn mark(id: String) -> String {
        let came = CAME.lock().ok().and_then(|came| came.get(&id).copied()).unwrap_or_default();
        format!("{id} {came}")
    }
}

impl Wires {
    pub fn new(heard: Sender<Heard>) -> Self {
        let (out, clock) = (Out::default(), Arc::new(AtomicBool::new(false)));
        let (to, on, (cards, next)) = (out.clone(), clock.clone(), channel());
        std::thread::spawn(move || keep_time(to, on, next));
        Wires { wish: Wish::default(), heard, ins: vec![], out, said: Value::Null, looked: None, refused: 0, clock, cards }
    }

    /// Another sound card was opened, and the ticks come from it.
    pub fn follow(&self, ticks: Consumer<Tick>) {
        let _ = self.cards.send(ticks);
    }

    /// Gives back whether another keyboard plays from now on. What was held on the one before has no end any more.
    pub fn wish(&mut self, wish: Wish) -> bool {
        self.clock.store(wish.clock, Relaxed);
        let other = (&self.wish.keyboard, self.wish.channel) != (&wish.keyboard, wish.channel);
        self.wish = wish;
        self.looked = None;
        other
    }

    pub fn plays(&self, from: &str) -> bool {
        self.wish.keyboard.as_deref() == Some(from)
    }

    pub fn is_korg(&self, from: &str) -> bool {
        self.wish.korg_in.as_deref() == Some(from)
    }

    pub fn channel(&self) -> Option<u8> {
        self.wish.channel
    }

    pub fn send(&self, bytes: &[u8]) -> Result<(), &'static str> {
        let mut out = self.out.lock().map_err(|_| "internal")?;
        out.as_mut().ok_or("no_korg")?.to.send(bytes).map_err(|_| "no_korg")
    }

    /// Looks every two seconds what is plugged in. Tells it when it is not what it was. The service of macOS that knows it may
    /// fall, and it ends soon after the last program that needed it, maybe just when this one asks. A program that asked it
    /// never gets to the next one, only another program does: midi_over.
    pub fn tick(&mut self) -> Option<Value> {
        if self.looked.is_some_and(|looked| looked.elapsed() < Duration::from_secs(2)) {
            return None;
        }
        #[cfg(target_os = "macos")]
        let there = news::listens()?;
        // Without it, asking would only fill the journal of the computer.
        #[cfg(not(target_os = "macos"))]
        let there = !cfg!(target_os = "linux") || std::path::Path::new("/dev/snd/seq").exists();
        let first = self.looked.is_none();
        self.looked = Some(Instant::now());
        let port = |name: Option<String>, id: String| name.map(|name| Port { name: plain(&name), mark: mark(id) });
        let list = |ports: Vec<Option<Port>>| -> Vec<Port> { ports.into_iter().flatten().filter(|port| !port.name.starts_with(NAME) && !port.name.starts_with("Midi Through")).collect() };
        let ins = there.then(|| MidiInput::new(NAME).ok()).flatten();
        let outs = there.then(|| MidiOutput::new(NAME).ok()).flatten();
        if cfg!(target_os = "macos") && ins.is_none() {
            self.refused += if there { 3 } else { 1 }; // it was there and is gone, or it may come yet
        }
        let known = [
            ins.as_ref().map_or(vec![], |midi| list(midi.ports().iter().map(|one| port(midi.port_name(one).ok(), one.id())).collect())),
            outs.as_ref().map_or(vec![], |midi| list(midi.ports().iter().map(|one| port(midi.port_name(one).ok(), one.id())).collect())),
        ];
        let wanted: Vec<&String> = [&self.wish.keyboard, &self.wish.korg_in].into_iter().flatten().collect();
        self.ins.retain(|(port, _)| {
            let there = known[0].contains(port);
            if !there && self.wish.keyboard.as_ref() == Some(&port.name) {
                // It was pulled out, maybe under somebody's hands. This is what it would say to let go of all keys.
                let _ = self.heard.send((port.name.clone(), vec![0xB0 | self.wish.channel.map_or(0, |channel| channel - 1), 123, 0], card::now()));
            }
            there && wanted.contains(&&port.name)
        });
        for name in wanted {
            if !self.ins.iter().any(|(open, _)| open.name == *name) && let Some(port) = known[0].iter().find(|port| port.name == *name) && let Some(connection) = self.listen(port) {
                self.ins.push((port.clone(), connection));
            }
        }
        if let Ok(mut out) = self.out.lock() {
            if let Some(line) = out.as_mut() && (!known[1].contains(&line.port) || self.wish.korg_out.as_ref() != Some(&line.port.name)) {
                if self.clock.load(Relaxed) && line.to.send(&[0xFC]).is_ok() {
                    // It would wait for the next tick. A Mac now and then loses what was said last when the line is closed at once.
                    std::thread::sleep(Duration::from_millis(50));
                }
                *out = None;
            }
            if out.is_none() && let (Some(name), Some(midi)) = (&self.wish.korg_out, outs) && let Some(wanted) = known[1].iter().find(|port| port.name == *name) {
                let found = midi.ports().into_iter().find(|one| port(midi.port_name(one).ok(), one.id()).as_ref() == Some(wanted));
                *out = found.and_then(|found| midi.connect(&found, "to KORG").ok()).map(|to| Line { port: wanted.clone(), to, fresh: true });
            }
        }
        let connected = [self.wish.keyboard.as_ref(), self.wish.korg_in.as_ref()].map(|name| name.is_some_and(|name| self.ins.iter().any(|(open, _)| open.name == *name)));
        let out = self.out.lock().is_ok_and(|out| out.is_some());
        let [inputs, outputs] = known.map(|ports| ports.into_iter().map(|port| port.name).collect::<Vec<_>>());
        let now = json!({"is": "midi", "inputs": inputs, "outputs": outputs, "keyboard": connected[0], "korg": [connected[1], out]});
        let news = (std::mem::replace(&mut self.said, now.clone()) != now || first).then_some(now);
        news.or((self.refused > 2).then(|| json!({"is": "midi_over"})))
    }

    fn listen(&self, port: &Port) -> Option<MidiInputConnection<()>> {
        let mut midi = MidiInput::new(NAME).ok()?;
        midi.ignore(Ignore::TimeAndActiveSense);
        let found = midi.ports().into_iter().find(|one| midi.port_name(one).is_ok_and(|name| plain(&name) == port.name) && mark(one.id()) == port.mark)?;
        let (heard, from) = (self.heard.clone(), port.name.clone());
        let hear = move |_: u64, bytes: &[u8], _: &mut ()| {
            if !bytes.is_empty() && bytes.len() <= LONGEST {
                let _ = heard.send((from.clone(), bytes.to_vec(), card::now()));
            }
        };
        midi.connect(&found, "keys", hear, ()).ok()
    }
}

/// What the KORG is told of the music: where a song begins or jumps to, in sixteenths, and every tick from there on.
#[derive(Default)]
struct Baton {
    next: Option<i64>, // the tick that it waits for
}

impl Baton {
    /// What is said before a tick that is not the next one. In the middle of a sixteenth it waits for the one after it.
    fn turn(&mut self, tick: i64) -> Vec<Vec<u8>> {
        let mut says = vec![];
        if let Some(next) = self.next.take() {
            if (1..=6).contains(&(tick - next)) {
                // They were lost together with some sound. The KORG gets them now, all at once.
                self.next = Some(tick);
                return vec![vec![0xF8]; (tick - next) as usize];
            }
            says.push(vec![0xFC]);
        }
        if tick % 6 == 0 {
            match (tick / 6).min(0x3FFF) {
                0 => says.push(vec![0xFA]),
                place => says.extend([vec![0xF2, (place & 0x7F) as u8, (place >> 7) as u8], vec![0xFB]]),
            }
            self.next = Some(tick);
        }
        says
    }
}

/// Sends the ticks when they are due. The sound card's thread counts them, so they are as even as the music, and the
/// KORG plays together with what is heard, however long the buffer is.
fn keep_time(out: Out, on: Arc<AtomicBool>, cards: Receiver<Consumer<Tick>>) {
    crate::foreign::come_first(48_000);
    let (mut ticks, mut waiting, mut baton, mut ready) = (None::<Consumer<Tick>>, VecDeque::new(), Baton::default(), 0);
    // Gives back whether there is a KORG that hears it.
    let send = |bytes: &[u8]| out.lock().is_ok_and(|mut out| out.as_mut().is_some_and(|line| line.to.send(bytes).is_ok()));
    loop {
        let (wanted, card) = (on.load(Relaxed), cards.try_recv().ok());
        let closed = card.is_some() || ticks.as_ref().is_some_and(Consumer::is_abandoned);
        let mut stops = closed || !wanted;
        if closed {
            ticks = card;
        }
        if stops {
            waiting.clear();
        }
        while let Some(Ok((time, tick))) = ticks.as_mut().map(Consumer::pop) {
            match tick {
                // A card that tells a wrong time does not hold it up for long.
                Some(tick) if wanted => waiting.push_back((time.min(card::now() + 1_000_000_000), tick)),
                Some(_) => {}
                None => {
                    waiting.clear();
                    stops = true;
                }
            }
        }
        // After a loose cable, what the KORG was told meanwhile went nowhere. It is told the place anew.
        let fresh = out.lock().is_ok_and(|mut out| out.as_mut().is_some_and(|line| std::mem::take(&mut line.fresh)));
        if (stops || fresh) && baton.next.take().is_some() {
            send(&[0xFC]);
        }
        while let Some((time, tick)) = waiting.front().copied() {
            let mut there = true;
            if baton.next != Some(tick) {
                there = baton.turn(tick).iter().all(|says| send(says));
                ready = card::now() + 1_000_000; // it needs a moment before the first tick
            }
            if there && baton.next == Some(tick) {
                if card::now() < time.max(ready) {
                    break;
                }
                there = send(&[0xF8]);
                baton.next = Some(tick + 1);
            }
            if !there {
                baton.next = None; // when it is plugged in again, it is told the place anew
            }
            waiting.pop_front();
        }
        let rest = waiting.front().map_or(u64::MAX, |(time, _)| ready.max(*time).saturating_sub(card::now()));
        std::thread::sleep(if wanted { Duration::from_nanos(rest.min(2_000_000)) } else { Duration::from_millis(100) });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_is_known_again_by_its_name() {
        assert_eq!(plain("Pa4X:Pa4X MIDI 1 20:0"), "Pa4X:Pa4X MIDI 1");
        assert_eq!(plain("Pa4X:Pa4X MIDI 1 131:12"), "Pa4X:Pa4X MIDI 1");
        assert_eq!(plain("KEYBOARD"), "KEYBOARD");
        assert_eq!(plain("Pa 1000"), "Pa 1000");
    }

    #[test]
    fn the_korg_is_told_where_the_music_begins() {
        let mut baton = Baton::default();
        assert_eq!((baton.turn(0), baton.next), (vec![vec![0xFA]], Some(0)));
        // Ticks 1 and 2 were lost, and then the song jumped to the middle of a sixteenth.
        baton.next = Some(1);
        assert_eq!((baton.turn(3), baton.next), (vec![vec![0xF8], vec![0xF8]], Some(3)));
        baton.next = Some(4);
        assert_eq!((baton.turn(301), baton.next), (vec![vec![0xFC]], None));
        assert_eq!((baton.turn(302), baton.next), (vec![], None));
        assert_eq!((baton.turn(306), baton.next), (vec![vec![0xF2, 51, 0], vec![0xFB]], Some(306)));
        assert_eq!(baton.turn(24 * 4 * 100), [vec![0xFC], vec![0xF2, 0x40, 0x0C], vec![0xFB]]);
        assert_eq!(baton.turn(0), [vec![0xFC], vec![0xFA]]);
    }
}
