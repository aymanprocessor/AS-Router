//! Turns on "Allow listed" without cutting off the devices that the user chose: all of them are
//! in the list before the mode changes.

use crate::mac::Mac;
use crate::router::{Change, Mode, Result, Router, RouterError, State};

/// What the user saw and chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub seen: Mode,
    /// The list that the user saw. These addresses can connect afterwards.
    pub listed: Vec<Mac>,
    pub add: Vec<Mac>,
    /// The devices on the Wi-Fi that the user left out.
    pub without: Vec<Mac>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Done(State),
    /// The router shows something that the user has not seen. The mode was not turned on.
    Changed(State),
    /// The mode was not turned on, or it is not sure that it was.
    Stopped {
        step: Step,
        error: RouterError,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    TurnOff,
    /// Adding an address: which one of how many, from 1.
    Add(Mac, usize, usize),
    TurnOn,
}

/// `own` has the addresses with which this computer is on the Wi-Fi. They are always added.
/// `report` is called before each step. An error means that nothing was sent.
pub fn run(
    router: &Router,
    plan: &Plan,
    own: &[Mac],
    mut report: impl FnMut(Step),
) -> Result<Outcome> {
    let mut add: Vec<Mac> = Vec::new();
    for mac in own.iter().chain(&plan.add) {
        if !plan.listed.contains(mac) && !add.contains(mac) {
            add.push(*mac);
        }
    }
    let mut steps = Vec::new();
    if plan.seen == Mode::DenyListed {
        // In this mode each address that is added would lose the Wi-Fi.
        steps.push(Step::TurnOff);
    }
    let count = add.len();
    let adds = add.iter().enumerate();
    steps.extend(adds.map(|(index, mac)| Step::Add(*mac, index + 1, count)));
    steps.push(Step::TurnOn);

    let mut mode = plan.seen;
    let mut list = plan.listed.clone();
    let is_known =
        |mac: &Mac| plan.listed.contains(mac) || add.contains(mac) || plan.without.contains(mac);
    // The first time an error is not a reason to wait, because nothing has changed yet.
    let mut snapshot = router.read()?;
    for step in steps {
        let state = &snapshot.state;
        let mut wireless = state.devices.iter().filter(|device| device.is_wireless);
        let is_expected = state.mode == mode
            && sorted(&state.list) == sorted(&list)
            && wireless.all(|device| is_known(&device.mac));
        if !is_expected {
            return Ok(Outcome::Changed(snapshot.state));
        }
        report(step);
        let change = match step {
            Step::TurnOff => Change::SetMode(Mode::Off),
            Step::Add(mac, ..) => Change::Add(mac),
            Step::TurnOn => Change::SetMode(Mode::AllowListed),
        };
        match router.apply(snapshot, change) {
            Ok(state) if step == Step::TurnOn => return Ok(Outcome::Done(state)),
            Ok(state) => (mode, list) = (state.mode, state.list),
            Err(error) => return Ok(Outcome::Stopped { step, error }),
        }
        snapshot = match router.read_after_change() {
            Ok(snapshot) => snapshot,
            Err(error) => return Ok(Outcome::Stopped { step, error }),
        };
    }
    Ok(Outcome::Changed(snapshot.state))
}

fn sorted(list: &[Mac]) -> Vec<Mac> {
    let mut list = list.to_vec();
    list.sort();
    list
}
