//! The ordering table and packets as the libgpu calls of the frame use them.
//!
//! `ClearOTagR(ot, 0x400)` (`0x0005EA00`) links every entry to the one below it and entry 0 to the
//! static packet at `0x00074B40`; the game's `addPrim` sequence (`p->tag = (p->tag & 0xFF000000) |
//! (*ot & 0xFFFFFF); *ot = (*ot & 0xFF000000) | (p & 0xFFFFFF)`) makes the new packet the head of
//! its entry; `DrawOTag(ot + 0x3FF)` (`0x0005EB08`) sends entry 0x3FF's packets first, then each
//! lower entry, then the static terminator packets. The model keeps each entry's packets in that
//! drawing order instead of linked RAM.

use hp2_psx_gpu_subset::Gp0;

/// One packet: the GP0 commands of its words, in order.
pub type Packet = Vec<Gp0>;

/// The frame element a packet belongs to (diagnostics: pixel attribution in manifests).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, hp2_checkpoint::Snapshot)]
pub enum Element {
    /// The libgpu ClearImage packet of `fn_00011474`.
    Clear,
    /// DR_AREA / DR_OFFSET of `fn_00011474`.
    DrawEnvironment,
    /// `fn_0001208C` strips at y 0 (FE5_TTL1 rows 0..0xAB, opaque).
    BackgroundTop,
    /// `fn_00011D7C` sprites (FE5_TTL2) and their DR_MODE packets.
    BackgroundOverlay,
    /// `fn_0001208C` strips at y 0xAC (FE5_TTL1 rows 0xAC..0xEF, blend function 1).
    BackgroundFog,
    /// The mesh of flag `n` (`fn_000165A4`).
    Flag(u8),
    /// Hint glyph sprites from the glyph cache and their DR_MODE packets.
    HintGlyph,
    /// Hint icon sprites and their DR_MODE packets.
    HintIcon,
    /// The static terminator packets of `ClearOTagR`.
    Terminator,
    /// The lightning sprite of `fn_00012654` (FE5_TTL3, entry 0x3FE) and its DR_MODE packets
    /// (task 011).
    Lightning,
    /// The fade overlay of the transition callback `fn_00029A00` (task 011).
    FadeOverlay,
    /// The GP0(01h) libgpu `LoadImage` (`0x0005E888`) sends before the font texture transfer of
    /// `fn_0005B354` (task 011).
    FontUpload,
}

impl Element {
    /// A stable tag (1-based) for per-pixel attribution.
    pub fn tag(self) -> u16 {
        match self {
            Element::Clear => 1,
            Element::DrawEnvironment => 2,
            Element::BackgroundTop => 3,
            Element::BackgroundOverlay => 4,
            Element::BackgroundFog => 5,
            Element::Flag(n) => 6 + u16::from(n),
            Element::HintGlyph => 9,
            Element::HintIcon => 10,
            Element::Terminator => 11,
            Element::Lightning => 12,
            Element::FadeOverlay => 13,
            Element::FontUpload => 14,
        }
    }

    /// A stable name.
    pub fn name(self) -> String {
        match self {
            Element::Clear => "clear".into(),
            Element::DrawEnvironment => "draw-environment".into(),
            Element::BackgroundTop => "background-top".into(),
            Element::BackgroundOverlay => "background-overlay".into(),
            Element::BackgroundFog => "background-fog".into(),
            Element::Flag(n) => format!("flag-{n}"),
            Element::HintGlyph => "hint-glyphs".into(),
            Element::HintIcon => "hint-icon".into(),
            Element::Terminator => "terminator".into(),
            Element::Lightning => "lightning".into(),
            Element::FadeOverlay => "fade-overlay".into(),
            Element::FontUpload => "font-upload".into(),
        }
    }
}

/// An ordering table of `len` entries.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct OrderingTable {
    entries: Vec<Vec<(Element, Packet)>>,
}

impl OrderingTable {
    /// A cleared table (every entry empty).
    pub fn new(len: usize) -> Self {
        Self {
            entries: vec![Vec::new(); len],
        }
    }

    /// `addPrim(ot + index, packet)`: the packet becomes the first of its entry.
    pub fn add_prim(
        &mut self,
        index: usize,
        element: Element,
        packet: Packet,
    ) -> Result<(), crate::FrameError> {
        let entry = self
            .entries
            .get_mut(index)
            .ok_or(crate::FrameError::Internal("OT index"))?;
        entry.insert(0, (element, packet));
        Ok(())
    }

    /// The commands `DrawOTag(ot + len - 1)` sends, before the terminator packets, each with its
    /// element.
    pub fn draw_order(&self) -> Vec<(Element, Gp0)> {
        self.entries
            .iter()
            .rev()
            .flat_map(|e| {
                e.iter()
                    .flat_map(|(el, p)| p.iter().map(move |c| (*el, c.clone())))
            })
            .collect()
    }

    /// Packets of one entry in drawing order.
    pub fn entry(&self, index: usize) -> &[(Element, Packet)] {
        self.entries.get(index).map(Vec::as_slice).unwrap_or(&[])
    }
}
