# Building hp2-native

The repository pins Rust 1.97.1 in `rust-toolchain.toml`. Install rustup first;
opening a Rust command in the project selects that toolchain. Keep `Cargo.lock`.

## Linux x86-64

Install a C linker, pkg-config and ALSA development headers. Debian/Ubuntu package
names are `build-essential`, `pkg-config` and `libasound2-dev`. A working Vulkan
loader/driver or OpenGL ES driver is required for the window (`libvulkan1` and
`mesa-vulkan-drivers` are typical Mesa packages). X11 or Wayland must be available.

```sh
cargo build --release --locked
```

The executable is `target/release/hp2-native`. For an already populated Cargo cache,
append `--offline`. No disc is needed to build.

## Windows x86-64 (MSVC)

Install rustup and Visual Studio Build Tools with the Desktop development with C++
workload, the MSVC x64 toolset and Windows SDK. Use the x86_64 MSVC host toolchain;
Cargo follows the pinned Rust version. Run the same Cargo build command above.
The executable is `target/release/hp2-native.exe`. DirectX 12 is tried first, then
Vulkan. Sound uses cpal's WASAPI backend. Keyboard input is supported; XInput is
not implemented. Native gameplay still needs testing on Windows hardware.

The GNU Windows target in the toolchain file is for Linux-hosted compile checks;
it does not select the target for an ordinary Windows MSVC build.

## Run your own disc

Keep the files named by the CUE next to it, then pass the CUE path to the executable.
The image must boot `SLUS_015.03`; PAL builds are rejected before creating a window.
The fingerprints and supported languages are listed in [README](../README.md).

## Tests without a disc

```sh
cargo test --release --workspace --locked --offline
```

Disc-backed tests print `skipped: no disc` when no image is available. The fallback
path is `SLUS-01503.CUE` in the repository root. `HP2_CUE` selects another path;
use an absolute path when the image is outside the checkout.

```sh
HP2_CUE=/absolute/path/SLUS-01503.CUE cargo test --release --workspace --locked --offline
```

On PowerShell, set `$env:HP2_CUE` to that path before running the Cargo command.
Tests never need a BIOS. Some route tests are ignored because they prepare a long
story chain. To validate the official dump through the credits from a cold cache:

```sh
cargo test --release --locked --offline -- --ignored chain
```

This is a long check, roughly 20 minutes on the development machine. It prepares
ordinary pad-input routes, validates each reached start boundary and restores the
final native checkpoint. It needs a user-owned official image. New builds have new
cache identities. Do not edit cache files or supply game state in place of input.

## Headless replay

Window recording produces an input JSON using ordinary press/release/axis events.
To replay it, select the same start used for the recording and a new output folder:

```sh
hp2-native game.cue --start loader --headless --diagnostics bounded --input run.json --output replay
```

Headless defaults to bounded diagnostics and disabled audio. `--audio wav` writes
PCM to the output folder. `--frame-interpolation off` selects endpoint pictures.
Full tracing is available only with `--start boot --diagnostics full`; long traces
consume substantially more memory. Headless uses no memory card unless one is
explicitly supplied with `--memory-card`. Output folders and recordings must be new.

## Quick starts and saves

`--start loader` is the ordinary entry; `boot` skips the loader and opens language
selection. `courtyard`, `menu` and `after-*` require the verified official archive.
Preparation uses ordinary play; later invocations restore a complete native graph.
Caches and memory-card saves are separate. See the platform paths in README.

## Local checks

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo clippy --workspace --all-targets --locked --offline --no-default-features -- -D warnings
```

Libraries also compile for `wasm32-unknown-unknown`. The player window uses the
native desktop adapter. Linux-hosted Windows checking requires the GNU target
listed in the toolchain file, while release CI builds on Windows with MSVC.
