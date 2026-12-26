//! Installing firmware through the KL25Z's programming port, which shows
//! up as a small USB drive.

use std::io::Write;
use std::path::{Path, PathBuf};

use crate::say;
use crate::settings::Settings;
use crate::text::Text;

type Result<T> = std::result::Result<T, Text>;

/// The KL25Z has this much flash.
const FLASH: usize = 128 * 1024;
const ID_MARK: &[u8] = b"///Pinscape.OpenSDA.TUID///";
const SETTINGS_MARK: &[u8] = b"///Pinscape.HostLoadedConfig//";
const BUILD_MARK: &[u8] = b"///Pinscape.Build.ID///";

/// A programming port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    pub path: PathBuf,
    /// The programmer chip's ID, 32 hex digits.
    pub id: String,
    pub boot_loader: String,
}

impl Drive {
    /// From the drive's SDA_INFO.HTM; `None` for any other drive.
    fn read(path: &Path) -> Option<Self> {
        let page = std::fs::read(path.join("SDA_INFO.HTM")).ok()?;
        let page = String::from_utf8_lossy(&page);
        if !input_value(&page, "BOARD")?.contains("KL25Z") {
            return None;
        }
        let id = input_value(&page, "TUID")?.replace('-', "").to_uppercase();
        if id.len() != 32 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        let boot_loader = input_value(&page, "BOOTVER").unwrap_or_default();
        Some(Self {
            path: path.to_owned(),
            id,
            boot_loader,
        })
    }

    /// Whether this is the programming port of the controller with this
    /// ID, which only keeps the last 20 digits.
    pub fn belongs_to(&self, programmer: &str) -> bool {
        let short = programmer.replace('-', "").to_uppercase();
        short.len() == 20 && self.id.ends_with(&short)
    }

    /// The factory boot loader can't install firmware reliably.
    pub fn needs_update(&self) -> bool {
        let mut parts = self
            .boot_loader
            .split('.')
            .map(|p| p.trim().parse::<u32>().unwrap_or(0));
        let version = (parts.next().unwrap_or(0), parts.next().unwrap_or(0));
        version < (1, 11)
    }
}

/// The value of an `<input name=... value=...>`.
fn input_value(page: &str, name: &str) -> Option<String> {
    page.split('<').find_map(|tag| {
        let tag = tag.split('>').next()?;
        if !tag.trim_start().to_lowercase().starts_with("input") {
            return None;
        }
        (attribute(tag, "name")?.eq_ignore_ascii_case(name)).then(|| attribute(tag, "value"))?
    })
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let start = lower.find(&format!("{name}="))? + name.len() + 1;
    let rest = tag.get(start..)?;
    let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    rest.get(1..)?.split(quote).next().map(str::to_owned)
}

/// The programming ports among the mounted drives.
pub fn drives() -> Vec<Drive> {
    system::mounted()
        .iter()
        .filter_map(|p| Drive::read(p))
        .collect()
}

/// A board that is plugged in but not mounted. Only Linux leaves that to
/// the user.
pub fn unmounted() -> Option<PathBuf> {
    system::unmounted().filter(|_| drives().is_empty())
}

pub use system::mount;

#[cfg(target_os = "linux")]
mod system {
    use super::{Path, PathBuf, Result, say};

    pub fn mounted() -> Vec<PathBuf> {
        fat_drives(&std::fs::read_to_string("/proc/mounts").unwrap_or_default())
    }

    /// The boards are FAT drives; the rest is not worth a look.
    pub fn fat_drives(mounts: &str) -> Vec<PathBuf> {
        let points = mounts.lines().filter_map(|line| {
            let mut words = line.split(' ').skip(1);
            let point = words.next()?;
            words.next().filter(|kind| kind.contains("fat"))?;
            Some(PathBuf::from(unescape(point)))
        });
        points.collect()
    }

    /// A space in a mount point is written as \040.
    pub fn unescape(text: &str) -> String {
        text.replace("\\040", " ")
            .replace("\\011", "\t")
            .replace("\\134", "\\")
    }

    /// By its disk label.
    pub fn unmounted() -> Option<PathBuf> {
        Some(PathBuf::from("/dev/disk/by-label/FRDM-KL25Z")).filter(|d| d.exists())
    }

    /// The way a desktop does, without asking for a password.
    pub fn mount(disk: &Path) -> Result<()> {
        let out = std::process::Command::new("udisksctl")
            .args(["mount", "--no-user-interaction", "-b"])
            .arg(disk)
            .output()
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::NotFound => say!("the package udisks2 is not installed"),
                _ => say!("can't run {program}: {why}", program = "udisksctl", why = e),
            })?;
        if out.status.success() {
            return Ok(());
        }
        Err(say!(
            "can't mount the drive: {why}",
            why = String::from_utf8_lossy(&out.stderr).trim()
        ))
    }
}

/// Windows and macOS mount every drive that is plugged in.
#[cfg(not(target_os = "linux"))]
mod system {
    use super::{Path, PathBuf, Result, say};

    #[cfg(windows)]
    pub fn mounted() -> Vec<PathBuf> {
        // A and B are floppy disk drives, and C is the system's.
        ('D'..='Z')
            .map(|l| PathBuf::from(format!("{l}:\\")))
            .collect()
    }

    #[cfg(not(windows))]
    pub fn mounted() -> Vec<PathBuf> {
        let volumes = std::fs::read_dir("/Volumes").into_iter().flatten();
        volumes.flatten().map(|e| e.path()).collect()
    }

    pub fn unmounted() -> Option<PathBuf> {
        None
    }

    pub fn mount(_: &Path) -> Result<()> {
        Err(say!("the drive is opened by the system itself"))
    }
}

/// A firmware file that was checked to be one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    bytes: Vec<u8>,
    /// "2021-03-16 0905", from the file itself.
    pub build: Option<String>,
}

fn after(bytes: &[u8], mark: &[u8]) -> Option<usize> {
    bytes
        .windows(mark.len())
        .position(|w| w == mark)
        .map(|at| at + mark.len())
}

impl Image {
    pub fn load(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path)
            .map_err(|e| say!("can't read {path}: {why}", path = path.display(), why = e))?;
        Self::parse(bytes)
    }

    pub fn parse(bytes: Vec<u8>) -> Result<Self> {
        if bytes.len() > FLASH {
            return Err(say!("the file is larger than the KL25Z's memory"));
        }
        // A program starts with the top of its stack, in RAM, and the
        // address it starts at, in flash.
        let word = |at: usize| -> Option<u32> {
            Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
        };
        let stack = word(0).is_some_and(|a| (0x1FFF_F000..=0x2000_3000).contains(&a));
        let entry = word(4).is_some_and(|a| a & 1 == 1 && (a as usize) < bytes.len());
        let id = after(&bytes, ID_MARK).is_some_and(|at| at + 16 <= bytes.len());
        if !stack || !entry || !id {
            return Err(say!(
                "this is not Pinscape Controller firmware for the KL25Z"
            ));
        }
        let build = after(&bytes, BUILD_MARK).and_then(|at| build_name(bytes.get(at..at + 20)?));
        Ok(Self { bytes, build })
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Puts in the programmer's ID, which the controller reports later,
    /// and the settings to start with. False when this firmware has no
    /// room for those.
    fn prepare(&mut self, id: &str, settings: Option<&Settings>) -> Result<bool> {
        let at = after(&self.bytes, ID_MARK)
            .ok_or(say!("there is no place for the ID in this firmware"))?;
        for (i, byte) in self.bytes.iter_mut().skip(at).take(16).enumerate() {
            let digits = id
                .get(i * 2..i * 2 + 2)
                .ok_or(say!("the drive's ID is too short"))?;
            *byte = u8::from_str_radix(digits, 16)
                .map_err(|_| say!("the drive's ID is not a number"))?;
        }
        let Some(settings) = settings else {
            return Ok(false);
        };
        let Some(at) = after(&self.bytes, SETTINGS_MARK) else {
            return Ok(false);
        };
        let size = self.bytes.get(at..at + 2).map_or(0, |b| {
            b.iter().rev().fold(0, |n, b| n << 8 | usize::from(*b))
        });
        let start = at + 2;
        // One message of eight bytes for each, with room for the end.
        if size <= settings.len() * 8 || self.bytes.len() < start + size {
            return Ok(false);
        }
        let area = self.bytes.iter_mut().skip(start).take(size);
        let messages = settings.iter().flat_map(|(id, value)| {
            let head = [66, id.variable]
                .into_iter()
                .chain((id.slot > 0).then_some(id.slot));
            let mut message: Vec<u8> = head.chain(value.iter().copied()).collect();
            message.resize(8, 0);
            message
        });
        for (to, from) in area.zip(messages) {
            *to = from;
        }
        Ok(true)
    }
}

/// "Mar 16 2021 09:05:07" as "2021-03-16 0905".
fn build_name(text: &[u8]) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let text = std::str::from_utf8(text).ok()?;
    let month = MONTHS.iter().position(|m| text.get(..3) == Some(m))? + 1;
    let day: u8 = text.get(4..6)?.trim().parse().ok()?;
    let year: u16 = text.get(7..11)?.parse().ok()?;
    Some(format!(
        "{year}-{month:02}-{day:02} {}{}",
        text.get(12..14)?,
        text.get(15..17)?
    ))
}

/// What an installation did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Installed {
    /// The settings went along. Otherwise the controller starts with
    /// its factory settings and they have to be restored.
    pub with_settings: bool,
}

/// Copies firmware to a board. The board programs itself while the file
/// is written and then restarts.
pub fn install(drive: &Drive, mut image: Image, settings: Option<&Settings>) -> Result<Installed> {
    // It may have been unplugged, or swapped for another one.
    if Drive::read(&drive.path).as_ref() != Some(drive) {
        return Err(say!("the programming port is no longer there"));
    }
    let with_settings = image.prepare(&drive.id, settings)?;
    let path = drive.path.join("PINSCAPE.BIN");
    let write = || -> std::io::Result<()> {
        let mut file = std::fs::File::create(&path)?;
        file.write_all(&image.bytes)?;
        // The board only gets it once it leaves the cache.
        file.sync_all()
    };
    write().map_err(|e| {
        say!(
            "can't write {path}: {why}",
            path = drive.path.display(),
            why = e
        )
    })?;
    Ok(Installed { with_settings })
}

/// A file that passes for firmware, for tests and the simulated board.
#[cfg(test)]
pub fn sample(settings_room: u16) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(0x2000_3000u32.to_le_bytes());
    bytes.extend(0x0000_0101u32.to_le_bytes());
    bytes.resize(0x200, 0);
    bytes.extend(ID_MARK);
    bytes.extend([b'X'; 16]);
    bytes.extend(BUILD_MARK);
    bytes.extend(b"Mar  6 2021 09:05:07\0");
    bytes.extend(SETTINGS_MARK);
    bytes.extend(settings_room.to_le_bytes());
    bytes.resize(bytes.len() + usize::from(settings_room) + 8, 0xEE);
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{Id, factory};

    const PAGE: &str = r#"<html><FORM><input name="BOARD" type="text" value="FRDM-KL25Z">
        <INPUT value='01234567-89ABCDEF-01234567-89abcdef' name='TUID'>
        <input name="BOOTVER" value="1.11"></form>"#;

    fn board(page: &str) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("SDA_INFO.HTM"), page).unwrap();
        dir
    }

    #[test]
    fn a_programming_port_is_recognized_by_its_page() {
        let dir = board(PAGE);
        let drive = Drive::read(dir.path()).unwrap();
        assert_eq!(drive.id, "0123456789ABCDEF0123456789ABCDEF");
        assert!(!drive.needs_update());
        assert!(drive.belongs_to("CDEF-01234567-89ABCDEF"));
        assert!(!drive.belongs_to("CDEF-01234567-89ABCDEE") && !drive.belongs_to(""));
        assert!(
            Drive {
                boot_loader: "1.09".into(),
                ..drive
            }
            .needs_update()
        );
        for other in [
            PAGE.replace("KL25Z", "K64F"),
            PAGE.replace("0123", "xyz"),
            String::new(),
        ] {
            assert_eq!(Drive::read(board(&other).path()), None);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_fat_mounts_are_looked_at() {
        let mounts =
            "/dev/sda1 /media/FRDM\\040KL25Z vfat rw 0 0\n/dev/sdb1 / ext4 rw 0 0\nnonsense\n";
        assert_eq!(
            system::fat_drives(mounts),
            [PathBuf::from("/media/FRDM KL25Z")]
        );
    }

    #[test]
    fn a_file_that_is_not_firmware_is_refused() {
        assert!(Image::parse(vec![]).is_err());
        assert!(Image::parse(vec![0; FLASH + 1]).is_err());
        let good = sample(64);
        assert_eq!(
            Image::parse(good.clone()).unwrap().build.as_deref(),
            Some("2021-03-06 0905")
        );
        let mut no_program = good.clone();
        no_program[3] = 0;
        assert!(Image::parse(no_program).is_err());
        let mut no_id = good;
        no_id[0x200] = b'x';
        assert!(Image::parse(no_id).is_err());
    }

    #[test]
    fn installing_patches_the_id_and_the_settings() {
        let dir = board(PAGE);
        let drive = Drive::read(dir.path()).unwrap();
        let settings = factory(0).unwrap();
        let image = Image::parse(sample(4096)).unwrap();
        let done = install(&drive, image.clone(), Some(&settings)).unwrap();
        assert!(done.with_settings);
        let written = std::fs::read(dir.path().join("PINSCAPE.BIN")).unwrap();
        assert_eq!(written.len(), image.bytes.len());
        let id = after(&written, ID_MARK).unwrap();
        assert_eq!(written[id..id + 4], [0x01, 0x23, 0x45, 0x67]);
        let area = after(&written, SETTINGS_MARK).unwrap() + 2;
        // Each setting is the message that would set it.
        let mut read = Settings::default();
        for message in written[area..area + settings.len() * 8].chunks(8) {
            assert_eq!(message[0], 66);
            if message[1] >= 250 {
                read.set(Id::at(message[1], message[2]), message[3..].to_vec());
            } else {
                read.set(Id::one(message[1]), message[2..].to_vec());
            }
        }
        assert_eq!(read, settings);
        // What follows is left alone.
        assert_eq!(written[area + settings.len() * 8], 0xEE);
    }

    #[test]
    fn settings_that_do_not_fit_are_reported() {
        let dir = board(PAGE);
        let drive = Drive::read(dir.path()).unwrap();
        let image = Image::parse(sample(64)).unwrap();
        let done = install(&drive, image, Some(&factory(0).unwrap())).unwrap();
        assert!(!done.with_settings);
    }

    #[test]
    fn a_drive_that_is_gone_or_swapped_is_not_written() {
        let dir = board(PAGE);
        let drive = Drive::read(dir.path()).unwrap();
        std::fs::write(
            dir.path().join("SDA_INFO.HTM"),
            PAGE.replace("89abcdef'", "89abcdee'"),
        )
        .unwrap();
        let image = Image::parse(sample(64)).unwrap();
        assert!(install(&drive, image, None).is_err());
        assert!(!dir.path().join("PINSCAPE.BIN").exists());
    }
}
