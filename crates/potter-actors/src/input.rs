//! The input mapper (`fn_00013208`, once per frame from `fn_00010720`) for digital and DualShock pads in port 1,
//! and the per-tick action edges (`fn_00013B20`).
//!
//! The mapper turns the pad word into the game's "action" word `[0x0007DF94]` (`gp+0x167C`) and a
//! virtual stick: digital directions become the stick vector `x = [gp+0x1660]`, `y = [gp+0x165C]`
//! (UP `y = 0x1FC0`, DOWN `y = -0x2000`, LEFT `x = 0x1FC0`, RIGHT `x = -0x2000`, `0x000135FC..0x00013638`),
//! its angle `fn_000630C8(x, y)` (`[gp+0x1644]`), magnitude `0xB5` (`[gp+0x161C]`) and mode `2`
//! (`[gp+0x1650]`). When the magnitude exceeds `[gp+0x1604]` the action word also gets the
//! direction of the stick relative to the player's heading (`0x00013844..0x00013904`). At the end the
//! stick words are stored inverted (`nor`, `0x00013ADC..0x00013AE8`).
//!
//! Digital and DualShock mode-seven controllers share this mapper. The original calibration
//! controls analog direction bits, clamping, magnitude and relative heading. Recorded demos use
//! the separate source134A4 branch below; unsupported physical kinds remain outside this API.

use crate::math::Tables;
use crate::{ActorError, unsupported};

/// Thresholds `fn_00012E24` derives from the analog calibration words `[gp+0x2E0..0x2F4]`
/// (`0x0007CBF8..0x0007CC0C`, initialised data of `US.GAM`). Only `[gp+0x1600]` and `[gp+0x1604]`
/// are read on the digital path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Thresholds {
    /// `[gp+0x1600]` (`0x00012F88`): `(3 * m) >> 3`, `m` the smaller half-range.
    pub direction: u32,
    /// `[gp+0x1604]` (`0x00012F98`): `((2 * m) * 0xAAAAAAAB >> 32) >> 1`.
    pub relative: u32,
}

impl Thresholds {
    /// The arithmetic of `fn_00012E24` (`0x00012EC8..0x00012F98`) over the six calibration words
    /// `[gp+0x2E0, 0x2E4, 0x2E8, 0x2EC, 0x2F0, 0x2F4]` as stored in `US.GAM`.
    pub fn from_calibration(c: [u32; 6]) -> Self {
        let [x_mid, y_mid, x_max, y_max, x_min, y_min] = c;
        let a2 = x_mid.wrapping_sub(x_min);
        let a3 = x_max.wrapping_sub(x_mid);
        let t0 = y_mid.wrapping_sub(y_min);
        let a0 = y_max.wrapping_sub(y_mid);
        // 0x00012F24..0x00012F5C: the smallest of the four half-ranges (unsigned compares).
        let a2 = if a3 < a2 { a3 } else { a2 };
        let v1 = if a0 < t0 { a0 } else { t0 };
        let m = if a2 < v1 { a2 } else { v1 };
        let direction = (m.wrapping_shl(1).wrapping_add(m)) >> 3;
        let product = u64::from(m.wrapping_shl(1)) * 0xAAAA_AAAB;
        let relative = ((product >> 32) as u32) >> 1;
        Thresholds {
            direction,
            relative,
        }
    }
}

/// The calibration words `[gp+0x2E0..0x2F4]` in the initialised data of `US.GAM`.
pub const CALIBRATION: u32 = 0x0007_CBF8;

impl Thresholds {
    /// [`Thresholds::from_calibration`] over the six words at [`CALIBRATION`] in the executable.
    pub fn from_executable(exe: &hp2_potter_static_world::Executable) -> Result<Self, ActorError> {
        let mut c = [0u32; 6];
        for (k, w) in c.iter_mut().enumerate() {
            let b = exe.bytes_at(CALIBRATION + 4 * k as u32, 4)?;
            *w = u32::from_le_bytes([
                b.first().copied().unwrap_or(0),
                b.get(1).copied().unwrap_or(0),
                b.get(2).copied().unwrap_or(0),
                b.get(3).copied().unwrap_or(0),
            ]);
        }
        Ok(Self::from_calibration(c))
    }
}

/// What the pad library reports for the pad, the external input of the mapper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PadKind {
    /// `PadInfoMode(port, 1, 0) == 4`: a digital controller digital mode.
    Digital,
    /// DualShock mode seven, axes LX/LY/RX/RY and the executable's six calibration words.
    DualShock {
        /// Physical axes LX, LY, RX, RY.
        axes: [u8; 4],
        /// Source x/y centers, maxima and minima.
        calibration: [u32; 6],
    },
}

/// The mapper's outputs for one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct MapperOutput {
    /// `[gp+0x15FC]` = `[0x0007DF14]`: the held pad word (`~buttons`).
    pub pad: u32,
    /// `[gp+0x167C]` = `[0x0007DF94]`: the action word.
    pub actions: u32,
    /// `[gp+0x1644]` = `[0x0007DF5C]`, halfword: stick angle (12-bit).
    pub angle: u16,
    /// `[gp+0x161C]` = `[0x0007DF34]`: stick magnitude.
    pub magnitude: u32,
    /// `[gp+0x15F8]` = `[0x0007DF10]`, halfword: the camera yaw copied from `[0x0007DB0E]`.
    pub camera_yaw: u16,
    /// `[gp+0x1660]` = `[0x0007DF78]`: stick x as stored (inverted).
    pub stick_x: u32,
    /// `[gp+0x165C]` = `[0x0007DF74]`: stick y as stored (inverted).
    pub stick_y: u32,
    /// `[gp+0x1650]` = `[0x0007DF68]`: stick mode.
    pub mode: u32,
}

/// One frame of `fn_00013208` for a digital or DualShock pad.
///
/// `buttons` is the pad buffer halfword `[0x0007DEA8+6]` (active low), `camera_yaw` the halfword
/// `[0x0007DB0E]` written by the camera eye of the previous frame, `player_heading` the player's
/// `+0x28` word (20.12), `previous_mode` `[gp+0x1650]` before the call.
pub fn map_digital(
    tables: &Tables,
    buttons: u16,
    kind: PadKind,
    thresholds: Thresholds,
    camera_yaw: u16,
    player_heading: Option<i32>,
    previous_mode: u32,
) -> Result<MapperOutput, ActorError> {
    map_digital_with_heading(
        tables,
        buttons,
        kind,
        thresholds,
        camera_yaw,
        || Ok(player_heading),
        previous_mode,
    )
}

/// Digital mapping with the source-ordered player read at `13860..13880`.
/// The reader is called only above the relative-direction threshold. `None` means a known null
/// selected-player pointer; a missing or invalid selected object must return an error instead.
pub fn map_digital_with_heading(
    tables: &Tables,
    buttons: u16,
    kind: PadKind,
    thresholds: Thresholds,
    camera_yaw: u16,
    player_heading: impl FnOnce() -> Result<Option<i32>, ActorError>,
    previous_mode: u32,
) -> Result<MapperOutput, ActorError> {
    // 0x00013318..0x00013364: first pad, [gp+0x168C] == 0, PadInfoMode 4 -> mode 2.
    let _ = previous_mode;
    let mut mode = if matches!(kind, PadKind::DualShock { .. }) {
        3u32
    } else {
        2u32
    };
    let s2 = u32::from(!buttons);
    // 0x000135D4: config 0x7F -> SELECT|START.
    let mut actions = s2 & 0x9;
    let mut stick_x = 0i32;
    let mut stick_y = 0i32;
    let mut magnitude = 0u32;
    // 0x000135E8: config & 1 and magnitude (0) below the direction threshold.
    if magnitude < thresholds.direction {
        if s2 & 0x10 != 0 {
            stick_y = 0x1FC0;
        }
        if s2 & 0x40 != 0 {
            stick_y = -0x2000;
        }
        if s2 & 0x80 != 0 {
            stick_x = 0x1FC0;
        }
        if s2 & 0x20 != 0 {
            stick_x = -0x2000;
        }
        let dirs = s2 & 0xF0;
        actions |= dirs;
        let angle = tables.ratan2(stick_x, stick_y)?;
        if dirs != 0 {
            magnitude = 0xB5;
            mode = 2;
        }
        //13668..137D8: a connected DualShock supplies its axes when the dpad is below
        //the direction threshold. Calibration and all integer operations come from US.GAM.
        let mut angle = angle;
        if let PadKind::DualShock {
            axes: [lx, ly, rx, _ry],
            calibration: [xm, ym, xmax, ymax, xmin, ymin],
        } = kind
            && magnitude < thresholds.direction
        {
            let low_x = xm.wrapping_sub(xmin).wrapping_shr(1).wrapping_add(xmin);
            let high_x = xmax.wrapping_sub(xm).wrapping_shr(1).wrapping_add(xm);
            let low_y = ym.wrapping_sub(ymin).wrapping_shr(1).wrapping_add(ymin);
            let high_y = ymax.wrapping_sub(ym).wrapping_shr(1).wrapping_add(ym);
            if u32::from(lx) < low_x {
                actions |= 0x80;
            }
            if high_x < u32::from(lx) {
                actions |= 0x20;
            }
            if u32::from(ly) < low_y {
                actions |= 0x10;
            }
            if high_y < u32::from(ly) {
                actions |= 0x40;
            }
            if u32::from(rx) < low_x {
                actions |= 0x100;
            }
            if high_x < u32::from(rx) {
                actions |= 0x200;
            }
            stick_x = (xm.wrapping_sub(u32::from(lx)) as i32)
                .clamp(-128, 127)
                .wrapping_shl(6);
            stick_y = (ym.wrapping_sub(u32::from(ly)) as i32)
                .clamp(-128, 127)
                .wrapping_shl(6);
            magnitude = (tables.sqrt(
                stick_x
                    .wrapping_mul(stick_x)
                    .wrapping_add(stick_y.wrapping_mul(stick_y)),
            )? >> 12) as u32;
            angle = tables.ratan2(stick_x, stick_y)?;
        }
        // 0x000137DC..0x00013830: config bits 2,4,8,0x10,0x20 map buttons.
        actions |= s2 & 0x8000;
        actions |= s2 & 0x4000;
        actions |= s2 & 0x0C00;
        actions |= s2 & 0x2000;
        actions |= s2 & 0x1300;
        let out = MapperOutput {
            pad: s2 & 0xFFFF,
            actions,
            angle: angle as u16,
            magnitude,
            camera_yaw,
            stick_x: !(stick_x as u32),
            stick_y: !(stick_y as u32),
            mode,
        };
        return relative_directions(out, thresholds, player_heading);
    }
    unsupported("input mapper: zero direction threshold at135F8")
}

/// The action edges of one tick (`fn_00013B20`): `pressed = new & !previous` (`[0x0007DF8C]`),
/// `released = previous & !new` (`[0x0007DF88]`), `previous = new` (`[0x0007DF98]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Edges {
    /// `[0x0007DF98]`.
    pub previous: u32,
    /// `[0x0007DF8C]`.
    pub pressed: u32,
    /// `[0x0007DF88]`.
    pub released: u32,
}

impl Edges {
    /// One tick with the current action word.
    pub fn tick(&mut self, actions: u32) {
        self.pressed = !self.previous & actions;
        self.released = self.previous & !actions;
        self.previous = actions;
    }
}

fn relative_directions(
    mut out: MapperOutput,
    thresholds: Thresholds,
    player_heading: impl FnOnce() -> Result<Option<i32>, ActorError>,
) -> Result<MapperOutput, ActorError> {
    let magnitude = out.magnitude;
    let camera_yaw = out.camera_yaw;
    let angle = out.angle;
    // 0x00013844..0x00013904: relative direction bits.
    if thresholds.relative < magnitude {
        let Some(heading) = player_heading()? else {
            // Actual BEQZ selected-player at 13868 skips relative bits, retaining the pad.
            return Ok(out);
        };
        let sum = (u32::from(camera_yaw).wrapping_add(angle as u32)) & 0xFFF;
        let d = sum.wrapping_sub((heading >> 12) as u32);
        let v1 = ((d << 20) as i32) >> 20;
        let mut bits = 0u32;
        if ((v1 + 0x1FF) as u32 & 0xFFFF) < 0x3FF {
            bits |= 0x1_0000;
        }
        if v1 >= -0x67F {
            if v1 < -0x180 {
                bits |= 0x8_0000;
            }
            if (((v1 - 0x181) as u32) & 0xFFFF) < 0x4FF {
                bits |= 0x4_0000;
            }
        } else if (((v1 - 0x181) as u32) & 0xFFFF) < 0x4FF {
            bits |= 0x4_0000;
        }
        if (((v1 + 0x600) as u32) & 0xFFFF) >= 0xC01 {
            bits |= 0x2_0000;
        }
        out.actions |= bits;
    }
    Ok(out)
}

/// Source134A4..13598: one DEM row, followed by the shared13844 relative-direction suffix.
/// The physical pad remains separate from recorded actions, so any real button can exit the demo.
/// An exhausted recording clears axes/magnitude while preserving the previous angle and camera yaw.
pub fn map_recorded_with_heading(
    tables: &Tables,
    buttons: u16,
    thresholds: Thresholds,
    current: MapperOutput,
    row: Option<[u8; 8]>,
    player_heading: impl FnOnce() -> Result<Option<i32>, ActorError>,
) -> Result<(MapperOutput, Option<u16>), ActorError> {
    let mut out = MapperOutput {
        pad: u32::from(!buttons),
        actions: 0,
        angle: current.angle,
        magnitude: 0,
        camera_yaw: current.camera_yaw,
        stick_x: !0,
        stick_y: !0,
        mode: 2,
    };
    let mut ticks = None;
    if let Some([b0, b1, c0, c1, t0, t1, x, y]) = row {
        let x = i32::from(x as i8) << 6;
        let y = i32::from(y as i8) << 6;
        let held = u16::from_le_bytes([b0, b1]);
        out.camera_yaw = u16::from_le_bytes([c0, c1]);
        out.angle = tables.ratan2(x, y)? as u16;
        out.magnitude =
            (tables.sqrt(x.wrapping_mul(x).wrapping_add(y.wrapping_mul(y)))? >> 12) as u32;
        out.actions = u32::from(held);
        if held != 0 || x != 0 || y != 0 {
            out.actions = out.actions.wrapping_add(1);
        }
        out.stick_x = !(x as u32);
        out.stick_y = !(y as u32);
        ticks = Some(u16::from_le_bytes([t0, t1]));
    }
    relative_directions(out, thresholds, player_heading).map(|out| (out, ticks))
}

/// Physical controller kind, with calibration read from its actual initialized scalar owner.
pub(crate) fn host_pad_kind(
    g: &crate::engine_globals::Globals,
    axes: Option<[u8; 4]>,
) -> Result<PadKind, ActorError> {
    let Some(axes) = axes else {
        return Ok(PadKind::Digital);
    };
    let mut calibration = [0; 6];
    for (i, v) in calibration.iter_mut().enumerate() {
        let address = CALIBRATION.wrapping_add((i as u32).wrapping_mul(4));
        *v = g.read(0x12E24, address, 4)?;
    }
    Ok(PadKind::DualShock { axes, calibration })
}

#[cfg(test)]
mod recorded_tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    fn tables() -> Tables {
        let gam = hp2_test_data::us_gam().unwrap();
        Tables::new(&hp2_potter_static_world::Executable::parse(&gam).unwrap()).unwrap()
    }
    #[test]
    fn axis_calibration_requires_complete_source_initialized_words() {
        let mut g = crate::engine_globals::Globals::new();
        assert!(matches!(host_pad_kind(&g, None).unwrap(), PadKind::Digital));
        assert!(host_pad_kind(&g, Some([128; 4])).is_err());
        g.write(0, CALIBRATION, 1, 128).unwrap();
        assert!(host_pad_kind(&g, Some([128; 4])).is_err());
        let calibration = [128, 128, 255, 255, 0, 0];
        for (i, value) in calibration.into_iter().enumerate() {
            g.write(0, CALIBRATION + i as u32 * 4, 4, value).unwrap();
        }
        assert!(matches!(host_pad_kind(&g, Some([128; 4])).unwrap(),
            PadKind::DualShock { calibration: actual, .. } if actual == calibration));
    }
    #[test]
    fn dualshock_axes_and_dpad_priority() {
        if hp2_test_data::disc().is_none() {
            return;
        }

        let tables = tables();
        let calibration = [128, 128, 255, 255, 0, 0];
        let thresholds = Thresholds::from_calibration(calibration);
        let map = |buttons, axes| {
            map_digital(
                &tables,
                buttons,
                PadKind::DualShock { axes, calibration },
                thresholds,
                0,
                None,
                2,
            )
            .unwrap()
        };
        let neutral = map(0xFFFF, [128; 4]);
        assert_eq!(
            (neutral.magnitude, neutral.actions, neutral.mode),
            (0, 0, 3)
        );
        let left = map(0xFFFF, [0, 128, 128, 128]);
        assert!(left.magnitude > thresholds.direction);
        assert_eq!((left.angle, left.actions & 0xF0), (1024, 0x80));
        let right_stick = map(0xFFFF, [128, 128, 255, 128]);
        assert_eq!(right_stick.actions & 0x300, 0x200);
        let dpad = map(!0x10, [255, 255, 128, 128]);
        assert_eq!((dpad.magnitude, dpad.angle, dpad.mode), (0xB5, 0, 2));
    }
    #[test]
    fn recorded_actions_keep_physical_exit_pad_separate() {
        if hp2_test_data::disc().is_none() {
            return;
        }

        let (out, ticks) = map_recorded_with_heading(
            &tables(),
            !0x4000,
            Thresholds {
                direction: 0,
                relative: 0,
            },
            MapperOutput::default(),
            Some([0xFF, 0x3F, 0x34, 0x12, 0, 1, 0, 0]),
            || Ok(None),
        )
        .unwrap();
        assert_eq!(out.pad, 0x4000);
        assert_eq!(out.actions, 0x4000);
        assert_eq!(out.camera_yaw, 0x1234);
        assert_eq!(ticks, Some(0x100));
        assert_eq!((out.stick_x, out.stick_y, out.magnitude), (!0, !0, 0));
    }
    #[test]
    fn recorded_signed_axes_and_exhausted_record() {
        if hp2_test_data::disc().is_none() {
            return;
        }

        let current = MapperOutput {
            angle: 123,
            camera_yaw: 456,
            ..Default::default()
        };
        let (empty, ticks) = map_recorded_with_heading(
            &tables(),
            0xFFFF,
            Thresholds {
                direction: 0,
                relative: u32::MAX,
            },
            current,
            None,
            || Ok(None),
        )
        .unwrap();
        assert_eq!(
            (empty.angle, empty.camera_yaw, empty.actions),
            (123, 456, 0)
        );
        assert_eq!(ticks, None);
        let (out, _) = map_recorded_with_heading(
            &tables(),
            0xFFFF,
            Thresholds {
                direction: 0,
                relative: u32::MAX,
            },
            current,
            Some([0, 0, 0, 0, 0, 0, 128, 127]),
            || Ok(None),
        )
        .unwrap();
        assert_eq!((out.stick_x, out.stick_y), (8191, !(8128u32)));
        assert_eq!(out.actions, 1);
        assert!(out.magnitude > 0);
    }
}
