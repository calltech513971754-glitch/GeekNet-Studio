//! Plug-ins of other makers, as the studio, the engine and the pages speak about them. Two open kinds are known, CLAP and
//! VST3, both under the MIT licence, and on a Mac its own, the Audio Units. What a plug-in costs and who may use it is not
//! known here: whoever installs one has to have the right to.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// How many plug-ins one track, or the whole mix, may have.
pub const MOST_PLUGS: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Clap,
    Vst3,
    /// Only on a Mac. Anywhere else a song with such a plug-in opens too, says that it is not there, and keeps it.
    Au,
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

/// Some call the frequency of every band of an equalizer "Frequency". These get numbers, in the order of the plug-in.
pub fn tell_apart(knobs: &mut [Knob]) {
    let mut names: HashMap<(String, String), (u32, u32)> = HashMap::new();
    let called = |knob: &Knob| (knob.group.clone(), knob.name.clone());
    knobs.iter().for_each(|knob| names.entry(called(knob)).or_default().0 += 1);
    for knob in knobs {
        if let Some((2.., number)) = names.get_mut(&called(knob)) {
            *number += 1;
            knob.name = format!("{} {number}", knob.name).trim().into();
        }
    }
}

/// One plug-in of a track, as the engine is told.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fitted {
    pub id: u32, // of the project, so no other one has it
    pub kind: Kind,
    pub path: PathBuf,
    pub code: String,
    pub wet: f32, // how much of it is heard, from 0 to 1
    pub state: Option<PathBuf>, // the file with its settings
    pub serial: u64,            // grows whenever the settings are to be read from that file again
    #[serde(default)]
    pub out: bool, // it fell too often, and is left out
}

/// All that the process with the plug-ins of one track has to know at first.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Fit {
    pub rate: u32,
    pub offline: bool, // for an export, which has time
    pub tempo: f64,
    pub beats: u32,
    pub states: PathBuf, // the folder where the settings are kept
    pub plugs: Vec<Fitted>,
}

/// What an attempt with a plug-in has shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tried {
    pub mono: bool, // it makes one side of two
    pub delay: usize,
    pub knobs: usize,
    pub load: f32,   // the part of one processor that it needs
    pub keeps: bool, // whether its settings can be kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knobs_with_one_name_are_told_apart() {
        let knob = |group: &str, name: &str| Knob { group: group.into(), name: name.into(), ..Knob::default() };
        let mut knobs = vec![knob("", "Gain"), knob("", "Frequency"), knob("", "Q"), knob("Low", "Q"), knob("", "Frequency"), knob("", ""), knob("", "Frequency"), knob("", "")];
        tell_apart(&mut knobs);
        assert_eq!(knobs.iter().map(|knob| knob.name.as_str()).collect::<Vec<_>>(), ["Gain", "Frequency 1", "Q", "Q", "Frequency 2", "1", "Frequency 3", "2"]);
    }
}
