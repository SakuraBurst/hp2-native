//! Static world resources and packet composition for the native game.

use std::ffi::CString;
use std::fmt;
use std::fs::File;
use std::path::Path;

use hp2_potter_archive::ArchiveIndex;
use hp2_potter_disc::{Disc, DiscError, PotterArchiveFiles};
use hp2_potter_static_world::draw::{
    self, Item, Matrix, Packet, PassGlobals, Screen, element_matrices, quarter_turns,
};
use hp2_potter_static_world::{Archive, Executable, StaticWorld, WorldError, load_level, wad};
use hp2_psx_gpu_subset::{ClutRule, DitherSetting, Gpu, GpuError, Rect, Vram, decode};

use crate::assets::ArchiveFile;
use crate::assets::{Lookup, US_GAM_IDENTIFIER, file_info};
use crate::frame::{Framebuffer, HEIGHT, WIDTH};
use crate::json::{Json, hex};

/// Read-only physical UI snapshot. Unknown source texture/packet lanes stay unknown.
pub(crate) struct UiFrame<'a> {
    pub world: &'a hp2_potter_static_world::dpsx::DpsxWorld,
    pub clear_rgb: Option<u32>,
    pub scene_vram: Option<std::cell::Ref<'a, Vram>>,
    pub scene_records: Option<Vec<hp2_potter_static_world::tpsx::TextureRecord>>,
    pub textures: Vec<(Rect, Vec<Option<u16>>)>,
    pub words: Vec<[Option<u8>; 4]>,
    /// Full frontend OT buckets, merged with native world packets at their actual depths.
    pub buckets: Option<std::collections::BTreeMap<u32, Vec<[Option<u8>; 4]>>>,
    /// The drawing buffer this native frame's ordering table selects.
    pub draw: DrawBuffer,
    /// The other buffer of the original double buffering, where the previous frame was drawn.
    pub other: Option<DrawBuffer>,
    /// The final picture of the previous simulation frame and the VRAM rectangle it was drawn in.
    /// Without it the current scene (before the UI words) stands in for it at `other`.
    pub previous: Option<(Rect, Vec<u16>)>,
}

/// One drawing buffer: the `GP0(E3h)`/`GP0(E4h)`/`GP0(E5h)` words a frame executes before its
/// first ordering-table bucket. Native frames take them from the `DR_AREA`/`DR_OFFSET` packets
/// that present `11474`/`11598` links at the ordering-table tail (`5F164`/`5F1E4` in graphics
/// setup: `7DDD8`/`7DD98` draw at y = 0, `7DDE4`/`7DDA4` at y = 256).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DrawBuffer {
    pub area_start: u32,
    pub area_end: u32,
    pub offset: u32,
}

impl DrawBuffer {
    /// The buffer at y = 0 of [`DRAW_ENVIRONMENT`].
    pub const TOP: Self = Self {
        area_start: DRAW_ENVIRONMENT[1],
        area_end: DRAW_ENVIRONMENT[2],
        offset: DRAW_ENVIRONMENT[3],
    };

    /// The VRAM rectangle of the drawing area; only one whole 512x240 frame is presentable.
    pub fn rect(self) -> Result<Rect, PreviewError> {
        let corner = |word: u32| (word & 0x3FF, (word >> 10) & 0x1FF);
        let ((x0, y0), (x1, y1)) = (corner(self.area_start), corner(self.area_end));
        if x1.checked_sub(x0) != Some(WIDTH as u32 - 1)
            || y1.checked_sub(y0) != Some(HEIGHT as u32 - 1)
        {
            return Err(PreviewError::Request(format!(
                "drawing area {:08X}..{:08X} is not one {WIDTH}x{HEIGHT} frame",
                self.area_start, self.area_end
            )));
        }
        Ok(Rect {
            x: x0 as u16,
            y: y0 as u16,
            w: WIDTH as u16,
            h: HEIGHT as u16,
        })
    }
}

/// Default native clear color.
pub const CLEAR_RGB: u32 = 0x0068_B090;
/// Default GPU draw environment.
pub const DRAW_ENVIRONMENT: [u32; 4] = [0xE100_0200, 0xE300_0000, 0xE403_BDFF, 0xE500_0000];

/// Source GTE screen registers used by native startup.
pub const SCREEN: Screen = Screen {
    ofx: 0x0100_0000,
    ofy: 0x00C0_0000,
    h: 240,
    dqa: -4194,
    dqb: 20_971_520,
};

/// Which elements the frame draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Elements {
    /// An explicit list, in the given order (for example the order the game drew them in).
    List(Vec<u16>),
}

/// A camera for one frame: the matrix, the position used for the LOD distance, the screen
/// registers and the pass globals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct View {
    /// Camera matrix.
    pub camera: Matrix,
    /// Camera position (`[0x0007DB14]`, `[0x0007DB18]`, `[0x0007DB1C]`).
    pub position: [i32; 3],
    /// GTE screen registers.
    pub screen: Screen,
    /// Globals.
    pub globals: PassGlobals,
}

/// Why the scene could not be built or drawn.
#[derive(Debug)]
pub enum PreviewError {
    /// Opening the image or reading US.GAM / POTTER.DIR failed.
    Disc(DiscError),
    /// The world decode or the static pass failed.
    World(WorldError),
    /// The GPU model rejected a packet or transfer.
    Gpu(GpuError),
    /// A request outside the scene (for example an element index beyond the world).
    Request(String),
}

impl fmt::Display for PreviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disc(error) => write!(f, "{error}"),
            Self::World(error) => write!(f, "level preview: {error}"),
            Self::Gpu(error) => write!(f, "level preview: GPU model: {error}"),
            Self::Request(message) => write!(f, "level preview: {message}"),
        }
    }
}

impl std::error::Error for PreviewError {}

/// The archive of the image through the accepted readers, recording every lookup.
struct DiscArchive {
    files: PotterArchiveFiles<File>,
    index: Vec<u8>,
    lookups: Vec<Lookup>,
}

impl Archive for DiscArchive {
    type Error = String;

    fn data_offset(&mut self, name: &str) -> Result<u64, String> {
        let index = ArchiveIndex::parse(&self.index).map_err(|e| e.to_string())?;
        let query = CString::new(name).map_err(|e| e.to_string())?;
        let record = index
            .lookup(&query)
            .ok_or_else(|| format!("POTTER.DIR has no record for {name}"))?;
        self.lookups.push(Lookup {
            name: name.to_owned(),
            record_index: record.index(),
            record_raw: record.raw_bytes().to_vec(),
            data_offset: record.data_offset(),
        });
        Ok(u64::from(record.data_offset()))
    }

    fn read(&mut self, offset: u64, len: usize) -> Result<Vec<u8>, String> {
        self.files.read_data(offset, len).map_err(|e| e.to_string())
    }
}

/// The loaded scene.
#[derive(Debug)]
pub struct LevelPreview {
    /// `US.GAM;1`.
    pub us_gam: ArchiveFile,
    /// `POTTER.DIR;1`.
    pub index: ArchiveFile,
    /// `POTTER.DAT;1`.
    pub data: ArchiveFile,
    /// BIN name from the CUE sheet.
    pub bin_name: String,
    /// BIN size.
    pub bin_len: u64,
    /// The lookups, in order.
    pub lookups: Vec<Lookup>,
    /// The decoded static world.
    pub world: StaticWorld,
    /// The `PORT` chunk of the WAD as read (sectors, portals, cell list: the actor visibility of task
    /// 014; the static pass does not read it). Its length is the chunk's length word.
    pub port_bytes: Vec<u8>,
    /// The element rotations `B[k]`.
    pub quarter_turns: [[i16; 9]; 4],
    exe: Executable,
    base_vram: Vram,
}

/// One drawn frame.
#[derive(Clone, Debug)]
pub struct Frame {
    /// The 512 x 240 buffer.
    pub framebuffer: Framebuffer,
    /// The items, in drawing order.
    pub items: Vec<Item>,
    /// The packets of each item, in build order.
    pub item_packets: Vec<Vec<Packet>>,
    /// The GP0 commands of the frame (environment, clear, packets in OT order).
    pub gp0: Vec<u32>,
    /// Faces reached by the original near-plane pass after the far face pass.
    pub near_faces: usize,
    /// Faces culled by the clip-flag test.
    pub clipped: usize,
    /// Back faces.
    pub back_faces: usize,
}

impl LevelPreview {
    /// Switch the pure presenter to inputs produced by the actual native loader. No disc reads,
    /// constructors, simulation or GPU work run here; immutable metadata is decoded once.
    pub(crate) fn adopt_native(
        &mut self,
        scene: &crate::native_startup::NativeScene,
    ) -> Result<(), PreviewError> {
        let input = scene.presentation_resources();
        let args = scene.scene_arguments();
        let name = crate::native_startup::wad_name(&self.exe, args).map_err(PreviewError::World)?;
        let mut chunks = Vec::new();
        let mut offset = 4u64;
        let mut reads = vec![wad::ReadRecord {
            offset: 0,
            len: 4,
            length_source: "native header read",
        }];
        for h in &input.manifest.headers {
            reads.push(wad::ReadRecord {
                offset,
                len: 4,
                length_source: "native tag read",
            });
            reads.push(wad::ReadRecord {
                offset: offset + 4,
                len: 4,
                length_source: "native length read",
            });
            chunks.push(wad::Chunk {
                tag: h.tag,
                data_offset: offset + 8,
                len: h.bytes,
            });
            if h.tag != wad::TAG_END {
                reads.push(wad::ReadRecord {
                    offset: offset + 8,
                    len: h.bytes as usize,
                    length_source: "native chunk length",
                });
            }
            offset += 8 + u64::from(h.bytes);
        }
        self.world = StaticWorld {
            name: name.clone(),
            chunks: wad::WadChunks {
                name,
                base: u64::from(scene.wad_data_offset()),
                header: input.manifest.header,
                chunks,
                reads,
            },
            textures: hp2_potter_static_world::tpsx::TexturePages::parse(
                input.textures.bytes(),
                &self.exe,
            )
            .map_err(PreviewError::World)?,
            world: (*scene.parts.world.static_world).clone(),
            dpsx_bytes: scene.parts.world.dpsx.clone(),
        };
        self.port_bytes = input.port.bytes().to_vec();
        let graphics = scene
            .parts
            .vm
            .graphics_for_world(&scene.parts.world)
            .map_err(|e| PreviewError::Request(e.to_string()))?;
        self.base_vram = graphics
            .gpu()
            .stream()
            .ok_or_else(|| PreviewError::Request("native GP0 receiver absent".into()))?
            .gpu()
            .vram()
            .clone();
        Ok(())
    }
    /// Opens the image of `cue` and decodes the static world of `T1L2M001.WAD`.
    pub fn load(cue: &Path) -> Result<Self, PreviewError> {
        let mut disc = Disc::open(cue).map_err(PreviewError::Disc)?;
        let us_gam_record = disc
            .root_file(US_GAM_IDENTIFIER)
            .map_err(PreviewError::Disc)?;
        let us_gam = disc.read_file(&us_gam_record).map_err(PreviewError::Disc)?;
        let exe = Executable::parse(&us_gam).map_err(PreviewError::World)?;
        let bin_name = disc.bin_name().to_owned();
        let bin_len = disc.bin_len();
        let mut files = PotterArchiveFiles::new(disc).map_err(PreviewError::Disc)?;
        let index = files.read_index().map_err(PreviewError::Disc)?;
        let index_info = file_info(files.index_record());
        let data_info = file_info(files.data_record());
        let mut archive = DiscArchive {
            files,
            index,
            lookups: Vec::new(),
        };
        let (t, l, m) = (1, 2, 1);
        let world = load_level(&mut archive, &exe, t, l, m).map_err(PreviewError::World)?;
        // The PORT branch of the chunk walk (0x00017E58: fn_000107EC allocates, fn_00010CF4 reads the
        // chunk's length).
        let port_bytes = world
            .chunks
            .read_chunk(&mut archive, wad::TAG_PORT)
            .map_err(PreviewError::World)?;
        let quarter_turns = quarter_turns(&exe).map_err(PreviewError::World)?;
        let mut base_vram = Vram::new();
        for page in &world.textures.pages {
            let r = page.rect;
            base_vram
                .write_rect_partial(
                    Rect {
                        x: r.x,
                        y: r.y,
                        w: r.w,
                        h: r.h,
                    },
                    &page.words,
                )
                .map_err(PreviewError::Gpu)?;
        }
        Ok(Self {
            us_gam: file_info(&us_gam_record),
            index: index_info,
            data: data_info,
            bin_name,
            bin_len,
            lookups: archive.lookups,
            world,
            port_bytes,
            quarter_turns,
            exe,
            base_vram,
        })
    }

    /// The executable the tables come from.
    pub fn executable(&self) -> &Executable {
        &self.exe
    }

    /// The items for `elements` under `camera`.
    pub fn items(&self, camera: &Matrix, elements: &Elements) -> Result<Vec<Item>, PreviewError> {
        self.items_in(&self.world.world, camera, elements)
    }

    fn items_in(
        &self,
        world: &hp2_potter_static_world::dpsx::DpsxWorld,
        camera: &Matrix,
        elements: &Elements,
    ) -> Result<Vec<Item>, PreviewError> {
        let matrices = element_matrices(camera, &self.quarter_turns);
        let list: Vec<usize> = match elements {
            Elements::List(l) => l.iter().map(|&e| usize::from(e)).collect(),
        };
        list.into_iter()
            .map(|i| {
                let e = world.elements.get(i).ok_or_else(|| {
                    PreviewError::Request(format!(
                        "element {i} beyond the {} elements of the world",
                        world.elements.len()
                    ))
                })?;
                Item::new(camera, &matrices, e).map_err(PreviewError::World)
            })
            .collect()
    }

    /// Draws one frame: the static pass for `elements` under `view`, the packets in ordering-table
    /// order, rasterized by the GPU model with `clut_rule`.
    pub fn render(
        &self,
        view: &View,
        elements: &Elements,
        clut_rule: ClutRule,
    ) -> Result<Frame, PreviewError> {
        self.render_with(view, elements, clut_rule, &[])
    }

    /// [`LevelPreview::render`] with `later` packets linked into the same ordering table after the
    /// static pass's (the actor pass of the frame runs after the static pass, task 015): the walk
    /// order of [`draw::ot_order`] over both, so within a bucket the later packets come first.
    pub fn render_with(
        &self,
        view: &View,
        elements: &Elements,
        clut_rule: ClutRule,
        later: &[Packet],
    ) -> Result<Frame, PreviewError> {
        self.render_with_color_overrides(
            view,
            elements,
            clut_rule,
            later,
            &std::collections::BTreeMap::new(),
        )
    }

    /// [`LevelPreview::render_with`] with temporary selected-color replacements keyed by `DPSX`
    /// byte offset. The decoded level remains immutable and later packets keep their original order.
    pub fn render_with_color_overrides(
        &self,
        view: &View,
        elements: &Elements,
        clut_rule: ClutRule,
        later: &[Packet],
        overrides: &std::collections::BTreeMap<u32, u32>,
    ) -> Result<Frame, PreviewError> {
        self.render_composed(view, elements, clut_rule, later, overrides, None)
    }

    pub(crate) fn render_composed(
        &self,
        view: &View,
        elements: &Elements,
        clut_rule: ClutRule,
        later: &[Packet],
        overrides: &std::collections::BTreeMap<u32, u32>,
        ui: Option<&UiFrame<'_>>,
    ) -> Result<Frame, PreviewError> {
        let world = ui.map_or(&self.world.world, |frame| frame.world);
        let items = self.items_in(world, &view.camera, elements)?;
        let outputs = draw::draw_items_with_color_overrides(
            world,
            ui.and_then(|u| u.scene_records.as_deref())
                .unwrap_or(&self.world.textures.records),
            &items,
            [view.position[0], view.position[2]],
            &view.screen,
            &view.globals,
            overrides,
        )
        .map_err(PreviewError::World)?;
        // The frame is drawn where the original draws it: effects in the UI words texture from the
        // other buffer (the previous picture), so its location is part of the result.
        let draw = ui.map_or(DrawBuffer::TOP, |u| u.draw);
        let target = draw.rect()?;
        let mut gp0: Vec<u32> = vec![
            DRAW_ENVIRONMENT[0],
            draw.area_start,
            draw.area_end,
            draw.offset,
        ];
        gp0.extend_from_slice(&[
            0x0200_0000 | ui.and_then(|u| u.clear_rgb).unwrap_or(CLEAR_RGB),
            (u32::from(target.y) << 16) | u32::from(target.x),
            (u32::from(target.h) << 16) | u32::from(target.w),
        ]);
        let (mut near_faces, mut clipped, mut back_faces) = (0, 0, 0);
        for o in &outputs {
            near_faces += o.near_faces.len();
            clipped += o.clipped;
            back_faces += o.back_faces;
        }
        let ordered = draw::ot_order(outputs.iter().flat_map(|o| &o.packets).chain(later));
        if ui.is_none_or(|u| u.buckets.is_none()) {
            for p in &ordered {
                gp0.extend_from_slice(p.gp0());
            }
        }
        let mut vram = ui
            .and_then(|u| u.scene_vram.as_deref())
            .unwrap_or(&self.base_vram)
            .clone();
        if let Some(ui) = ui {
            for (rect, words) in &ui.textures {
                vram.write_rect_with_unknown(*rect, words)
                    .map_err(PreviewError::Gpu)?;
            }
            if let Some((rect, words)) = &ui.previous {
                vram.write_rect(*rect, words).map_err(PreviewError::Gpu)?;
            }
        }
        let mut gpu = Gpu::new(vram, DitherSetting::GameDependent);
        gpu.set_clut_rule(clut_rule);
        let mut words = gp0.as_slice();
        while !words.is_empty() {
            let (cmd, used) = decode(words).map_err(PreviewError::Gpu)?;
            gpu.execute(&cmd).map_err(PreviewError::Gpu)?;
            words = words.get(used..).unwrap_or(&[]);
        }
        if let Some(ui) = ui
            && ui.previous.is_none()
            && let Some(other) = ui.other
        {
            // No previous picture (first frame after a load or reset, or a skipped presentation):
            // the scene of this frame, one frame newer, stands in for it.
            let other = other.rect()?;
            if other != target {
                let xy = |v: u16| i16::try_from(v).unwrap_or(i16::MAX);
                gpu.execute(&hp2_psx_gpu_subset::Gp0::CopyVram {
                    src_x: xy(target.x),
                    src_y: xy(target.y),
                    dst_x: xy(other.x),
                    dst_y: xy(other.y),
                    w: target.w,
                    h: target.h,
                })
                .map_err(PreviewError::Gpu)?;
            }
        }
        let mut stream = hp2_psx_gpu_subset::Gp0Stream::new(gpu);
        if let Some(ui) = ui {
            if let Some(buckets) = &ui.buckets {
                let mut depths = std::collections::BTreeSet::new();
                depths.extend(buckets.keys().copied());
                depths.extend(ordered.iter().map(|p| p.bucket));
                let mut next = 0;
                for depth in depths.into_iter().rev() {
                    while let Some(packet) = ordered.get(next).filter(|p| p.bucket == depth) {
                        for &word in packet.gp0() {
                            stream.write_word(word).map_err(PreviewError::Gpu)?;
                        }
                        next += 1;
                    }
                    if let Some(words) = buckets.get(&depth) {
                        for &word in words {
                            stream.write_partial_word(word).map_err(PreviewError::Gpu)?;
                        }
                    }
                }
            } else {
                for &word in &ui.words {
                    stream.write_partial_word(word).map_err(PreviewError::Gpu)?;
                }
            }
            if !stream.pending_words().is_empty() {
                return Err(PreviewError::Request("incomplete scene UI command".into()));
            }
        }
        let drawn = stream
            .gpu()
            .vram()
            .read_rect_checked(target)
            .map_err(PreviewError::Gpu)?;
        let framebuffer = Framebuffer::from_words(&drawn)
            .ok_or_else(|| PreviewError::Request("frame size".to_owned()))?;
        Ok(Frame {
            framebuffer,
            items,
            item_packets: outputs.into_iter().map(|o| o.packets).collect(),
            gp0,
            near_faces,
            clipped,
            back_faces,
        })
    }

    /// Manifest sections: input files, lookups, the WAD chunk walk and reads, the decoded world.
    /// No host paths, no times.
    pub fn manifest_sections(&self, cue: &Path) -> Vec<(String, Json)> {
        let file = |f: &ArchiveFile| {
            Json::obj([
                ("identifier", f.identifier.as_str().into()),
                ("extent_lba", f.extent_lba.into()),
                ("data_length", f.data_length.into()),
                ("xa_attributes", format!("0x{:04X}", f.xa_attributes).into()),
                ("xa_file_number", f.xa_file_number.into()),
            ])
        };
        let cue_name = cue
            .file_name()
            .map(|name| name.to_string_lossy().into_owned());
        let input = Json::obj([
            ("cue_file_name", cue_name.into()),
            ("bin_file_name", self.bin_name.as_str().into()),
            ("bin_size", self.bin_len.into()),
            ("executable_file", file(&self.us_gam)),
            ("index_file", file(&self.index)),
            ("data_file", file(&self.data)),
        ]);
        let lookups = Json::Arr(
            self.lookups
                .iter()
                .map(|l| {
                    Json::obj([
                        ("name", l.name.as_str().into()),
                        ("record_index", l.record_index.into()),
                        ("record_raw_hex", hex(&l.record_raw).into()),
                        ("data_offset", l.data_offset.into()),
                        ("field_0c_use", "none".into()),
                    ])
                })
                .collect(),
        );
        let c = &self.world.chunks;
        let tag_name = |t: u32| -> String {
            t.to_be_bytes()
                .iter()
                .map(|b| char::from(*b))
                .collect::<String>()
        };
        let mut reads: Vec<Json> = c
            .reads
            .iter()
            .map(|r| {
                Json::obj([
                    ("wad_offset", r.offset.into()),
                    ("dat_offset", (c.base + r.offset).into()),
                    ("len", r.len.into()),
                    ("length_source", r.length_source.into()),
                ])
            })
            .collect();
        for tag in [wad::TAG_TPSX, wad::TAG_DPSX] {
            if let Some(r) = c.chunk_read_record(tag) {
                reads.push(Json::obj([
                    ("wad_offset", r.offset.into()),
                    ("dat_offset", (c.base + r.offset).into()),
                    ("len", r.len.into()),
                    ("length_source", r.length_source.into()),
                ]));
            }
        }
        let wad = Json::obj([
            ("name", self.world.name.as_str().into()),
            ("dat_offset", c.base.into()),
            ("header_word", c.header.into()),
            (
                "chunks",
                Json::Arr(
                    c.chunks
                        .iter()
                        .map(|ch| {
                            Json::obj([
                                ("tag", tag_name(ch.tag).into()),
                                ("data_wad_offset", ch.data_offset.into()),
                                ("length", ch.len.into()),
                            ])
                        })
                        .collect(),
                ),
            ),
            ("reads", Json::Arr(reads)),
        ]);
        let t = &self.world.textures;
        let w = &self.world.world;
        let textures = Json::obj([
            ("flags", format!("0x{:08X}", t.flags).into()),
            ("records", t.records.len().into()),
            (
                "records_chunk_range",
                Json::Arr(vec![
                    t.records_range.start.into(),
                    t.records_range.end.into(),
                ]),
            ),
            (
                "pixel_data_chunk_range",
                Json::Arr(vec![t.pixels_range.start.into(), t.pixels_range.end.into()]),
            ),
            ("rle", t.rle.into()),
            ("rle_overshoot_halfwords", t.rle_overshoot.into()),
            (
                "pages",
                Json::Arr(
                    t.pages
                        .iter()
                        .map(|p| {
                            let unwritten = p.words.iter().filter(|w| w.is_none()).count();
                            let bytes: Vec<u8> = p
                                .words
                                .iter()
                                .flat_map(|w| w.unwrap_or(0).to_le_bytes())
                                .collect();
                            Json::obj([
                                ("x", p.rect.x.into()),
                                ("y", p.rect.y.into()),
                                ("w", p.rect.w.into()),
                                ("h", p.rect.h.into()),
                                ("unwritten_halfwords", unwritten.into()),
                                (
                                    "sha256_le_unwritten_as_0",
                                    crate::hash::sha256_hex(&bytes).into(),
                                ),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "records_with_clut_bit15",
                t.records
                    .iter()
                    .filter(|r| r.clut() & 0x8000 != 0)
                    .count()
                    .into(),
            ),
        ]);
        let vertices: usize = w.meshes.iter().map(|m| m.vertices.len()).sum();
        let faces: usize = w.meshes.iter().map(|m| m.faces.len()).sum();
        let world = Json::obj([
            ("flags", format!("0x{:08X}", w.flags).into()),
            ("meshes", w.meshes.len().into()),
            ("vertices", vertices.into()),
            ("faces", faces.into()),
            ("elements", w.elements.len().into()),
            ("extra_color_entries", w.extra_colors.len().into()),
            ("grid_width", w.grid.width.into()),
            ("grid_height", w.grid.height.into()),
            ("world_header_chunk_offset", w.world_header.into()),
            ("walked_end", w.walked_end.into()),
        ]);
        vec![
            ("input".to_owned(), input),
            ("lookups".to_owned(), lookups),
            ("wad".to_owned(), wad),
            ("textures".to_owned(), textures),
            ("world".to_owned(), world),
        ]
    }
}

/// A signed integer as JSON (negative values through `F64`, exact below 2^53).
pub fn int(v: i64) -> Json {
    u64::try_from(v).map_or(Json::F64(v as f64), Json::U64)
}

/// The JSON of a view.
pub fn view_json(view: &View) -> Json {
    let i = |v: &[i32]| Json::Arr(v.iter().map(|x| int(i64::from(*x))).collect());
    Json::obj([
        (
            "camera_matrix",
            Json::Arr(view.camera.m.iter().map(|x| int(i64::from(*x))).collect()),
        ),
        ("camera_translation", i(&view.camera.t)),
        ("camera_position", i(&view.position)),
        ("ofx", int(i64::from(view.screen.ofx))),
        ("ofy", int(i64::from(view.screen.ofy))),
        ("h", view.screen.h.into()),
        ("dqa", int(i64::from(view.screen.dqa))),
        ("dqb", int(i64::from(view.screen.dqb))),
        ("near", int(i64::from(view.globals.near))),
        ("far", int(i64::from(view.globals.far))),
        ("lod_distance_sq", view.globals.lod_distance_sq.into()),
        ("color_set_global", view.globals.color_set_global.into()),
    ])
}

/// Name of the physical CLUT rule recorded in captures.
pub fn clut_rule_name(rule: ClutRule) -> &'static str {
    match rule {
        ClutRule::Retail9Bit => {
            "psx-spx: CLUT Y = bits 6..14 of the CLUT halfword, bit 15 unused (PSX-SPX, GPU \
             with 1 MiB VRAM); not checked on hardware here"
        }
        ClutRule::Emulator2MiBView => {
            "pcsx-redux: CLUT Y = bits 6..15, rows 512..1023 read 0xFFFF (PCSX-Redux 176ab981 \
             soft GPU, the reference of task 012)"
        }
    }
}
