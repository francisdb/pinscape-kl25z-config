# <img src="crates/pinscape-kl25z-config/assets/icon.svg" width="36" alt=""> Pinscape KL25Z Config

Set up and test the Pinscape Controller on a KL25Z from Linux, macOS or Windows, in a window or on the command line.

**This is a Rust port of the Windows [Pinscape Config Tool](https://github.com/mjrgh/PinscapeConfigTool) by M J Roberts**, who also wrote the [Pinscape Controller](https://github.com/mjrgh/Pinscape_Controller) firmware it talks to. It is not an official Pinscape project, and not for [Pinscape Pico](https://github.com/mjrgh/PinscapePico), which has tools of its own.

![The Plunger page: calibration, and a live view of the sensor](docs/plunger.png)

- Plunger: live view of every sensor type, calibration, jitter filter, orientation, scan speed, bar code offset
- Nudge and joystick view, centering, recording to CSV
- Buttons, outputs with testing, remote control codes with learning, TV ON
- Every other setting, factory settings for the known boards, and a check for pins that clash
- Backup and restore in the Windows tool's `.psconfig` format
- In English and French
- Installing firmware. The controller gets its settings back, also when its two USB ports are connected one after the other

## Status

Linux is what it is used on. macOS and Windows are built and tested automatically, but have not been tried with a real controller yet; reports are welcome.

Tried on two controllers: reading, the live plunger view and backups with firmware 2021-12-22, and on the other one also calibrating, writing settings, restoring a backup, night mode, and updating the firmware from 2024-08-19 to 2024-10-05. Outputs and remote control codes have only been tested with the simulated controller.

## Run

```sh
cargo run --release
cargo run --release -- --demo    # with a simulated controller
```

Ready-made builds for Linux (x86 and ARM), Windows and both kinds of Mac are on the [releases page](https://github.com/francisdb/pinscape-kl25z-config/releases). They are not signed, so macOS blocks them until you allow it:

```sh
xattr -d com.apple.quarantine pinscape-kl25z-config
```

The `.deb` is for Debian 13, Ubuntu 24.04 and newer. It also gives access to the controller and adds the tool to the menu:

```sh
sudo apt install ./pinscape-kl25z-config_*.deb
```

On Linux without the `.deb`, access to the controller without root needs the udev rule:

```sh
sudo cp packaging/udev/70-pinscape-kl25z.rules /etc/udev/rules.d/
sudo udevadm control --reload && sudo udevadm trigger
```

Installing firmware also needs the package `udisks2` there, which most desktops have. The `.deb` brings it along.

## Commands

For a cabinet over SSH, or in a script:

```sh
pinscape-kl25z-config list
pinscape-kl25z-config info
pinscape-kl25z-config plunger                  # show the position for ten seconds
pinscape-kl25z-config calibrate
pinscape-kl25z-config backup cab.psconfig
pinscape-kl25z-config restore cab.psconfig
pinscape-kl25z-config night-mode on
pinscape-kl25z-config tv pulse
pinscape-kl25z-config send-ir 1.0.20DF10EF     # or the number of a stored code
```

`--device N` picks one of several controllers, by its number in `list`.

## What it takes care of

- Settings are only written after a yes, and after a backup in `pinscape-kl25z-config/backups`, in `~/.local/share` on Linux, `~/Library/Application Support` on macOS and `%LOCALAPPDATA%` on Windows. Only what changed is sent, and it is read back before it is saved.
- Settings that keep the firmware from starting are refused.
- Outputs that are being tested go off when leaving the page, closing the window, or restarting the controller. They stay on if the program is killed or the PC hangs: the firmware has no timeout of its own.
- Firmware files are checked before they are installed. The Pinscape site only offers them over plain HTTP.

The boot loader on a new KL25Z has to be updated once on Windows 7 before firmware can be installed; the tool says when that is needed.

## Development

`crates/pinscape-kl25z-core` is the protocol, the settings and a simulated controller, without a window. `crates/pinscape-kl25z-config` is the window ([iced](https://iced.rs)) and the command line.

```sh
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all --check
cargo run -- --demo --page plunger --screenshot plunger.png
```

Commit messages and pull request titles follow [Conventional Commits](https://www.conventionalcommits.org), such as `feat: app icon` or `fix: plunger scale`. [release-plz](https://release-plz.dev) makes the next version and the changelog from them.

To add a language, copy `crates/pinscape-kl25z-config/lang/en.json` to a file named after the language's code, such as `nl.json`, and translate the text on the right of each line. Words in `{braces}` stay as they are. Then add the file to the list in `src/lang.rs`. A line that is left out is shown in English. After changing texts in the code, this writes `en.json` anew:

```sh
UPDATE=1 cargo test -p pinscape-kl25z-config lang
```

`tools/generate-tables.mjs` makes the pin, key and board tables from the Windows tool's sources.

A review of the controller's firmware is in [docs/firmware-review.md](docs/firmware-review.md).

## License

MIT, as the Windows tool. The tables and factory settings are M J Roberts' work. The French uses the terms of [Fabrice NLN's translation](https://github.com/mjrgh/PinscapeConfigTool/pull/17) of the Windows tool.
