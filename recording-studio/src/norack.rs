//! Where there are no processes for plug-ins yet, on Windows. A song that has some is heard without them, and does not
//! go out without them.

use crate::dsp::Stereo;
use crate::plug::{Fit, Fitted};
use serde_json::{Value, json};

/// There is never one.
pub struct Patch {
    pub key: u64,
    never: std::convert::Infallible,
}

impl Patch {
    pub fn delay(&self) -> usize {
        match self.never {}
    }

    pub fn take_over(&mut self, _: &mut Patch) {}
    pub fn run(&mut self, _: &mut Stereo, _: usize, _: Option<i64>, _: bool) {}
    pub fn wake(&self) {}
}

#[derive(Default)]
pub struct Racks {
    left: Vec<u32>, // what was asked for and is not said yet
}

impl Racks {
    pub fn want(&mut self, chains: Vec<Fit>) {
        self.left = chains.iter().flat_map(|fit| &fit.plugs).map(|plug| plug.id).collect();
    }

    pub fn again(&mut self, plug: u32) {
        self.left.push(plug);
    }

    pub fn tempo(&mut self, _: f64) {}
    pub fn switch(&mut self, _: u32, _: bool) {}
    pub fn turn(&mut self, _: u32, _: u32, _: f64, _: u64) {}

    pub fn tick(&mut self, say: &mut dyn FnMut(Value)) -> bool {
        if !self.left.is_empty() {
            say(json!({"is": "plug_fell", "plugs": std::mem::take(&mut self.left), "hung": false, "out": true}));
        }
        false
    }

    pub fn about(&self, _: u32, _: &[Fitted], _: usize) -> Option<(u64, usize)> {
        None
    }

    pub fn patch(&self, _: u32, _: &[Fitted], _: (u64, usize)) -> Option<Box<Patch>> {
        None
    }

    pub fn now(&self) -> Vec<Value> {
        vec![]
    }
}

pub type Fault = (&'static str, Option<u32>);

pub struct Patient(std::convert::Infallible);

impl Patient {
    pub fn new(fit: Fit) -> Result<Self, Fault> {
        Err(("plug_failed", fit.plugs.first().map(|plug| plug.id)))
    }

    pub fn begin(&mut self) -> Result<(), Fault> {
        match self.0 {}
    }

    pub fn run(&mut self, _: &mut Stereo, _: impl FnMut(&mut Stereo) -> Result<(), Fault>) -> Result<(), Fault> {
        match self.0 {}
    }
}
