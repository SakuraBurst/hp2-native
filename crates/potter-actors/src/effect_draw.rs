//! The draw of the op-`0x1A4` records (task 018): `fn_00055D10`, called at `0x00028DE4` in the draw
//! pass `fn_00028D7C` after the static world (`fn_0001EB5C`) and the actor pass (`fn_0003BD1C`),
//! walks the active list `[0x0007DA3C]` of the record pool ([`crate::effects`]) and links one
//! textured quad per drawn record (and reached world-position line prefixes in036) into the ordering table of the frame. It reads the records and
//! writes none (task 017 store census); everything it builds (the stack matrices, the packets) is
//! renderer state.
//!
//! Task066 reaches wholly unwritten halfwords in the adjacent native lighting-undo allocation.
//! The user's task049 old-heap decision skips these off-grid effects, reporting each decision
//! through the cell observer and current draw result. Known and partial lanes keep their rules.
//!
//! | Step | `US.GAM` | Here |
//! |---|---|---|
//! | the matrix template `0x0007DA88` (twice to `sp+0x38`, `sp+0x58`), the corners `0x0007DAA8` (`sp+0x78`) and `0x0007DAC8` (`sp+0x98`), a zero vector (`sp+0xB8`) | `0x00055D48..0x00055EE4` | [`Shapes`] |
//! | `fn_00057C3C`: four slots at `0x00080610` (`0x24C` bytes each), drawn when `[slot+0x234] != 0` | `0x00055EE8` | not ported: no slot is set in the reference window and no ported code sets one |
//! | the view matrix `[0x0007F404]` into RT/TR; the packet pointer `[0x0007F77C + 4 * [0x0007DB50]]` | `0x00055EF0..0x00055F54` | [`View`] |
//! | per record of the active list: without flag `0x10000` the mark test of its cell, `fn_00055CBC`: `[[0x00080354] + 2 * ([hdr+0x10] * (z >> 12) + (x >> 12))] == [0x0007DC54]` (`hdr` = `[0x0007E51C]`) | `0x00055F80..0x00055F9C`, `0x00055CBC..0x00055D0C` | [`Marks`] |
//! | `flags & 7 == 0`: nothing | `0x00056B64` | [`Outcome::NoFrames`] |
//! | the texture record `[0x00080358] + 12 * h`, `h` the halfword `+0x0C + 2 * [+0x41]`; the scale `[+0x38] >> 4`; the page `(byte 6 of the record & 0x9F) \| ((flags >> 16) & 0x60)` | `0x00056B6C..0x00056BB8` | [`draw_record`] |
//! | `TR` = the view transform of the position `+0x18..+0x20` (split as in the static pass); `RT` = the template with the scale on the diagonal | `0x000571B4..0x000572EC` | [`draw_record`] |
//! | `RTPS` of the fourth corner: its `SXY` and `SZ3`; nothing below depth `0x100` | `0x000572F0..0x0005732C` | [`Outcome::Near`] |
//! | `RTPT` of the first three corners | `0x00057388..0x000573C4` | [`draw_record`] |
//! | the outside counts of the four corners (`x < 0`, `x >= 0x200`, `y < 0`, `y * 5 / 8 >= 0x180`): nothing when all four are outside one side | `0x000573C8..0x00057440` | [`Outcome::Outside`] |
//! | rotation of the corners about the center `(x0 + (x1 - x0) / 2, y0 + (y2 - y0) / 2)` by `a = [+0x3C]`: with `c = sin[(0x400 - a) & 0xFFF]`, `s = sin[-a & 0xFFF]` (table `0x000718F8`) `x' = ((dx c + dy s) >> 12) + cx`, `y' = ((dy c - dx s) >> 12) + cy`; then `y' * 5 / 8` | `0x00057444..0x00057728` | [`draw_record`] |
//! | the packet `GP0(2Ch)` (`2Eh` without flag `0x01000000`): the color `+0x31..+0x33`, the corners, the texture record's UVs in the order `+4, +0, +0xA, +8`, its CLUT, the page; bucket `z >> 5` (beyond `0x100`: `(z >> 8) + 0xE0`) of the fourth corner's depth; linked at the bucket head | `0x0005772C..0x000578B8` | [`Outcome::Drawn`] |
//! | the packet pointer stored back | `0x00057914..0x0005792C` | (the host's packet list) |
//!
//! Covered is the variant the records of the reference window take: the flags `0x20200001`,
//! `0x74200001`, `0x74200004` (task 017 inventory) all reach the textured quad of a world position
//! (no flag `0x10000`, `0x20000`, `0x4000`, `0x1000`, `0x400`). Task 048 adds screen-position
//! textured quads: skip the cell test and GTE, form halfword corners at570CC, link bucket1.
//! Task 053 adds ground quads56BC8..570BC: compose the camera with the rotated ground-plane
//! matrix, project all four ground corners and link by their average depth.
//! Other variants return [`ActorError::Unsupported`] with their source instruction: screen-position
//! lines (world-position flag `0x20000` lines are covered by task 036), the square of flag `0x400` (`0x00057344`), and a cycle `[+0x41]` beyond
//! the four source halfwords (`0x00056B6C` would read the flags and the position).
//!
//! The GTE operations are those of the static pass ([`hp2_potter_static_world::gte`]) with the
//! write-delay orderings of the exact build checked against the instructions: every `MTC2`/`CTC2`/
//! `LWC2` here is at least three instructions before the operation that reads it.

use hp2_potter_static_world::Executable;
use hp2_potter_static_world::draw::{Matrix, Packet, Screen, element_translation};
use hp2_potter_static_world::gte::Gte;
use hp2_potter_static_world::tpsx::TextureRecord;

use crate::effects::{Pool, Record};
use crate::material::Materials;
use crate::math::Tables;
use crate::visibility::Visibility;
use crate::{ActorError, unsupported};

mod ground;
mod line;
pub use line::{LineSteps, draw_line};
mod point;
pub use point::{PointSteps, draw_point};

/// The matrix template the consumer copies to `sp+0x38` (`0x00055D48..0x00055D88`).
pub const MATRIX_TEMPLATE: u32 = 0x0007_DA88;
/// The four corners of the quad (`0x00055DD4..0x00055E54`, `sp+0x78`).
pub const QUAD_CORNERS: u32 = 0x0007_DAA8;

/// Record flags of the variants outside the covered quad (see the module header).
const FLAG_SCREEN: u32 = 0x0001_0000;
const FLAG_LINE: u32 = 0x0002_0000;
const FLAG_POINT: u32 = 0x0000_4000;
const FLAG_GROUND: u32 = 0x0000_1000;
const FLAG_SQUARE: u32 = 0x0000_0400;
/// Without this flag the packet is semi-transparent (`0x00057810..0x00057824`).
pub const FLAG_OPAQUE: u32 = 0x0100_0000;

/// The data `US.GAM` holds for the draw: the rotation of the matrix template and the four corners.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shapes {
    /// The template's rotation (its diagonal is replaced by each record's scale).
    pub rotation: [i16; 9],
    /// The corners (x, y, z; the fourth halfword of each vector is not read by `RTPS`/`RTPT`).
    pub corners: [[i16; 3]; 4],
    /// Ground-plane corners copied from 0x7DAC8 to sp+0x98.
    pub ground_corners: [[i16; 3]; 4],
}

impl Shapes {
    /// Reads the template and the corners from the executable.
    pub fn new(exe: &Executable) -> Result<Self, ActorError> {
        let h = |a: u32| -> Result<i16, ActorError> { Ok(exe.i16_at(a)?) };
        let mut rotation = [0i16; 9];
        for (k, r) in rotation.iter_mut().enumerate() {
            *r = h(MATRIX_TEMPLATE + 2 * k as u32)?;
        }
        let mut corners = [[0i16; 3]; 4];
        for (k, c) in corners.iter_mut().enumerate() {
            for (j, v) in c.iter_mut().enumerate() {
                *v = h(QUAD_CORNERS + 8 * k as u32 + 2 * j as u32)?;
            }
        }
        let mut ground_corners = [[0i16; 3]; 4];
        for (k, c) in ground_corners.iter_mut().enumerate() {
            for (j, v) in c.iter_mut().enumerate() {
                *v = h(0x7DAC8 + 8 * k as u32 + 2 * j as u32)?;
            }
        }
        Ok(Self {
            rotation,
            corners,
            ground_corners,
        })
    }
}

/// The camera and screen the draw projects with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    /// The view matrix `[0x0007F404]`.
    pub camera: Matrix,
    /// The GTE screen registers.
    pub screen: Screen,
}

/// The cell test `fn_00055CBC`: the grid of the world header and the cells this frame's builder
/// marked (the guest compares the grid halfword with the frame's mark).
pub struct Marks<'a> {
    /// The grid (cells per row, cell count).
    pub grid: &'a Visibility,
    /// The marked cells in ascending order.
    pub marked: &'a [u32],
    /// Live native owners for source55CBC reads outside the allocated mark array.
    /// Legacy fixtures retain the strict grid boundary when this is absent.
    pub native_world: Option<&'a crate::world::World>,
    /// Read-only bytes of the actual adjacent 1EC18 allocation, when established by the loader.
    pub native_tail: Option<&'a NativeMarkTail>,
}

/// Read-only native bytes for source55CBC, bounded to one established live allocation.
/// Unknown lanes remain unknown; this view never supplies marks or changes the physical owner.
#[derive(Debug)]
pub struct NativeMarkTail {
    base: u32,
    bytes: Vec<Option<u8>>,
}
impl NativeMarkTail {
    /// Takes a read-only copy from the actual native payload, retaining partial byte validity.
    pub fn new(base: u32, bytes: Vec<Option<u8>>) -> Result<Self, ActorError> {
        let len = u32::try_from(bytes.len())
            .map_err(|_| ActorError::Range("55CBC allocation byte length".into()))?;
        if base == 0 || !base.is_multiple_of(2) || base.checked_add(len).is_none() {
            return Err(ActorError::Range("55CBC allocation address range".into()));
        }
        Ok(Self { base, bytes })
    }
    // Read-only lane access for visibility203E4. Unknown bytes remain absent (ADR0044).
    pub(crate) fn known_byte(&self, address: u32) -> Option<u8> {
        self.bytes
            .get(address.checked_sub(self.base)? as usize)
            .copied()
            .flatten()
    }
    fn unwritten_halfword(&self, address: u32) -> bool {
        let Some(offset) = address.checked_sub(self.base) else {
            return false;
        };
        let Some(end) = (offset as usize).checked_add(2) else {
            return false;
        };
        address.is_multiple_of(2)
            && matches!(self.bytes.get(offset as usize..end), Some([None, None]))
    }
    /// Reads a complete aligned word for the source light-distance reader `4AE7C`.
    /// Returns None outside this live allocation; unknown lanes remain typed errors.
    pub(crate) fn light_word(&self, address: u32) -> Result<Option<u32>, ActorError> {
        let Some(offset) = address.checked_sub(self.base) else {
            return Ok(None);
        };
        let Some(end) = (offset as usize).checked_add(4) else {
            return Ok(None);
        };
        let Some(bytes) = self.bytes.get(offset as usize..end) else {
            return Ok(None);
        };
        if !address.is_multiple_of(4) {
            return Err(ActorError::Range("4AE7C unaligned light word".into()));
        }
        let [Some(a), Some(b), Some(c), Some(d)] = bytes else {
            return unsupported(format!(
                "4AE7C unknown light word {address:#x} in native 1EC18 allocation"
            ));
        };
        Ok(Some(u32::from_le_bytes([*a, *b, *c, *d])))
    }
    /// Reads the exact LHU lanes, or returns None for an address outside this allocation.
    pub fn halfword(&self, address: u32) -> Result<Option<u16>, ActorError> {
        let Some(offset) = address.checked_sub(self.base) else {
            return Ok(None);
        };
        let Some(end) = (offset as usize).checked_add(2) else {
            return Ok(None);
        };
        let Some(bytes) = self.bytes.get(offset as usize..end) else {
            return Ok(None);
        };
        if !address.is_multiple_of(2) {
            return Err(ActorError::Range("55CF4 unaligned halfword".into()));
        }
        let [Some(low), Some(high)] = bytes else {
            return unsupported(format!(
                "55CF4 unknown halfword {address:#x} in native 1EC18 allocation"
            ));
        };
        Ok(Some(u16::from_le_bytes([*low, *high])))
    }
}

/// One effect-cell read handled by the user's task049 old-heap no-draw decision.
/// This is a current draw result, never retained in World or checkpoint state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnknownEffectMark {
    /// Original LHU instruction.
    pub pc: u32,
    /// Source cell, including its wrapping unsigned representation.
    pub cell: u32,
    /// Address of the two wholly unwritten lanes in the established live allocation.
    pub address: u32,
}

impl Marks<'_> {
    /// The cell of a position and whether it is marked.
    pub fn test(&self, position: [i32; 3]) -> Result<(u32, bool), ActorError> {
        self.test_observed(position, |_| {})
    }
    /// The same read, streaming a no-draw decision for an entirely unwritten tail halfword.
    /// Known values, partial lanes, grid cells and unestablished owners retain their rules.
    pub fn test_observed(
        &self,
        position: [i32; 3],
        mut observe: impl FnMut(UnknownEffectMark),
    ) -> Result<(u32, bool), ActorError> {
        let cell = (self.grid.width as i32)
            .wrapping_mul(position[2] >> 12)
            .wrapping_add(position[0] >> 12);
        if cell >= 0 && (cell as u32) < self.grid.cell_count {
            return Ok((
                cell as u32,
                self.marked.binary_search(&(cell as u32)).is_ok(),
            ));
        }
        if let Some(world) = self.native_world {
            //107EC/10798 is a bump allocator. In the duel the preceding allocation is the
            //DPSX buffer, with no block header. Resolve this particular55CBC halfword there.
            let base = world.engine.word(0x80354)?;
            let address = base.wrapping_add((cell as u32).wrapping_mul(2));
            let offset = address.wrapping_sub(world.guest.dpsx_base);
            if offset.is_multiple_of(2)
                && offset
                    .checked_add(2)
                    .is_some_and(|end| end <= world.guest.dpsx_len)
            {
                let value = world.load(crate::value::Ptr::Dpsx(offset & !3))?;
                let bits = world.guest_word(value)?;
                let mark = (bits >> ((offset & 2) * 8)) as u16;
                return Ok((cell as u32, mark == world.engine.current_mark));
            }
            if !world.world_light_requested
                && let Some(tail) = self.native_tail
            {
                if tail.unwritten_halfword(address) {
                    // QUESTIONS product2 (2026-11-11): an off-grid effect over old heap
                    // is not drawn. 1EC18 allocates without initializing these lanes.
                    // Do not invent a mark or write anything into the physical owner.
                    observe(UnknownEffectMark {
                        pc: 0x55CF4,
                        cell: cell as u32,
                        address,
                    });
                    return Ok((cell as u32, false));
                }
                if let Some(mark) = tail.halfword(address)? {
                    return Ok((cell as u32, mark == world.engine.current_mark));
                }
            }
            return unsupported(format!(
                "55CBC cell {cell} halfword {address:#x} has no established adjacent owner"
            ));
        }
        self.grid
            .cell(position[0], position[2])
            .map(|cell| (cell, self.marked.binary_search(&cell).is_ok()))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod native_tail_tests {
    use super::NativeMarkTail;

    #[test]
    fn light_word_preserves_bounds_alignment_and_unknown_lanes() {
        let tail = NativeMarkTail::new(
            0x1000,
            vec![
                Some(1),
                Some(2),
                Some(3),
                Some(4),
                Some(5),
                Some(6),
                Some(7),
                None,
            ],
        )
        .unwrap();
        assert_eq!(tail.light_word(0x1000).unwrap(), Some(0x04030201));
        assert_eq!(tail.light_word(0x0ffc).unwrap(), None);
        assert_eq!(tail.light_word(0x1008).unwrap(), None);
        assert_eq!(tail.light_word(0xffff_fffc).unwrap(), None);
        assert!(tail.light_word(0x1001).is_err());
        assert!(tail.light_word(0x1004).is_err());
    }

    #[test]
    fn native_lhu_preserves_bounds_and_unknown_lanes() {
        let tail =
            NativeMarkTail::new(0x1000, vec![Some(0x12), Some(0x34), Some(0x56), None]).unwrap();
        assert_eq!(tail.halfword(0x1000).unwrap(), Some(0x3412));
        assert_eq!(tail.halfword(0x0FFE).unwrap(), None);
        assert_eq!(tail.halfword(0x1004).unwrap(), None);
        assert!(tail.halfword(0x1001).is_err());
        assert!(tail.halfword(0x1002).is_err());
        assert!(NativeMarkTail::new(u32::MAX - 1, vec![Some(0); 4]).is_err());
    }
}

/// What the draw computed for a record that reached the quad (the values the guest keeps on its
/// stack, for comparisons).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Steps {
    /// The texture index `+0x0C + 2 * [+0x41]`.
    pub texture: u16,
    /// The texture record.
    pub record: TextureRecord,
    /// `[+0x38] >> 4`.
    pub scale: i16,
    /// The texture page halfword of the packet.
    pub tpage: u16,
    /// RT and TR of the projection (`sp+0x38`).
    pub matrix: Matrix,
    /// `SXY` of the fourth corner.
    pub corner3: u32,
    /// Its `SZ3` for projected records; zero for the screen branch that performs no GTE call.
    pub depth: u16,
    /// The four corners as projected (`sp+0xD8..+0xE7`).
    pub corners: [u32; 4],
    /// The outside counts.
    pub clip: u32,
    /// The corners after the rotation (zero for a record outside the screen).
    pub rotated: [u32; 4],
    /// The corners after the y scaling, the packet's (zero for a record outside the screen).
    pub scaled: [u32; 4],
}

/// Why a record produced no packet, or its packet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Its cell is not marked this frame.
    Unmarked,
    /// `flags & 7 == 0`.
    NoFrames,
    /// The fourth corner's depth below `0x100`.
    Near,
    /// All four corners outside one side (the counts).
    Outside,
    /// The packet (its `face` field holds the record's pool index).
    Drawn(Packet),
}

/// One record of the walk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordDraw {
    /// Pool index.
    pub record: u16,
    /// The record's flags.
    pub flags: u32,
    /// The cell and its mark (`None` for flag `0x10000`, which skips the test).
    pub cell: Option<(u32, bool)>,
    /// Current-pass no-draw decision for wholly unwritten off-grid mark bytes, if reached.
    pub unknown_mark: Option<UnknownEffectMark>,
    /// The values of the quad, when the record reached it.
    pub steps: Option<Steps>,
    /// Optional line prefix, before the independent point/quad tests at56518/56B64.
    pub line: Option<LineSteps>,
    /// Optional4000 point/rectangle projection, whose branch ends before the textured quad.
    pub point: Option<PointSteps>,
    /// The result.
    pub outcome: Outcome,
}

/// The draw of one frame: the records in list order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Draw {
    /// The records of the active list, in list order.
    pub records: Vec<RecordDraw>,
}

impl Draw {
    /// The packets in build order.
    pub fn packets(&self) -> Vec<Packet> {
        self.records
            .iter()
            .flat_map(|r| {
                r.line
                    .iter()
                    .filter_map(|l| l.packet.clone())
                    .chain(match &r.outcome {
                        Outcome::Drawn(p) => Some(p.clone()),
                        _ => None,
                    })
                    .chain(r.point.iter().filter_map(|p| p.draw_mode.clone()))
            })
            .collect()
    }
}

/// What the draw reads besides the pool.
pub struct Inputs<'a> {
    /// The template and corners.
    pub shapes: &'a Shapes,
    /// The sine table.
    pub tables: &'a Tables,
    /// The texture table `[0x00080358]`.
    pub textures: &'a Materials,
    /// The view.
    pub view: &'a View,
    /// The cell test.
    pub marks: &'a Marks<'a>,
}

fn half(w: u32) -> i32 {
    i32::from(w as u16 as i16)
}

fn high(w: u32) -> i32 {
    i32::from((w >> 16) as u16 as i16)
}

fn word(x: i32, y: i32) -> u32 {
    (u32::from(y as u16) << 16) | u32::from(x as u16)
}

/// `y * 5 / 8` as the guest forms it from a halfword (`sll 16`, `sra 17` + `sra 19`).
fn five_eighths(y: i32) -> i32 {
    let y = i32::from(y as u16 as i16);
    (y >> 1) + (y >> 3)
}

/// The source halfword `+0x0C + 2 * cycle`.
fn source_half(r: &Record, cycle: u8) -> Option<u16> {
    let w = r.source.get(usize::from(cycle / 2))?;
    Some((w >> (16 * u32::from(cycle % 2))) as u16)
}

/// The draw of one record (`0x00055F80..0x00057904`).
pub fn draw_record(index: u16, r: &Record, inputs: &Inputs) -> Result<RecordDraw, ActorError> {
    {
        let mut current = inputs.view.camera;
        draw_record_inner(index, r, inputs, &mut current, r.position)
    }
}

fn draw_record_inner(
    index: u16,
    r: &Record,
    inputs: &Inputs,
    current: &mut Matrix,
    mark_position: [i32; 3],
) -> Result<RecordDraw, ActorError> {
    let flags = r.flags;
    let fail = |what: &str, at: u32| -> Result<RecordDraw, ActorError> {
        unsupported(format!(
            "record {index} with flags {flags:#010x}: {what} ({at:#010x})"
        ))
    };
    let mut out = RecordDraw {
        record: index,
        flags,
        cell: None,
        unknown_mark: None,
        steps: None,
        line: None,
        point: None,
        outcome: Outcome::Unmarked,
    };
    if flags & FLAG_SCREEN == 0 {
        let (cell, marked) = inputs.marks.test_observed(mark_position, |event| {
            out.unknown_mark = Some(event);
        })?;
        out.cell = Some((cell, marked));
        if !marked {
            return Ok(out);
        }
    }
    if flags & FLAG_LINE != 0 {
        out.line = Some(draw_line(
            index,
            r,
            inputs.view,
            inputs.shapes.rotation,
            current,
        )?);
    }
    if flags & FLAG_POINT != 0 {
        let (steps, outcome) = draw_point(index, r, inputs.view, inputs.shapes.rotation, current)?;
        out.point = Some(steps);
        out.outcome = outcome;
        return Ok(out);
    }
    if flags & 7 == 0 {
        out.outcome = Outcome::NoFrames;
        return Ok(out);
    }
    // 0x00056B6C..0x00056BB8
    let Some(texture) = source_half(r, r.cycle) else {
        return fail(
            &format!("cycle {} beyond the four source halfwords", r.cycle),
            0x0005_6B6C,
        );
    };
    let record = inputs.textures.record(u32::from(texture))?;
    let scale = (r.h38 >> 4) as i16;
    let tpage = (((record.words[1] >> 16) & 0x9F) | ((flags >> 16) & 0x60)) as u16;
    if flags & FLAG_GROUND != 0 {
        let (steps, outcome) = ground::draw(index, r, inputs, current)?;
        out.steps = Some(steps);
        out.outcome = outcome;
        return Ok(out);
    }
    let (matrix, depth, corners) = if flags & FLAG_SCREEN != 0 {
        //570CC..571B0: texture byte differences scale the two screen-space half-extents.
        let [w0, _, w2] = record.words;
        let byte = |word: u32, shift: u32| ((word >> shift) & 0xFF) as i32;
        let dx = byte(w2, 0)
            .wrapping_sub(byte(w2, 16))
            .wrapping_mul(i32::from(scale));
        let dy = byte(w0, 8)
            .wrapping_sub(byte(w2, 24))
            .wrapping_mul(i32::from(scale));
        let left = (r.position[0].wrapping_sub(dx) >> 9).wrapping_add(256);
        let right = (r.position[0].wrapping_add(dx) >> 9).wrapping_add(256);
        let top = 120i32.wrapping_sub(r.position[1].wrapping_sub(dy) >> 9);
        let bottom = 120i32.wrapping_sub(r.position[1].wrapping_add(dy) >> 9);
        (
            *current,
            0,
            [
                word(left, top),
                word(right, top),
                word(left, bottom),
                word(right, bottom),
            ],
        )
    } else {
        // 0x000571B4..0x000572EC: TR, then RT = the template with the scale on the diagonal.
        let mut rotation = inputs.shapes.rotation;
        for k in [0, 4, 8] {
            if let Some(e) = rotation.get_mut(k) {
                *e = scale;
            }
        }
        let matrix = Matrix {
            m: rotation,
            t: element_translation(current, r.position),
        };
        let s = &inputs.view.screen;
        let mut g = Gte {
            rt: matrix.m,
            tr: matrix.t,
            ofx: s.ofx,
            ofy: s.ofy,
            h: s.h,
            dqa: s.dqa,
            dqb: s.dqb,
            ..Gte::default()
        };
        let [c0, c1, c2, c3] = inputs.shapes.corners;
        // 0x000572F0..0x0005732C
        g.rtps(c3);
        let corner3 = g.sxy[2];
        let depth = g.sz[3];
        // Every supported quad exit restores the camera at578BC, including near and outside.
        // A preceding rejected line can leave its second projection matrix live at56518.
        *current = inputs.view.camera;
        if i32::from(depth) < 0x100 {
            out.outcome = Outcome::Near;
            return Ok(out);
        }
        if flags & FLAG_SQUARE != 0 {
            return fail("the square of flag 0x400", 0x0005_7344);
        }
        // 0x00057388..0x000573C4
        g.v = [c0, c1, c2];
        g.rtpt();
        let corners = [g.sxy[0], g.sxy[1], g.sxy[2], corner3];
        (matrix, depth, corners)
    };
    *current = inputs.view.camera;
    // 0x000573C8..0x00057440
    let mut clip = 0u32;
    for &w in &corners {
        let (x, y) = (half(w), high(w));
        if x < 0 {
            clip += 1;
        }
        if x >= 0x200 {
            clip += 0x10;
        }
        if y < 0 {
            clip += 0x100;
        }
        if five_eighths(y) >= 0x180 {
            clip += 0x1000;
        }
    }
    let mut steps = Steps {
        texture,
        record,
        scale,
        tpage,
        matrix,
        corner3: corners[3],
        depth,
        corners,
        clip,
        rotated: [0; 4],
        scaled: [0; 4],
    };
    if clip & 0x4444 != 0 {
        out.steps = Some(steps);
        out.outcome = Outcome::Outside;
        return Ok(out);
    }
    // 0x00057444..0x00057668: c = sin(0x400 - a), s = sin(-a); about the center of corners 0..1 (x)
    // and 0..2 (y); 32-bit products, >> 12, stored as halfwords.
    let a = i32::from(r.h3c);
    let c = inputs.tables.sin(0x400_i32.wrapping_sub(a));
    let sn = inputs.tables.sin(a.wrapping_neg());
    let [x0, x1, _, _] = corners.map(half);
    let [y0, _, y2, _] = corners.map(high);
    let cx = x0.wrapping_add(x1.wrapping_sub(x0) >> 1);
    let cy = y0.wrapping_add(y2.wrapping_sub(y0) >> 1);
    let mut rotated = [0u32; 4];
    let mut scaled = [0u32; 4];
    for ((&w, ro), so) in corners
        .iter()
        .zip(rotated.iter_mut())
        .zip(scaled.iter_mut())
    {
        let dx = half(w).wrapping_sub(cx);
        let dy = high(w).wrapping_sub(cy);
        let x = (dx.wrapping_mul(c).wrapping_add(dy.wrapping_mul(sn)) >> 12).wrapping_add(cx);
        let y = (dy.wrapping_mul(c).wrapping_sub(dx.wrapping_mul(sn)) >> 12).wrapping_add(cy);
        *ro = word(x, y);
        // 0x0005766C..0x00057728: screen records scale about y = 0x78.
        let sy = if flags & FLAG_SCREEN != 0 {
            five_eighths(y.wrapping_sub(0x78)).wrapping_add(0x78)
        } else {
            five_eighths(y)
        };
        *so = word(x, sy);
    }
    steps.rotated = rotated;
    steps.scaled = scaled;
    // 0x0005772C..0x000578B0
    let z = i32::from(depth);
    let bucket = if flags & FLAG_SCREEN != 0 {
        1 //5783C..57870 links screen records directly into OT+4.
    } else if z >> 5 > 0x100 {
        (z >> 8) + 0xE0
    } else {
        z >> 5
    } as u32;
    let code: u32 = if flags & FLAG_OPAQUE != 0 { 0x2C } else { 0x2E };
    let [ch0, ch1, ch2] = r.channels.map(u32::from);
    let [w0, w1, w2] = record.words;
    let words = vec![
        0x0900_0000,
        (code << 24) | (ch2 << 16) | (ch1 << 8) | ch0,
        scaled[0],
        (w1 & 0xFFFF) | (w0 & 0xFFFF_0000),
        scaled[1],
        (w0 & 0xFFFF) | (u32::from(tpage) << 16),
        scaled[2],
        w2 >> 16,
        scaled[3],
        w2 & 0xFFFF,
    ];
    out.steps = Some(steps);
    out.outcome = Outcome::Drawn(Packet {
        bucket,
        words,
        face: usize::from(index),
    });
    Ok(out)
}

/// The draw of the active list of `pool` (`0x00055F48..0x00057910`), in list order.
pub fn draw(pool: &Pool, inputs: &Inputs) -> Result<Draw, ActorError> {
    draw_sampled(pool, inputs, |_, record| *record)
}

/// The same active-list pass with continuous presentation inputs. Cell selection uses the
/// current source record; carried line/point matrices retain source list order.
pub fn draw_sampled(
    pool: &Pool,
    inputs: &Inputs,
    mut sample: impl FnMut(u16, &Record) -> Record,
) -> Result<Draw, ActorError> {
    let mut out = Draw::default();
    let mut current = inputs.view.camera;
    for i in pool.list(pool.active)? {
        let r = pool
            .records
            .get(usize::from(i))
            .ok_or_else(|| ActorError::Range(format!("record {i}")))?;
        out.records.push(draw_record_inner(
            i,
            &sample(i, r),
            inputs,
            &mut current,
            r.position,
        )?);
    }
    Ok(out)
}

/// A packet's words with what the GPU does not read cleared, for comparisons with the guest: the
/// link of the tag (a guest address) and the high halves of the third and fourth UV words (the
/// guest's `sh` stores leave the previous contents of its packet buffer there).
pub fn canonical_words(words: &[u32]) -> Vec<u32> {
    words
        .iter()
        .enumerate()
        .map(|(k, &w)| match k {
            0 => w & 0xFF00_0000,
            7 | 9 => w & 0xFFFF,
            _ => w,
        })
        .collect()
}
