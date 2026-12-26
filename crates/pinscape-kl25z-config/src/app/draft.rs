//! The settings being edited: what is on the controller, and what is to
//! become of it.

use std::collections::BTreeMap;
use std::sync::Arc;

use pinscape_kl25z_core::fields::{FIELDS, Field, Kind};
use pinscape_kl25z_core::outputs;
use pinscape_kl25z_core::say;
use pinscape_kl25z_core::settings::{File, Id, Labels, Settings, apply_factory};
use pinscape_kl25z_core::text::Text;

use crate::lang::tr;

#[derive(Debug, Clone)]
pub struct Draft {
    /// The controller these belong to.
    pub cpu: String,
    pub settings: Settings,
    pub labels: Labels,
    base: Arc<Settings>,
    base_labels: Arc<Labels>,
    /// What was typed in number fields, by their place in `FIELDS`; it
    /// may not be a valid number yet.
    typed: BTreeMap<usize, String>,
}

impl Draft {
    pub fn new(cpu: String, base: Arc<Settings>, base_labels: Arc<Labels>) -> Self {
        Self {
            cpu,
            settings: (*base).clone(),
            labels: (*base_labels).clone(),
            base,
            base_labels,
            typed: BTreeMap::new(),
        }
    }

    /// Takes in what is on the controller now, and keeps the edits.
    pub fn rebase(&mut self, base: &Arc<Settings>, labels: &Arc<Labels>) {
        if !Arc::ptr_eq(&self.base, base) && self.base != *base {
            let edits = self.settings.changes(&self.base);
            self.settings = (**base).clone();
            for (id, value) in edits {
                if self.settings.has(id) {
                    self.settings.set(id, value);
                }
            }
        }
        if self.labels == *self.base_labels {
            self.labels = (**labels).clone();
        }
        self.base = base.clone();
        self.base_labels = labels.clone();
    }

    pub fn undo(&mut self) {
        *self = Self::new(
            self.cpu.clone(),
            self.base.clone(),
            self.base_labels.clone(),
        );
    }

    /// How many settings and names differ from the controller's.
    pub fn changes(&self) -> usize {
        self.settings.changes(&self.base).len() + usize::from(self.labels != *self.base_labels)
    }

    pub fn is_changed(&self) -> bool {
        self.changes() > 0 || !self.typed.is_empty()
    }

    /// Whether the outputs are still those the controller is using.
    pub fn outputs_changed(&self) -> bool {
        self.settings
            .changes(&self.base)
            .iter()
            .any(|(id, _)| id.variable == 255)
    }

    pub fn text(&self, index: usize, field: &Field) -> String {
        self.typed
            .get(&index)
            .cloned()
            .unwrap_or_else(|| field.text(&self.settings))
    }

    /// What is wrong with what was typed.
    pub fn error(&self, index: usize) -> Option<Text> {
        let (text, field) = (self.typed.get(&index)?, FIELDS.get(index)?);
        field.parse(text).err()
    }

    /// Fields that can't be written as they are.
    pub fn invalid(&self) -> Vec<Text> {
        let wrong = self.typed.keys().filter_map(|i| {
            let field = FIELDS.get(*i)?;
            Some(say!(
                "{section}, {field}: {error}",
                section: field.section,
                field: field.name,
                error: self.error(*i)?
            ))
        });
        wrong.collect()
    }

    /// Forgets how valid numbers were typed.
    pub fn tidy(&mut self) {
        self.typed
            .retain(|i, text| FIELDS.get(*i).is_some_and(|f| f.parse(text).is_err()));
    }

    pub fn type_text(&mut self, index: usize, text: String) {
        let Some(field) = FIELDS.get(index) else {
            return;
        };
        if let Ok(value) = field.parse(&text) {
            self.set(index, value);
        }
        // Even a valid one, or "1." would lose its dot.
        self.typed.insert(index, text);
    }

    pub fn set(&mut self, index: usize, value: u32) {
        let Some(field) = FIELDS.get(index) else {
            return;
        };
        self.typed.remove(&index);
        let before = self.settings.clone();
        field.write(&mut self.settings, value);
        // Pins are only kept for what is in use.
        if field.id == Id::one(5) && field.at == 0 {
            self.settings.set(Id::one(6), vec![0xFF; 4]);
            self.settings
                .set_byte(Id::one(5), 1, if value == 12 { 1 } else { 0 });
        }
        let boards = field.id == Id::one(14) && field.at >= 2;
        let chips = matches!(field.id.variable, 10 | 11 | 21) && field.at == 0;
        if boards {
            outputs::chips_for_boards(&mut self.settings);
        }
        if (boards || chips) && !outputs::follow_chips(&mut self.settings, &mut self.labels) {
            // More outputs than there is room for.
            self.settings = before;
            if matches!(field.kind, Kind::Number { .. } | Kind::Hex) {
                self.typed.insert(index, tr("too many outputs").into());
            }
        }
    }

    /// Takes over a file. Settings this firmware doesn't have are left out.
    pub fn load(&mut self, file: File) {
        self.typed.clear();
        self.settings.overlay(&file.settings);
        if let Some(labels) = file.labels {
            self.labels = labels;
        }
    }

    pub fn load_factory(&mut self, board: u8) {
        self.typed.clear();
        apply_factory(&mut self.settings, board);
        self.labels = Labels::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pinscape_kl25z_core::settings::{OUTPUT_LABELS, factory};

    fn draft() -> Draft {
        let mut base = factory(0).unwrap();
        for id in 1..=23 {
            if !base.has(Id::one(id)) {
                base.set(Id::one(id), vec![]);
            }
        }
        Draft::new("A".into(), Arc::new(base), Arc::default())
    }

    fn index(section: &str, name: &str) -> usize {
        FIELDS
            .iter()
            .position(|f| f.section == section && f.name == name)
            .unwrap()
    }

    #[test]
    fn an_edit_is_counted_and_undone() {
        let mut d = draft();
        assert!(!d.is_changed());
        d.type_text(index("Joystick", "Report interval"), "8.5".into());
        assert_eq!(d.changes(), 1);
        d.labels.set(OUTPUT_LABELS, 1, "Knocker");
        assert_eq!(d.changes(), 2);
        d.undo();
        assert!(!d.is_changed());
    }

    #[test]
    fn something_invalid_stays_as_typed_and_is_named() {
        let mut d = draft();
        let interval = index("Joystick", "Report interval");
        d.type_text(interval, "fast".into());
        assert_eq!(d.text(interval, &FIELDS[interval]), "fast");
        assert_eq!(d.invalid(), ["Joystick, Report interval: 1 to 100 ms"]);
        d.type_text(interval, "10.".into());
        assert_eq!(d.text(interval, &FIELDS[interval]), "10.");
        d.tidy();
        assert_eq!(d.text(interval, &FIELDS[interval]), "10");
        assert!(d.invalid().is_empty());
    }

    #[test]
    fn a_new_calibration_does_not_get_lost_among_edits() {
        let mut d = draft();
        d.settings.set_byte(Id::one(2), 0, 5);
        let mut on_device = (*d.base).clone();
        on_device.set(Id::one(13), vec![1, 2, 3, 4, 5, 1]);
        d.rebase(&Arc::new(on_device), &Arc::default());
        assert_eq!(d.settings.byte(Id::one(2), 0), 5);
        assert_eq!(d.settings.byte(Id::one(13), 0), 1);
        assert_eq!(d.changes(), 1);
        // Once written, there is nothing left to write.
        let written = Arc::new(d.settings.clone());
        d.rebase(&written, &Arc::default());
        assert!(!d.is_changed());
    }

    #[test]
    fn another_sensor_starts_without_pins() {
        let mut d = draft();
        d.settings.set(Id::one(6), vec![1, 2, 3, 4]);
        d.set(index("Plunger sensor", "Sensor"), 12);
        assert_eq!(
            d.settings.get(Id::one(6)).map(|v| &v[..4]),
            Some([0xFF; 4].as_slice())
        );
        assert_eq!(d.settings.byte(Id::one(5), 1), 1);
    }

    #[test]
    fn chips_bring_their_outputs_unless_there_is_no_room() {
        let mut d = draft();
        let before = outputs::count(&d.settings);
        let chips = index("TLC5940 chips", "Chips");
        d.type_text(chips, "1".into());
        assert_eq!(outputs::count(&d.settings), before + 16);
        let full = d.settings.clone();
        d.type_text(chips, "8".into());
        assert_eq!(d.settings, full);
    }

    #[test]
    fn factory_settings_replace_buttons_but_not_the_calibration() {
        let mut d = draft();
        d.settings.set(Id::one(13), vec![9; 6]);
        d.load_factory(4);
        assert_eq!(d.settings.byte(Id::one(14), 0), 4);
        assert_eq!(d.settings.byte(Id::one(13), 0), 9);
    }
}
