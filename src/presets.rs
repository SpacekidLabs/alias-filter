//! Presets. Factory ones are built in; Save writes the user's own as small JSON files
//! (same scheme as PHASER and the other effects).

use crate::ceiling::Controls;
use crate::{to_hz, to_oct, AliasFilterParams};
use crate::folders::{self, env_path};
use nih_plug::prelude::*;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    #[serde(skip)]
    pub name: &'static str,
    /// Hz, %, %, %, on, octaves under the ceiling.
    pub ceiling: f32,
    pub reso: f32,
    pub wide: f32,
    pub mix: f32,
    pub floor: bool,
    pub floor_oct: f32,
}

const fn q(name: &'static str, ceiling: f32, reso: f32, wide: f32, mix: f32) -> Preset {
    Preset { name, ceiling, reso, wide, mix, floor: false, floor_oct: 2. }
}
const fn floor(mut p: Preset, oct: f32) -> Preset {
    p.floor = true;
    p.floor_oct = oct;
    p
}

pub const FACTORY: &[Preset] = &[
    // The ear test's four stars: CEILING, GLOW, WIDE, CEILING + FLOOR.
    q("Default", 2_400., 0., 0., 100.),
    q("Ringing Edge", 1_600., 60., 0., 100.),
    q("Split Ears", 1_800., 0., 30., 100.),
    floor(q("Two Walls", 2_400., 35., 30., 100.), 2.),
    // Then some more.
    q("Low Ceiling", 500., 20., 0., 100.),
    q("Cellar", 180., 0., 0., 100.),
    q("Glass Top", 7_000., 45., 20., 100.),
    q("Folded Air", 4_500., 0., 100., 60.),
    q("Half In", 900., 25., 0., 50.),
    floor(q("One Octave Room", 1_400., 0., 0., 100.), 1.),
    floor(q("Tall Room", 6_000., 30., 15., 100.), 4.),
    q("Whistle", 3_200., 100., 40., 100.),
];

/// What the controls say now, as a preset.
pub fn capture(p: &AliasFilterParams) -> Preset {
    Preset { name: "", ceiling: to_hz(p.ceiling.value()), reso: p.reso.value(), wide: p.wide.value(), mix: p.mix.value(), floor: p.floor.value(), floor_oct: p.floor_oct.value() }
}

pub fn apply(setter: &ParamSetter, p: &AliasFilterParams, q: &Preset) {
    fn set<P: Param>(setter: &ParamSetter, param: &P, v: P::Plain) {
        setter.begin_set_parameter(param);
        setter.set_parameter(param, v);
        setter.end_set_parameter(param);
    }
    set(setter, &p.ceiling, to_oct(q.ceiling));
    set(setter, &p.reso, q.reso);
    set(setter, &p.wide, q.wide);
    set(setter, &p.mix, q.mix);
    set(setter, &p.floor, q.floor);
    set(setter, &p.floor_oct, q.floor_oct);
}

/// The settings the engine runs for a preset.
pub fn controls(q: &Preset) -> Controls {
    Controls { ceiling: q.ceiling, reso: q.reso / 100., wide: q.wide / 100., mix: q.mix / 100., floor: q.floor, floor_oct: q.floor_oct }
}

/// Whether two presets sound different (the name's star).
pub fn differs(a: &Preset, b: &Preset) -> bool {
    a.floor != b.floor || (a.ceiling / b.ceiling - 1.).abs() > 0.002 || (a.floor_oct - b.floor_oct).abs() > 0.005 || [(a.reso, b.reso), (a.wide, b.wide), (a.mix, b.mix)].iter().any(|(x, y)| (x - y).abs() > 0.05)
}

const EXTENSION: &str = "aliasfilterpreset";
const MAX_FILE: u64 = 64 * 1024;

#[derive(Serialize, Deserialize)]
struct File {
    format: String,
    version: u32,
    name: String,
    preset: Preset,
}

pub fn to_json(name: &str, p: &Preset) -> String {
    serde_json::to_string_pretty(&File { format: "alias-filter-preset".into(), version: 1, name: name.into(), preset: p.clone() }).unwrap_or_default()
}

pub fn from_json(text: &str) -> Option<(String, Preset)> {
    let f: File = serde_json::from_str(text).ok()?;
    let p = f.preset;
    let ok = f.format == "alias-filter-preset"
        && [p.ceiling, p.reso, p.wide, p.mix, p.floor_oct].iter().all(|v| v.is_finite());
    ok.then_some((f.name, p))
}

pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub preset: Preset,
}

/// `~/Library/Audio/Presets/SpaceKidLabs/ALIAS FILTER` on macOS,
/// `%APPDATA%\Audio\Presets\SpaceKidLabs\ALIAS FILTER` on Windows,
/// `~/.local/share/SpaceKidLabs/ALIAS FILTER/Presets` elsewhere. Saved in the first, read from all (see `folders`).
fn user_folders() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        env_path("HOME").map_or(Vec::new(), |h| folders::mac(&h, "Library/Audio/Presets/SpaceKidLabs/ALIAS FILTER"))
    } else if cfg!(target_os = "windows") {
        env_path("APPDATA")
            .or_else(|| env_path("USERPROFILE").map(|u| u.join("AppData").join("Roaming")))
            .map(|a| a.join("Audio").join("Presets").join("SpaceKidLabs").join("ALIAS FILTER"))
            .into_iter()
            .collect()
    } else {
        folders::linux("SpaceKidLabs/ALIAS FILTER/Presets")
    }
}

/// The user's own presets.
pub struct Library {
    /// Saves go in the first; the others are only read.
    dirs: Vec<PathBuf>,
    pub entries: Vec<Entry>,
}

impl Library {
    pub fn user() -> Self {
        Self::at_dirs(user_folders())
    }

    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self::at_dirs(vec![dir.into()])
    }

    fn at_dirs(dirs: Vec<PathBuf>) -> Self {
        let mut l = Self { dirs, entries: Vec::new() };
        l.refresh();
        l
    }

    pub fn refresh(&mut self) {
        self.entries.clear();
        for dir in &self.dirs {
            let Ok(files) = fs::read_dir(dir) else { continue };
            let newer = self.entries.len();
            for path in files.flatten().map(|f| f.path()) {
                let ok = path.extension().is_some_and(|e| e == EXTENSION) && fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE);
                if let Some((name, preset)) = ok.then(|| fs::read_to_string(&path).ok().and_then(|t| from_json(&t))).flatten() {
                    if !self.entries[..newer].iter().any(|e| e.name == name) {
                        self.entries.push(Entry { name, path, preset });
                    }
                }
            }
        }
        self.entries.sort_by_key(|e| e.name.to_lowercase());
    }

    /// The file for this name: the one it has, or the first free one. Different names can ask for the
    /// same file ("a?b" and "a_b"); the second one gets a number, so neither is lost.
    fn path_for(&self, dir: &Path, name: &str, file: &str) -> PathBuf {
        if let Some(e) = self.entries.iter().find(|e| e.name == name && e.path.parent() == Some(dir)) {
            return e.path.clone();
        }
        let lower = |p: &Path| p.to_string_lossy().to_lowercase();
        let mut n = 1;
        loop {
            let path = dir.join(if n == 1 { format!("{file}.{EXTENSION}") } else { format!("{file} {n}.{EXTENSION}") });
            if !path.exists() {
                return path;
            }
            // Only the case differs: on most Macs and on Windows that is the same file.
            let same = |e: &&Entry| lower(&e.path) == lower(&path) && e.name.to_lowercase() == name.to_lowercase();
            if let Some(e) = self.entries.iter().find(same) {
                return e.path.clone();
            }
            n += 1;
        }
    }

    /// Saves (replacing one of the same name); returns its index.
    pub fn save(&mut self, name: &str, p: &Preset) -> Option<usize> {
        let name: String = name.trim().trim_end_matches('*').trim().chars().filter(|c| !c.is_control()).take(40).collect();
        if name.is_empty() {
            return None;
        }
        let file: String = name.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' }).collect();
        let mut file = file.trim().to_owned();
        if cfg!(windows) && folders::windows_reserved(&file) {
            file.insert(0, '_');
        }
        self.refresh();
        let path = self.path_for(self.dirs.first()?, &name, &file);
        folders::write_whole(&path, &to_json(&name, p)).ok()?;
        self.refresh();
        self.entries.iter().position(|e| e.path == path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ceiling::Engine;

    #[test]
    fn factory_presets_all_sound_and_differ() {
        let sounds: Vec<Vec<f32>> = FACTORY
            .iter()
            .map(|p| {
                let (mut e, c) = (Engine::new(48_000.), controls(p));
                e.settle(&c);
                (0..48_000).flat_map(|i| { let x = 0.4 * (2. * (i as f32 * 110. / 48_000.).fract() - 1.); e.process([x, x], 2, &c) }).skip(24_000).collect()
            })
            .collect();
        for (i, a) in sounds.iter().enumerate() {
            let rms = (a.iter().map(|v| v * v).sum::<f32>() / a.len() as f32).sqrt();
            println!("{} {rms:.3}", FACTORY[i].name);
            assert!(rms > 0.05 && rms < 0.7, "{} level {rms}", FACTORY[i].name);
            for (j, b) in sounds.iter().enumerate().skip(i + 1) {
                assert!(a.iter().zip(b).map(|(x, y)| (x - y).abs()).sum::<f32>() > 1., "{} and {} sound the same", FACTORY[i].name, FACTORY[j].name);
                assert!(FACTORY[i].name != FACTORY[j].name && differs(&FACTORY[i], &FACTORY[j]));
            }
        }
    }

    #[test]
    fn a_preset_survives_json_and_saving() {
        let dir = std::env::temp_dir().join(format!("alias-filter-presets-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut lib = Library::at(&dir);
        let p = Preset { name: "", ..FACTORY[3].clone() };
        let i = lib.save("My room*", &p).unwrap();
        assert_eq!(lib.entries[i].name, "My room");
        assert_eq!(lib.entries[i].preset, p);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn junk_files_are_ignored() {
        assert!(from_json("{}").is_none());
        assert!(from_json(r#"{"format":"phaser-preset","version":1,"name":"x"}"#).is_none());
    }

    /// fax#17: "a?b" and "a_b" are the same file name.
    #[test]
    fn names_that_share_a_file_name_are_both_kept() {
        let dir = std::env::temp_dir().join(format!("skl-clash-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut l = Library::at(&dir);
        let names = |l: &Library| l.entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
        for name in ["a_b", "a?b", "a*b"] {
            let i = l.save(name, &FACTORY[0]).unwrap();
            assert_eq!(l.entries[i].name, name);
        }
        assert_eq!(l.entries.len(), 3, "{:?}", names(&l));
        // The same name again replaces its own, and nothing else.
        for name in ["a?b", "a_b", "a*b"] {
            let i = l.save(name, &FACTORY[1]).unwrap();
            let (e, wanted) = (&l.entries[i], FACTORY[1].clone());
            assert_eq!((e.name.as_str(), &e.preset), (name, &Preset { name: e.preset.name.clone(), ..wanted }));
        }
        assert_eq!(l.entries.len(), 3, "{:?}", names(&l));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Saved from inside a sandbox by an older version.
    #[test]
    fn presets_in_an_old_folder_still_show() {
        let dir = std::env::temp_dir().join(format!("skl-old-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (new, old) = (dir.join("new"), dir.join("old"));
        Library::at(&old).save("Before", &FACTORY[0]).unwrap();
        Library::at(&old).save("Both", &FACTORY[0]).unwrap();
        let mut l = Library::at_dirs(vec![new.clone(), old.clone()]);
        l.save("Both", &FACTORY[1]).unwrap();
        let found: Vec<_> = l.entries.iter().map(|e| (e.name.as_str(), e.path.parent().unwrap())).collect();
        assert_eq!(found, [("Before", old.as_path()), ("Both", new.as_path())]);
        fs::remove_dir_all(&dir).unwrap();
    }
}
