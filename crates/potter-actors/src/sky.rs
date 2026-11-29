//! The original environment model pass `4BAB4..4C30C`.
//!
//! Constructors `4C340` prepare both packet buffers on the actual scalar owner. The simulation
//! refreshes their colors once per source draw; presentation only projects the captured templates.
use crate::{ActorError, render::Assets, value::Ptr, world::World};
use hp2_potter_static_world::draw::{
    Matrix, Packet, Screen, element_matrices, element_translation,
};
use hp2_potter_static_world::gte::Gte;

fn error(message: &str) -> ActorError {
    ActorError::Range(format!("source sky: {message}"))
}

fn model(world: &World) -> Result<Option<(u32, u32)>, ActorError> {
    let environment = match world.resolve(world.engine.words.read(0x28DF0, 0x7E0F8, 4)?)? {
        Ptr::Dpsx(offset) => offset,
        _ => return Err(error("environment owner is not DPSX")),
    };
    match world.dpsx_ptr(environment.wrapping_add(0x24))? {
        None => Ok(None),
        Some(Ptr::Dpsx(header)) => Ok(Some((environment, header))),
        _ => Err(error("environment model is not DPSX")),
    }
}

/// Immutable source templates for one completed native draw and resource lifetime.
#[derive(Clone, Debug, hp2_checkpoint::Snapshot)]
pub struct Frame {
    owner: crate::startup_lifecycle::WorldIdentity,
    /// The environment record in the current DPSX.
    pub environment: u32,
    /// The selected model header in the same resource.
    pub model: u32,
    /// Original yaw plus the simulation's20.12 rotation property.
    pub yaw: i32,
    /// Original vertical displacement, including source `-200h`.
    pub height: i32,
    /// Source packet buffer selected before the frame-end swap.
    pub packet_base: u32,
    /// Color/command followed by UV/CLUT/page words, in face order.
    pub templates: Vec<Vec<u32>>,
}

/// Runs the source color-refresh prefix, and captures actual constructor-produced packet fields.
/// Repeated presentation never calls this routine and cannot consume the two-buffer countdown.
pub fn advance(world: &mut World, assets: &Assets) -> Result<Option<Frame>, ActorError> {
    let Some((environment, header)) = model(world)? else {
        return Ok(None);
    };
    let mesh = assets
        .meshes
        .get(&header)
        .ok_or_else(|| error("model header"))?;
    let globals = &mut world.engine.words;
    let buffer = globals.read(0x4BAD0, 0x7DB50, 4)?;
    if buffer > 1 {
        return Err(error("packet buffer index"));
    }
    let base = globals.read(0x4BB04, 0x7F3F4 + buffer * 4, 4)?;
    let mut changed = false;
    for (prior_pc, prior, current_pc, current) in [
        (0x4BB6C, 0x8033C, 0x4BB74, 0x80338),
        (0x4BB88, 0x80344, 0x4BB90, 0x80340),
        (0x4BBA4, 0x7F3E4, 0x4BBAC, 0x7F3E0),
    ] {
        let prior = globals.read(prior_pc, prior, 4)?;
        if prior != globals.read(current_pc, current, 4)? {
            changed = true;
            break;
        }
    }
    if changed {
        let colors = [
            globals.read(0x4BBC0, 0x80338, 4)?,
            globals.read(0x4BBC8, 0x80340, 4)?,
            globals.read(0x4BBD0, 0x7F3E0, 4)?,
        ];
        globals.write(0x4BBDC, 0x7F284, 4, 2)?;
        for (value, (pc, address)) in
            colors
                .into_iter()
                .zip([(0x4BBE4, 0x8033C), (0x4BBEC, 0x80344), (0x4BBF4, 0x7F3E4)])
        {
            globals.write(pc, address, 4, value)?;
        }
    }
    let remaining = globals.read(0x4BBFC, 0x7F284, 4)?;
    if remaining != 0 {
        globals.write(0x4BC10, 0x7F284, 4, remaining.wrapping_sub(1))?;
        let r = (globals.read(0x4BC18, 0x80338, 4)? as i32 >> 12) as u32 & 255;
        let b = (globals.read(0x4BC28, 0x7F3E0, 4)? as i32 >> 12) as u32 & 255;
        let g = (globals.read(0x4BC38, 0x80340, 4)? as i32 >> 12) as u32 & 255;
        for (index, face) in mesh.faces.iter().enumerate() {
            let i = u32::try_from(index).map_err(|_| error("face count"))?;
            let command = if face.flags & 0x800 != 0 { 0x2C } else { 0x24 };
            let pc = if face.flags & 0x800 != 0 {
                0x4BCC4
            } else {
                0x4BCD0
            };
            globals.write(
                pc,
                base.wrapping_add(i.wrapping_mul(0x34)).wrapping_add(4),
                4,
                (command << 24) | (b << 16) | (g << 8) | r,
            )?;
        }
    }
    let mut templates = Vec::with_capacity(mesh.faces.len());
    for (index, face) in mesh.faces.iter().enumerate() {
        let i = u32::try_from(index).map_err(|_| error("face count"))?;
        let packet = base.wrapping_add(i.wrapping_mul(0x34));
        let mut template = vec![globals.read(0x4C10C, packet.wrapping_add(4), 4)?];
        for offset in [0xC, 0x14, 0x1C] {
            let width = if offset == 0x1C { 2 } else { 4 };
            template.push(globals.read(0x4C10C, packet.wrapping_add(offset), width)?);
        }
        if face.flags & 0x800 != 0 {
            template.push(globals.read(0x4C10C, packet.wrapping_add(0x24), 2)?);
        }
        templates.push(template);
    }
    let rotation = globals.read(0x4BD50, 0x803F8, 4)? as i32;
    Ok(Some(Frame {
        owner: world.lifecycle.identity(),
        environment,
        model: header,
        packet_base: base,
        templates,
        yaw: (world.dpsx_u32(environment.wrapping_add(0x28))? as i32)
            .wrapping_add((rotation >> 12) & 0xFFF),
        height: (world.dpsx_u32(environment.wrapping_add(0x2C))? as i32).wrapping_sub(0x200),
    }))
}

// The last RTPT overreads the tail of the model's SVECTOR array. Only the
// screen/clip entries for actual vertices feed the face loop at 4C10C.
fn complete_vertex_triple(
    world: &World,
    model: u32,
    count: usize,
    tail: &[[i16; 3]],
) -> Result<[[i16; 3]; 3], ActorError> {
    let Some(Ptr::Dpsx(vertices)) = world.dpsx_ptr(model.wrapping_add(0x4C))? else {
        return Err(error("model vertices are not DPSX"));
    };
    let count = u32::try_from(count).map_err(|_| error("vertex count"))?;
    let mut offset = vertices.wrapping_add(count.wrapping_mul(8));
    let mut triple = [[0; 3]; 3];
    for (i, out) in triple.iter_mut().enumerate() {
        if let Some(vertex) = tail.get(i) {
            *out = *vertex;
        } else {
            *out = [
                world.dpsx_i16(offset)?,
                world.dpsx_i16(offset.wrapping_add(2))?,
                world.dpsx_i16(offset.wrapping_add(4))?,
            ];
            offset = offset.wrapping_add(8);
        }
    }
    Ok(triple)
}

impl Frame {
    /// Projects the original model through the same camera as the other world passes.
    /// Source clipping rejects a face only when all its vertices share a clip bit; no back-face
    /// or modern near-plane pass is added. All packets link at source OT byte offset `FF8h`.
    pub fn draw(
        &self,
        world: &World,
        assets: &Assets,
        camera: &Matrix,
        eye: [i32; 3],
        screen: &Screen,
    ) -> Result<Vec<Packet>, ActorError> {
        if !self.owner.same_world(&world.lifecycle.identity()) {
            return Err(error("foreign or retired sky resource lifetime"));
        }
        if model(world)? != Some((self.environment, self.model)) {
            return Err(error("stale environment/model"));
        }
        let mesh = assets
            .meshes
            .get(&self.model)
            .ok_or_else(|| error("model header"))?;
        // 4BAC4/4BAC8 select scratchpad+0x100 for 32-bit screen coordinates;
        // 4BAE0 selects scratchpad+0x000 for one clip byte per projection.
        if mesh.vertices.is_empty()
            || mesh.vertices.len() > (0x400 - 0x100) / 4
            || mesh.faces.len() != self.templates.len()
        {
            return Err(error("unsupported model vertex/template count"));
        }
        let mut local = [0i16; 9];
        for (i, out) in local.iter_mut().enumerate() {
            let offset = u32::try_from(i * 2).map_err(|_| error("matrix offset"))?;
            *out = world.exe.i16_at(0x7D8F0 + offset)?;
        }
        let sine = (world.tables.sin(self.yaw) as i16).wrapping_mul(2);
        let cosine = (world.tables.cos(self.yaw) as i16).wrapping_mul(2);
        let [a, _, _, _, _, _, _, _, i] = &mut local;
        *a = cosine;
        *i = cosine;
        if let Some(v) = local.get_mut(2) {
            *v = sine.wrapping_neg();
        }
        if let Some(v) = local.get_mut(6) {
            *v = sine;
        }
        let [rotation, ..] = element_matrices(camera, &[local; 4]);
        let [x, y, z] = eye;
        let translation = element_translation(camera, [x, y.wrapping_add(self.height), z]);
        let mut gte = Gte {
            rt: rotation,
            tr: translation,
            ofx: screen.ofx,
            ofy: screen.ofy,
            h: screen.h,
            dqa: screen.dqa,
            dqb: screen.dqb,
            ..Gte::default()
        };
        let mut projected = Vec::with_capacity(mesh.vertices.len());
        for triple in mesh.vertices.chunks(3) {
            gte.v = match triple {
                [a, b, c] => [*a, *b, *c],
                tail => complete_vertex_triple(world, self.model, mesh.vertices.len(), tail)?,
            };
            gte.rtpt();
            let [_, z0, z1, z2] = gte.sz;
            for (sxy, depth) in gte.sxy.into_iter().zip([z0, z1, z2]).take(triple.len()) {
                let x = sxy & 0xFFFF;
                let y = sxy >> 16;
                let clip = (u32::from(depth < 512) << 4)
                    | (u32::from(x > 511) << (x >> 15))
                    | (u32::from(y > 383) << (2 + (y >> 15)));
                let scaled_y = ((sxy as i32 >> 17) + (sxy as i32 >> 19)) as u32;
                projected.push((x.wrapping_add(scaled_y << 16), clip));
            }
        }
        let mut packets = Vec::new();
        for (index, (face, template)) in mesh.faces.iter().zip(&self.templates).enumerate() {
            let n = if face.flags & 0x800 != 0 { 4 } else { 3 };
            let mut clip = 0x3F;
            let mut xy = Vec::with_capacity(n);
            for corner in face.corners.iter().take(n) {
                let &(point, flags) = projected
                    .get(usize::from(*corner))
                    .ok_or_else(|| error("face vertex"))?;
                xy.push(point);
                clip &= flags;
            }
            if clip != 0 {
                continue;
            }
            let (&command, uv) = template
                .split_first()
                .ok_or_else(|| error("empty template"))?;
            if uv.len() != n {
                return Err(error("template corners"));
            }
            let mut words = vec![(if n == 4 { 9 } else { 7 }) << 24, command];
            for (point, texture) in xy.into_iter().zip(uv) {
                words.extend([point, *texture]);
            }
            packets.push(Packet {
                bucket: 0x3FE,
                words,
                face: index,
            });
        }
        Ok(packets)
    }
}
