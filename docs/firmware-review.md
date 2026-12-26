# Review of the Pinscape Controller firmware (KL25Z)

Reviewed on 2026-12-25: [mjrgh/Pinscape_Controller](https://github.com/mjrgh/Pinscape_Controller) at `41e746b`. By reading only; nothing was built or run on a board. Line numbers without a file name are in `main.cpp`.

Not read in depth: the remote control protocols, the TSL14xx and TCD1103 image sensors, bar code, rotary, VL6180X and VCNL4010 sensors, and FastInterruptIn.

## Summary

- The firmware is mature and well commented, and has a good, versioned USB protocol. Its weak spot is output safety: there is no watchdog, and there are several ways for a coil to stay on.
- It can't be built as it was made: that took Arm's online Mbed compiler, which is gone. There is a port to CMake and GCC, which is the best place to go on from.
- A Rust port is possible. Most of the work is drivers that don't exist yet for this chip, USB first. It is worth doing for its own sake, not to get a build that works.

## Findings

"Checked" was read a second time in the source for this document. The rest is from one careful reading.

### Outputs and coils

1. **No watchdog.** (Checked: there is no code for it.) After a crash or a hang, GPIO, 74HC595 and TLC59116 outputs keep their last level and PWM keeps running. The time limits of flipper and chime logic run in the main loop (7339, 7767), so they stop as well.
2. **Active low with flipper or chime logic is on from the start**, on an output of an external chip. The logic ignores being switched off when it is already off (checked, 976), so the inverter below it (2115) never writes the "off" level. "All outputs off" doesn't help either.
3. **A failed "off" to a TLC59116 is not sent again.** (Checked.) The I2C result is ignored and the output counts as written (`TLC59116/TLC59116.h:231-248`). One missed write can leave a coil on, past its time limit.
4. **Outputs stay as they are during the restart after a save.** (Checked, 6535.) The firmware disconnects and waits two seconds, without switching anything off. A coil in its full power phase stays at full power.
5. **The disconnect timer isn't reset after a short USB interruption** (7662). Its value later becomes negative, and a real disconnect can go unnoticed for up to about 35 minutes. The default restart after 10 seconds usually hides this.
6. **No timeout when the PC goes silent.** If DOF or the game crashes and USB stays up, outputs stay on, unless they have flipper logic or a chime time limit.
7. **Flipper logic doesn't lower the power on on/off outputs** (1695, 1976): any hold power above zero is fully on.
8. **A 74HC595 can be enabled with random outputs** if it had no power when the firmware started (1681, 7285).

### Starting and saving

9. **Some settings stop the firmware from starting.** (Checked.) An output on a TLC59116 without such a chip set up leaves a pointer unset (2098), and a PWM output on a pin without PWM fails an assertion (`NewPwm/NewPwm.h:291`). There is no safe mode: the firmware has to be installed again.
10. **One copy of the settings, erased in place** (`nvm.h`, `FreescaleIAP/FreescaleIAP.cpp:239-303`). A power cut during a save brings back the factory settings without a word (7098). Those drive 22 pins low, which would switch on a board with active low inputs.
11. **Reading past the end** of the settings that came with the firmware, when every slot is used (5386).

### Plunger, nudge and buttons

12. **A calibration without a full pull is accepted.** (Checked, 6085-6124.) Only a maximum at or below the rest position is refused. After a very small range, a full pull overflows and the plunger jumps.
13. **Accelerometer errors are ignored** (`MMA8451Q/MMA8451Q.cpp:159, 230, 339`). When the chip doesn't answer, the firmware uses values that were never set, and can wait forever for its buffer to empty (4445). This may be why newer boards without an accelerometer never connect; that is a guess.
14. **The night mode button can be the wrong one.** (Checked, 3563 and 3672.) Its number is compared with a count of the buttons in use, not with the button's own number. With a gap in the button list the two differ.
15. **A restart loop when nothing reads the controller, possibly.** Without a joystick report sent for 10 seconds, the firmware restarts (checked, 7831-7854). Linux usually only reads a USB input device while a program has it open. Not seen so far: a board stayed connected to a Linux desktop for 20 minutes, though a program may have had it open there. To test: leave the controller plugged in with no program using it, and watch `journalctl -k -f`.

### Minor

- `tReportPlungerStat` is one byte but holds a time in microseconds (5410, 6741).
- A missing pair of brackets in the Roku protocol: `a == code ^ mask` (`IRRemote/IRProtocols.h:1973`).

Numbers that come from the PC are checked against the size of the lists, in all the settings, output and remote control messages that were read.

### Worth keeping

The design of flipper and chime logic, outputs held off until the firmware is ready and after a disconnect, averaging of the potentiometer, detection of a plunger release, automatic centering of the nudge sensor, button debouncing, USB recovery, the check of what was written to flash, and the protocol as documented in `USBProtocol.h`.

## What this tool does about it

- Settings that would stop the firmware from starting (9) are refused.
- All outputs are switched off before it saves and restarts the controller (4). That doesn't help with (2).
- A calibration with too little travel (12) is shown as wrong, and the previous one can be put back.
- Every write is preceded by a backup (10).

## Building it today

- Arm set the end of life of Mbed for July 2026 and no longer maintains it ([notice](https://web.archive.org/web/20250108112737/https://os.mbed.com/blog/entry/Important-Update-on-Mbed/)).
- The repository only refers to four parts on mbed.org: the Mbed library itself, `USBDevice` with the author's changes, `FastPWM` and `FastIO`. The Wayback Machine has the last three, for example [USBDevice](https://web.archive.org/web/20240714174416/https://os.mbed.com/users/mjr/code/USBDevice/archive/2e181d51495a.zip). Keep a copy.
- GCC can't build it unchanged. Two files are in the Arm compiler's assembly: `Plunger/edgeSensorScan2.s` (175 lines, image sensors) and `FreescaleIAP/IAP.s` (60 lines, writing flash). `NewMalloc` and `mbed_Fixes` depend on the Arm linker.
- [mjrgh/Pinscape_Controller#4](https://github.com/mjrgh/Pinscape_Controller/pull/4) ports it to Mbed CE, CMake and GCC. Its author reports it working in a cabinet with a potentiometer, buttons and nudge, at 91% of the flash; image sensors, TLC5940 and remote control were not tried on hardware. The pull request is open and mjrgh welcomed it.
- [bremen79's fork](https://github.com/bremen79/Pinscape_Controller) builds on that, with handling of accelerometer errors, 20 tests on the PC and other changes.
- Findings 3, 4, 5, 9 and 12 are still in both; 11 is fixed in both.

## A port to Rust

`main.cpp` has 7,895 lines, about 3,400 of them code. The difficulty is a judgement.

| Part | Lines, about | Difficulty |
|---|---|---|
| USB devices and LedWiz | 1,560 and an external library | High |
| Protocol and settings | 1,900 | Medium, can be tested on a PC |
| Outputs, flipper and chime logic, night mode | 1,900 | Low to medium |
| Buttons | 800 | Low |
| Accelerometer | 1,200 | Medium |
| Potentiometer | 800 | Low to medium |
| Plunger logic | 1,550 | Medium |
| Saving to flash | 500 | Medium, has to run from RAM |
| PWM | 400 | Low to medium |
| TLC59116 and 74HC595 | 640 | Low |
| TLC5940 | 620 | High |
| Image sensors | 3,300 | High |
| Other plunger sensors | 2,600 | Medium |
| Remote control | 5,000 | High, by its size |
| TV ON | 400 | Low |

What there is in Rust for this chip:

- Registers: [`mkl25z4`](https://crates.io/crates/mkl25z4) 0.0.3 from 2020. It can be generated again from the [chip description](https://github.com/cmsis-svd/cmsis-svd-data/tree/main/data/Freescale).
- Drivers: [mkl25z4-hal](https://github.com/mgottschlag/mkl25z4-hal), untouched since 2020, without USB, analog inputs, I2C, flash or PWM.
- Embassy supports other NXP chips, not this one.
- USB: no driver for the KL25Z was found. [`mk20dx-hal`](https://github.com/cosmikwolf/mk20dx-hal) has one for a related chip, whose USB part is probably the same. Not compared.
- No KL25Z support in probe-rs was found. OpenOCD and pyOCD have it, and copying a file to the programming drive needs neither.

## Choices

| | For | Against |
|---|---|---|
| Keep C++, build with CMake and GCC | Works soon; same protocol, settings and tools | Mbed CE stays a dependency |
| Port to Rust | Modern tools, safer code, can start with a small part | USB and other drivers to write; many sensors to match |
| Mix Rust into the C++ | | Flash is nearly full; awkward to link |
| [Pinscape Pico](https://github.com/mjrgh/PinscapePico) | Maintained, works with DOF and on Linux | Another board, an external accelerometer, new wiring |

**Advice:** go on from the GCC port, and fix 1, 3, 4, 5, 9 and 12 there. That solves the build now, and those fixes are useful to every cabinet.

**If the Rust port is wanted**, start on a spare board without coils: the same USB identity, reading settings but not writing them, potentiometer, accelerometer and buttons. This tool can then compare it with the C++ firmware, answer by answer. Outputs come after that, with a watchdog and time limits from the first day, and settings in two copies that take turns. Keep the marks in the `.bin` that config tools look for (343-375, 5369).

The main risks are USB reconnects (see the comments at 3857-4071), staying compatible with DOF, 16 KB of RAM, and that Rust stops where C++ goes on: a panic must switch all outputs off and restart.

**Testing:** protocol, settings, time limits, buttons and calibration can be tested on a PC. On the spare board, with LEDs for coils: compare old and new, unplug and suspend USB, kill the program on the PC, cut the power during a save, and force a hang.

## Still open

- Which findings matter for a given cabinet depends on its output chips and flags; the settings show those.
- New KL25Z boards with square corners have no accelerometer, and the firmware's README says they don't work with it. Look at the board before using it.
