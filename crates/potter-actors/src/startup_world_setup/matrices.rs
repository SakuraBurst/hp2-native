use super::*;
use hp2_potter_static_world::{
    Executable, draw,
    gte::{Gte, MvmvaMatrix, MvmvaTranslation, MvmvaVector},
};

/// Executes the three matrix callees and reached direct control transfers on an actual GTE.
/// The executable sine table is immutable. Allocation is deliberately a different service.
/// The last `63D44` store is a full sign-extended IR3 word, including matrix padding bytes.
pub fn execute_matrix_call(
    owner: &mut impl Owner,
    executable: &Executable,
    gte: &mut Gte,
    call: Call,
) -> Result<(), ActorError> {
    match call {
        Call::Allocate(_) => return Err(error("allocator passed to matrix service")),
        Call::Control(register, value) => match register {
            13 => gte.bk[0] = value as i32,
            14 => gte.bk[1] = value as i32,
            15 => gte.bk[2] = value as i32,
            21 => gte.fc[0] = value as i32,
            22 => gte.fc[1] = value as i32,
            23 => gte.fc[2] = value as i32,
            26 => gte.h = value as u16,
            _ => return Err(error(format!("unreached GTE control{register}"))),
        },
        Call::Rotate(angles, destination) => {
            let matrix = draw::rotation_matrix(executable, angles)?;
            for (pc, index) in [
                (0x13F0C, 5usize),
                (0x13F68, 3),
                (0x13F74, 4),
                (0x13FD0, 2),
                (0x13FDC, 8),
                (0x140BC, 0),
                (0x140C0, 7),
                (0x141A8, 1),
                (0x141AC, 6),
            ] {
                let value = matrix
                    .get(index)
                    .copied()
                    .ok_or_else(|| error("matrix lane"))?;
                owner.write(
                    pc,
                    add(destination, index as u32 * 2),
                    2,
                    u32::from(value as u16),
                )?;
            }
        }
        Call::Transpose(source, destination) => {
            let mut transpose = [0u32; 9];
            for (i, value) in transpose.iter_mut().enumerate() {
                let offset = (i % 3) * 6 + (i / 3) * 2;
                *value = owner.read(0x4ADB4, add(source, offset as u32), 2)?;
            }
            for (i, value) in transpose.into_iter().enumerate() {
                owner.write(0x4AD58, add(destination, i as u32 * 2), 2, value)?;
            }
        }
        Call::Multiply(source, destination) => multiply(owner, gte, source, destination)?,
    }
    Ok(())
}
fn multiply(
    owner: &mut impl Owner,
    gte: &mut Gte,
    source: u32,
    destination: u32,
) -> Result<(), ActorError> {
    let mut words = [0u32; 5];
    for (i, value) in words.iter_mut().enumerate() {
        *value = owner.read(0x63C48 + i as u32 * 4, add(source, i as u32 * 4), 4)?;
    }
    let halves: Vec<_> = words
        .into_iter()
        .flat_map(|w| [w as i16, (w >> 16) as i16])
        .collect();
    for (lane, value) in gte.rt.iter_mut().zip(halves) {
        *lane = value;
    }
    let a = owner.read(0x63C70, destination, 2)?;
    let b = owner.read(0x63C74, add(destination, 4), 4)?;
    let c = owner.read(0x63C78, add(destination, 12), 4)?;
    gte.v[0] = [a as i16, (b >> 16) as i16, c as i16];
    gte.mvmva(
        true,
        false,
        MvmvaMatrix::Rotation,
        MvmvaVector::V0,
        MvmvaTranslation::None,
    );
    let a = owner.read(0x63C98, add(destination, 2), 2)?;
    let b = owner.read(0x63C9C, add(destination, 8), 4)?;
    let c = owner.read(0x63CA0, add(destination, 14), 2)?;
    let first = gte.ir;
    gte.v[0] = [a as i16, b as i16, c as i16];
    gte.mvmva(
        true,
        false,
        MvmvaMatrix::Rotation,
        MvmvaVector::V0,
        MvmvaTranslation::None,
    );
    let a = owner.read(0x63CC8, add(destination, 4), 2)?;
    let b = owner.read(0x63CCC, add(destination, 8), 4)?;
    // LW63CD0 followed by MTC2 VZ0 at63CF0 transfers a word, but MVMVA consumes its signed low
    // half. The matrix's
    // two padding bytes have no reaching writer here and must not become an invented zero.
    let c = owner.read_masked_word(0x63CD0, add(destination, 16), 0xFFFF)?;
    let second = gte.ir;
    gte.v[0] = [a as i16, (b >> 16) as i16, c as i16];
    gte.mvmva(
        true,
        false,
        MvmvaMatrix::Rotation,
        MvmvaVector::V0,
        MvmvaTranslation::None,
    );
    let third = gte.ir;
    let pack = |a: i16, b: i16| u32::from(a as u16) | (u32::from(b as u16) << 16);
    owner.write(0x63D08, destination, 4, pack(first[0], second[0]))?;
    owner.write(0x63D18, add(destination, 12), 4, pack(first[2], second[2]))?;
    owner.write(0x63D30, add(destination, 4), 4, pack(third[0], first[1]))?;
    owner.write(0x63D40, add(destination, 8), 4, pack(second[1], third[1]))?;
    owner.write(0x63D44, add(destination, 16), 4, third[2] as i32 as u32)
}
