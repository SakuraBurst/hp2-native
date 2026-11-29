//! Native construction of the first language-selection frame of Harry Potter and the Chamber of
//! Secrets (PlayStation, SLUS-01503), from the original resources and the tables of `US.GAM`.
//!
//! This is a port of the frame-building path of state 8 of `US.GAM` (task 010), not an emulator:
//! the game functions below were read from the raw instructions and rewritten in Rust; the GPU
//! commands they produce are drawn by `hp2-psx-gpu-subset`.
//!
//! | Original | Here |
//! |---|---|
//! | `fn_000119D0` image loader (TTL1, TTL2, FL3) | `hp2-potter-fe-image` |
//! | `fn_00017644` WAD walk, `UNIF` branch (font, icons) | [`wad`], [`text::Font::parse`] |
//! | `fn_000190F0` string table | [`text::Strings`] |
//! | `fn_0005B054` / `fn_0005B1B0` / `fn_0005AF0C` / `fn_0005B354` glyph cache | [`text::GlyphCache`] |
//! | `fn_00028E44` state-8 draw | [`build`] |
//! | `fn_00012654`, `fn_0001208C`, `fn_00011D7C` background | [`background`] |
//! | `fn_000283BC` message check | [`Phase::message_state`] (only the "no message" value) |
//! | `fn_000165A4`, `fn_00016020`, `fn_0001641C`, `fn_00016128` flags | [`flags`] |
//! | `0x00063E18` RotTransPers, MVMVA in `fn_00016128` | [`gte`] (RTPS / MVMVA only) |
//! | `fn_0001A340` -> `fn_00019B94` -> `fn_000197BC` text | [`text::GlyphCache::draw_line`] |
//! | `fn_000141B8` / `ClearOTagR`, `fn_00011474` (ClearImage, DR_AREA, DR_OFFSET), `fn_0001429C` / `DrawOTag` | [`build`], [`ot`] |
//! | `fn_00025DF4` state-8 update (task 011) | [`update`] |
//! | `fn_00013208` digital pad sample, `fn_00013AF4` pad edges (task 011) | [`input`] |
//! | effect branches of `fn_00012654`, FE5_TTL3 lightning (task 011) | [`background::background_frame`] |
//! | `rand` `0x00062B7C`, tail of `fn_00020270` (task 011) | [`rng`], [`world`] |
//! | `fn_0002B534(1)`, `fn_0002B4D4`, `fn_00029A00`, `fn_00029768`, `fn_000299A8` (task 011) | [`transition`] |
//! | main-loop frame `0x000100DC..0x00010158`, `fn_00010720`, `fn_0005A66C` order (task 011) | [`scene::Scene::step`] |
//!
//! [`build`] (task 010) draws one frame for an explicit [`Phase`]; it does not run the effect
//! branches of `fn_00012654` that call `rand()`, the message branches of `fn_000283BC`, two-line
//! text or mode 5 of the image loader, and asking for any of them returns
//! [`FrameError::Unsupported`].
//!
//! [`scene::Scene`] (task 011) continues state 8 frame by frame from an explicit start
//! ([`scene::REFERENCE_START`]) with persistent VRAM, glyph cache, random generator and pad
//! state: the update `fn_00025DF4` ([`update`]), the pad sample and edges ([`input`]), the
//! effect branches of `fn_00012654` ([`background::background_frame`]), the per-frame `rand()` of
//! `fn_000292C0`'s services ([`world`]), the fade-out transition ([`transition`]) and the exit
//! to state 11.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![deny(
    clippy::panic,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::unreachable,
    clippy::todo,
    clippy::unimplemented
)]

pub mod background;
pub mod flags;
pub mod gte;
pub mod input;
pub mod ot;
pub mod rng;
pub mod scene;
pub mod text;
pub mod transition;
pub mod update;
pub mod usgam;
pub mod wad;
pub mod world;

use std::fmt;

use hp2_potter_fe_image::{LoadError, LoaderCall};
use hp2_psx_gpu_subset::{DitherSetting, Gp0, Gpu, GpuError, Rect, Vram};

use background::BackgroundState;
use gte::Gte;
use ot::{Element, OrderingTable};
use text::{Font, GlyphCache, Strings};
use usgam::{Tables, UsGam};

/// Width of the drawn frame.
pub const WIDTH: usize = 512;
/// Height of the drawn frame (the drawing area; the display range has two more rows).
pub const HEIGHT: usize = 240;

/// Access to `POTTER.DIR` / `POTTER.DAT` as the game's loader uses it.
pub trait Archive {
    /// Error type of the implementation.
    type Error: fmt::Display;
    /// The data offset (`field_10`) of the record `fn_00010B10` selects for `name`.
    fn data_offset(&mut self, name: &str) -> Result<u64, Self::Error>;
    /// Exactly `len` bytes of `POTTER.DAT` from `offset`.
    fn read(&mut self, offset: u64, len: usize) -> Result<Vec<u8>, Self::Error>;
}

/// Errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FrameError {
    /// `US.GAM` is not the expected executable or a table is outside it.
    UsGam(&'static str),
    /// A resource is shorter or shaped differently than the ported code expects.
    Resource(&'static str),
    /// The archive implementation failed.
    Archive(String),
    /// The image loader model rejected a call.
    Loader(LoadError),
    /// The GPU model rejected a transfer or command.
    Gpu(GpuError),
    /// A state or branch the port does not cover.
    Unsupported(&'static str),
    /// An internal inconsistency.
    Internal(&'static str),
}

impl fmt::Display for FrameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FrameError::UsGam(what) => write!(f, "US.GAM: {what}"),
            FrameError::Resource(what) => write!(f, "resource: {what}"),
            FrameError::Archive(what) => write!(f, "archive: {what}"),
            FrameError::Loader(e) => write!(f, "image loader: {e}"),
            FrameError::Gpu(e) => write!(f, "GPU model: {e}"),
            FrameError::Unsupported(what) => write!(f, "not covered by the port: {what}"),
            FrameError::Internal(what) => write!(f, "internal error: {what}"),
        }
    }
}

impl std::error::Error for FrameError {}

impl From<GpuError> for FrameError {
    fn from(e: GpuError) -> Self {
        FrameError::Gpu(e)
    }
}

impl From<LoadError> for FrameError {
    fn from(e: LoadError) -> Self {
        FrameError::Loader(e)
    }
}

/// One VRAM rectangle transfer (a `LoadImage`).
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Transfer {
    /// X.
    pub x: u16,
    /// Y.
    pub y: u16,
    /// Width in words.
    pub w: u16,
    /// Height.
    pub h: u16,
    /// Row-major words.
    pub words: Vec<u16>,
}

impl From<hp2_potter_fe_image::Transfer> for Transfer {
    fn from(t: hp2_potter_fe_image::Transfer) -> Self {
        Self {
            x: t.x,
            y: t.y,
            w: t.w,
            h: t.h,
            words: t.words,
        }
    }
}

/// Where the words of a transfer come from.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum TransferSource {
    /// Bytes `range` of a resource (offsets relative to its POTTER.DIR data offset).
    Resource {
        /// Resource name.
        name: String,
        /// Byte range.
        range: std::ops::Range<u64>,
    },
    /// Built by the code from constants.
    Constant(&'static str),
    /// Glyph bitmaps of the `UNIF` chunk expanded into cache slots; the rest unknown.
    GlyphCache {
        /// Resource name of the WAD.
        name: String,
        /// The characters expanded, in slot order.
        characters: Vec<u16>,
    },
}

/// One read of `POTTER.DAT`, for manifests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadRecord {
    /// Resource name.
    pub resource: String,
    /// Offset inside the resource.
    pub offset: u64,
    /// Bytes read.
    pub len: usize,
    /// Where the length comes from.
    pub length_source: &'static str,
}

/// One image load of `fn_000119D0`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageLoad {
    /// Resource name.
    pub name: String,
    /// The call's arguments.
    pub call: LoaderCall,
    /// The model's result.
    pub loaded: hp2_potter_fe_image::Loaded,
}

/// Everything read from the image for the frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resources {
    /// US.GAM tables.
    pub tables: Tables,
    /// TTL1, TTL2 and FL3 in load order.
    pub images: Vec<ImageLoad>,
    /// The font chunk.
    pub font: Font,
    /// The string table.
    pub strings: Strings,
    /// Every read, in order.
    pub reads: Vec<ReadRecord>,
    /// POTTER.DIR data offsets of the resources.
    pub data_offsets: Vec<(String, u64)>,
    /// The WAD name and the offset of the `UNIF` chunk's bytes in it.
    pub unif: (String, u64),
}

/// The three `fn_000119D0` calls of state 8 (arguments from the call sites `0x000276E4`,
/// `0x00027718` (both with `[0x0007E02C] == 0`, set at `0x00027DDC`) and `0x00027C30`).
pub fn loader_calls() -> [LoaderCall; 3] {
    let ttl = LoaderCall {
        a1: 0x100,
        a2: 0x200,
        a3: 0xf0,
        image_x: 0x300,
        image_y: 0,
        clut_x: 0x200,
        clut_y: 0xfa,
        mode: 2,
    };
    [
        ttl,
        LoaderCall {
            image_y: 0x100,
            clut_y: 0xfb,
            ..ttl
        },
        LoaderCall {
            a1: 0x100,
            a2: 0x80,
            a3: 0x180,
            image_x: 0x200,
            image_y: 0x100,
            clut_x: 0x200,
            clut_y: 0x1fe,
            mode: 3,
        },
    ]
}

impl Resources {
    /// Reads every resource the frame needs, in the order and with the lengths the game uses.
    pub fn load<A: Archive>(archive: &mut A, us_gam: &[u8]) -> Result<Self, FrameError> {
        let exe = UsGam::parse(us_gam)?;
        let tables = Tables::read(&exe)?;
        let mut reads = Vec::new();
        let mut data_offsets = Vec::new();
        let lookup = |archive: &mut A,
                      name: &str,
                      data_offsets: &mut Vec<(String, u64)>|
         -> Result<u64, FrameError> {
            let off = archive
                .data_offset(name)
                .map_err(|e| FrameError::Archive(e.to_string()))?;
            data_offsets.push((name.to_owned(), off));
            Ok(off)
        };
        // fn_000190F0: a 4-byte length, then that many bytes.
        let strings_name = tables.strings_name.clone();
        let base = lookup(archive, &strings_name, &mut data_offsets)?;
        let len_bytes = archive
            .read(base, 4)
            .map_err(|e| FrameError::Archive(e.to_string()))?;
        reads.push(ReadRecord {
            resource: strings_name.clone(),
            offset: 0,
            len: 4,
            length_source: "constant 4 (call site 0x000191C0)",
        });
        let len = u32::from_le_bytes(
            len_bytes
                .as_slice()
                .try_into()
                .map_err(|_| FrameError::Resource("AMERICAN.BIN length"))?,
        );
        let n = usize::try_from(len).map_err(|_| FrameError::Resource("AMERICAN.BIN length"))?;
        let data = archive
            .read(base + 4, n)
            .map_err(|e| FrameError::Archive(e.to_string()))?;
        reads.push(ReadRecord {
            resource: strings_name,
            offset: 4,
            len: n,
            length_source: "u32 of the first read (load at 0x000191D8, call site 0x000191F4)",
        });
        let strings = Strings::parse(&data)?;
        // fn_00017644(1, 0, 1, 3): the WAD up to its UNIF chunk.
        let wad_name = tables.wad_name(1, 0, 1)?;
        let base = lookup(archive, &wad_name, &mut data_offsets)?;
        let unif = wad::read_unif(archive, &wad_name, base, &mut reads)?;
        let unif_offset = reads
            .last()
            .map(|r| r.offset)
            .ok_or(FrameError::Internal("UNIF read"))?;
        let font = Font::parse(&unif, &tables)?;
        // fn_000119D0 for TTL1, TTL2, FL3.
        let names = [
            tables.ttl1_name.clone(),
            tables.ttl2_name.clone(),
            tables.fl3_name.clone(),
        ];
        let mut images = Vec::new();
        for (name, call) in names.iter().zip(loader_calls()) {
            let base = lookup(archive, name, &mut data_offsets)?;
            let clut_len = call
                .clut_read_len()
                .ok_or(FrameError::Unsupported("image without CLUT"))?;
            let clut = archive
                .read(base, clut_len)
                .map_err(|e| FrameError::Archive(e.to_string()))?;
            reads.push(ReadRecord {
                resource: name.clone(),
                offset: 0,
                len: clut_len,
                length_source: "a1 << 1 (fn_000119D0 0x00011A78, call site 0x00011A74)",
            });
            let image_len = call.image_read_len()?;
            let image = archive
                .read(base + clut_len as u64, image_len)
                .map_err(|e| FrameError::Archive(e.to_string()))?;
            reads.push(ReadRecord { resource: name.clone(), offset: clut_len as u64, len: image_len, length_source: "sext16(a2) * sext16(a3) (fn_000119D0 0x00011B10..0x00011B38, call site 0x00011BA8)" });
            let loaded = call.load(Some(&clut), &image)?;
            images.push(ImageLoad {
                name: name.clone(),
                call,
                loaded,
            });
        }
        Ok(Self {
            tables,
            images,
            font,
            strings,
            reads,
            data_offsets,
            unif: (wad_name, unif_offset),
        })
    }
}

/// The state the frame is drawn in. Every field is a value the game holds when `fn_00028E44`
/// starts; see `docs/adr/0002-native-language-frame.md` for how each one evolves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Phase {
    /// Calls of `fn_00028E44` since the state-8 init, this one included (1 = first frame). The
    /// scroll counter `[0x0007E520]` is `2 * (draw_call - 1)` (0 after the init, `+2` per call at
    /// `0x00012C7C`), and from the second call on the icon glyphs are active.
    pub draw_call: u32,
    /// `[0x0007FBF4]`, the counter the VSync callback (`0x0005A5F4`) increments once per vsync.
    pub vsync_counter: u32,
    /// `[0x0007F424]`.
    pub flash_state: u8,
    /// `[0x0007E464]`.
    pub flash_countdown: i32,
    /// `[0x0007E468]`.
    pub g_7e468: i32,
    /// `[0x0007DB58]`.
    pub g_7db58: u32,
    /// `[0x0007DFBC]`.
    pub pad_bits: u32,
    /// `[0x000802D0]`, the selected language.
    pub selected: u32,
    /// `[0x0007DF68]`; `fn_000283BC` draws a message and suppresses the flags for 0 and 1.
    pub message_state: u32,
    /// `[0x0007CB94]` after the toggle at `0x00011484`: the DRAWENV whose clip, offset and clear
    /// rectangle the frame uses (0: y 0, 1: y 256).
    pub draw_env: u32,
    /// GPUSTAT bits 0..10 when `fn_00011474` calls `ClearImage`; the libgpu clear packet copies
    /// them into its GP0(E1h) word (`0x0005FAxx`).
    pub clear_status_tpage: u32,
}

/// The reference phase of task 010: the frame displayed at vsync 4425, built by the 819th call
/// of `fn_00028E44` (trace event `lang_draw` call 819, vsync 4420, run A = run B).
pub const REFERENCE_PHASE: Phase = Phase {
    draw_call: 819,
    vsync_counter: 2008,
    flash_state: 0,
    flash_countdown: 127,
    g_7e468: 0,
    g_7db58: 0,
    pad_bits: 0,
    selected: 0,
    message_state: 2,
    draw_env: 0,
    clear_status_tpage: 0x298,
};

/// A VRAM transfer of the frame's history, with a label.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct TransferRecord {
    /// What the transfer is.
    pub label: String,
    /// The transfer.
    pub transfer: Transfer,
    /// Where its words come from.
    pub source: TransferSource,
    /// For a partly known source: which words are known.
    pub known: Option<Vec<bool>>,
}

impl TransferRecord {
    /// The VRAM rectangle of the transfer.
    pub fn rect(&self) -> Rect {
        Rect {
            x: self.transfer.x,
            y: self.transfer.y,
            w: self.transfer.w,
            h: self.transfer.h,
        }
    }

    /// The words with `None` where the source is unknown.
    pub fn partial_words(&self) -> Vec<Option<u16>> {
        match &self.known {
            None => self.transfer.words.iter().map(|&w| Some(w)).collect(),
            Some(known) => self
                .transfer
                .words
                .iter()
                .zip(known)
                .map(|(&w, &k)| if k { Some(w) } else { None })
                .collect(),
        }
    }
}

/// Sampled texture/CLUT words of one element, per transfer index (`None`: no transfer wrote them).
pub type TextureSources = Vec<(Option<usize>, usize)>;

/// The built frame.
#[derive(Clone, Debug)]
pub struct BuiltFrame {
    /// VRAM transfers in order.
    pub transfers: Vec<TransferRecord>,
    /// GP0 commands of the frame in the order the GPU receives them: the clear packet, then the
    /// ordering table, then the terminator packets.
    pub commands: Vec<Gp0>,
    /// The element of each command.
    pub command_elements: Vec<Element>,
    /// Per pixel of the 512 x 240 frame, the element that last drew it ([`Element::tag`]).
    pub pixel_elements: Vec<u16>,
    /// For each element in drawing order, the VRAM words its commands sampled as texels or CLUT
    /// entries, counted per transfer that last wrote them (index into
    /// [`BuiltFrame::transfers`]; `None`: no transfer wrote the word).
    pub texture_sources: Vec<(Element, TextureSources)>,
    /// Number of commands in the clear packet at the start of [`BuiltFrame::commands`].
    pub clear_commands: usize,
    /// The drawn 512 x 240 words.
    pub framebuffer: Vec<u16>,
    /// Intermediate buffers of the three flags.
    pub flags: Vec<flags::FlagMesh>,
    /// Background globals after `fn_00012654`.
    pub background_after: BackgroundState,
    /// The text drawn.
    pub text: Vec<u16>,
    /// Glyph expansions of the history, in order.
    pub glyph_expansions: Vec<(u16, usize)>,
    /// GPUSTAT bits 0..10 of the model after drawing the frame.
    pub status_after: u32,
    /// The VRAM after drawing.
    pub vram: Vram,
}

impl BuiltFrame {
    /// For each element in drawing order, the commands it sent and the frame pixels it drew last;
    /// then the pixels no command drew, as `None` (0 for a complete frame).
    pub fn element_summary(&self) -> Vec<(Option<Element>, usize, usize)> {
        let mut order: Vec<Element> = Vec::new();
        for e in &self.command_elements {
            if !order.contains(e) {
                order.push(*e);
            }
        }
        let mut out: Vec<(Option<Element>, usize, usize)> = order
            .iter()
            .map(|e| {
                let commands = self.command_elements.iter().filter(|c| *c == e).count();
                let pixels = self
                    .pixel_elements
                    .iter()
                    .filter(|&&t| t == e.tag())
                    .count();
                (Some(*e), commands, pixels)
            })
            .collect();
        out.push((
            None,
            0,
            self.pixel_elements.iter().filter(|&&t| t == 0).count(),
        ));
        out
    }
}

/// String table offset of the hint text for each language (`fn_00028E44`: `+0x2E0`, `+0x2E8`,
/// `+0x2F0`).
pub(crate) fn hint_offset(selected: u32) -> Result<usize, FrameError> {
    match selected {
        0 => Ok(0x2e0),
        1 => Ok(0x2e8),
        2 => Ok(0x2f0),
        _ => Err(FrameError::Unsupported("selected language outside 0..=2")),
    }
}

/// The GTE control registers the flag projection runs with (the values at every traced state-8
/// draw; see ADR 0002).
pub(crate) fn flag_gte() -> Gte {
    Gte {
        ofx: 0x100 << 16,
        ofy: 0xc0 << 16,
        h: 0xf0,
        dqa: -0x1062,
        dqb: 0x0140_0000,
        ..Gte::default()
    }
}

/// The VRAM transfers before the continuation, in call order: the UNIF branch of `fn_00017644`
/// (text CLUT from `fn_0005B054`, then each icon's CLUT and image), the image loads of the state-8
/// init (TTL1, TTL2, `ttl3` when given, FL3: call order of `fn_00027898` and `fn_00027BE4`), then
/// the font texture of the first state-8 frame, which draws `first_text` with the icon characters
/// still plain glyphs (every visible character enters the cache in order; `fn_0005B354` uploads
/// the texture at that frame's end and activates the icon glyphs). Returns the transfers and the
/// glyph cache after that first frame.
pub(crate) fn history(
    resources: &Resources,
    ttl3: Option<&ImageLoad>,
    first_text: &[u16],
) -> Result<(Vec<TransferRecord>, GlyphCache), FrameError> {
    let tables = &resources.tables;
    let mut transfers = Vec::new();
    transfers.push(TransferRecord {
        label: "fn_0005B054 text CLUT".into(),
        transfer: text::text_clut(),
        source: TransferSource::Constant("fn_0005B054: 15 zero entries, then 0xFFFF"),
        known: None,
    });
    let (wad_name, unif_offset) = &resources.unif;
    for (k, (t, range)) in resources
        .font
        .icon_transfers
        .iter()
        .zip(&resources.font.icon_sources)
        .enumerate()
    {
        let what = if k % 2 == 0 { "CLUT" } else { "image" };
        transfers.push(TransferRecord {
            label: format!("UNIF icon {} {what}", k / 2),
            transfer: t.clone(),
            source: TransferSource::Resource {
                name: wad_name.clone(),
                range: unif_offset + range.start as u64..unif_offset + range.end as u64,
            },
            known: None,
        });
    }
    let mut images: Vec<&ImageLoad> = resources.images.iter().collect();
    if let Some(t) = ttl3 {
        let at = images
            .iter()
            .position(|i| i.name == tables.ttl2_name)
            .map_or(images.len(), |p| p + 1);
        images.insert(at, t);
    }
    for image in images {
        let clut_len = image.call.clut_read_len().unwrap_or(0) as u64;
        let resource = |range: &std::ops::Range<usize>, base: u64| TransferSource::Resource {
            name: image.name.clone(),
            range: base + range.start as u64..base + range.end as u64,
        };
        if let Some(c) = &image.loaded.clut {
            transfers.push(TransferRecord {
                label: format!("{} CLUT", image.name),
                source: resource(&c.transfer.source, 0),
                transfer: c.transfer.clone().into(),
                known: None,
            });
        }
        for (k, t) in image.loaded.image.iter().enumerate() {
            transfers.push(TransferRecord {
                label: format!("{} image {k}", image.name),
                source: resource(&t.source, clut_len),
                transfer: t.clone().into(),
                known: None,
            });
        }
    }
    let mut cache = GlyphCache::new(resources.font.clone());
    {
        let mut scratch = OrderingTable::new(0x400);
        cache.draw_line(&mut scratch, tables, first_text, 0xe0)?;
    }
    if let Some((t, known)) = cache.end_frame(tables)? {
        transfers.push(TransferRecord {
            label: "fn_0005B354 font texture (first frame)".into(),
            transfer: t,
            source: TransferSource::GlyphCache {
                name: wad_name.clone(),
                characters: cache.expansions.iter().map(|(c, _)| *c).collect(),
            },
            known: Some(known),
        });
    }
    Ok((transfers, cache))
}

/// The commands the GPU receives for a frame whose ordering table is `ot`: `fn_00011474`'s libgpu
/// `ClearImage(&drawenv.clip, 0, 0, 0)` packet (`isbg = 1`; mask setting 0, the GPUSTAT bits 0..10
/// `status_tpage` copied into GP0(E1h), the fill of the environment's 512 x 240 rectangle), then
/// its DR_OFFSET and DR_AREA in entry 0x3FF, the table in `DrawOTag` order and the static
/// terminator packets 0x00074B40 and 0x00074B2C. Returns the commands with their elements and
/// the number of clear-packet commands at their start.
pub(crate) fn frame_commands(
    ot: &mut OrderingTable,
    tables: &Tables,
    draw_env: u32,
    status_tpage: u32,
) -> Result<(Vec<(Element, Gp0)>, usize), FrameError> {
    if draw_env > 1 {
        return Err(FrameError::Unsupported("draw environment index"));
    }
    let env_y = draw_env * 0x100;
    let clear = [
        Gp0::MaskBit(0),
        Gp0::TexPage(status_tpage & 0x7ff),
        Gp0::Fill {
            color: 0,
            x: 0,
            y: env_y as u16,
            w: 0x200,
            h: 0xf0,
        },
    ];
    ot.add_prim(
        0x3ff,
        Element::DrawEnvironment,
        vec![Gp0::DrawOffset(env_y << 11), Gp0::Nop(0)],
    )?;
    ot.add_prim(
        0x3ff,
        Element::DrawEnvironment,
        vec![
            Gp0::DrawAreaStart(env_y << 10),
            Gp0::DrawAreaEnd(((env_y + 0xef) << 10) | 0x1ff),
        ],
    )?;
    let mut tagged: Vec<(Element, Gp0)> =
        clear.iter().map(|c| (Element::Clear, c.clone())).collect();
    tagged.extend(ot.draw_order());
    let mut term_words: Vec<u32> = tables.term_move_words.to_vec();
    term_words.extend(tables.term_end.get(1..).unwrap_or(&[]));
    tagged.extend(
        hp2_psx_gpu_subset::decode_all(&term_words)?
            .into_iter()
            .map(|c| (Element::Terminator, c)),
    );
    Ok((tagged, clear.len()))
}

/// Builds the frame: the VRAM history, the frame's commands, then the drawing.
pub fn build(resources: &Resources, phase: &Phase) -> Result<BuiltFrame, FrameError> {
    let tables = &resources.tables;
    if phase.draw_call < 2 {
        return Err(FrameError::Unsupported(
            "the first frame of state 8 (icons not yet active)",
        ));
    }
    if phase.message_state <= 1 {
        return Err(FrameError::Unsupported("fn_000283BC message branches"));
    }
    if phase.draw_env > 1 {
        return Err(FrameError::Unsupported("draw environment index"));
    }
    let text = resources.strings.text_at(hint_offset(phase.selected)?)?;
    let (transfers, mut cache) = history(resources, None, &text)?;

    let mut vram = Vram::new();
    // Diagnostics: per VRAM word, 1 + the index of the transfer that last wrote it (0: none).
    let mut written_by = vec![0usize; 1024 * 512];
    for (n, r) in transfers.iter().enumerate() {
        let rect = r.rect();
        match &r.known {
            None => vram.write_rect(rect, &r.transfer.words)?,
            Some(known) => {
                let partial: Vec<Option<u16>> = r
                    .transfer
                    .words
                    .iter()
                    .zip(known)
                    .map(|(&w, &k)| if k { Some(w) } else { None })
                    .collect();
                vram.write_rect_partial(rect, &partial)?;
            }
        }
        let (x, y, w) = (
            usize::from(rect.x),
            usize::from(rect.y),
            usize::from(rect.w),
        );
        for k in 0..r.transfer.words.len() {
            if r.known
                .as_ref()
                .is_none_or(|known| known.get(k).copied().unwrap_or(false))
                && let Some(slot) = written_by.get_mut((y + k / w) * 1024 + x + k % w)
            {
                *slot = n + 1;
            }
        }
    }

    // The frame: fn_000141B8 (ClearOTagR), fn_00028E44, fn_00011474, fn_0001429C.
    let mut ot = OrderingTable::new(0x400);
    let mut bg = BackgroundState {
        state_index: 8,
        g_7db58: phase.g_7db58,
        g_7e468: phase.g_7e468,
        flash_state: phase.flash_state,
        flash_countdown: phase.flash_countdown,
        pad_bits: phase.pad_bits,
        scroll: u16::try_from((phase.draw_call - 1).wrapping_mul(2) & 0xffff).unwrap_or(0),
    };
    background::draw_background(&mut ot, &mut bg)?;
    let mut gte = flag_gte();
    let selected =
        i32::try_from(phase.selected).map_err(|_| FrameError::Unsupported("selected"))?;
    let mut meshes = Vec::new();
    for call in flags::calls(selected) {
        meshes.push(flags::draw_flag(
            &mut ot,
            tables,
            &mut gte,
            &call,
            phase.vsync_counter,
            phase.flash_state,
        )?);
    }
    cache.draw_line(&mut ot, tables, &text, 0xe0)?;
    if cache.end_frame(tables)?.is_some() {
        return Err(FrameError::Unsupported("a new glyph in the drawn frame"));
    }
    let (tagged, clear_commands) =
        frame_commands(&mut ot, tables, phase.draw_env, phase.clear_status_tpage)?;

    let mut gpu = Gpu::new(vram, DitherSetting::GameDependent);
    gpu.track_owners();
    for (element, cmd) in &tagged {
        gpu.execute_tagged(cmd, element.tag())?;
    }
    let status_after = gpu.status_tpage_bits();
    let owners = gpu.owners().map(<[u16]>::to_vec).unwrap_or_default();
    let readers = gpu
        .texture_readers()
        .map(<[u32]>::to_vec)
        .unwrap_or_default();
    let mut texture_sources: Vec<(Element, TextureSources)> = Vec::new();
    for (element, _) in &tagged {
        if texture_sources.iter().any(|(e, _)| e == element) {
            continue;
        }
        let bit = 1u32.checked_shl(u32::from(element.tag())).unwrap_or(0);
        let mut counts: TextureSources = Vec::new();
        for (word, mask) in readers.iter().enumerate() {
            if mask & bit == 0 {
                continue;
            }
            let source = written_by.get(word).copied().unwrap_or(0).checked_sub(1);
            match counts.iter_mut().find(|(s, _)| *s == source) {
                Some((_, n)) => *n += 1,
                None => counts.push((source, 1)),
            }
        }
        counts.sort();
        texture_sources.push((*element, counts));
    }
    let vram = gpu.into_vram();
    let env_y = phase.draw_env * 0x100;
    let rect = Rect {
        x: 0,
        y: env_y as u16,
        w: WIDTH as u16,
        h: HEIGHT as u16,
    };
    let framebuffer = vram.read_rect(rect)?;
    let start = env_y as usize * 1024;
    let pixel_elements = (0..HEIGHT)
        .flat_map(|row| {
            owners
                .get(start + row * 1024..start + row * 1024 + WIDTH)
                .unwrap_or(&[])
                .to_vec()
        })
        .collect();
    let (command_elements, commands): (Vec<Element>, Vec<Gp0>) = tagged.into_iter().unzip();
    Ok(BuiltFrame {
        transfers,
        commands,
        command_elements,
        pixel_elements,
        texture_sources,
        clear_commands,
        framebuffer,
        flags: meshes,
        background_after: bg,
        text,
        glyph_expansions: cache.expansions.clone(),
        status_after,
        vram,
    })
}
