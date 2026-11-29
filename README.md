# hp2-native

An unofficial native engine for **Harry Potter and the Chamber of Secrets**
(PlayStation, 2002), written in Rust. Supply your own game disc image.

[Building](docs/BUILDING.md) · [Behavior differences](docs/DEVIATIONS.md)

## What works

The game has been played from the EA logo through the credits and the post-game:
all 24 wizard cards, portrait duels and the bonus book. Original scripts run in a
ported bytecode VM, with original sound and memory-card saves. Simulation runs at
30 Hz; optional frame interpolation smooths presentation. The renderer covers the
commands encountered on the played routes and is still incomplete.

![The Burrow](docs/screenshots/burrow.png)
![Wizard cards](docs/screenshots/wizard-cards.png)
![Portrait challenge](docs/screenshots/portrait.png)
![Bonus book](docs/screenshots/bonus-book.png)

## Requirements

- Windows x86-64 with DirectX 12 or Vulkan, or Linux x86-64 with Vulkan or OpenGL ES.
- Your own **SLUS-01503 (NTSC-U)** CUE/BIN image. No game data is included.
- The verified Redump BIN has SHA-1 `1138250c591443c305f6c58a07b8473da1fdec01`.

| Checked file | Verified value |
|---|---|
| `SYSTEM.CNF` BOOT | `SLUS_015.03` |
| `US.GAM` SHA-256 | `958fcb959f73c08f88fd8bc66a973cfa7dd10543df62d3110b4413bc2531d51f` |
| `POTTER.DIR` SHA-256 | `845e4ff35137604fe2793c375f8151806a774b7e5491a66d5b6c09dea0bc8179` |

The language selector offers English, French and Spanish. The full route was
checked in English; French and Spanish were checked at startup. Several versions
of the US release were tested: quick starts are recorded on the Redump dump above,
and the other tested versions play from the loader. PAL versions, including
SLES-03974 with `NORDIC2.GAM`, are unsupported. Unknown SLUS-01503 data prints a
warning. The ignored `chain` test checks a dump from
the root through the credits; see [Building](docs/BUILDING.md).

## Download

After publication, Windows ZIP and Linux x86-64 tar.gz archives will be available
from [Releases](https://github.com/SakuraBurst/hp2-native/releases). Extract an
archive and keep your CUE/BIN files together. Releases contain no game data.
Version 0.1.0 is currently unreleased.

## Build from source

Install [Rust with rustup](https://rustup.rs/). The pinned toolchain is selected
by `rust-toolchain.toml`. Linux needs ALSA development files and a graphics driver;
Windows builds use the MSVC C++ tools. Package details are in [Building](docs/BUILDING.md).

```sh
cargo build --release --locked
```

The executable is `target/release/hp2-native` on Linux and
`target/release/hp2-native.exe` on Windows.

## Run

Pass your CUE path as the first argument:

```sh
hp2-native SLUS-01503.CUE
```

Windows also supports dragging a `.cue` file onto `hp2-native.exe`.
The default entry is the original loader: EA video, legal screen, Hogwarts and
language selection. `--help` lists options. Paths containing spaces need quotes.

| Key | Action |
|---|---|
| Arrows / W A S D | Move; select menu options |
| Space | Cast; hold to charge and release to fire; confirm |
| Left Shift | Aim (R1) |
| F | Talk / advance dialogue on release (Square) |
| E | Drop an object / back (Triangle) |
| Q | Special jinx (Circle) |
| Enter | Pause (Start) |
| Tab | Photo album (Select) |
| R | Restore the selected start |
| Escape | Quit |

Click **Skip Intro** to fast-forward the opening. Some cutscenes block pause.
Linux reads the first `/dev/input/js0` controller: sticks / D-pad, buttons
0/1/2/3 = Cross/Circle/Triangle/Square, 5 = R1, 9 = Start. Motor values are computed
but physical vibration is not sent. Windows currently supports the keyboard.

Saves use a raw 128-KiB memory card, created formatted when absent:

| Platform | Default save |
|---|---|
| Windows | `%APPDATA%\hp2-native\memory-card-1.mcd` |
| Linux | `$XDG_DATA_HOME/hp2-native/memory-card-1.mcd`, or `~/.local/share/hp2-native/memory-card-1.mcd` |

Use `--memory-card <path>` for another card, or `--no-memory-card` to play without
one. Close the game before copying a card for backup. Autosave is controlled in
the game's pause options. Save/load is tested on selected routes, not every branch.

Quick starts use `--start courtyard`, `--start menu` or `--start after-*`;
examples include `after-attic`, `after-car`, `after-castle`, `after-match`,
`after-chamber-tunnels` and `after-credits`. They replay ordinary input once per
build and may take minutes (up to about 20 minutes for the final start), then use
a native cache. Every prepared story boundary has full health. Caches live under
`$XDG_CACHE_HOME/hp2-native` (default `~/.cache/hp2-native`) on Linux, and
`%LOCALAPPDATA%\hp2-native\cache` on Windows. Quick starts require the official
English archive. They do not replace the game's memory-card saves.

Available story starts:

`after-attic`, `after-barrels`, `after-card`, `after-arthur`,
`after-gloves`, `after-garden`, `after-duel`, `after-forest`,
`after-ginny`, `after-floo`, `after-car`, `after-willow`,
`after-castle`, `after-common-room`, `after-front-door`, `after-herbology`,
`after-quidditch`, `after-slug`, `after-lockhart`, `after-deathday`,
`after-potions`, `after-boomslang`, `after-match-intro`, `after-match`,
`after-apothecary`, `after-menagerie`, `after-brewing`, `after-polyjuice`,
`after-slytherin`, `after-myrtle`, `after-lumos`, `after-dwarf-chase`,
`after-sneak`, `after-dark-forest`, `after-aragog`, `after-chamber-entry`,
`after-chamber-slide`, `after-lockhart-duel`, `after-chamber-tunnels`, `after-credits`.

For a bug report, add `--record-input run.json`, note the selected start, OS and
GPU, and attach the input JSON and text error. Use a new recording filename.
Do not upload your disc, BIOS, memory card or extracted game files.

## How it works

This is a native engine: no PlayStation emulator, BIOS or MIPS interpreter is used.
Functions from `US.GAM` are ported to Rust and named by their original addresses.
The original game bytecode runs in the ported VM.
Checked disc and archive readers supply the original maps, models and audio.
A software SPU mixes the original samples; native GPU packets are rasterized on the CPU.
wgpu presents the resulting framebuffer, while simulation remains independent of rendering.
[Behavior differences](docs/DEVIATIONS.md) records deliberate host policies and remaining limits.
[PCSX-Redux](https://github.com/grumpycoders/pcsx-redux) was the reference emulator during
development: the original's behavior was recorded with it, and the SPU mixer and GPU
rasterizer follow the behavior of its build `176ab981`.

## Known limitations

- The full English story and post-game routes are checked, not every possible input sequence.
- French and Spanish have startup coverage; the full translated routes have not been checked.
- Windows is covered by build/check configuration; native Windows gameplay needs user testing.
- Windows gamepad / XInput support is pending. Keyboard input works in the ported adapter.
- PAL builds are unsupported. Simulation remains 30 Hz; interpolation does not increase it.
- Rendering, SPU features and hardware timing remain limited; see the behavior document.
- Retry restores saved health with a minimum of six segments, then replays the level introduction.

## Written by AI

Code and documentation were written by AI agents — Claude (Anthropic) as project
lead and reviewer, OpenAI Codex as implementer — under the direction of SakuraBurst.

## Legal and license

hp2-native is an unofficial, non-commercial fan project. It contains no game data;
you need your own copy. Harry Potter and related names are trademarks of their
owners. This project is not affiliated with or endorsed by Warner Bros., Electronic
Arts, Argonaut Games or Sony.

The engine code is licensed under [Apache-2.0](LICENSE).
See [NOTICE](NOTICE) and [third-party licenses](THIRD-PARTY-LICENSES.txt).

