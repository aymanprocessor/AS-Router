//! The names that the user gives to devices. Only this program knows them, not the router.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{fs, io};

use anyhow::{Context, Result, bail};

use crate::mac::Mac;
use crate::settings;

pub const MAX_LENGTH: usize = 40;

/// A file with one line for each device: the address, a space and the name.
#[derive(Default)]
pub struct Names {
    /// None if the file could not be read. Then it is not written either, so that nothing is lost.
    path: Option<PathBuf>,
    names: BTreeMap<Mac, String>,
}

impl Names {
    /// The names of this Windows account. The first time they come from the folder of the program
    /// when it was called Router MAC.
    pub fn load_default() -> Result<Self> {
        let path = settings::folder()?.join("names.txt");
        Self::load_or_copy(path, &settings::old_folder()?.join("names.txt"))
    }

    fn load_or_copy(path: PathBuf, old: &Path) -> Result<Self> {
        if !path.exists() && old.exists() {
            let folder = path.parent().unwrap_or(Path::new("."));
            fs::create_dir_all(folder)
                .and_then(|()| fs::copy(old, &path))
                .context("The names of the devices could not be copied")?;
        }
        Self::load(path)
    }

    pub fn load(path: PathBuf) -> Result<Self> {
        let text = match fs::read_to_string(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => String::new(),
            text => text.context("The names of the devices could not be read")?,
        };
        let lines = text.lines().filter_map(|line| {
            let (mac, name) = line.split_once(' ')?;
            Some((mac.parse().ok()?, clean(name))).filter(|(_, name)| !name.is_empty())
        });
        Ok(Self {
            names: lines.collect(),
            path: Some(path),
        })
    }

    pub fn get(&self, mac: Mac) -> Option<&str> {
        self.names.get(&mac).map(String::as_str)
    }

    /// Saves a name. An empty one removes it, so that the name from the router is used again.
    pub fn set(&mut self, mac: Mac, name: &str) -> Result<()> {
        let Some(path) = &self.path else {
            bail!("The name was not saved, because the file with the names could not be read");
        };
        let mut names = self.names.clone();
        match clean(name) {
            name if name.is_empty() => names.remove(&mac),
            name => names.insert(mac, name),
        };
        let text: String = names
            .iter()
            .map(|(mac, name)| format!("{mac} {name}\n"))
            .collect();
        let write = || {
            if let Some(folder) = path.parent() {
                fs::create_dir_all(folder)?;
            }
            // First next to it, so that a failure cannot leave half a file.
            let new = path.with_extension("new");
            fs::write(&new, text)?;
            fs::rename(&new, path)
        };
        write().context("The name was not saved")?;
        self.names = names;
        Ok(())
    }
}

/// One line without spaces at its ends, and not too long.
fn clean(name: &str) -> String {
    let words: Vec<&str> = name
        .split(|letter: char| letter.is_whitespace() || letter.is_control())
        .filter(|word| !word.is_empty())
        .collect();
    let name: String = words.join(" ").chars().take(MAX_LENGTH).collect();
    name.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use std::env;

    use super::*;

    fn folder(name: &str) -> PathBuf {
        let folder = env::temp_dir().join(format!("router-mac-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        folder
    }

    #[test]
    fn names_are_kept() {
        let folder = folder("names");
        let path = folder.join("sub").join("names.txt");
        let first: Mac = "02000000000A".parse().unwrap();
        let second: Mac = "02000000000B".parse().unwrap();
        let mut names = Names::load(path.clone()).unwrap();
        assert_eq!(names.get(first), None);
        names.set(first, "  موبايل\n سارة ").unwrap();
        names.set(second, &"x".repeat(100)).unwrap();
        let mut names = Names::load(path.clone()).unwrap();
        assert_eq!(names.get(first), Some("موبايل سارة"));
        assert_eq!(names.get(second), Some(&*"x".repeat(MAX_LENGTH)));
        names.set(first, " ").unwrap();
        let names = Names::load(path).unwrap();
        assert_eq!(names.get(first), None);
        assert!(names.get(second).is_some());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn names_of_the_old_program_are_copied_once() {
        let folder = folder("old");
        let (old, new) = (folder.join("old.txt"), folder.join("new").join("names.txt"));
        fs::create_dir_all(&folder).unwrap();
        fs::write(&old, "02:00:00:00:00:0A Phone\n").unwrap();
        let mac: Mac = "02000000000A".parse().unwrap();
        let mut names = Names::load_or_copy(new.clone(), &old).unwrap();
        assert_eq!(names.get(mac), Some("Phone"));
        names.set(mac, "").unwrap();
        assert_eq!(Names::load_or_copy(new, &old).unwrap().get(mac), None);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn unreadable_names_are_not_overwritten() {
        let folder = folder("unreadable");
        fs::create_dir_all(&folder).unwrap();
        let path = folder.join("names.txt");
        fs::write(&path, [0xFF, 0xFE, 0x00]).unwrap();
        assert!(Names::load(path.clone()).is_err());
        let mac: Mac = "02000000000A".parse().unwrap();
        assert!(Names::default().set(mac, "Phone").is_err());
        assert_eq!(fs::read(path).unwrap(), [0xFF, 0xFE, 0x00]);
        fs::remove_dir_all(folder).unwrap();
    }
}
