//! Every setting on a controller, as the raw variables it stores. What
//! this tool doesn't know is kept as it is, so nothing gets lost between
//! a device, a file and back.

use std::collections::BTreeMap;
use std::fmt::Write;

use crate::check;
use crate::device::{Device, Error, Result};
use crate::protocol::{Fields, variable};
use crate::say;
use crate::text::Text;

/// A variable, and a slot from 1 for an array; slot 0 is no array.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id {
    pub variable: u8,
    pub slot: u8,
}

impl Id {
    pub const fn one(variable: u8) -> Self {
        Self { variable, slot: 0 }
    }
    pub const fn at(variable: u8, slot: u8) -> Self {
        Self { variable, slot }
    }
    /// The bytes a value has in a message.
    fn length(self) -> usize {
        if self.slot == 0 { 6 } else { 5 }
    }
}

impl std::fmt::Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.slot {
            0 => write!(f, "{}", self.variable),
            slot => write!(f, "{}[{slot}]", self.variable),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Settings {
    values: BTreeMap<Id, Vec<u8>>,
}

/// A settings file: the settings, and the names given to outputs and
/// remote control codes, which are only kept on the PC.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct File {
    pub settings: Settings,
    pub labels: Option<Labels>,
}

impl Settings {
    pub fn set(&mut self, id: Id, mut value: Vec<u8>) {
        value.resize(id.length(), 0);
        self.values.insert(id, value);
    }

    pub fn get(&self, id: Id) -> Option<&[u8]> {
        self.values.get(&id).map(Vec::as_slice)
    }

    pub fn has(&self, id: Id) -> bool {
        self.values.contains_key(&id)
    }

    pub fn iter(&self) -> impl Iterator<Item = (Id, &[u8])> {
        self.values.iter().map(|(id, v)| (*id, v.as_slice()))
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn byte(&self, id: Id, at: usize) -> u8 {
        self.get(id).and_then(|v| Fields(v).u8(at)).unwrap_or(0)
    }

    /// A little-endian number of `width` bytes.
    pub fn number(&self, id: Id, at: usize, width: usize) -> u32 {
        (0..width).fold(0, |n, i| n | u32::from(self.byte(id, at + i)) << (8 * i))
    }

    pub fn set_byte(&mut self, id: Id, at: usize, to: u8) {
        self.set_number(id, at, 1, to.into());
    }

    /// Does nothing to a variable the device doesn't have.
    pub fn set_number(&mut self, id: Id, at: usize, width: usize, to: u32) {
        if let Some(value) = self.values.get_mut(&id) {
            for (byte, new) in value.iter_mut().skip(at).take(width).zip(to.to_le_bytes()) {
                *byte = new;
            }
        }
    }

    /// The slots an array variable has.
    pub fn slots(&self, variable: u8) -> Vec<u8> {
        let ids = self
            .values
            .keys()
            .filter(|id| id.variable == variable && id.slot > 0);
        ids.map(|id| id.slot).collect()
    }

    /// The variables that differ from `old`, with their new values.
    /// Those the device doesn't have are left out.
    pub fn changes(&self, old: &Self) -> Vec<(Id, Vec<u8>)> {
        let known = self.values.iter().filter(|(id, _)| old.has(**id));
        known
            .filter(|(id, v)| {
                old.get(**id).map(|o| comparable(**id, o)) != Some(comparable(**id, v))
            })
            .map(|(id, v)| (*id, v.clone()))
            .collect()
    }

    /// Takes over what `other` has, for the variables that are here.
    pub fn overlay(&mut self, other: &Self) {
        for (id, value) in other.iter() {
            if self.has(id) {
                self.set(id, value.to_vec());
            }
        }
    }

    /// Reads everything. `progress` gets the part done, 0 to 1.
    pub fn read(device: &mut Device, mut progress: impl FnMut(f32)) -> Result<Self> {
        let described = device.variable(variable::DESCRIBE)?;
        let (Some(&scalars), Some(&arrays)) = (described.first(), described.get(1)) else {
            return Err(Error::Unexpected(say!("the list of settings is too short")));
        };
        let mut ids: Vec<Id> = (1..=scalars).map(Id::one).collect();
        // The arrays are at the top of the range, up to 255.
        for id in (0..=u8::MAX).skip(256 - usize::from(arrays)) {
            let slots = device.array_variable(id, 0)?.first().copied().unwrap_or(0);
            ids.extend((1..=slots).map(|slot| Id::at(id, slot)));
        }
        let mut settings = Self::default();
        let total = ids.len().max(1) as f32;
        for (n, id) in ids.into_iter().enumerate() {
            settings.set(id, device.setting(id)?);
            progress((n + 1) as f32 / total);
        }
        Ok(settings)
    }

    /// Writes what differs from what is on the device, checks that it
    /// arrived, saves it to flash and lets the device restart with it.
    /// Returns how many variables changed.
    pub fn program(&self, device: &mut Device, mut progress: impl FnMut(f32)) -> Result<usize> {
        let old = Self::read(device, |p| progress(p * 0.7))?;
        // As the device will have them: with what it has and this lacks.
        let mut whole = old.clone();
        whole.overlay(self);
        let known = check::unbootable(&old);
        if let Some(problem) = check::unbootable(&whole)
            .into_iter()
            .find(|p| !known.contains(p))
        {
            return Err(Error::Unexpected(say!(
                "the controller would not start with these settings: {problem} Nothing was written",
                problem: problem,
            )));
        }
        let changes = self.changes(&old);
        let total = changes.len().max(1) as f32;
        for (n, (id, value)) in changes.iter().enumerate() {
            device.set_setting(*id, value)?;
            let kept = device.setting(*id)?;
            if comparable(*id, &kept) != comparable(*id, value) {
                // Back to what it had, in case something else saves.
                for (id, _) in changes.iter().take(n + 1) {
                    device.set_setting(*id, old.get(*id).unwrap_or_default())?;
                }
                return Err(Error::Unexpected(say!(
                    "the controller did not take setting {id}: sent {sent}, it has {kept}. \
                     Its settings are as they were",
                    id = id,
                    sent = format!("{value:?}"),
                    kept = format!("{kept:?}"),
                )));
            }
            progress(0.7 + 0.3 * (n + 1) as f32 / total);
        }
        if !changes.is_empty() {
            // The firmware leaves them as they are while it restarts.
            device.all_outputs_off()?;
            device.save(true)?;
        }
        Ok(changes.len())
    }
}

/// A value without the bytes that only the device decides.
fn comparable(id: Id, value: &[u8]) -> Vec<u8> {
    let mut value = value.to_vec();
    value.resize(id.length(), 0);
    let used = match id.variable {
        2 | 12 => 1,
        5 | 16 | 17 | 18 | 20 | 23 => 2,
        7 | 15 | 19 | 252 | 253 => 3,
        1 | 6 | 250 | 255 => 4,
        4 | 8 | 9 | 11 | 21 | 251 | 254 => 5,
        _ => 6,
    };
    value.truncate(used);
    // The firmware takes no interval as its default.
    if id.variable == 3 && value.get(2..6) == Some([0; 4].as_slice()) {
        value.splice(2.., 8333u32.to_le_bytes());
    }
    // The top bits of the filter flags say what the firmware can do.
    if let (19, Some(flags)) = (id.variable, value.get_mut(2)) {
        *flags &= 0x01;
    }
    value
}

impl File {
    /// The Windows tool's format, which it can read back.
    pub fn to_text(&self, comments: &[String]) -> String {
        let mut out = String::from("# Pinscape Controller configuration\n");
        for comment in comments {
            let _ = writeln!(out, "# {}", comment.replace(['\n', '\r'], " "));
        }
        out.push('\n');
        for (id, value) in self.settings.iter() {
            let bytes: Vec<String> = value.iter().map(u8::to_string).collect();
            let _ = writeln!(out, "{id}: {}", bytes.join(" "));
        }
        if let Some(labels) = &self.labels {
            let _ = writeln!(out, "###XCONFIG={}", labels.to_json());
        }
        out
    }

    pub fn parse(text: &str) -> std::result::Result<Self, Text> {
        let mut file = Self::default();
        for (n, line) in text.lines().enumerate() {
            let line = line.trim_start_matches('\u{feff}').trim();
            if let Some(json) = line.strip_prefix("###XCONFIG=") {
                file.labels = Some(
                    Labels::parse(json).map_err(|e| say!("line {n}: {why}", n = n + 1, why: e))?,
                );
                continue;
            }
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (id, value) = parse_line(line)
                .ok_or_else(|| say!("line {n} is not a setting: {line}", n = n + 1, line = line))?;
            file.settings.set(id, value);
        }
        if file.settings.is_empty() {
            return Err(say!("there are no settings in this file"));
        }
        Ok(file)
    }
}

fn parse_line(line: &str) -> Option<(Id, Vec<u8>)> {
    let (id, value) = line.split_once(':')?;
    let id = match id.split_once('[') {
        Some((variable, slot)) => {
            let slot = slot
                .trim()
                .strip_suffix(']')?
                .trim()
                .parse()
                .ok()
                .filter(|s| *s > 0)?;
            Id::at(variable.trim().parse().ok()?, slot)
        }
        None => Id::one(id.trim().parse().ok()?),
    };
    let value: Option<Vec<u8>> = value.split_whitespace().map(|b| b.parse().ok()).collect();
    let value = value.filter(|v| !v.is_empty() && v.len() <= id.length())?;
    Some((id, value))
}

/// Names for outputs and remote control codes, in the Windows tool's
/// JSON. Anything else in there is kept.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Labels(serde_json::Map<String, serde_json::Value>);

pub const OUTPUT_LABELS: &str = "outputs";
pub const IR_LABELS: &str = "IRCommand";

impl Labels {
    pub fn parse(json: &str) -> std::result::Result<Self, Text> {
        serde_json::from_str(json)
            .map(Self)
            .map_err(|e| say!("the names can't be read: {why}", why = e))
    }

    pub fn to_json(&self) -> String {
        serde_json::Value::Object(self.0.clone()).to_string()
    }

    pub fn get(&self, group: &str, slot: u8) -> &str {
        let entry = self.0.get(group).and_then(|g| g.get(slot.to_string()));
        entry
            .and_then(|e| e.get("desc"))
            .and_then(|d| d.as_str())
            .unwrap_or("")
    }

    pub fn set(&mut self, group: &str, slot: u8, name: &str) {
        let empty = || serde_json::Value::Object(serde_json::Map::new());
        let group = self.0.entry(group).or_insert_with(empty);
        if let Some(entries) = group.as_object_mut() {
            let entry = entries.entry(slot.to_string()).or_insert_with(empty);
            if let Some(entry) = entry.as_object_mut() {
                entry.insert("desc".into(), name.into());
            }
        }
    }
}

/// The boards with factory settings, by the number the firmware has for
/// them.
pub const BOARDS: &[(u32, &str)] = &[
    (0, "KL25Z on its own"),
    (1, "Pinscape expansion boards"),
    (2, "Oak Micros Pinscape AIO"),
    (3, "Oak Micros Pinscape Lite"),
    (4, "Arnoz RigMaster"),
    (5, "Arnoz KLShield"),
];

/// A board's factory settings; the variables it says nothing about are
/// not in it.
pub fn factory(board: u8) -> Option<Settings> {
    let text = match board {
        0 => include_str!("../presets/standalone.psconfig"),
        1 => include_str!("../presets/expansion.psconfig"),
        2 => include_str!("../presets/aio.psconfig"),
        3 => include_str!("../presets/lite.psconfig"),
        4 => include_str!("../presets/rigmaster.psconfig"),
        5 => include_str!("../presets/klshield.psconfig"),
        _ => return None,
    };
    File::parse(text).ok().map(|f| f.settings)
}

/// Puts a board's factory settings over `settings`. Buttons it doesn't
/// have are cleared.
pub fn apply_factory(settings: &mut Settings, board: u8) {
    let Some(preset) = factory(board) else {
        return;
    };
    for slot in settings.slots(variable::BUTTONS) {
        settings.set(
            Id::at(variable::BUTTONS, slot),
            vec![crate::pins::NC, 0, 0, 0, 0],
        );
    }
    settings.overlay(&preset);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sim::{Sim, resting};

    fn device() -> Device {
        Device::new(Box::new(Sim::new(false, resting)))
    }

    #[test]
    fn a_device_is_read_whole_and_a_file_brings_it_back() {
        let settings = Settings::read(&mut device(), |_| {}).unwrap();
        assert_eq!(settings.len(), 23 + 3 * 16 + 2 * 48 + 128);
        let mut labels = Labels::default();
        labels.set(OUTPUT_LABELS, 3, "Left \"flipper\"");
        let file = File {
            settings,
            labels: Some(labels),
        };
        let text = file.to_text(&["CPU ID x\nnot: a setting".into()]);
        assert_eq!(File::parse(&text).unwrap(), file);
    }

    #[test]
    fn a_file_from_the_windows_tool_is_read() {
        let text = "\u{feff}# Pinscape Controller configuration\r\n# 13 = plungerCal\r\n\
                    13: 16 39 0 192 65 1\r\n# 255[1] = x\r\n255 [ 1 ] : 1 1 0 0 0\r\n\
                    ###XCONFIG={\"outputs\":{\"1\":{\"desc\":\"Knocker\"}}}\r\n";
        let file = File::parse(text).unwrap();
        assert_eq!(file.settings.number(Id::one(13), 0, 2), 10000);
        assert_eq!(file.settings.byte(Id::at(255, 1), 1), 1);
        assert_eq!(file.labels.unwrap().get(OUTPUT_LABELS, 1), "Knocker");
    }

    #[test]
    fn a_broken_file_is_refused_with_the_line() {
        for bad in [
            "13: 1 2 x",
            "13: 256",
            "13 1 2",
            "255[0]: 1",
            "13:",
            "13: 1 2 3 4 5 6 7",
            "300: 1",
        ] {
            let error = File::parse(&format!("2: 1\n{bad}\n")).unwrap_err();
            assert!(error.to_string().contains("line 2"), "{bad}: {error}");
        }
        assert!(File::parse("# nothing\n").is_err());
        assert!(File::parse("2: 1\n###XCONFIG=[1]\n").is_err());
    }

    #[test]
    fn programming_writes_only_the_changes_and_they_last() {
        let mut device = device();
        let mut settings = Settings::read(&mut device, |_| {}).unwrap();
        assert_eq!(settings.program(&mut device, |_| {}).unwrap(), 0);
        settings.set_byte(Id::one(2), 0, 5);
        settings.set_byte(Id::at(255, 7), 2, 0x02);
        let mut last = 0.0;
        assert_eq!(settings.program(&mut device, |p| last = p).unwrap(), 2);
        assert!((last - 1.0).abs() < 0.001);
        // Past the restart, which loads what is in flash.
        for _ in 0..300 {
            device.joystick().unwrap();
        }
        let after = Settings::read(&mut device, |_| {}).unwrap();
        assert!(settings.changes(&after).is_empty());
    }

    #[test]
    fn a_refused_setting_stops_the_save() {
        let mut device = device();
        let mut settings = Settings::read(&mut device, |_| {}).unwrap();
        let before = settings.clone();
        // Written first, and to be undone.
        settings.set(Id::one(1), vec![9, 9, 9, 9]);
        // The firmware only takes units 1 to 16.
        settings.set_byte(Id::one(2), 0, 99);
        let error = settings
            .program(&mut device, |_| {})
            .unwrap_err()
            .to_string();
        assert!(error.contains("setting 2:"), "{error}");
        let after = Settings::read(&mut device, |_| {}).unwrap();
        assert_eq!(after, before);
    }

    #[test]
    fn settings_the_firmware_can_not_start_with_are_not_written() {
        let mut device = device();
        let before = Settings::read(&mut device, |_| {}).unwrap();
        let mut settings = before.clone();
        // PWM on a pin that has none, as a damaged file could ask for.
        let pin = crate::pins::parse("PTC5").unwrap();
        settings.set(Id::at(255, 1), vec![1, pin, 0, 0]);
        let error = settings
            .program(&mut device, |_| {})
            .unwrap_err()
            .to_string();
        assert!(
            error.contains("would not start") && error.contains("PTC5"),
            "{error}"
        );
        assert_eq!(Settings::read(&mut device, |_| {}).unwrap(), before);
    }

    #[test]
    fn what_older_firmware_lacks_is_not_sent() {
        let mut old = Settings::default();
        old.set(Id::one(2), vec![1]);
        let mut new = old.clone();
        new.set(Id::one(23), vec![1, 2]);
        assert!(new.changes(&old).is_empty());
        new.set_byte(Id::one(22), 0, 1);
        assert!(!new.has(Id::one(22)));
    }

    #[test]
    fn capability_flags_are_no_change() {
        let mut a = Settings::default();
        a.set(Id::one(19), vec![40, 0, 0xC0]);
        let mut b = Settings::default();
        b.set(Id::one(19), vec![40, 0, 0]);
        assert!(a.changes(&b).is_empty());
        b.set(Id::one(19), vec![40, 0, 1]);
        assert_eq!(a.changes(&b).len(), 1);
    }

    #[test]
    fn every_board_has_factory_settings() {
        for (board, name) in BOARDS {
            let preset = factory(*board as u8).unwrap();
            assert_eq!(u32::from(preset.byte(Id::one(14), 0)), *board, "{name}");
            assert_eq!(preset.slots(255).len(), 128, "{name}");
        }
        assert!(factory(9).is_none());
        // Two main board chips and two on one power board.
        assert_eq!(factory(1).unwrap().byte(Id::one(10), 0), 4);
    }

    #[test]
    fn labels_keep_what_they_do_not_know() {
        let mut labels =
            Labels::parse(r#"{"new":{"a":1},"outputs":{"1":{"color":"red"}}}"#).unwrap();
        labels.set(OUTPUT_LABELS, 1, "Strobe");
        let json = labels.to_json();
        assert!(
            json.contains(r#""new":{"a":1}"#) && json.contains(r#""color":"red""#),
            "{json}"
        );
        assert_eq!(labels.get(OUTPUT_LABELS, 1), "Strobe");
        assert_eq!(labels.get(IR_LABELS, 1), "");
    }
}
