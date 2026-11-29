//! Source `116D0..11968`: red/green table quantization for the outgoing storybook picture.
//! Blue is deliberately absent. Aliases are revisited in table order when building the CLUT.
use crate::ActorError;
/// Completed11668 observation, emitted only after both original allocations were released.
/// The pixels are the actual StoreImage result and never supply production state.
#[derive(Clone, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Report {
    /// Original shown rectangle returned by5F130.
    pub rectangle: [u16; 4],
    /// Actual shown VRAM pixels before conversion.
    pub pixels: Vec<u16>,
    /// Converted eight-bit pixel indices.
    pub indices: Vec<u8>,
    /// Actual established CLUT entries, retaining untouched slots as unknown.
    pub clut: Vec<Option<u16>>,
    /// Original allocator calls and completed rollback operations, in execution order.
    pub allocations: Vec<crate::sound_init::SoundAllocatorEvent>,
}
fn error() -> ActorError {
    ActorError::Range("11668 transition image table range".into())
}
/// Converted 8-bit image and the halfwords actually established on the source stack.
pub struct Image {
    /// One index per original pixel.
    pub indices: Vec<u8>,
    /// Unused stack palette slots remain unknown, rather than becoming black.
    pub clut: [Option<u16>; 256],
}
fn slot(r: i32, g: i32) -> Option<usize> {
    if (0..32).contains(&r) && (0..32).contains(&g) {
        Some((r * 32 + g) as usize)
    } else {
        None
    }
}
/// Executes the source table loops. `neighbors` is the original 48 signed pairs at `7CB98`.
/// The finite square fallback is searched in increasing radius, red first, then green.
pub fn convert(pixels: &[u16], neighbors: &[[i8; 2]]) -> Result<Image, ActorError> {
    if pixels.is_empty() || neighbors.len() != 48 {
        return Err(error());
    }
    let mut table = [(0u16, false); 1024];
    let mut count = 0u16;
    for pixel in pixels {
        let r = i32::from(pixel & 31);
        let g = i32::from((pixel >> 5) & 31);
        let at = slot(r, g).ok_or_else(error)?;
        if table.get(at).ok_or_else(error)?.1 {
            continue;
        }
        if count < 256 {
            *table.get_mut(at).ok_or_else(error)? = (count, true);
            count += 1;
            continue;
        }
        let mut found = None;
        for &[dr, dg] in neighbors {
            if let Some(i) = slot(r + i32::from(dr), g + i32::from(dg)) {
                let entry = *table.get(i).ok_or_else(error)?;
                if entry.1 {
                    found = Some(entry.0);
                    break;
                }
            }
        }
        if found.is_none() {
            'search: for radius in 1..16 {
                for dr in -radius..=radius {
                    for dg in -radius..=radius {
                        if let Some(i) = slot(r + dr, g + dg) {
                            let entry = *table.get(i).ok_or_else(error)?;
                            if entry.1 {
                                found = Some(entry.0);
                                break 'search;
                            }
                        }
                    }
                }
            }
        }
        if let Some(index) = found {
            *table.get_mut(at).ok_or_else(error)? = (index, true);
        }
    }
    let mut indices = Vec::with_capacity(pixels.len());
    for pixel in pixels {
        let at = usize::from(pixel & 31) * 32 + usize::from((pixel >> 5) & 31);
        indices.push(table.get(at).ok_or_else(error)?.0 as u8);
    }
    let mut clut = [None; 256];
    for r in 0..32u16 {
        for g in 0..32u16 {
            let &(index, used) = table
                .get(usize::from(r) * 32 + usize::from(g))
                .ok_or_else(error)?;
            if used && index < 256 {
                *clut.get_mut(usize::from(index)).ok_or_else(error)? = Some(0x8000 | r | (g << 5));
            }
        }
    }
    Ok(Image { indices, clut })
}
#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    #[test]
    fn source_indices_ignore_blue_and_palette_uses_red_green() {
        // First encounters: (1,2)->0, (4,3)->1, (0,0)->2. Blue aliases index 0.
        let image = convert(&[0x41, 0x64, 0x7C41, 0], &[[0, 0]; 48]).unwrap();
        assert_eq!(image.indices, [0, 1, 0, 2]);
        assert_eq!(
            &image.clut[..4],
            &[Some(0x8041), Some(0x8064), Some(0x8000), None]
        );
    }
    #[test]
    fn source_limit_256_alias_overwrites_palette_in_table_order() {
        // Fill r=0..7, all g, in encounter order. The 257th color (8,0) aliases (7,0)
        // through the first signed pair; final CLUT scan overwrites index 224 with (8,0).
        let mut pixels: Vec<u16> = (0..8)
            .flat_map(|r| (0..32).map(move |g| r | (g << 5)))
            .collect();
        pixels.push(8);
        let mut neighbors = [[0, 0]; 48];
        neighbors[0] = [-1, 0];
        let image = convert(&pixels, &neighbors).unwrap();
        assert_eq!(image.indices[256], 224);
        assert_eq!(image.clut[224], Some(0x8008));
        assert_eq!(image.clut.iter().flatten().count(), 256);
        assert!(convert(&[], &neighbors).is_err());
        assert!(convert(&[0], &[]).is_err());
    }
}
