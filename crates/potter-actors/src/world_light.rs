//! Reached dynamic world-color table, apply and undo of task 022a.
//!
//! This is the frame-draw consumer of op `0x152`, not the actor light choice in [`crate::lights`].
//! `fn_0001ECA4` keeps eight 0x24-byte entries at `0x0007F28C`. `fn_0001EF2C` adds a
//! distance/table-derived value to one, two or all three RGB bytes, according to the request.
//! Each selected byte uses the original upper clamp and low-byte wrapping. Complete saved words
//! are restored in reverse order by `fn_0001EEC0`.
//!
//! Guest pointers are replaced by indices. The caller supplies an explicit mutable render-color
//! buffer, so applying light does not mutate an immutable resource. [`WorldLight::apply`] first
//! undoes the preceding apply, just like `fn_0001EF2C`; [`WorldLight::clear`] has the narrower
//! behavior of `fn_0001EC78` and clears only table active/owner fields, not colors or saved words.

use std::fmt;

use hp2_potter_static_world::Executable;

use crate::ActorError;
use crate::math::{SINE_TABLE, SQRT_TABLE, lzcr};

/// Number of entries in the original table at `0x0007F28C`.
pub const TABLE_CAPACITY: usize = 8;

/// The two original tables consumed by this pass, copied once from `US.GAM`.
///
/// In particular, `square_root` is the `0x00063D58` routine called by `fn_0001EF2C`, including its
/// final logical shift by 12; it is not replaced by a host square root or another engine helper.
#[derive(Clone, Debug)]
pub struct WorldLightTables {
    sine: Vec<i16>,
    square_root: Vec<i16>,
}

impl WorldLightTables {
    /// Reads 4096 sine halfwords and the 0xC0 `SquareRoot0` halfwords from the executable.
    pub fn new(exe: &Executable) -> Result<Self, WorldLightError> {
        Ok(Self {
            sine: read_halfwords(exe, SINE_TABLE, 4096)?,
            square_root: read_halfwords(exe, SQRT_TABLE, 0xC0)?,
        })
    }

    fn sin(&self, angle: i32) -> Result<i32, WorldLightError> {
        let index = usize::try_from(angle & 0xFFF)
            .map_err(|_| WorldLightError::Range("sine index".into()))?;
        self.sine
            .get(index)
            .copied()
            .map(i32::from)
            .ok_or_else(|| WorldLightError::Range(format!("sine table index {index}")))
    }

    fn square_root(&self, value: i32) -> Result<i32, WorldLightError> {
        let leading = lzcr(value);
        if leading == 32 {
            return Ok(0);
        }
        let even = leading & !1;
        let shift = (0x1F - even) >> 1;
        let mantissa_shift = even - 0x18;
        let mantissa = if mantissa_shift >= 0 {
            value.wrapping_shl(mantissa_shift as u32)
        } else {
            value >> (0x18 - even)
        };
        let index = mantissa - 0x40;
        let table_index = usize::try_from(index)
            .map_err(|_| WorldLightError::Range(format!("SquareRoot0 table index {index}")))?;
        let entry = self
            .square_root
            .get(table_index)
            .copied()
            .map(i32::from)
            .ok_or_else(|| {
                WorldLightError::Range(format!("SquareRoot0 table index {table_index}"))
            })?;
        let shifted = entry.wrapping_shl(shift as u32);
        Ok(((shifted as u32) >> 12) as i32)
    }
}

fn read_halfwords(
    exe: &Executable,
    address: u32,
    count: usize,
) -> Result<Vec<i16>, WorldLightError> {
    let byte_count = count
        .checked_mul(2)
        .ok_or_else(|| WorldLightError::Range("table byte count".into()))?;
    let bytes = exe
        .bytes_at(address, byte_count)
        .map_err(|error| WorldLightError::Math(ActorError::Data(error)))?;
    let mut words = Vec::new();
    words
        .try_reserve_exact(count)
        .map_err(|_| WorldLightError::Capacity("original math table"))?;
    for bytes in bytes.chunks_exact(2) {
        words.push(i16::from_le_bytes([
            bytes.first().copied().unwrap_or(0),
            bytes.get(1).copied().unwrap_or(0),
        ]));
    }
    Ok(words)
}

/// One op `0x152` request after the opcode handler's stack conversions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    /// Opaque owner identity used only for the original duplicate test; never dereferenced.
    pub owner: usize,
    /// Object words `+0x34/+0x38/+0x3C` copied by `fn_0001ECA4`.
    pub position: [i32; 3],
    /// `a1`: the original variant, before its jump-table index is computed.
    pub variant: i32,
    /// `a2`: the radius word used by the distance tests.
    pub radius: i32,
    /// `a3`: only its low byte is stored and then clamped to `1..=8`.
    pub strength: i32,
}

/// One meaningful-field view of a 0x24-byte table entry.
///
/// Unread padding and word `+0x0C` are intentionally not represented. `bytes_14` is retained for
/// table comparisons, but has no consumer in the reached apply path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Words `+0x00/+0x04/+0x08`.
    pub position: [i32; 3],
    /// Word `+0x10`.
    pub radius: i32,
    /// Bytes `+0x14..+0x17`, initialized to one by `fn_0001EC34`.
    pub bytes_14: [u8; 3],
    /// Word `+0x18`, converted from a guest address to an opaque host identity.
    pub owner: Option<usize>,
    /// Byte `+0x1C`.
    pub active: bool,
    /// Byte `+0x1D`: number of color bytes selected by the apply variant.
    pub channel_count: u8,
    /// Bytes `+0x1E/+0x1F`; variant 7 deliberately leaves their old values intact.
    pub channel_offsets: [u8; 2],
    /// Byte `+0x20`: arithmetic right-shift amount of the table-derived color increment.
    pub strength_shift: u8,
}

impl Default for Entry {
    fn default() -> Self {
        Self {
            position: [0; 3],
            radius: 0,
            bytes_14: [1; 3],
            owner: None,
            active: false,
            channel_count: 0,
            channel_offsets: [0; 2],
            strength_shift: 0,
        }
    }
}

/// Result of attempting to add a request to the eight-entry table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestOutcome {
    /// The first inactive entry was populated.
    Inserted {
        /// Table slot.
        slot: usize,
    },
    /// An already scanned entry had the same owner; the request was not written.
    ExistingOwner {
        /// Table slot.
        slot: usize,
    },
}

/// The two-bit orientation read from group flags `+0x02`, bits 10–11.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    /// Coordinate mapping at `0x0001FC84`.
    Zero,
    /// Coordinate mapping at `0x0001FDE0`.
    One,
    /// Coordinate mapping at `0x0001FF40`.
    Two,
    /// Coordinate mapping at `0x000200A4`.
    Three,
}

impl Orientation {
    /// Extracts the original two-bit value; all other flag bits are ignored.
    pub fn from_group_flags(flags: u16) -> Self {
        match (flags >> 10) & 3 {
            0 => Self::Zero,
            1 => Self::One,
            2 => Self::Two,
            _ => Self::Three,
        }
    }
}

/// The signed group index read at receiver `+0x12`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Receiver {
    /// Index into [`ApplyInput::groups`]; a negative or past-end value is a host data error.
    pub group: i16,
}

/// The group fields consumed before individual vertices are tested.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Group {
    /// Group words `+0x08/+0x0C/+0x10`.
    pub center: [i32; 3],
    /// Group flags `+0x02`, bits 10–11.
    pub orientation: Orientation,
    /// Host surface index built from the original context `+0x4C` descriptor and `+0x54` color stream.
    pub surface: u32,
}

/// One descriptor and its initial color stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Surface<'a> {
    /// Descriptor word `+0x48`, also used by the initial color-stream skip.
    pub vertex_count: u32,
    /// Three little-endian signed halfwords per vertex from descriptor pointer `+0x4C`.
    pub vertices: &'a [[i16; 3]],
    /// Initial color pointer converted to a word index into the caller's color buffer.
    pub color_word_offset: usize,
    /// Byte `+0x07` at the initial color pointer, before the original conditional skip.
    pub color_flags: u8,
}

/// Explicit world/view inputs of one apply call.
#[derive(Clone, Copy, Debug)]
pub struct ApplyInput<'a> {
    /// Receiver records in original order.
    pub receivers: &'a [Receiver],
    /// Groups addressed by the receivers.
    pub groups: &'a [Group],
    /// Descriptors and their vertex/color streams.
    pub surfaces: &'a [Surface<'a>],
    /// Original global `0x0007DC0C`, used only by the initial color-stream skip.
    pub color_mode: i32,
}

/// One original saved-word write and its resulting color.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorWrite {
    /// Table entry that caused the write.
    pub slot: usize,
    /// Receiver index.
    pub receiver: usize,
    /// Resolved group index.
    pub group: usize,
    /// Resolved surface index.
    pub surface: usize,
    /// Vertex index within the surface.
    pub vertex: u32,
    /// Group orientation used for this vertex.
    pub orientation: Orientation,
    /// Index in the explicit color buffer.
    pub color_index: usize,
    /// Complete word immediately before this write.
    pub before: u32,
    /// Complete word after the three low-byte additions.
    pub after: u32,
    /// Original wrapping 32-bit squared distance.
    pub distance_squared: i32,
    /// Signed table-derived increment added independently to each low byte.
    pub delta: i32,
}

/// Observable output of [`WorldLight::apply`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApplyReport {
    /// Number of words restored by the undo at the start of this apply.
    pub undone_before: usize,
    /// Every saved color-word write, including writes whose value happens not to change.
    pub writes: Vec<ColorWrite>,
}

/// One reverse-order restoration performed by [`WorldLight::undo`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UndoWrite {
    /// Index in the explicit color buffer.
    pub color_index: usize,
    /// Complete word before restoration.
    pub before: u32,
    /// Complete restored word.
    pub after: u32,
}

/// Errors at the typed host boundary of the reached subset.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorldLightError {
    /// All eight entries were active and no already scanned owner matched.
    TableFull,
    /// A proven table variant outside the reached apply subset, or an invalid active entry.
    Unsupported(String),
    /// An index, count, buffer length or host offset is invalid.
    Range(String),
    /// A host allocation could not reserve the required output/save storage.
    Capacity(&'static str),
    /// The original executable's table bytes could not be read.
    Math(ActorError),
}

impl fmt::Display for WorldLightError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TableFull => write!(f, "dynamic world-light table is full"),
            Self::Unsupported(what) => write!(f, "unsupported world-light input: {what}"),
            Self::Range(what) => write!(f, "world-light range: {what}"),
            Self::Capacity(what) => write!(f, "world-light capacity: {what}"),
            Self::Math(error) => write!(f, "world-light original math tables: {error}"),
        }
    }
}

impl std::error::Error for WorldLightError {}

impl From<ActorError> for WorldLightError {
    fn from(error: ActorError) -> Self {
        Self::Math(error)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SavedColor {
    index: usize,
    word: u32,
}

/// The eight-entry request table and the saved words of the latest apply.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldLight {
    entries: [Entry; TABLE_CAPACITY],
    saved: Vec<SavedColor>,
}

impl Default for WorldLight {
    fn default() -> Self {
        Self::new()
    }
}

impl WorldLight {
    /// Fresh state corresponding to `fn_0001EC34`: no owners/active entries and no saved words.
    pub fn new() -> Self {
        Self {
            entries: [Entry::default(); TABLE_CAPACITY],
            saved: Vec::new(),
        }
    }

    /// Uses explicit existing table state with no outstanding apply.
    ///
    /// This is suitable for component comparisons and native state owners. It does not invent an
    /// undo history: callers must not supply entries whose colors still need an unrepresented undo.
    pub fn from_entries(entries: [Entry; TABLE_CAPACITY]) -> Self {
        Self {
            entries,
            saved: Vec::new(),
        }
    }

    /// Current table entries in slot order.
    pub fn entries(&self) -> &[Entry; TABLE_CAPACITY] {
        &self.entries
    }

    /// Number of saved words that [`WorldLight::undo`] will restore on every call until the
    /// separate count reset in [`WorldLight::apply`].
    pub fn saved_len(&self) -> usize {
        self.saved.len()
    }

    /// Adds one request with the original first-inactive/owner scan and byte clamps.
    pub fn request(&mut self, request: Request) -> Result<RequestOutcome, WorldLightError> {
        for (slot, entry) in self.entries.iter().enumerate() {
            if entry.owner == Some(request.owner) {
                return Ok(RequestOutcome::ExistingOwner { slot });
            }
            if !entry.active {
                return self.write_request(slot, request);
            }
        }
        Err(WorldLightError::TableFull)
    }

    fn write_request(
        &mut self,
        slot: usize,
        request: Request,
    ) -> Result<RequestOutcome, WorldLightError> {
        let variant_index = request.variant.wrapping_sub(1) as u32;
        if variant_index >= 7 {
            return Err(WorldLightError::Unsupported(format!(
                "request variant {} (fn_0001ECA4)",
                request.variant
            )));
        }
        let entry = self
            .entries
            .get_mut(slot)
            .ok_or_else(|| WorldLightError::Range(format!("request slot {slot}")))?;
        entry.position = request.position;
        entry.radius = request.radius;
        entry.owner = Some(request.owner);
        entry.active = true;
        let low_strength = request.strength as u32 as u8;
        entry.strength_shift = match low_strength {
            0 => 1,
            1..=8 => low_strength,
            _ => 8,
        };
        match variant_index {
            0 => {
                entry.channel_count = 1;
                entry.channel_offsets[0] = 0;
            }
            1 => {
                entry.channel_count = 1;
                entry.channel_offsets[0] = 1;
            }
            2 => {
                entry.channel_count = 2;
                entry.channel_offsets = [0, 1];
            }
            3 => {
                entry.channel_count = 1;
                entry.channel_offsets[0] = 2;
            }
            4 => {
                entry.channel_count = 2;
                entry.channel_offsets = [0, 2];
            }
            5 => {
                entry.channel_count = 2;
                entry.channel_offsets = [1, 2];
            }
            6 => entry.channel_count = 3,
            _ => {
                return Err(WorldLightError::Unsupported(format!(
                    "request jump-table index {variant_index}"
                )));
            }
        }
        Ok(RequestOutcome::Inserted { slot })
    }

    /// Restores saved words in reverse order and clears every owner, preserving active flags.
    ///
    /// This is `fn_0001EEC0`. It preserves the saved-word history, active flags and other entry
    /// fields. The original saved count is reset separately by `fn_0001EF2C` at `0x0001EF94`;
    /// [`WorldLight::apply`] performs that reset after its initial undo.
    pub fn undo(&mut self, colors: &mut [u32]) -> Result<Vec<UndoWrite>, WorldLightError> {
        for saved in &self.saved {
            if saved.index >= colors.len() {
                return Err(WorldLightError::Range(format!(
                    "undo color index {} with buffer length {}",
                    saved.index,
                    colors.len()
                )));
            }
        }
        let mut restored = Vec::new();
        restored
            .try_reserve_exact(self.saved.len())
            .map_err(|_| WorldLightError::Capacity("undo report"))?;
        for saved in self.saved.iter().rev() {
            let before = *colors.get(saved.index).ok_or_else(|| {
                WorldLightError::Range(format!("undo color index {}", saved.index))
            })?;
            let cell = colors.get_mut(saved.index).ok_or_else(|| {
                WorldLightError::Range(format!("undo color index {}", saved.index))
            })?;
            *cell = saved.word;
            restored.push(UndoWrite {
                color_index: saved.index,
                before,
                after: saved.word,
            });
        }
        for entry in &mut self.entries {
            entry.owner = None;
        }
        Ok(restored)
    }

    /// Clears active and owner bytes/words only, exactly like `fn_0001EC78`.
    ///
    /// In particular, colors and the saved-word history are not changed. Call [`WorldLight::undo`]
    /// at the original next-apply boundary to restore them.
    pub fn clear(&mut self) {
        for entry in &mut self.entries {
            entry.active = false;
            entry.owner = None;
        }
    }

    /// Undoes the preceding apply and applies active one-, two- or three-channel entries.
    ///
    /// The one/two-channel branches address selected bytes while saving each complete color word.
    /// Offsets beyond that saved word remain unsupported. If host input validation or allocation
    /// fails after the initial undo, all writes of this call are rolled back before returning.
    pub fn apply(
        &mut self,
        tables: &WorldLightTables,
        input: &ApplyInput<'_>,
        colors: &mut [u32],
    ) -> Result<ApplyReport, WorldLightError> {
        let undone_before = self.undo(colors)?.len();
        self.saved.clear();
        let mut report = ApplyReport {
            undone_before,
            writes: Vec::new(),
        };
        let result = self.apply_active(tables, input, colors, &mut report);
        if let Err(error) = result {
            for saved in self.saved.iter().rev() {
                if let Some(cell) = colors.get_mut(saved.index) {
                    *cell = saved.word;
                }
            }
            self.saved.clear();
            return Err(error);
        }
        Ok(report)
    }

    fn apply_active(
        &mut self,
        tables: &WorldLightTables,
        input: &ApplyInput<'_>,
        colors: &mut [u32],
        report: &mut ApplyReport,
    ) -> Result<(), WorldLightError> {
        let entries = self.entries;
        for (slot, entry) in entries.into_iter().enumerate() {
            if !entry.active {
                continue;
            }
            if !(1..=3).contains(&entry.channel_count) || !(1..=8).contains(&entry.strength_shift) {
                return Err(WorldLightError::Unsupported(format!(
                    "active slot {slot}: channel_count {}, strength shift {} (reached apply is 1..=3, 1..=8)",
                    entry.channel_count, entry.strength_shift
                )));
            }
            if entry.channel_count < 3
                && entry
                    .channel_offsets
                    .iter()
                    .take(usize::from(entry.channel_count))
                    .any(|offset| *offset > 3)
            {
                return Err(WorldLightError::Unsupported(format!(
                    "active slot {slot}: channel offset crosses the saved color word"
                )));
            }
            self.apply_entry(tables, input, colors, report, slot, entry)?;
        }
        Ok(())
    }

    fn apply_entry(
        &mut self,
        tables: &WorldLightTables,
        input: &ApplyInput<'_>,
        colors: &mut [u32],
        report: &mut ApplyReport,
        slot: usize,
        entry: Entry,
    ) -> Result<(), WorldLightError> {
        let inner_radius_squared = square(entry.radius);
        let outer_radius_squared = square(entry.radius.wrapping_add(0xD00)) as u32;
        let distance_shift = if entry.radius == 0x800 { 1 } else { 2 };
        for (receiver_index, receiver) in input.receivers.iter().copied().enumerate() {
            let group_index = usize::try_from(receiver.group).map_err(|_| {
                WorldLightError::Range(format!(
                    "receiver {receiver_index} has negative group {}",
                    receiver.group
                ))
            })?;
            let group = input.groups.get(group_index).copied().ok_or_else(|| {
                WorldLightError::Range(format!(
                    "receiver {receiver_index} group {group_index} beyond {} groups",
                    input.groups.len()
                ))
            })?;
            let dx = group.center[0].wrapping_sub(entry.position[0]);
            let dz = group.center[2].wrapping_sub(entry.position[2]);
            if guest_abs(dx) >= 10_000 || guest_abs(dz) >= 10_000 {
                continue;
            }
            let broad_distance = square(dx).wrapping_add(square(dz)) as u32;
            if broad_distance >= outer_radius_squared {
                continue;
            }
            let surface_index = usize::try_from(group.surface).map_err(|_| {
                WorldLightError::Range(format!("group {group_index} surface index"))
            })?;
            let surface = input.surfaces.get(surface_index).copied().ok_or_else(|| {
                WorldLightError::Range(format!(
                    "group {group_index} surface {surface_index} beyond {} surfaces",
                    input.surfaces.len()
                ))
            })?;
            let vertex_count = usize::try_from(surface.vertex_count).map_err(|_| {
                WorldLightError::Range(format!("surface {surface_index} vertex count"))
            })?;
            if surface.vertices.len() < vertex_count {
                return Err(WorldLightError::Range(format!(
                    "surface {surface_index} declares {vertex_count} vertices but has {}",
                    surface.vertices.len()
                )));
            }
            let color_base = selected_color_base(surface, input.color_mode, surface_index)?;
            let delta_from_group = [
                entry.position[0].wrapping_sub(group.center[0]),
                entry.position[1].wrapping_sub(group.center[1]),
                entry.position[2].wrapping_sub(group.center[2]),
            ];
            for vertex in 0..vertex_count {
                let position = surface.vertices.get(vertex).copied().ok_or_else(|| {
                    WorldLightError::Range(format!("surface {surface_index} vertex {vertex}"))
                })?;
                let distance_squared =
                    oriented_distance(group.orientation, position, delta_from_group);
                if distance_squared >= inner_radius_squared {
                    continue;
                }
                let color_index = color_base.checked_add(vertex).ok_or_else(|| {
                    WorldLightError::Range(format!(
                        "surface {surface_index} color index overflow at vertex {vertex}"
                    ))
                })?;
                let before = *colors.get(color_index).ok_or_else(|| {
                    WorldLightError::Range(format!(
                        "surface {surface_index} vertex {vertex} color index {color_index} beyond {} words",
                        colors.len()
                    ))
                })?;
                let root = tables.square_root(distance_squared)?;
                let angle = (root >> distance_shift).wrapping_add(0x400) & 0xFFF;
                let delta = tables.sin(angle)? >> entry.strength_shift;
                let offsets = if entry.channel_count == 3 {
                    &[0, 1, 2][..]
                } else {
                    entry
                        .channel_offsets
                        .get(..usize::from(entry.channel_count))
                        .ok_or_else(|| {
                            WorldLightError::Range("selected color channel count".into())
                        })?
                };
                let after = add_channels(before, delta, offsets);
                self.saved
                    .try_reserve(1)
                    .map_err(|_| WorldLightError::Capacity("saved color words"))?;
                report
                    .writes
                    .try_reserve(1)
                    .map_err(|_| WorldLightError::Capacity("apply report"))?;
                self.saved.push(SavedColor {
                    index: color_index,
                    word: before,
                });
                report.writes.push(ColorWrite {
                    slot,
                    receiver: receiver_index,
                    group: group_index,
                    surface: surface_index,
                    vertex: u32::try_from(vertex).map_err(|_| {
                        WorldLightError::Range(format!("surface {surface_index} vertex number"))
                    })?,
                    orientation: group.orientation,
                    color_index,
                    before,
                    after,
                    distance_squared,
                    delta,
                });
                let cell = colors.get_mut(color_index).ok_or_else(|| {
                    WorldLightError::Range(format!("apply color index {color_index}"))
                })?;
                *cell = after;
            }
        }
        Ok(())
    }
}

fn guest_abs(value: i32) -> i32 {
    if value < 0 {
        value.wrapping_neg()
    } else {
        value
    }
}

fn square(value: i32) -> i32 {
    value.wrapping_mul(value)
}

fn selected_color_base(
    surface: Surface<'_>,
    color_mode: i32,
    surface_index: usize,
) -> Result<usize, WorldLightError> {
    let count = usize::try_from(surface.vertex_count)
        .map_err(|_| WorldLightError::Range(format!("surface {surface_index} skip count")))?;
    let kind = surface.color_flags & 0x3F;
    let skip = if kind == 1 {
        match color_mode {
            1 => 1,
            3 => 2,
            _ => 0,
        }
    } else if kind == 2 {
        match surface.color_flags >> 6 {
            1 => 1,
            2 => 2,
            _ => 0,
        }
    } else {
        0
    };
    let byte_words = count.checked_mul(skip).ok_or_else(|| {
        WorldLightError::Range(format!(
            "surface {surface_index} color-stream skip overflow"
        ))
    })?;
    surface
        .color_word_offset
        .checked_add(byte_words)
        .ok_or_else(|| {
            WorldLightError::Range(format!("surface {surface_index} color base overflow"))
        })
}

fn oriented_distance(orientation: Orientation, vertex: [i16; 3], delta: [i32; 3]) -> i32 {
    let x = i32::from(vertex[0]);
    let y = i32::from(vertex[1]);
    let z = i32::from(vertex[2]);
    let (vx, vz) = match orientation {
        Orientation::Zero => (x, z),
        Orientation::One => (z, x.wrapping_neg()),
        Orientation::Two => (x.wrapping_neg(), z.wrapping_neg()),
        Orientation::Three => (z.wrapping_neg(), x),
    };
    let dx = vx.wrapping_sub(delta[0]);
    let dy = y.wrapping_sub(delta[1]);
    let dz = vz.wrapping_sub(delta[2]);
    square(dx).wrapping_add(square(dy)).wrapping_add(square(dz))
}

fn add_channels(before: u32, delta: i32, offsets: &[u8]) -> u32 {
    let mut after = before;
    for offset in offsets {
        let shift = u32::from(*offset) * 8;
        // Two-channel source loads the second byte after the first SB, including aliases.
        let channel = ((after >> shift) & 0xFF) as i32;
        let sum = channel.wrapping_add(delta);
        let result = if sum < 0x100 { sum as u32 & 0xFF } else { 0xFF };
        after = (after & !(0xFF_u32 << shift)) | (result << shift);
    }
    after
}
