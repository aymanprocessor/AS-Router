//! Keeps the user from cutting this computer off the Wi-Fi.

use std::ptr;

use anyhow::{Result, bail};
use windows_sys::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, ERROR_SUCCESS};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
    IF_TYPE_IEEE80211, IP_ADAPTER_ADDRESSES_LH,
};
use windows_sys::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows_sys::Win32::Networking::WinSock::AF_UNSPEC;

use crate::mac::Mac;
use crate::router::{Device, Mode, State};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Allowed,
    /// Ask first. These devices lose the Wi-Fi.
    Confirm(Vec<Device>),
    /// Do not do it, for this reason.
    Blocked(&'static str),
}

/// Whether the router may change to `mode`. `own` has the addresses of `wifi_macs()`.
pub fn check_mode(state: &State, mode: Mode, own: &[Mac]) -> Verdict {
    let is_listed = |mac: &Mac| state.list.contains(mac);
    match mode {
        Mode::Off => Verdict::Allowed,
        Mode::AllowListed if !own.iter().all(is_listed) => Verdict::Blocked(
            "This computer uses the Wi-Fi and is not in the list, so it would lose the connection. \
             Connect it with a cable, or add it first.",
        ),
        Mode::DenyListed if own.iter().any(is_listed) => Verdict::Blocked(
            "This computer uses the Wi-Fi and is in the list, so it would lose the connection. \
             Delete it from the list first.",
        ),
        Mode::AllowListed => Verdict::Confirm(wireless(state, |mac| !is_listed(mac))),
        Mode::DenyListed => Verdict::Confirm(wireless(state, is_listed)),
    }
}

/// Whether `mac` may be added to the list.
pub fn check_add(state: &State, mac: Mac, own: &[Mac]) -> Verdict {
    if state.mode != Mode::DenyListed {
        return Verdict::Allowed;
    }
    if own.contains(&mac) {
        return Verdict::Blocked("This is the computer you are using. It would lose the Wi-Fi.");
    }
    let lost = wireless(state, |found| *found == mac);
    if lost.is_empty() {
        Verdict::Allowed
    } else {
        Verdict::Confirm(lost)
    }
}

/// Whether `mac` may be removed from the list.
pub fn check_remove(state: &State, mac: Mac, own: &[Mac]) -> Verdict {
    if state.mode != Mode::AllowListed {
        return Verdict::Confirm(Vec::new());
    }
    if own.contains(&mac) {
        return Verdict::Blocked("This is the computer you are using. It would lose the Wi-Fi.");
    }
    Verdict::Confirm(wireless(state, |found| *found == mac))
}

fn wireless(state: &State, is_lost: impl Fn(&Mac) -> bool) -> Vec<Device> {
    let devices = state.devices.iter();
    devices
        .filter(|device| device.is_wireless && is_lost(&device.mac))
        .cloned()
        .collect()
}

/// The addresses with which this computer is on a Wi-Fi now. Empty when it uses a cable.
pub fn wifi_macs() -> Result<Vec<Mac>> {
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size: u32 = 16 * 1024;
    // The list can grow between two calls.
    for _ in 0..4 {
        // u64, because the entries need its alignment.
        let mut buffer = vec![0u64; size.div_ceil(8) as usize];
        let first: *mut IP_ADAPTER_ADDRESSES_LH = buffer.as_mut_ptr().cast();
        // SAFETY: `buffer` has at least `size` bytes, with the right alignment.
        let result =
            unsafe { GetAdaptersAddresses(AF_UNSPEC.into(), flags, ptr::null(), first, &mut size) };
        match result {
            ERROR_SUCCESS => {}
            ERROR_NO_DATA => return Ok(Vec::new()),
            ERROR_BUFFER_OVERFLOW => continue,
            error => bail!("Windows did not list the network adapters (error {error})"),
        }
        let mut macs = Vec::new();
        let mut next = first.cast_const();
        // SAFETY: Windows filled the list. Each entry is in `buffer`, and the last has no next.
        while let Some(adapter) = unsafe { next.as_ref() } {
            let is_wifi = adapter.IfType == IF_TYPE_IEEE80211;
            if is_wifi && adapter.OperStatus == IfOperStatusUp && adapter.PhysicalAddressLength == 6
            {
                let digits = adapter.PhysicalAddress[..6].iter();
                let text: String = digits.map(|byte| format!("{byte:02X}")).collect();
                macs.push(text.parse()?);
            }
            next = adapter.Next;
        }
        return Ok(macs);
    }
    bail!("the list of network adapters keeps changing")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mac(last: u8) -> Mac {
        format!("0200000000{last:02X}").parse().unwrap()
    }

    fn device(last: u8, is_wireless: bool) -> Device {
        Device {
            name: format!("device {last}"),
            ip: String::new(),
            mac: mac(last),
            is_wireless,
        }
    }

    /// Devices 1 and 2 are on the Wi-Fi, and 3 has a cable.
    fn state(mode: Mode, list: &[u8]) -> State {
        State {
            mode,
            list: list.iter().copied().map(mac).collect(),
            devices: vec![device(1, true), device(2, true), device(3, false)],
        }
    }

    fn is_blocked(verdict: Verdict) -> bool {
        matches!(verdict, Verdict::Blocked(_))
    }

    #[test]
    fn allowing_needs_this_computer_in_the_list() {
        let state = state(Mode::Off, &[1]);
        assert!(is_blocked(check_mode(&state, Mode::AllowListed, &[mac(2)])));
        let lost = Verdict::Confirm(vec![device(2, true)]);
        assert_eq!(check_mode(&state, Mode::AllowListed, &[mac(1)]), lost);
        // With a cable.
        assert_eq!(check_mode(&state, Mode::AllowListed, &[]), lost);
    }

    #[test]
    fn denying_must_not_hit_this_computer() {
        let state = state(Mode::Off, &[1]);
        assert!(is_blocked(check_mode(&state, Mode::DenyListed, &[mac(1)])));
        let lost = Verdict::Confirm(vec![device(1, true)]);
        assert_eq!(check_mode(&state, Mode::DenyListed, &[mac(2)]), lost);
    }

    #[test]
    fn turning_off_is_always_allowed() {
        let state = state(Mode::AllowListed, &[1]);
        assert_eq!(check_mode(&state, Mode::Off, &[mac(1)]), Verdict::Allowed);
    }

    #[test]
    fn adding_asks_only_when_a_device_is_lost() {
        let deny = state(Mode::DenyListed, &[]);
        assert!(is_blocked(check_add(&deny, mac(1), &[mac(1)])));
        let lost = Verdict::Confirm(vec![device(2, true)]);
        assert_eq!(check_add(&deny, mac(2), &[mac(1)]), lost);
        assert_eq!(check_add(&deny, mac(9), &[mac(1)]), Verdict::Allowed);
        let allow = state(Mode::AllowListed, &[]);
        assert_eq!(check_add(&allow, mac(1), &[mac(1)]), Verdict::Allowed);
    }

    #[test]
    fn removing_always_asks() {
        let allow = state(Mode::AllowListed, &[1, 2, 9]);
        assert!(is_blocked(check_remove(&allow, mac(1), &[mac(1)])));
        let lost = Verdict::Confirm(vec![device(2, true)]);
        assert_eq!(check_remove(&allow, mac(2), &[mac(1)]), lost);
        assert_eq!(
            check_remove(&allow, mac(9), &[mac(1)]),
            Verdict::Confirm(vec![])
        );
        let deny = state(Mode::DenyListed, &[1]);
        assert_eq!(
            check_remove(&deny, mac(1), &[mac(1)]),
            Verdict::Confirm(vec![])
        );
    }

    #[test]
    fn windows_lists_the_adapters() {
        wifi_macs().unwrap();
    }
}
