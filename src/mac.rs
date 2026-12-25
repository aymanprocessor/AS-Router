//! The address of a network device.

use std::fmt;
use std::str::FromStr;

use anyhow::{Error, Result, bail};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Mac([u8; 6]);

impl Mac {
    /// As the router writes it: `AABBCCDDEEFF`.
    pub fn router_text(self) -> String {
        self.0.map(|byte| format!("{byte:02X}")).concat()
    }
}

impl FromStr for Mac {
    type Err = Error;

    fn from_str(text: &str) -> Result<Self> {
        let digits: Option<Vec<u8>> = text
            .chars()
            .filter(|letter| !matches!(letter, ':' | '-' | '.') && !letter.is_whitespace())
            .map(|letter| letter.to_digit(16).map(|digit| digit as u8))
            .collect();
        let Some(digits) = digits.filter(|digits| digits.len() == 12) else {
            bail!("A MAC address has 12 digits from 0 to F, such as AA:BB:CC:DD:EE:F0");
        };
        let mut bytes = [0; 6];
        for (byte, pair) in bytes.iter_mut().zip(digits.chunks(2)) {
            *byte = pair[0] << 4 | pair[1];
        }
        // The lowest bit of the first byte marks an address for many devices at once.
        if bytes == [0; 6] || bytes[0] & 1 == 1 {
            bail!("This address does not belong to a single device");
        }
        Ok(Self(bytes))
    }
}

impl fmt::Display for Mac {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0.map(|byte| format!("{byte:02X}")).join(":"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_every_format() {
        for text in [
            "aa:bb:cc:dd:ee:f0",
            "AA-BB-CC-DD-EE-F0",
            " aabbccddeef0 ",
            "aa bb cc dd ee f0",
        ] {
            let mac: Mac = text.parse().unwrap();
            assert_eq!(mac.router_text(), "AABBCCDDEEF0");
            assert_eq!(mac.to_string(), "AA:BB:CC:DD:EE:F0");
        }
    }

    #[test]
    fn rejects_wrong_addresses() {
        for text in [
            "",
            "AABBCC",
            "AA:BB:CC:DD:EE:F0:11",
            "GG:BB:CC:DD:EE:F0",
            "هاتف",
            "FF:FF:FF:FF:FF:FF",
            "01:00:5E:00:00:01",
            "00:00:00:00:00:00",
        ] {
            assert!(text.parse::<Mac>().is_err(), "{text}");
        }
    }
}
