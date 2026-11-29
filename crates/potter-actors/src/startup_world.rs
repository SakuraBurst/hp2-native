//! Materialization of the constructor owner into a resource-backed World.
//!
//! Scalar scene inputs outside the implemented reset remain explicit. In particular this factory
//! neither reconstructs preloader current memory nor populates VM globals from a reference image.
use crate::{
    ActorError,
    actor::Block,
    effects::Effects,
    frame_tail::TailState,
    initial_objects::{GuestObjectLayout, InitialState, InitialWorldInputs},
    interaction_state::InteractionState,
    lights::Lights,
    material::Materials,
    math::{Rand, Tables},
    startup_resources::Resources,
    visibility::Visibility,
    world::{Engine, GuestMap, Property98State, World},
};
use std::{collections::BTreeMap, rc::Rc};

/// Explicit state not produced by the resource parser or object constructors.
/// There is deliberately no default implementation that could silently invent reaching bytes.
pub struct Inputs {
    /// Actual scalar engine owner, including validity of its global bytes.
    pub engine: Engine,
    /// VM-global owner; use unknown bytes until a reaching source writer exists.
    pub vm_globals: Block,
    /// Incoming common LCG seed at the declared startup boundary.
    pub random_seed: u32,
    /// Legacy interaction boundary. The native path uses its retained LevelState owner.
    pub legacy_interaction: InteractionState,
    /// Property97–99 storage at the declared boundary.
    pub property_98: Property98State,
    /// Existing player selection, or absence until the actual script selects one.
    pub player: Option<usize>,
    /// Existing camera selection, or absence until the actual script selects one.
    pub camera: Option<usize>,
    /// Static renderer cell marks at the declared boundary.
    pub cell_marks: Vec<u16>,
    /// Frame-tail color selector at the declared boundary.
    pub frame_tail: TailState,
    /// Loaded DPSX allocation address.
    pub dpsx_base: u32,
    /// Original object-pool coordinates.
    pub object_layout: GuestObjectLayout,
    /// Explicit residual CPU transform input used by the source constructor.
    pub constructor_residue: InitialWorldInputs,
}
/// Bound result; constructor/frame owners remain available for the continuous native driver.
pub struct NativeWorld {
    /// Actual constructor, scheduler and lifecycle state.
    pub initial: InitialState,
    /// Actual object records and detached frame payload owner.
    pub world: World,
}
/// Consumes completed constructors and moves their single frame owner into a new World.
/// All resource validation occurs before detachment. No zeroed actor shells, fabricated links,
/// reference heap, or guest-coordinate-based identity shortcut is used.
pub fn materialize(
    resources: &Resources,
    mut initial: InitialState,
    inputs: Inputs,
) -> Result<NativeWorld, ActorError> {
    if inputs.cell_marks.len() != resources.scene.world.grid.cells.len() {
        return Err(ActorError::Range(
            "startup world cell-mark input length".into(),
        ));
    }
    let dpsx_len = u32::try_from(resources.scene.dpsx_bytes.len())
        .map_err(|_| ActorError::Range("startup DPSX length".into()))?;
    let visibility = Visibility::new(
        &resources.port,
        &resources.scene.dpsx_bytes,
        &resources.scene.world,
        &BTreeMap::new(),
    )?;
    visibility.install_native_port(&resources.port)?;
    let lights = Lights::new(&resources.scene.world)?;
    let materials = Materials::new(Rc::new(resources.scene.textures.records.clone()))?;
    let effects = Effects::from_dpsx_reset(&resources.scene.world)?;
    let tables = Tables::new(&resources.executable)?;
    let frames = initial
        .detach_frames()
        .map_err(|e| ActorError::Range(e.to_string()))?;
    let heap_base = frames
        .guest_base_address()
        .ok_or_else(|| ActorError::Range("startup frame owner has no guest base".into()))?;
    let mut world = World {
        lifecycle: Default::default(),
        dpsx: resources.scene.dpsx_bytes.clone(),
        relocations: resources.scene.world.relocations.clone(),
        dpsx_state: BTreeMap::new(),
        packet_spans: Vec::new(),
        tables,
        exe: resources.executable.clone(),
        objects: Vec::new(),
        object_order: Vec::new(),
        actors: Vec::new(),
        heap: Block::from_frame_blocks(frames, "native constructor frame owner"),
        vmg: inputs.vm_globals,
        rand: Rand {
            seed: inputs.random_seed,
        },
        engine: inputs.engine,
        interaction: inputs.legacy_interaction,
        progress_history: None,
        property_98: inputs.property_98,
        guest: GuestMap {
            dpsx_base: inputs.dpsx_base,
            dpsx_len,
            heap_base,
            objects: Vec::new(),
        },
        // This host sentinel is not a fabricated guest pointer: reads fail the checked actor lookup
        // until an actual selector writes the corresponding field.
        player: inputs.player.unwrap_or(usize::MAX),
        camera: inputs.camera.unwrap_or(usize::MAX),
        sound: Vec::new(),
        light_requests: Vec::new(),
        world_light_requested: false,
        record_requests: Vec::new(),
        effects: Some(effects),
        world_header: Some(resources.scene.world.world_header as u32),
        rng_input: None,
        rng_log: None,
        rng_actor: None,
        geometry: None,
        visibility: Rc::new(visibility),
        static_world: Rc::new(resources.scene.world.clone()),
        static_cell_marks: inputs.cell_marks,
        lights: Rc::new(lights),
        materials,
        pairs: Default::default(),
        frame_tail: inputs.frame_tail,
    };
    initial.install_initial_world(&mut world, inputs.object_layout, inputs.constructor_residue)?;
    Ok(NativeWorld { initial, world })
}
