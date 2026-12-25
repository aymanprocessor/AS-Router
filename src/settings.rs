//! What the program keeps between two starts, except the login.

use std::path::PathBuf;
use std::{env, fs};

use anyhow::{Context, Result};
use serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq)]
pub struct Settings {
    pub check_updates: bool,
}

impl Settings {
    /// Uses the defaults for what is missing or cannot be read.
    pub fn load() -> Self {
        let text = folder().and_then(|folder| Ok(fs::read_to_string(folder.join(FILE))?));
        Self::from_text(&text.unwrap_or_default())
    }

    fn from_text(text: &str) -> Self {
        let saved: Value = serde_json::from_str(text).unwrap_or_default();
        Self {
            check_updates: saved["check_updates"].as_bool().unwrap_or(true),
        }
    }

    pub fn save(&self) -> Result<()> {
        let folder = folder()?;
        let text = json!({ "check_updates": self.check_updates }).to_string();
        fs::create_dir_all(&folder)
            .and_then(|()| fs::write(folder.join(FILE), text))
            .context("The settings were not saved")
    }
}

const FILE: &str = "settings.json";

/// The folder of this Windows account for the files of the program.
pub fn folder() -> Result<PathBuf> {
    Ok(app_data()?.join("AS Router"))
}

/// The folder from when the program was called Router MAC.
pub fn old_folder() -> Result<PathBuf> {
    Ok(app_data()?.join("Router MAC"))
}

fn app_data() -> Result<PathBuf> {
    let folder = env::var_os("APPDATA").context("Windows did not say where to keep settings")?;
    Ok(PathBuf::from(folder))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_settings_are_the_defaults() {
        for (text, check_updates) in [
            ("", true),
            ("{", true),
            (r#"{"check_updates":1}"#, true),
            (r#"{"check_updates":false}"#, false),
        ] {
            assert_eq!(Settings::from_text(text), Settings { check_updates });
        }
    }
}
