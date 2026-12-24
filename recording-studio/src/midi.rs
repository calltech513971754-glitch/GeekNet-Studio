//! MIDI: a keyboard that plays the studio's sounds, and the KORG that is looked after.
//!
//! Ports come and go with their plugs, so they are remembered by name and connected again when they are back.
//! Only ordinary, documented messages are sent: choosing a sound or a style, asking what the instrument is, and
//! the clock. Nothing that changes what is stored in an instrument.

use midir::{Ignore, MidiInput, MidiInputConnection, MidiOutput, MidiOutputConnection};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::*};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const NAME: &str = "GeekNet Recording";
const LONGEST: usize = 256;

/// Which devices are used for what.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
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

/// What the clock has to know of the music.
#[derive(Default)]
pub struct Beat {
    pub playing: AtomicBool,
    pub position: AtomicI64,
    pub frames: AtomicU64, // in one beat, times a thousand
    pub rate: AtomicU64,
}

type Out = Arc<Mutex<Option<(String, MidiOutputConnection)>>>;

pub struct Wires {
    wish: Wish,
    heard: Sender<(String, Vec<u8>)>,
    ins: Vec<(String, MidiInputConnection<()>)>,
    out: Out,
    known: [Vec<String>; 2],
    looked: Option<Instant>,
    clock: Arc<AtomicBool>,
}

/// The name without the numbers that ALSA gives anew every time.
fn plain(name: &str) -> String {
    match name.rsplit_once(' ') {
        Some((name, numbers)) if numbers.split_once(':').is_some_and(|(a, b)| [a, b].iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))) => name.into(),
        _ => name.into(),
    }
}

impl Wires {
    pub fn new(heard: Sender<(String, Vec<u8>)>, beat: Arc<Beat>) -> Self {
        let (out, clock) = (Out::default(), Arc::new(AtomicBool::new(false)));
        let (to, on) = (out.clone(), clock.clone());
        std::thread::spawn(move || keep_time(to, on, beat));
        Wires { wish: Wish::default(), heard, ins: vec![], out, known: Default::default(), looked: None, clock }
    }

    pub fn wish(&mut self, wish: Wish) {
        self.clock.store(wish.clock, Relaxed);
        self.wish = wish;
        self.looked = None;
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
        let (_, connection) = out.as_mut().ok_or("no_korg")?;
        connection.send(bytes).map_err(|_| "no_korg")
    }

    /// Looks every two seconds what is plugged in. Gives back the list when it is not what it was.
    pub fn tick(&mut self) -> Option<Value> {
        if self.looked.is_some_and(|looked| looked.elapsed() < Duration::from_secs(2)) {
            return None;
        }
        let first = self.looked.is_none();
        self.looked = Some(Instant::now());
        let list = |ports: Vec<Option<String>>| -> Vec<String> { ports.into_iter().flatten().map(|name| plain(&name)).filter(|name| !name.starts_with(NAME) && !name.starts_with("Midi Through")).collect() };
        // Without it, asking would only fill the journal of the computer.
        let there = !cfg!(target_os = "linux") || std::path::Path::new("/dev/snd/seq").exists();
        let ins = there.then(|| MidiInput::new(NAME).ok()).flatten();
        let outs = there.then(|| MidiOutput::new(NAME).ok()).flatten();
        let known = [
            ins.as_ref().map_or(vec![], |midi| list(midi.ports().iter().map(|port| midi.port_name(port).ok()).collect())),
            outs.as_ref().map_or(vec![], |midi| list(midi.ports().iter().map(|port| midi.port_name(port).ok()).collect())),
        ];
        let wanted: Vec<&String> = [&self.wish.keyboard, &self.wish.korg_in].into_iter().flatten().collect();
        self.ins.retain(|(name, _)| known[0].contains(name) && wanted.contains(&name));
        for name in wanted {
            if known[0].contains(name) && !self.ins.iter().any(|(open, _)| open == name) && let Some(connection) = self.listen(name) {
                self.ins.push((name.clone(), connection));
            }
        }
        if let Ok(mut out) = self.out.lock() {
            if out.as_ref().is_some_and(|(name, _)| !known[1].contains(name) || self.wish.korg_out.as_ref() != Some(name)) {
                *out = None;
            }
            if out.is_none() && let (Some(name), Some(midi)) = (&self.wish.korg_out, outs) {
                let port = midi.ports().into_iter().find(|port| midi.port_name(port).is_ok_and(|found| plain(&found) == *name));
                *out = port.and_then(|port| midi.connect(&port, "to KORG").ok()).map(|connection| (name.clone(), connection));
            }
        }
        if !first && known == self.known {
            return None;
        }
        self.known = known;
        let connected = [self.wish.keyboard.as_ref(), self.wish.korg_in.as_ref()].map(|name| name.is_some_and(|name| self.ins.iter().any(|(open, _)| open == name)));
        let out = self.out.lock().is_ok_and(|out| out.is_some());
        Some(json!({"is": "midi", "inputs": self.known[0], "outputs": self.known[1], "keyboard": connected[0], "korg": [connected[1], out]}))
    }

    fn listen(&self, name: &str) -> Option<MidiInputConnection<()>> {
        let mut midi = MidiInput::new(NAME).ok()?;
        midi.ignore(Ignore::TimeAndActiveSense);
        let port = midi.ports().into_iter().find(|port| midi.port_name(port).is_ok_and(|found| plain(&found) == name))?;
        let (heard, from) = (self.heard.clone(), name.to_string());
        let hear = move |_: u64, bytes: &[u8], _: &mut ()| {
            if !bytes.is_empty() && bytes.len() <= LONGEST {
                let _ = heard.send((from.clone(), bytes.to_vec()));
            }
        };
        midi.connect(&port, "keys", hear, ()).ok()
    }
}

/// Twenty-four times in a beat, while the song plays. The place that the sound card tells moves in steps, so a
/// clock of its own runs evenly and is only pulled gently towards it.
fn keep_time(out: Out, on: Arc<AtomicBool>, beat: Arc<Beat>) {
    let mut running: Option<(Instant, f64, i64)> = None; // a moment, the beat that it was, and the last tick sent
    let send = |bytes: &[u8]| {
        if let Ok(mut out) = out.lock() && let Some((_, connection)) = out.as_mut() {
            let _ = connection.send(bytes);
        }
    };
    loop {
        if !on.load(Relaxed) || !beat.playing.load(Acquire) {
            if running.take().is_some() {
                send(&[0xFC]);
            }
            std::thread::sleep(Duration::from_millis(if on.load(Relaxed) { 2 } else { 100 }));
            continue;
        }
        let (frames, rate) = (beat.frames.load(Relaxed) as f64 / 1000.0, beat.rate.load(Relaxed) as f64);
        if frames <= 0.0 || rate <= 0.0 {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        let told = beat.position.load(Acquire) as f64 / frames;
        let now = Instant::now();
        if told >= 0.0 {
            let mut fresh = false;
            let (moment, at, last) = running.get_or_insert_with(|| {
                fresh = true;
                (now, told, (told * 24.0).ceil() as i64 - 1)
            });
            let guess = *at + now.duration_since(*moment).as_secs_f64() * rate / frames;
            if fresh || (told - guess).abs() * frames / rate > 0.15 {
                // The song began, or jumped: the KORG is told the place, in sixteenths, and goes on from there.
                let sixteenth = (told * 4.0).ceil() as i64;
                if sixteenth == 0 {
                    send(&[0xFA]);
                } else {
                    let place = sixteenth.min(0x3FFF);
                    send(&[0xFC]);
                    send(&[0xF2, (place & 0x7F) as u8, (place >> 7) as u8]);
                    send(&[0xFB]);
                }
                (*moment, *at, *last) = (now, told, sixteenth * 6 - 1);
            } else {
                (*moment, *at) = (now, guess + (told - guess) * 0.02);
                while ((*last + 1) as f64) <= *at * 24.0 {
                    *last += 1;
                    send(&[0xF8]);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(1));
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
}
