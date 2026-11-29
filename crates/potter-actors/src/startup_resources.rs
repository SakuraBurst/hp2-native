//! Checked resources for the native startup path, obtained through the original WAD walk.
//!
//! This container parses immutable inputs. It does not execute loader callbacks, allocate guest
//! memory, advance clocks, or imply that the loading-screen font cache has been populated.
use crate::ActorError;
use hp2_potter_static_world::{
    Archive, Executable, StaticWorld, WorldError, dpsx::DpsxWorld, tpsx::TexturePages, wad,
};

/// Immutable map inputs retained by the native startup coordinator.
/// All offsets and lengths come from the WAD's chunk headers; no reference read bundle is used.
pub struct Resources {
    /// Checked original executable tables and source bytes.
    pub executable: Executable,
    /// Decoded static world and original DPSX script bytes.
    pub scene: StaticWorld,
    /// Raw TPSX bytes for the original callback's scalar writer.
    pub tpsx: Vec<u8>,
    /// Sound descriptors and sample bytes consumed by native sound loading.
    pub spsx: Vec<u8>,
    /// Font chunk used to construct the single native glyph cache.
    pub unif: Vec<u8>,
    /// Localized script/resource descriptors consumed by `InitialResourceOwner`.
    pub lpsx: Vec<u8>,
    /// Portal resource and mutable stamp initialization input.
    pub port: Vec<u8>,
}
fn invalid(what: &str) -> ActorError {
    ActorError::Unsupported {
        what: format!("native startup resources: {what}"),
        site: None,
    }
}
impl Resources {
    /// Reads a level WAD with the original checked archive reader and resource-derived chunk sizes.
    /// Missing or repeated required chunks are unsupported; no arbitrary last-chunk selection is
    /// inferred. The caller supplies the level tuple and retains responsibility for guest loading.
    pub fn load<A: Archive>(
        archive: &mut A,
        executable: Executable,
        level: [u32; 3],
    ) -> Result<Self, ActorError> {
        let name =
            hp2_potter_static_world::level_wad_name(&executable, level[0], level[1], level[2])?;
        let base = archive
            .data_offset(&name)
            .map_err(|e| WorldError::Archive(e.to_string()))?;
        let chunks = wad::walk(archive, &name, base)?;
        for tag in [
            wad::TAG_TPSX,
            wad::TAG_SPSX,
            wad::TAG_UNIF,
            wad::TAG_LPSX,
            wad::TAG_DPSX,
            wad::TAG_PORT,
        ] {
            if chunks.chunks.iter().filter(|c| c.tag == tag).count() != 1 {
                return Err(invalid("required chunk missing or repeated"));
            }
        }
        let tpsx = chunks.read_chunk(archive, wad::TAG_TPSX)?;
        let textures = TexturePages::parse(&tpsx, &executable)?;
        let spsx = chunks.read_chunk(archive, wad::TAG_SPSX)?;
        let unif = chunks.read_chunk(archive, wad::TAG_UNIF)?;
        let lpsx = chunks.read_chunk(archive, wad::TAG_LPSX)?;
        let dpsx_bytes = chunks.read_chunk(archive, wad::TAG_DPSX)?;
        let world = DpsxWorld::parse(&dpsx_bytes)?;
        let port = chunks.read_chunk(archive, wad::TAG_PORT)?;
        let scene = StaticWorld {
            name,
            chunks,
            textures,
            world,
            dpsx_bytes,
        };
        Ok(Self {
            executable,
            scene,
            tpsx,
            spsx,
            unif,
            lpsx,
            port,
        })
    }
}
