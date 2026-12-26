//! What is kept on the PC: a backup from before every change, the names
//! given to outputs and remote control codes, and downloaded firmware.

use std::path::{Path, PathBuf};

use crate::say;
use crate::settings::{File, Labels, Settings};
use crate::text::Text;

type Result<T> = std::result::Result<T, Text>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Store {
    folder: PathBuf,
}

impl Store {
    pub fn new(folder: PathBuf) -> Self {
        Self { folder }
    }

    /// In `~/.local/share` or where `XDG_DATA_HOME` says on Linux,
    /// `~/Library/Application Support` on macOS and `%LOCALAPPDATA%` on
    /// Windows. The simulated controller has a folder of its own in there.
    pub fn for_user(demo: bool) -> Self {
        let set = |name| {
            std::env::var_os(name)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        let home = |below: &str| set("HOME").map(|h| h.join(below));
        let data = if cfg!(windows) {
            set("LOCALAPPDATA")
        } else if cfg!(target_os = "macos") {
            home("Library/Application Support")
        } else {
            set("XDG_DATA_HOME").or_else(|| home(".local/share"))
        };
        let data = data.unwrap_or_default();
        let folder = data.join("pinscape-kl25z-config");
        Self::new(if demo { folder.join("demo") } else { folder })
    }

    pub fn backups(&self) -> PathBuf {
        self.folder.join("backups")
    }

    pub fn firmware(&self) -> PathBuf {
        self.folder.join("firmware")
    }

    fn labels_path(&self, cpu: &str) -> PathBuf {
        self.folder.join(format!("{}.xconfig", plain(cpu)))
    }

    /// The names for a controller; none when there are none yet.
    pub fn labels(&self, cpu: &str) -> Labels {
        let path = self.labels_path(cpu);
        let Ok(text) = std::fs::read_to_string(&path) else {
            return Labels::default();
        };
        Labels::parse(&text).unwrap_or_else(|e| {
            log::warn!("{}: {e}; going on without names", path.display());
            Labels::default()
        })
    }

    pub fn save_labels(&self, cpu: &str, labels: &Labels) -> Result<()> {
        write(&self.labels_path(cpu), &labels.to_json())
    }

    fn language_path(&self) -> PathBuf {
        self.folder.join("language")
    }

    /// The code of the language that was chosen for the window; none when
    /// it is to follow the system.
    pub fn language(&self) -> Option<String> {
        let code = std::fs::read_to_string(self.language_path()).ok()?;
        Some(code.trim().to_owned()).filter(|c| !c.is_empty())
    }

    pub fn save_language(&self, code: Option<&str>) -> Result<()> {
        write(&self.language_path(), code.unwrap_or_default())
    }

    fn last(&self) -> PathBuf {
        self.folder.join("last")
    }

    /// Keeps the settings a controller has now, so that they can go back
    /// after new firmware. Its programming port doesn't give them.
    pub fn remember(
        &self,
        cpu: &str,
        programmer: &str,
        settings: &Settings,
        labels: &Labels,
    ) -> Result<()> {
        if cpu.is_empty() {
            return Ok(());
        }
        let path = self.last().join(format!("{}.psconfig", plain(cpu)));
        save_with(
            &path,
            cpu,
            settings,
            labels,
            &[format!("{PROGRAMMER}{programmer}")],
        )
    }

    /// What was kept of every controller.
    pub fn remembered(&self) -> Vec<Remembered> {
        let read = |path: &PathBuf| {
            let text = std::fs::read_to_string(path).ok()?;
            let comment = |name: &str| {
                let line = text
                    .lines()
                    .find_map(|l| l.strip_prefix("# ")?.strip_prefix(name));
                line.unwrap_or_default().trim().to_owned()
            };
            Some(Remembered {
                cpu: comment(CPU),
                programmer: comment(PROGRAMMER),
                saved: comment(SAVED),
                settings: File::parse(&text).ok()?.settings,
            })
        };
        list(&self.last(), "psconfig")
            .iter()
            .filter_map(read)
            .collect()
    }

    /// Writes a settings file under a name of its own.
    pub fn back_up(&self, cpu: &str, settings: &Settings, labels: &Labels) -> Result<PathBuf> {
        let time = chrono::Local::now().format("%Y-%m-%d %H%M%S%.3f");
        let path = self
            .backups()
            .join(format!("{} {time}.psconfig", plain(cpu)));
        save(&path, cpu, settings, labels)?;
        Ok(path)
    }
}

/// The settings a controller had when it was last read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remembered {
    pub cpu: String,
    /// The ID of its programming port; empty when it doesn't know.
    pub programmer: String,
    /// When, as in the file.
    pub saved: String,
    pub settings: Settings,
}

const CPU: &str = "CPU ID ";
const PROGRAMMER: &str = "Programmer ";
const SAVED: &str = "Saved ";

/// Writes a settings file.
pub fn save(path: &Path, cpu: &str, settings: &Settings, labels: &Labels) -> Result<()> {
    save_with(path, cpu, settings, labels, &[])
}

fn save_with(
    path: &Path,
    cpu: &str,
    settings: &Settings,
    labels: &Labels,
    more: &[String],
) -> Result<()> {
    let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
    let file = File {
        settings: settings.clone(),
        labels: Some(labels.clone()),
    };
    let mut comments = vec![format!("{CPU}{cpu}"), format!("{SAVED}{time}")];
    comments.extend_from_slice(more);
    write(path, &file.to_text(&comments))
}

pub fn load(path: &Path) -> Result<File> {
    // Bytes that are no text are replaced, and then don't parse.
    let bytes = std::fs::read(path)
        .map_err(|e| say!("can't read {path}: {why}", path = path.display(), why = e))?;
    File::parse(&String::from_utf8_lossy(&bytes))
        .map_err(|e| say!("{path}: {why}", path = path.display(), why: e))
}

/// Files in a folder with this extension, the last by name first.
pub fn list(folder: &Path, extension: &str) -> Vec<PathBuf> {
    let entries = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path());
    let fits = |p: &PathBuf| {
        p.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(extension))
    };
    let mut files: Vec<PathBuf> = entries.filter(fits).collect();
    files.sort_by(|a, b| b.cmp(a));
    files
}

/// An ID is part of a file name, so nothing but its own characters.
fn plain(cpu: &str) -> String {
    let kept: String = cpu
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .collect();
    if kept.is_empty() {
        "unknown".into()
    } else {
        kept
    }
}

/// Through a file beside it, so a full disk doesn't cost the old one.
pub fn write(path: &Path, text: &str) -> Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".new");
    let new = path.with_file_name(name);
    let folder = path.parent().filter(|p| !p.as_os_str().is_empty());
    folder
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&new, text))
        .and_then(|()| std::fs::rename(&new, path))
        .map_err(|e| say!("can't write {path}: {why}", path = path.display(), why = e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{OUTPUT_LABELS, factory};

    #[test]
    fn backups_come_back_and_do_not_replace_each_other() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::new(folder.path().join("data"));
        let settings = factory(0).unwrap();
        let mut labels = Labels::default();
        labels.set(OUTPUT_LABELS, 1, "Knocker");
        let first = store.back_up("0029-AB", &settings, &labels).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        let second = store.back_up("0029-AB", &settings, &labels).unwrap();
        assert_eq!(list(&store.backups(), "psconfig"), [second, first.clone()]);
        let file = load(&first).unwrap();
        assert_eq!((file.settings, file.labels), (settings, Some(labels)));
    }

    #[test]
    fn names_are_kept_for_each_controller() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::new(folder.path().to_owned());
        let mut labels = Labels::default();
        labels.set(OUTPUT_LABELS, 1, "Knocker");
        store.save_labels("A", &labels).unwrap();
        assert_eq!(store.labels("A"), labels);
        assert_eq!(store.labels("B"), Labels::default());
        std::fs::write(folder.path().join("A.xconfig"), "{broken").unwrap();
        assert_eq!(store.labels("A"), Labels::default());
    }

    #[test]
    fn the_last_settings_of_each_controller_are_remembered() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::new(folder.path().to_owned());
        assert_eq!(store.remembered(), []);
        let (old, new) = (factory(0).unwrap(), factory(1).unwrap());
        let none = Labels::default();
        store.remember("A-1", "81EA-37", &old, &none).unwrap();
        store.remember("A-1", "81EA-37", &new, &none).unwrap();
        store.remember("B-2", "", &old, &none).unwrap();
        store.remember("", "", &old, &none).unwrap();
        let kept = store.remembered();
        let facts: Vec<_> = kept
            .iter()
            .map(|r| (r.cpu.as_str(), r.programmer.as_str()))
            .collect();
        assert_eq!(facts, [("B-2", ""), ("A-1", "81EA-37")]);
        assert_eq!((&kept[0].settings, &kept[1].settings), (&old, &new));
        assert!(kept.iter().all(|r| r.saved.len() == 19), "{kept:?}");
    }

    #[test]
    fn the_chosen_language_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let store = Store::new(folder.path().join("data"));
        assert_eq!(store.language(), None);
        store.save_language(Some("nl")).unwrap();
        assert_eq!(store.language().as_deref(), Some("nl"));
        store.save_language(None).unwrap();
        assert_eq!(store.language(), None);
    }

    #[test]
    fn an_id_can_not_leave_the_folder() {
        assert_eq!(plain("../../etc"), "etc");
        assert_eq!(plain("/"), "unknown");
    }

    #[test]
    fn what_can_not_be_written_or_read_is_an_error() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("file");
        std::fs::write(&file, "x").unwrap();
        assert!(write(&file.join("below"), "y").is_err());
        assert!(load(&folder.path().join("none")).is_err());
        assert!(load(&file).unwrap_err().to_string().contains("file"));
        assert!(list(&folder.path().join("none"), "bin").is_empty());
    }
}
