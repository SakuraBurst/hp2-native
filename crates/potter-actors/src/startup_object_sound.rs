//! Per-object sound service `3B7B0` and its primary/secondary list driver `3B954`.

use crate::ActorError;
use crate::effect_nodes::Store;
use crate::startup_sound_request::Scratch;
use crate::startup_sound_spatial::distance;
use crate::value::{Ptr, Value};
use crate::world::{ObjectEntry, World};

const CURRENT_ZONE: u32 = 0x0007_F280;
const SECONDARY_HEAD: u32 = 0x0007_DCC0;
const EXACT_FLAGS: u32 = 0x0001_8000;

/// Completed mutations of the object/request owners or events of the logical sound service.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// A completed raw object or shared request store.
    Store(Store),
    /// An event reported by the actual native sound owner.
    Sound(crate::startup_native_sound::Event),
}

/// Logical helpers called by `3B7B0` after their source gates.
pub trait Service {
    /// Executes `527E8`, returning the auxiliary zone mask or zero for its null/sentinel gates.
    fn zone_mask(&mut self, world: &World) -> Result<u32, ActorError>;

    /// Executes `52CF0(driver, bank)` on the retained native sound owner.
    fn release(
        &mut self,
        world: &mut World,
        driver: u8,
        bank: u32,
        observer: &mut dyn FnMut(Event),
    ) -> Result<(), ActorError>;

    /// Executes `52D24(driver, 0x0007F7B8)` and returns its full signed word.
    fn adjust(
        &mut self,
        world: &mut World,
        driver: u8,
        observer: &mut dyn FnMut(Event),
    ) -> Result<i32, ActorError>;
}

/// Explicit boundary for an outer frame without its logical sound service.
#[derive(Clone, Copy, Debug, Default)]
pub struct MissingService;

impl Service for MissingService {
    fn zone_mask(&mut self, _world: &World) -> Result<u32, ActorError> {
        Err(ActorError::Unsupported {
            what: "startup object sound helper fn_000527E8".into(),
            site: None,
        })
    }

    fn release(
        &mut self,
        _world: &mut World,
        _driver: u8,
        _bank: u32,
        _observer: &mut dyn FnMut(Event),
    ) -> Result<(), ActorError> {
        Err(ActorError::Unsupported {
            what: "startup object sound helper fn_00052CF0".into(),
            site: None,
        })
    }

    fn adjust(
        &mut self,
        _world: &mut World,
        _driver: u8,
        _observer: &mut dyn FnMut(Event),
    ) -> Result<i32, ActorError> {
        Err(ActorError::Unsupported {
            what: "startup object sound helper fn_00052D24".into(),
            site: None,
        })
    }
}

fn object_value(world: &World, object: usize, offset: u32) -> Result<Value, ActorError> {
    match world.objects.get(object) {
        Some(ObjectEntry::Ported(actor)) => world.actor(*actor)?.obj.value(offset),
        Some(ObjectEntry::Static(block)) => block.value(offset),
        _ => Err(ActorError::Range(format!(
            "startup object sound object {object}"
        ))),
    }
}

fn object_word(world: &World, object: usize, offset: u32) -> Result<u32, ActorError> {
    world.guest_word(object_value(world, object, offset)?)
}

fn object_byte(world: &World, object: usize, offset: u32) -> Result<u8, ActorError> {
    match world.objects.get(object) {
        Some(ObjectEntry::Ported(actor)) => world.actor(*actor)?.obj.u8(offset),
        Some(ObjectEntry::Static(block)) => block.u8(offset),
        _ => Err(ActorError::Range(format!(
            "startup object sound byte of object {object}"
        ))),
    }
}

fn store_object(
    world: &mut World,
    object: usize,
    pc: u32,
    offset: u32,
    value: u32,
    observer: &mut dyn FnMut(Event),
) -> Result<(), ActorError> {
    let address = world
        .guest_word(Value::Ptr(Ptr::Object(object)))?
        .wrapping_add(offset);
    match world.objects.get_mut(object) {
        Some(ObjectEntry::Ported(actor)) => {
            let actor = *actor;
            world.actor_mut(actor)?.obj.set_u32(offset, value)?;
        }
        Some(ObjectEntry::Static(block)) => block.set_u32(offset, value)?,
        _ => {
            return Err(ActorError::Range(format!(
                "startup object sound store to object {object}"
            )));
        }
    }
    observer(Event::Store(Store {
        pc,
        address,
        width: 4,
        value,
    }));
    Ok(())
}

fn write_request(
    request: &mut Scratch,
    pc: u32,
    offset: u32,
    value: u32,
    observer: &mut dyn FnMut(Event),
) -> Result<(), ActorError> {
    request.write_word(pc, offset, value, |store| {
        observer(Event::Store(store));
    })
}

fn write_request_half(
    request: &mut Scratch,
    pc: u32,
    offset: u32,
    value: u16,
    observer: &mut dyn FnMut(Event),
) -> Result<(), ActorError> {
    request.write_half(pc, offset, value, |store| {
        observer(Event::Store(store));
    })
}

fn scaled(value: u32, factor: u32) -> u32 {
    ((value as i32).wrapping_mul(factor as i32) >> 10) as u32
}

pub(crate) fn apply_52f64(
    request: &mut Scratch,
    distance: u32,
    direction: u32,
    observer: &mut dyn FnMut(Event),
) -> Result<(), ActorError> {
    let far = request.word(0x24)?;
    if far < distance {
        write_request(request, 0x0005_2F78, 0x18, 0, observer)?;
        write_request(request, 0x0005_2F80, 0x14, 0, observer)?;
    } else {
        let near = request.word(0x20)?;
        let (volume, pc) = if distance < near {
            (127, 0x0005_2FC8)
        } else {
            let span = far.wrapping_sub(near);
            let remaining = far.wrapping_sub(distance);
            let numerator = remaining.wrapping_shl(7).wrapping_sub(remaining);
            match numerator.checked_div(span) {
                Some(volume) => (volume, 0x0005_2FC4),
                None => (127, 0x0005_2FC8),
            }
        };
        write_request(request, pc, 0x18, volume, observer)?;
        write_request(request, 0x0005_2FCC, 0x14, volume, observer)?;
    }

    if direction == 0 {
        return Ok(());
    }
    match (direction as i32) >> 10 {
        0 => {
            let base = request.word(0x18)?;
            let value = scaled(base, 0x400u32.wrapping_sub(direction));
            write_request(request, 0x0005_3024, 0x18, value, observer)?;
        }
        1 => {
            let base = request.word(0x18)?;
            let opposite = request.word(0x14)?.wrapping_neg();
            write_request(request, 0x0005_3044, 0x14, opposite, observer)?;
            let value = scaled(base, direction.wrapping_sub(0x400));
            write_request(request, 0x0005_3024, 0x18, value, observer)?;
        }
        2 => {
            let base = request.word(0x14)?;
            let opposite = request.word(0x18)?.wrapping_neg();
            write_request(request, 0x0005_3064, 0x18, opposite, observer)?;
            let value = scaled(base, 0xC00u32.wrapping_sub(direction));
            write_request(request, 0x0005_307C, 0x14, value, observer)?;
        }
        _ => {
            let base = request.word(0x14)?;
            let value = scaled(base, direction.wrapping_sub(0xC00));
            write_request(request, 0x0005_307C, 0x14, value, observer)?;
        }
    }
    Ok(())
}

/// Executes `3B7B0` for one actual static or ported World object.
///
/// Object fields are reread at their source consumers. In particular, the adjust result is stored
/// to `+0xB8` before its branch, and each `+0xBC` clear follows a successful release. Earlier
/// completed request and service effects remain committed when a later read or helper fails.
pub fn execute_object(
    world: &mut World,
    object: usize,
    service: &mut dyn Service,
    observer: &mut dyn FnMut(Event),
) -> Result<(), ActorError> {
    if object_word(world, object, 0xBC)? == 0 {
        return Ok(());
    }
    if object_word(world, object, 0xA0)? & 0x0080_0000 != 0 {
        let available = service.zone_mask(world)?;
        let current = 1u32.wrapping_shl(world.engine.word(CURRENT_ZONE)?);
        if available != current {
            let driver = object_byte(world, object, 0xAF)?;
            let bank = object_word(world, object, 0xBC)?;
            service.release(world, driver, bank, observer)?;
            store_object(world, object, 0x0003_B814, 0xBC, 0, observer)?;
            store_object(world, object, 0x0003_B818, 0xB8, 0, observer)?;
        }
    }
    if object_word(world, object, 0xB8)? == 0 {
        return Ok(());
    }

    write_request(&mut world.engine.sound_request, 0x0003_B830, 0, 2, observer)?;
    let bank = object_word(world, object, 0xBC)?;
    write_request_half(
        &mut world.engine.sound_request,
        0x0003_B840,
        0x0E,
        u16::MAX,
        observer,
    )?;
    write_request(
        &mut world.engine.sound_request,
        0x0003_B848,
        8,
        bank,
        observer,
    )?;
    let near = object_word(world, object, 0xB0)?;
    write_request(
        &mut world.engine.sound_request,
        0x0003_B854,
        0x20,
        near,
        observer,
    )?;
    let far = object_word(world, object, 0xB4)?;
    write_request(
        &mut world.engine.sound_request,
        0x0003_B864,
        0x24,
        far,
        observer,
    )?;

    if object_word(world, object, 0xA0)? & EXACT_FLAGS == EXACT_FLAGS {
        write_request(
            &mut world.engine.sound_request,
            0x0003_B884,
            0x18,
            0,
            observer,
        )?;
        write_request(
            &mut world.engine.sound_request,
            0x0003_B88C,
            0x14,
            0,
            observer,
        )?;
        write_request(
            &mut world.engine.sound_request,
            0x0003_B8F8,
            0,
            0x8000_0002,
            observer,
        )?;
    } else {
        let position = [
            object_word(world, object, 0x34)? as i32,
            object_word(world, object, 0x38)? as i32,
            object_word(world, object, 0x3C)? as i32,
        ];
        let report = distance(
            &world.tables,
            position,
            world.engine.camera_eye,
            world.engine.camera_angles[1] as i16,
            true,
            true,
        )?;
        let measured = report.distance.ok_or_else(|| {
            ActorError::Range("startup object sound distance output at 3B8A4".into())
        })? as u32;
        let direction = report.direction.ok_or_else(|| {
            ActorError::Range("startup object sound direction output at 3B8BC".into())
        })? as u32;
        if measured < object_word(world, object, 0xB4)? {
            apply_52f64(
                &mut world.engine.sound_request,
                measured,
                direction,
                observer,
            )?;
        } else {
            let flags = world.engine.sound_request.word(0)?;
            write_request(
                &mut world.engine.sound_request,
                0x0003_B8E4,
                0x18,
                0,
                observer,
            )?;
            write_request(
                &mut world.engine.sound_request,
                0x0003_B8EC,
                0x14,
                0,
                observer,
            )?;
            write_request(
                &mut world.engine.sound_request,
                0x0003_B8F8,
                0,
                flags | 0x8000_0000,
                observer,
            )?;
        }
    }

    let driver = object_byte(world, object, 0xAF)?;
    let result = service.adjust(world, driver, observer)?;
    store_object(world, object, 0x0003_B914, 0xB8, result as u32, observer)?;
    if result != 0 || object_word(world, object, 0xA0)? & EXACT_FLAGS != EXACT_FLAGS {
        return Ok(());
    }
    let driver = object_byte(world, object, 0xAF)?;
    let bank = object_word(world, object, 0xBC)?;
    service.release(world, driver, bank, observer)?;
    store_object(world, object, 0x0003_B940, 0xBC, 0, observer)
}

fn successor(world: &World, object: usize) -> Result<Option<usize>, ActorError> {
    match object_value(world, object, 0x0C)? {
        Value::Int(0) => Ok(None),
        value => match world.as_ptr(value, "startup object sound successor")? {
            Ptr::Object(next) => Ok(Some(next)),
            pointer => Err(ActorError::Kind(format!(
                "startup object sound successor {pointer:?}"
            ))),
        },
    }
}

fn execute_list(
    world: &mut World,
    mut next: Option<usize>,
    service: &mut dyn Service,
    observer: &mut dyn FnMut(Event),
) -> Result<(), ActorError> {
    let mut seen = std::collections::BTreeSet::new();
    while let Some(object) = next {
        if !seen.insert(object) {
            return Err(ActorError::Range(
                "startup object sound cyclic object list".into(),
            ));
        }
        execute_object(world, object, service, observer)?;
        next = successor(world, object)?;
    }
    Ok(())
}

fn secondary_head(world: &World) -> Result<Option<usize>, ActorError> {
    let head = world.engine.word(SECONDARY_HEAD)?;
    if head == 0 {
        return Ok(None);
    }
    match world.resolve(head)? {
        Ptr::Object(object) => Ok(Some(object)),
        pointer => Err(ActorError::Kind(format!(
            "startup object sound secondary head {pointer:?}"
        ))),
    }
}

/// Executes `3B954`, reading the secondary head only after the completed primary pass and every
/// successor `+0xC` only after its object call. Null links are explicit; cycles are typed errors.
pub fn execute_lists(
    world: &mut World,
    service: &mut dyn Service,
    observer: &mut dyn FnMut(Event),
) -> Result<(), ActorError> {
    execute_lists_with_head(world, service, observer, secondary_head)
}

/// Runs the same source pass with the secondary head read from its actual pool owner.
/// The reader is invoked after the primary pass, and never requires a duplicate engine word.
pub fn execute_lists_with_head(
    world: &mut World,
    service: &mut dyn Service,
    observer: &mut dyn FnMut(Event),
    read_secondary: impl FnOnce(&World) -> Result<Option<usize>, ActorError>,
) -> Result<(), ActorError> {
    execute_list(world, world.first_object(), service, observer)?;
    let secondary = read_secondary(world)?;
    execute_list(world, secondary, service, observer)
}
