//! Dialogue construction on the retained World, LPSX, font, request and sound owners.
use super::*;
use crate::startup_dialogue::{self as source, Call, Owner};

struct Adapter<'a> {
    world: &'a mut World,
    level: &'a mut LevelState,
    resources: Option<&'a InitialResourceOwner>,
    text: Option<&'a mut crate::startup_native_text::NativeText>,
    sound: Option<&'a mut crate::startup_native_sound::NativeSound>,
    vm: &'a OwnerKey,
    events: &'a mut Vec<InitialNative>,
    site: Site,
    observer: &'a mut dyn vm::Observer,
}
impl Adapter<'_> {
    fn table(&self) -> Result<&crate::initial_resource_call::ResourceTable, ActorError> {
        self.resources
            .ok_or_else(|| ActorError::Range("dialogue LPSX owner missing".into()))?
            .table()
            .map_err(|e| ActorError::Range(format!("dialogue LPSX: {e}")))
    }
    fn font(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.text
            .as_mut()
            .ok_or_else(|| ActorError::Range("dialogue font owner missing".into()))?
            .read_bound_font_scalar(self.world, self.vm, pc, address, width)
    }
    fn state(&mut self) -> crate::startup_ui_owner::State<'_> {
        crate::startup_ui_owner::State {
            engine: &mut self.world.engine,
            level: self.level,
            vm_globals: &mut self.world.vmg,
            history: self.world.progress_history.as_mut(),
        }
    }
}
impl Owner for Adapter<'_> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        if matches!(pc, 0x584A4 | 0x58A60) {
            return self
                .world
                .exe
                .bytes_at(address, 1)?
                .first()
                .copied()
                .ok_or_else(|| ActorError::Range("dialogue executable byte".into()));
        }
        if matches!(pc, 0x589A8 | 0x589DC) {
            return self.font(pc, address, 1).map(|v| v as u8);
        }
        self.state().read(pc, address, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        if matches!(
            pc,
            0x5885C
                | 0x58490
                | 0x588B0
                | 0x588D0
                | 0x588D4
                | 0x58904
                | 0x58920
                | 0x5898C
                | 0x589F0
                | 0x58A5C
                | 0x58A94
                | 0x58AD0
        ) {
            for entry in self.table()?.entries() {
                if let Some(offset) = address
                    .checked_sub(entry.record_pointer)
                    .filter(|o| o & 1 == 0)
                {
                    if offset == 0 {
                        return Ok(entry.record.tag);
                    }
                    if let Some(&v) = entry.record.halfwords.get((offset / 2 - 1) as usize) {
                        return Ok(v);
                    }
                }
            }
            return Err(ActorError::Range(format!(
                "dialogue resource halfword at {pc:#x}/{address:#x}"
            )));
        }
        self.state().read(pc, address, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        if pc == 0x58800 {
            return self.table().map(|t| t.base());
        }
        if pc == 0x58830 {
            let table = self.table()?;
            let offset = address.wrapping_sub(table.base());
            if offset & 3 == 0
                && let Some(entry) = table.entries().get((offset / 4) as usize)
            {
                return Ok(entry.record_pointer);
            }
            return Err(ActorError::Range(format!(
                "dialogue resource entry at {pc:#x}/{address:#x}"
            )));
        }
        if matches!(pc, 0x589A0 | 0x589D0) {
            return self.font(pc, address, 4);
        }
        self.state().read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        let site = self.site;
        if (0x7F7B8..0x7F7E8).contains(&address) {
            let request = &mut self.world.engine.sound_request;
            return match width {
                2 => request.write_half(pc, address - 0x7F7B8, value as u16, |s| {
                    self.observer.store(site.actor, site, s)
                }),
                4 => request.write_word(pc, address - 0x7F7B8, value, |s| {
                    self.observer.store(site.actor, site, s)
                }),
                _ => Err(ActorError::Range("dialogue request store width".into())),
            };
        }
        crate::startup_ui_owner::State {
            engine: &mut self.world.engine,
            level: self.level,
            vm_globals: &mut self.world.vmg,
            history: self.world.progress_history.as_mut(),
        }
        .write(pc, address, width, value, |s| {
            self.observer.store(site.actor, site, s)
        })
    }
    fn call(&mut self, pc: u32, call: Call) -> Result<u32, ActorError> {
        let sound = self
            .sound
            .as_mut()
            .ok_or_else(|| ActorError::Range(format!("dialogue sound owner missing at {pc:#x}")))?;
        sound.check_binding(self.world, self.vm)?;
        match call {
            Call::CursorPrepare | Call::CursorStart | Call::AuxiliaryStore { .. } => {
                Err(ActorError::Unsupported {
                    what: "cursor sound belongs to the dialogue update owner".into(),
                    site: Some(self.site),
                })
            }
            Call::Group => crate::startup_sound_start::Service::construct_group(
                *sound,
                self.world,
                1,
                1,
                self.site,
                self.observer,
            ),
            Call::Prepare { selector, number } => {
                crate::startup_sound_start::Service::prepare_resource(
                    *sound,
                    self.world,
                    selector,
                    number,
                    self.site,
                    self.observer,
                )
            }
            Call::Start => crate::startup_sound_start::Service::start(
                *sound,
                self.world,
                1,
                self.site,
                self.observer,
            )
            .map(|v| v as u32),
            Call::Query => crate::startup_sound_status::Service::query(
                *sound,
                self.world,
                1,
                self.site,
                self.observer,
            )
            .map(u32::from),
            Call::Stop => sound.stop_dialogue(self.world, self.site, self.observer),
            Call::Adjust => crate::startup_sound_adjust::Service::adjust(
                *sound,
                self.world,
                1,
                self.site,
                self.observer,
            )
            .map(|()| 0),
        }
    }
    fn parser_count(&mut self, pc: u32, count: u32) {
        let event = InitialNative::ResourceParserCount {
            pc: self.site.pc,
            source_pc: pc,
            value: count,
        };
        self.events.push(event);
        self.observer.native(self.world, self.site.actor, &event);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn property136(
    sound: Option<&mut crate::startup_native_sound::NativeSound>,
    vm: &OwnerKey,
    events: &mut Vec<InitialNative>,
    world: &mut World,
    level: &mut LevelState,
    context: NativeContext<'_>,
) -> Result<i32, ActorError> {
    let NativeContext {
        actor,
        site,
        observer,
    } = context;
    let mut adapter = Adapter {
        world,
        level,
        resources: None,
        text: None,
        sound,
        vm,
        events,
        site,
        observer,
    };
    let mut result = (0u32, 0x42A40, 0x42F7C);
    for (base, active_pc, slot_pc, store_pc) in [
        (
            crate::ui_contexts::SECOND_CONTEXT,
            0x4299C,
            0x429B0,
            0x429D8,
        ),
        (crate::ui_contexts::FIRST_CONTEXT, 0x429EC, 0x42A00, 0x42A28),
    ] {
        if adapter.read8(active_pc, base)? == 0 {
            continue;
        }
        result = if (adapter.read32(slot_pc, base + 0x5B4)? as i32) < 0 {
            (0x1000, 0x42F70, 0x42F7C)
        } else {
            (source::status_58734(&mut adapter, base)?, store_pc, 0x42FC0)
        };
        break;
    }
    let (value, store_pc, sp_pc) = result;
    let sp = adapter.world.actor(actor)?.sp;
    let frame = adapter.world.actor(actor)?.frame;
    let pointer = Ptr::Heap(frame.wrapping_add(sp.wrapping_mul(4)));
    let address = adapter.world.guest_address(pointer)?;
    adapter.world.store(pointer, Value::Int(value as i32))?;
    adapter.observer.store(
        actor,
        site,
        Store {
            pc: store_pc,
            address,
            width: 4,
            value,
        },
    );
    resource_stack_pointer(
        adapter.world,
        site,
        sp.wrapping_add(1),
        sp_pc,
        adapter.observer,
    )?;
    Ok(value as i32)
}

pub(super) fn close_second(
    sound: Option<&mut crate::startup_native_sound::NativeSound>,
    vm: &OwnerKey,
    events: &mut Vec<InitialNative>,
    world: &mut World,
    level: &mut LevelState,
    context: NativeContext<'_>,
) -> Result<(), ActorError> {
    let mut adapter = Adapter {
        world,
        level,
        resources: None,
        text: None,
        sound,
        vm,
        events,
        site: context.site,
        observer: context.observer,
    };
    let base = crate::ui_contexts::SECOND_CONTEXT;
    adapter.write(0x58F80, base, 1, 0)?;
    if source::status_58734(&mut adapter, base)? != 0 {
        source::stop_584e8(&mut adapter, base)?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn execute(
    resources: Option<&InitialResourceOwner>,
    text: Option<&mut crate::startup_native_text::NativeText>,
    sound: Option<&mut crate::startup_native_sound::NativeSound>,
    vm: &OwnerKey,
    events: &mut Vec<InitialNative>,
    world: &mut World,
    level: &mut LevelState,
    context: NativeContext<'_>,
) -> Result<InitialNative, ActorError> {
    let NativeContext {
        actor,
        site,
        observer,
    } = context;
    let op = site.word & 0xFFFF;
    let (operand, index) = if matches!(op, 0xF2 | 0x107) {
        let cursor = world.actor(actor)?.obj.value(0)?;
        let Ptr::Dpsx(offset) = world.as_ptr(cursor, "inline dialogue cursor")? else {
            return Err(ActorError::Kind(
                "inline dialogue cursor outside DPSX".into(),
            ));
        };
        let inline = world.dpsx_u32(offset)?;
        let next = offset.wrapping_add(4);
        let address = world.guest_address(Ptr::Object(world.actor(actor)?.object))?;
        let value = world.guest_address(Ptr::Dpsx(next))?;
        world
            .actor_mut(actor)?
            .obj
            .set_value(0, Value::Ptr(Ptr::Dpsx(next)))?;
        observer.store(
            actor,
            site,
            Store {
                pc: if op == 0xF2 { 0x58CEC } else { 0x58DF4 },
                address,
                width: 4,
                value,
            },
        );
        (inline, inline)
    } else {
        let sp = world.actor(actor)?.sp.wrapping_sub(1);
        resource_stack_pointer(
            world,
            site,
            sp,
            match op {
                0x167 => 0x58E74,
                0x1DF => 0x58D30,
                _ => 0x58D90,
            },
            observer,
        )?;
        let frame = world.actor(actor)?.frame;
        let value = world.load(Ptr::Heap(frame.wrapping_add(sp.wrapping_mul(4))))?;
        let operand = world.guest_word(value)?;
        if operand as i32 <= 0 {
            return Ok(InitialNative::Dialogue {
                pc: site.pc,
                operand,
                index: None,
            });
        }
        (operand, ((operand as i32) >> 12).wrapping_sub(1) as u32)
    };
    let actor_address = world.guest_address(Ptr::Object(world.actor(actor)?.object))?;
    let mut adapter = Adapter {
        world,
        level,
        resources,
        text,
        sound,
        vm,
        events,
        site,
        observer,
    };
    let base = if op == 0x1DF {
        // 58D54/58D5C configure the first context before starting 587E4.
        adapter.write(0x58D54, 0x7EB1C, 4, 0)?;
        adapter.write(0x58D5C, 0x7EB20, 2, 0)?;
        crate::ui_contexts::FIRST_CONTEXT
    } else if matches!(op, 0x107 | 0x167) {
        configure_secondary(&mut adapter, op == 0x107)?;
        crate::ui_contexts::SECOND_CONTEXT
    } else {
        configure_secondary_voice(&mut adapter, op == 0xF2)?;
        crate::ui_contexts::SECOND_CONTEXT
    };
    source::begin_587e4(&mut adapter, base, actor_address, index)?;
    Ok(InitialNative::Dialogue {
        pc: site.pc,
        operand,
        index: Some(index),
    })
}

// 58CC8 (inline F2) and 58D78 (stack 1E0) share the same voice context setup.
fn configure_secondary_voice(owner: &mut impl Owner, inline: bool) -> Result<(), ActorError> {
    owner.write(if inline { 0x58CF4 } else { 0x58DB4 }, 0x7F190, 4, 0x1000)?;
    owner.write(if inline { 0x58CFC } else { 0x58DBC }, 0x7F194, 2, 0)
}

fn configure_secondary(owner: &mut impl Owner, inline: bool) -> Result<(), ActorError> {
    let previous = owner.read32(if inline { 0x58DFC } else { 0x58E8C }, 0x7FBAC)?;
    owner.write(if inline { 0x58E08 } else { 0x58E94 }, 0x7F190, 4, 0)?;
    owner.write(if inline { 0x58E10 } else { 0x58E9C }, 0x7F194, 2, 1)?;
    owner.write(
        match (inline, previous != 0) {
            (true, true) => 0x58E20,
            (true, false) => 0x58E30,
            (false, true) => 0x58EAC,
            (false, false) => 0x58EBC,
        },
        0x7F198,
        1,
        u32::from(previous != 0),
    )?;
    owner.write(if inline { 0x58E40 } else { 0x58EC4 }, 0x7FBAC, 4, 0)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    struct Prefix {
        previous: u32,
        stores: Vec<Store>,
    }
    impl Owner for Prefix {
        fn read8(&mut self, _: u32, _: u32) -> Result<u8, ActorError> {
            Err(ActorError::Range("unexpected byte".into()))
        }
        fn read16(&mut self, _: u32, _: u32) -> Result<u16, ActorError> {
            Err(ActorError::Range("unexpected halfword".into()))
        }
        fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
            assert_eq!((pc, address), (0x58DFC, 0x7FBAC));
            Ok(self.previous)
        }
        fn write(
            &mut self,
            pc: u32,
            address: u32,
            width: u8,
            value: u32,
        ) -> Result<(), ActorError> {
            self.stores.push(Store {
                pc,
                address,
                width,
                value,
            });
            Ok(())
        }
        fn call(&mut self, _: u32, _: Call) -> Result<u32, ActorError> {
            Err(ActorError::Range("unexpected call".into()))
        }
        fn parser_count(&mut self, _: u32, _: u32) {}
    }
    #[test]
    fn inline_f2_voice_context_preserves_source_store_widths_and_order() {
        let mut owner = Prefix {
            previous: 0,
            stores: Vec::new(),
        };
        configure_secondary_voice(&mut owner, true).unwrap();
        assert_eq!(
            owner.stores,
            [
                Store {
                    pc: 0x58CF4,
                    address: 0x7F190,
                    width: 4,
                    value: 0x1000
                },
                Store {
                    pc: 0x58CFC,
                    address: 0x7F194,
                    width: 2,
                    value: 0
                },
            ]
        );
    }
    #[test]
    fn inline_dialogue_secondary_both_prior_flag_branches() {
        for previous in [0, 1, 0x80000000] {
            let mut owner = Prefix {
                previous,
                stores: Vec::new(),
            };
            configure_secondary(&mut owner, true).unwrap();
            assert_eq!(
                owner.stores,
                [
                    Store {
                        pc: 0x58E08,
                        address: 0x7F190,
                        width: 4,
                        value: 0
                    },
                    Store {
                        pc: 0x58E10,
                        address: 0x7F194,
                        width: 2,
                        value: 1
                    },
                    Store {
                        pc: if previous == 0 { 0x58E30 } else { 0x58E20 },
                        address: 0x7F198,
                        width: 1,
                        value: u32::from(previous != 0)
                    },
                    Store {
                        pc: 0x58E40,
                        address: 0x7FBAC,
                        width: 4,
                        value: 0
                    }
                ]
            );
        }
    }
}
