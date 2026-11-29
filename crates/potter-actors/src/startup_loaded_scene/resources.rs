//! Storage transfer from actual loader outputs; no guest operation is performed here.
use super::*;
use crate::{
    engine_globals::Globals,
    material::Materials,
    visibility::{PortChunk, PortStampOwner, Visibility},
};
use hp2_potter_static_world::tpsx::{TexturePages, TextureRecord};
use std::{collections::BTreeMap, rc::Rc};

/// Move-only resource state prepared for the existing World representation.
/// Parser layout still belongs to the retained immutable WAD images. All mutable values here
/// came from the actual native payload, whose corresponding spans are retired on successful adoption.
pub struct Resources {
    pub(crate) dpsx: Vec<u8>,
    pub(crate) decoded: hp2_potter_static_world::dpsx::DpsxWorld,
    pub(crate) visibility: Visibility,
    pub(crate) materials: Materials,
    pub(crate) cell_marks: Vec<u16>,
    pub(crate) textures: Rc<Vec<TextureRecord>>,
    spans: Vec<(u32, u32)>,
}
impl Resources {
    /// Complete actual loaded DPSX bytes, including relocation and game helper writes.
    pub fn dpsx(&self) -> &[u8] {
        &self.dpsx
    }
    /// Renderer metadata decoded from the actual loaded values. Relocation layout remains
    /// chunk-relative, while the header matrices retain the executed loader's results.
    pub const fn decoded(&self) -> &hp2_potter_static_world::dpsx::DpsxWorld {
        &self.decoded
    }
    /// Actual portal stamps, zones and geometry consumed by visibility.
    pub const fn visibility(&self) -> &Visibility {
        &self.visibility
    }
    /// Actual texture records and empty swap ledger at the completed loader boundary.
    pub const fn materials(&self) -> &Materials {
        &self.materials
    }
    /// Existing cell marks written by186C4, not newly initialized host values.
    pub fn cell_marks(&self) -> &[u16] {
        &self.cell_marks
    }
    /// Existing texture words after any loader environment-texture changes.
    pub fn textures(&self) -> &[TextureRecord] {
        &self.textures
    }
    /// Physical spans whose access has moved to these typed representations.
    pub fn spans(&self) -> &[(u32, u32)] {
        &self.spans
    }
    pub(super) fn prepare(
        loaded: &Handoff,
        globals: &Globals,
        executable: &Executable,
    ) -> Result<Self, ActorError> {
        let data = |address, length| {
            loaded
                .physical
                .view(address, length)?
                .into_iter()
                .collect::<Option<Vec<_>>>()
                .ok_or_else(|| error(format!("unknown resource byte in {address:X}+{length:X}")))
        };
        // These are host representation checks, not new guest reads at a fabricated source PC.
        let global = |address, width| globals.read(0, address, width);
        let dpsx_len = u32::try_from(loaded.geometry.bytes().len()).map_err(error)?;
        let dpsx_base = loaded.dpsx.allocation;
        let parsed = loaded.geometry.parsed();
        if dpsx_base.checked_add(u32::try_from(parsed.world_header).map_err(error)?)
            != Some(loaded.world)
            || global(0x7E51C, 4)? != loaded.world
        {
            return Err(error("loaded world pointer changed before transfer"));
        }
        let dpsx = data(dpsx_base, dpsx_len)?;
        for (&offset, &target) in &parsed.relocations {
            let at = offset as usize;
            let word = dpsx
                .get(at..at + 4)
                .and_then(|b| b.try_into().ok())
                .map(u32::from_le_bytes)
                .ok_or_else(|| error("loaded relocation range"))?;
            if word != target.map_or(0, |v| dpsx_base.wrapping_add(v)) {
                return Err(error(format!("loaded relocation changed at {offset:X}")));
            }
        }
        let decoded = decode_loaded(&dpsx, loaded.geometry.bytes(), parsed)?;
        let layout = TexturePages::parse(loaded.textures.bytes(), executable)?;
        let texture_base = loaded
            .physical
            .base()
            .checked_add(u32::try_from(layout.records_range.start).map_err(error)?)
            .ok_or_else(|| error("texture address overflow"))?;
        let texture_len = u32::try_from(layout.records_range.len()).map_err(error)?;
        if global(0x80358, 4)? != texture_base
            || global(0x7F27C, 4)?
                != layout
                    .records
                    .len()
                    .checked_sub(16)
                    .ok_or_else(|| error("texture pool"))? as u32
            || global(0x7E474, 4)? != 0
        {
            return Err(error("texture table/pool changed before transfer"));
        }
        let texture_bytes = data(texture_base, texture_len)?;
        let mut records = Vec::with_capacity(layout.records.len());
        for raw in texture_bytes.as_chunks::<12>().0 {
            let mut words = [0; 3];
            for (word, bytes) in words.iter_mut().zip(raw.as_chunks::<4>().0) {
                *word = u32::from_le_bytes(*bytes);
            }
            records.push(TextureRecord { words });
        }
        let textures = Rc::new(records);
        let materials = Materials::new(Rc::clone(&textures))?;
        let report = loaded.port.report();
        let port_len = u32::try_from(loaded.port.bytes().len()).map_err(error)?;
        let mut port = data(report.base, port_len)?;
        let layout = PortChunk::parse(loaded.port.bytes())?;
        let sector_base = report
            .base
            .checked_add(u32::try_from(layout.sectors_offset).map_err(error)?)
            .ok_or_else(|| error("sector address overflow"))?;
        if global(0x802C8, 4)? != report.base + 8
            || global(0x80404, 4)? != sector_base
            || global(0x7E500, 4)? != report.sectors
            || global(0x7F70C, 4)? != report.portals
            || layout.sectors.len() != report.sectors as usize
            || layout.portals.len() != report.portals as usize
            || global(0x7E540, 4)? != sector_base + report.sectors * 12
        {
            return Err(error("PORT layout changed before transfer"));
        }
        // Pointer-to-index representation conversion, using each actual relocated word.
        // Sector stamps and all other consumed fields stay exactly as the payload holds them.
        for portal in 0..layout.portals.len() {
            for lane in 0..2 {
                let offset = 8 + portal * 32 + lane * 4;
                let bytes = port
                    .get_mut(offset..offset + 4)
                    .ok_or_else(|| error("portal word range"))?;
                let address = u32::from_le_bytes(bytes.as_ref().try_into().map_err(error)?);
                let delta = address
                    .checked_sub(sector_base)
                    .ok_or_else(|| error("portal sector address"))?;
                if delta % 12 != 0 || delta / 12 >= report.sectors {
                    return Err(error("portal sector pointer outside actual allocation"));
                }
                bytes.copy_from_slice(&(delta / 12).to_le_bytes());
            }
        }
        let mut visibility = Visibility::new(&port, &dpsx, parsed, &BTreeMap::new())?;
        let cells = visibility.cell_count;
        let zones = loaded.port.zones_allocation();
        match zones {
            Some((zones_base, bytes)) => {
                if bytes != cells || global(0x7E4C8, 4)? != zones_base {
                    return Err(error("zone selector differs from actual native allocation"));
                }
                visibility.zones = data(zones_base, cells)?.into();
            }
            None if report.sectors == 0 => visibility.zones = crate::visibility::Zones::Absent,
            None => return Err(error("nonempty PORT has no zone allocation")),
        }
        visibility.screen = global(0x80230, 4)? as i32;
        visibility.range = global(0x7E4CC, 4)? as i32;
        if global(0x7E0F8, 4)? != dpsx_base + visibility.environment {
            return Err(error("environment pointer changed before transfer"));
        }
        visibility.stamp_owner = std::cell::RefCell::new(PortStampOwner::Native(
            visibility
                .port
                .sectors
                .iter()
                .map(|s| s.file_stamp)
                .collect(),
        ));
        let mark_base = global(0x80354, 4)?;
        let mark_len = cells
            .checked_mul(2)
            .ok_or_else(|| error("mark byte count"))?;
        if loaded.geometry.marks_allocation() != Some((mark_base, mark_len)) {
            return Err(error("mark selector differs from actual native allocation"));
        }
        let marks = data(mark_base, mark_len)?;
        let cell_marks = marks
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes(*b))
            .collect();
        let mut spans = vec![
            (dpsx_base, dpsx_len),
            (texture_base, texture_len),
            (report.base, port_len),
            (mark_base, mark_len),
        ];
        if let Some(zone) = zones {
            spans.insert(3, zone);
        }
        Ok(Self {
            dpsx,
            decoded,
            visibility,
            materials,
            cell_marks,
            textures,
            spans,
        })
    }
}

fn decode_loaded(
    dpsx: &[u8],
    source: &[u8],
    parsed: &hp2_potter_static_world::dpsx::DpsxWorld,
) -> Result<hp2_potter_static_world::dpsx::DpsxWorld, ActorError> {
    // The existing parser walks file-relative pointer encodings. Only those already
    // validated relocation lanes are normalized for this host decode; every other byte
    // comes from the executed loader. The actual DPSX owner above is never changed.
    let mut normalized = dpsx.to_vec();
    for &offset in parsed.relocations.keys() {
        let at = offset as usize;
        let original = source
            .get(at..at + 4)
            .ok_or_else(|| error("source relocation range"))?;
        normalized
            .get_mut(at..at + 4)
            .ok_or_else(|| error("normalized relocation range"))?
            .copy_from_slice(original);
    }
    let mut decoded = hp2_potter_static_world::dpsx::DpsxWorld::parse(&normalized)?;
    if decoded.relocations != parsed.relocations
        || decoded.world_header != parsed.world_header
        || decoded.word_lists != parsed.word_lists
    {
        return Err(error("loaded geometry layout changed before transfer"));
    }
    decoded.world_header_bytes = dpsx
        .get(parsed.world_header..parsed.world_header + 0x98)
        .ok_or_else(|| error("loaded world header range"))?
        .to_vec();
    Ok(decoded)
}

#[cfg(test)]
#[path = "resources_tests.rs"]
mod tests;
