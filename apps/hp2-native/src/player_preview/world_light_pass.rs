//! Source world-color evaluation shared by presentation and the native undo writer.
use super::PlayerError;
use hp2_potter_actors::{
    natives::LightRequest,
    world::World,
    world_light::{
        ApplyInput, ColorWrite, Group, Orientation, Receiver, Request, Surface, WorldLight,
        WorldLightTables,
    },
};
use hp2_potter_static_world::selection::SelectionOutput;
use std::collections::BTreeMap;
pub(crate) struct Pass {
    pub overrides: BTreeMap<u32, u32>,
    pub undo: Vec<ColorWrite>,
}
pub(crate) fn evaluate(
    world: &World,
    selection: &SelectionOutput,
    requests: &[LightRequest],
    tables: &WorldLightTables,
    color_mode: i32,
) -> Result<Pass, PlayerError> {
    let mut out = BTreeMap::new();
    for sets in world
        .static_world
        .elements
        .iter()
        .filter_map(|e| e.colors.as_ref())
        .chain(
            world
                .static_world
                .extra_colors
                .iter()
                .filter_map(Option::as_ref),
        )
    {
        let start = u32::try_from(sets.range.start)
            .map_err(|_| PlayerError::Continuation("world color range start".into()))?;
        let end = u32::try_from(sets.range.end)
            .map_err(|_| PlayerError::Continuation("world color range end".into()))?;
        for (&offset, &value) in world.dpsx_state.range(start..end) {
            let index = (offset - start) as usize / 4;
            let original = sets
                .words
                .get(index)
                .ok_or_else(|| PlayerError::Continuation("world color range word".into()))?;
            if value != *original {
                out.insert(offset, value);
            }
        }
    }
    if requests.is_empty() {
        return Ok(Pass {
            overrides: out,
            undo: Vec::new(),
        });
    }
    let mut table = WorldLight::new();
    for request in requests {
        table.request(Request {
            owner: request.actor,
            position: request.position,
            variant: request.args[0],
            radius: request.args[1],
            strength: request.args[2],
        })?;
    }
    let bytes = &world.dpsx;
    if !bytes.len().is_multiple_of(4) {
        return Err(PlayerError::Continuation(
            "the DPSX length is not a whole number of color words".into(),
        ));
    }
    let mut colors: Vec<u32> = bytes
        .chunks_exact(4)
        .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
        .collect();
    let original = colors.clone();
    for (&offset, &value) in &out {
        if let Some(word) = colors.get_mut(offset as usize / 4) {
            *word = value;
        }
    }
    let items = &selection.items;
    let receivers = items
        .iter()
        .map(|item| {
            Ok(Receiver {
                group: i16::try_from(item.element)
                    .map_err(|_| PlayerError::Continuation("world-light receiver index".into()))?,
            })
        })
        .collect::<Result<Vec<_>, PlayerError>>()?;
    let elements = &world.static_world.elements;
    let mut groups = Vec::with_capacity(elements.len());
    let mut vertex_data = Vec::with_capacity(elements.len());
    for (index, element) in elements.iter().enumerate() {
        let flags = u16::from_le_bytes([element.record[2], element.record[3]]);
        groups.push(Group {
            center: element.position(),
            orientation: Orientation::from_group_flags(flags),
            surface: u32::try_from(index)
                .map_err(|_| PlayerError::Continuation("world-light surface index".into()))?,
        });
        let mesh = world
            .static_world
            .meshes
            .get(element.mesh as usize)
            .ok_or_else(|| PlayerError::Continuation("world-light mesh index".into()))?;
        vertex_data.push(
            mesh.vertices
                .iter()
                .map(|vertex| [vertex.x, vertex.y, vertex.z])
                .collect::<Vec<_>>(),
        );
    }
    let mut surfaces = Vec::with_capacity(elements.len());
    for (index, element) in elements.iter().enumerate() {
        let vertices = vertex_data
            .get(index)
            .ok_or_else(|| PlayerError::Continuation("world-light vertex storage".into()))?;
        let vertex_count = u32::try_from(vertices.len())
            .map_err(|_| PlayerError::Continuation("world-light vertex count".into()))?;
        let (color_word_offset, color_flags) =
            if let Some(sets) = &element.colors {
                let offset = sets.range.start.checked_div(4).ok_or_else(|| {
                    PlayerError::Continuation("world-light color alignment".into())
                })?;
                let flags_at =
                    sets.range.start.checked_add(7).ok_or_else(|| {
                        PlayerError::Continuation("world-light color flags".into())
                    })?;
                let color_flags = world.dpsx_u8(u32::try_from(flags_at).map_err(|_| {
                    PlayerError::Continuation("world-light color flag offset".into())
                })?)?;
                (offset, color_flags)
            } else if vertices.is_empty() {
                (0, 0)
            } else {
                return Err(PlayerError::Continuation(format!(
                    "world-light element {index} has vertices but no color stream"
                )));
            };
        surfaces.push(Surface {
            vertex_count,
            vertices,
            color_word_offset,
            color_flags,
        });
    }
    let input = ApplyInput {
        receivers: &receivers,
        groups: &groups,
        surfaces: &surfaces,
        color_mode,
    };
    let report = table.apply(tables, &input, &mut colors)?;
    table.clear();
    for (index, (before, after)) in original.into_iter().zip(colors).enumerate() {
        if before == after {
            continue;
        }
        let byte_offset = index
            .checked_mul(4)
            .and_then(|offset| u32::try_from(offset).ok())
            .ok_or_else(|| PlayerError::Continuation("world-light result offset".into()))?;
        out.insert(byte_offset, after);
    }
    Ok(Pass {
        overrides: out,
        undo: report.writes,
    })
}
