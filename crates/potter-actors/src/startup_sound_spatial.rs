//! Pure fixed-point helpers used by the startup sound wrappers.

use crate::ActorError;
use crate::math::{Tables, fixmul};
use crate::natives::square0;

/// Values calculated by `fn_00052DF4` for one explicit position and camera state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DistanceReport {
    /// Position minus camera eye, with X/Z shifted right by 6 and Y shifted right by 5.
    pub delta: [i32; 3],
    /// The three `Square0` outputs after signed 16-bit GTE IR truncation.
    pub squares: [i32; 3],
    /// The wrapping sum of all three squares, calculated before either optional output.
    pub square_sum: i32,
    /// `SquareRoot0(square_sum)` when requested.
    pub distance: Option<i32>,
    /// `(ratan2(delta_x, delta_z) - signed_camera_yaw) & 0xFFF` when requested.
    pub direction: Option<i32>,
}

/// Executes the calculations of `fn_00052DF4` with explicit component inputs.
///
/// The source reads the camera eye from `0x0007DB14..0x0007DB1C` and its signed yaw halfword from
/// `0x0007DB0E`. This API receives those values directly and does not read a world or any history.
/// `Square0` and the wrapping square sum are always evaluated. The square root and arctangent calls
/// are made only when their respective outputs are requested, in the original call order.
pub fn distance(
    tables: &Tables,
    position: [i32; 3],
    camera_eye: [i32; 3],
    camera_yaw: i16,
    want_distance: bool,
    want_direction: bool,
) -> Result<DistanceReport, ActorError> {
    let delta = [
        position[0].wrapping_sub(camera_eye[0]) >> 6,
        position[1].wrapping_sub(camera_eye[1]) >> 5,
        position[2].wrapping_sub(camera_eye[2]) >> 6,
    ];
    let squares = square0(delta);
    let square_sum = squares[0].wrapping_add(squares[1]).wrapping_add(squares[2]);
    let distance = if want_distance {
        Some(tables.sqrt(square_sum)?)
    } else {
        None
    };
    let direction = if want_direction {
        Some(
            tables
                .ratan2(delta[0], delta[2])?
                .wrapping_sub(i32::from(camera_yaw))
                & 0xFFF,
        )
    } else {
        None
    };
    Ok(DistanceReport {
        delta,
        squares,
        square_sum,
        distance,
        direction,
    })
}

/// Executes `fn_00053744(adjustment)` using its signed 64-bit `MULT`/`MFHI`/`MFLO` combinations.
///
/// `fn_0003DB68` clamps its argument to `[-0xA000, 0xA000]` and stores this helper's result at
/// `0x0007F7D4`. The helper itself does not clamp. Zero returns `0x1000`; positive and negative
/// inputs take their distinct source paths. The negative path returns a typed error for the
/// source's signed-division traps instead of panicking.
pub fn pitch_scale(adjustment: i32) -> Result<i32, ActorError> {
    if adjustment == 0 {
        return Ok(0x1000);
    }
    if adjustment > 0 {
        let square = fixmul(adjustment, adjustment);
        let cube = fixmul(adjustment, square);
        let linear = fixmul(adjustment, 0xB17);
        let quadratic = fixmul(square, 0x3D8);
        let cubic = fixmul(cube, 0xE3);
        return Ok(linear
            .wrapping_add(quadratic.wrapping_add(0x1000))
            .wrapping_add(cubic));
    }

    let magnitude = adjustment.wrapping_neg();
    let square = fixmul(magnitude, magnitude);
    let cube = fixmul(magnitude, square);
    let quadratic = fixmul(square, 0x3D8);
    let linear = fixmul(magnitude, 0xB17);
    let cubic = fixmul(cube, 0xE3);
    let denominator = linear
        .wrapping_add(quadratic.wrapping_add(0x1000))
        .wrapping_add(cubic);
    if denominator == 0 {
        return Err(ActorError::Range(
            "fn_00053744 division by zero (0x00053810)".into(),
        ));
    }
    let quotient = 0x10_0000i32.checked_div(denominator).ok_or_else(|| {
        ActorError::Range("fn_00053744 signed division overflow (0x00053828)".into())
    })?;
    Ok(quotient.wrapping_shl(4))
}
