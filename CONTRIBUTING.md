# Contributing

For a gameplay bug, record ordinary input with `--record-input run.json`. Report
the selected `--start` name, platform/GPU, engine version, disc boot identity,
reproduction steps and the text error. Attach the input JSON and relevant text logs.
A fresh recording filename is required. The [build guide](docs/BUILDING.md) explains
replays and optional disc tests.

Do not put disc images, BIOS files, extracted game files, memory cards or RAM dumps
in issues or pull requests. Changes must read game data from the user's image.

Keep original fixed-point arithmetic, operation order and failure side effects.
Unknown resource layouts or branches should return a typed error. Avoid state
substitution, recorded answers and host-frame-dependent simulation. Explain the
original function addresses behind a behavioral change and run focused checks.

Before submitting a change, run formatting, Clippy and the workspace tests listed
in the build guide. Disc-backed tests skip when no image is present. Rust code
must remain safe; public interfaces need documentation. Contributions are licensed
under Apache-2.0; retain required third-party attributions.
