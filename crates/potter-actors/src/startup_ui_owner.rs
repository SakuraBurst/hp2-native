//! Borrowed scalar view for startup UI helpers, sharing the actual scene owners.
//!
//! Current/progress bytes, input outputs, tick state and UI records never fall back to an
//! `Engine.words` mirror. Hardware game counters and resource pointers remain service-owned.
use crate::{
    ActorError,
    effect_nodes::Store,
    level_state::{INITIAL_CURRENT_ADDRESS, INITIAL_SAVED_ADDRESS, LevelState},
    world::Engine,
};

/// Mutable scene owners borrowed for one UI operation; no guest payload is copied.
pub struct State<'a> {
    /// Actual engine fields and byte-valid miscellaneous globals.
    pub engine: &'a mut Engine,
    /// Actual current/progress storage consumed by the script VM.
    pub level: &'a mut LevelState,
    /// The same VM-global block read and written by script opcodes `06/0A/43`.
    pub vm_globals: &'a mut crate::actor::Block,
    /// The actual reaching ledger, when this is an integrated scene operation.
    pub history: Option<&'a mut crate::progress_history::ProgressHistory>,
}
fn invalid(pc: u32, address: u32, width: u8) -> ActorError {
    ActorError::Range(format!(
        "startup UI access {pc:#x}: {width} bytes at {address:#x}"
    ))
}
fn check(pc: u32, address: u32, width: u8) -> Result<(), ActorError> {
    if !matches!(width, 1 | 2 | 4) || !address.is_multiple_of(u32::from(width)) {
        return Err(invalid(pc, address, width));
    }
    Ok(())
}
fn in_context(address: u32) -> bool {
    [
        crate::ui_contexts::FIRST_CONTEXT,
        crate::ui_contexts::SECOND_CONTEXT,
    ]
    .into_iter()
    .any(|base| address.wrapping_sub(base) < 0x5F4)
}
impl State<'_> {
    /// Reads consumed tag bits through the actual scalar owners, preserving unknown other lanes.
    pub fn read_masked_word(&self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        check(pc, address, 4)?;
        let mut value = 0;
        for lane in 0..4u32 {
            let shift = lane * 8;
            if mask.wrapping_shr(shift) & 0xFF != 0 {
                value |= self
                    .read(pc, address.wrapping_add(lane), 1)?
                    .wrapping_shl(shift);
            }
        }
        Ok(value & mask)
    }
    fn word_field(&self, base: u32) -> Option<u32> {
        match base {
            0x7DF14 => Some(self.engine.mapper.pad),
            0x7DF94 => Some(self.engine.mapper.actions),
            0x7DF34 => Some(self.engine.mapper.magnitude),
            0x7DF78 => Some(self.engine.mapper.stick_x),
            0x7DF74 => Some(self.engine.mapper.stick_y),
            0x7DF68 => Some(self.engine.mapper.mode),
            0x7DF98 => Some(self.engine.edges.previous),
            0x7DF8C => Some(self.engine.edges.pressed),
            0x7DF88 => Some(self.engine.edges.released),
            0x7FBF8 => Some(self.engine.tick_counter),
            0x7DC64 => Some(self.engine.word_7dc64),
            0x7F1C8 => Some(self.engine.accumulator),
            0x7DB0C => Some(
                u32::from(self.engine.camera_angles[0])
                    | (u32::from(self.engine.camera_angles[1]) << 16),
            ),
            0x7DB14 => Some(self.engine.camera_eye[0] as u32),
            0x7DB18 => Some(self.engine.camera_eye[1] as u32),
            0x7DB1C => Some(self.engine.camera_eye[2] as u32),
            0x7F428 => Some(self.engine.static_far as u32),
            0x7E530 => Some(self.engine.pair_request),
            _ => None,
        }
    }
    fn set_word_field(&mut self, base: u32, value: u32) -> Result<(), ActorError> {
        match base {
            0x7DB0C => {
                self.engine.camera_angles = [value as u16, (value >> 16) as u16];
                return Ok(());
            }
            0x7DB14 | 0x7DB18 | 0x7DB1C => {
                if let Some(v) = self
                    .engine
                    .camera_eye
                    .get_mut(((base - 0x7DB14) / 4) as usize)
                {
                    *v = value as i32;
                }
                return Ok(());
            }
            0x7F428 => {
                self.engine.static_far = value as i32;
                return Ok(());
            }
            _ => {}
        }
        let field = match base {
            0x7DF14 => &mut self.engine.mapper.pad,
            0x7DF94 => &mut self.engine.mapper.actions,
            0x7DF34 => &mut self.engine.mapper.magnitude,
            0x7DF78 => &mut self.engine.mapper.stick_x,
            0x7DF74 => &mut self.engine.mapper.stick_y,
            0x7DF68 => &mut self.engine.mapper.mode,
            0x7DF98 => &mut self.engine.edges.previous,
            0x7DF8C => &mut self.engine.edges.pressed,
            0x7DF88 => &mut self.engine.edges.released,
            0x7FBF8 => &mut self.engine.tick_counter,
            0x7DC64 => &mut self.engine.word_7dc64,
            0x7F1C8 => &mut self.engine.accumulator,
            0x7E530 => &mut self.engine.pair_request,
            _ => return Err(invalid(0, base, 4)),
        };
        *field = value;
        Ok(())
    }
    fn narrow_field(&self, address: u32) -> Option<u8> {
        let (base, value) = match address {
            0x7DF10..=0x7DF11 => (0x7DF10, u32::from(self.engine.mapper.camera_yaw)),
            0x7DF5C..=0x7DF5D => (0x7DF5C, u32::from(self.engine.mapper.angle)),
            0x7DC54..=0x7DC55 => (0x7DC54, u32::from(self.engine.current_mark)),
            0x7DCD4 => (address, u32::from(self.engine.traversal_stamp)),
            0x7E554 => (address, u32::from(self.engine.accumulate)),
            _ => return None,
        };
        Some((value >> ((address - base) * 8)) as u8)
    }
    fn write_narrow(&mut self, address: u32, value: u8) -> Result<(), ActorError> {
        let (base, field) = match address {
            0x7DF10..=0x7DF11 => (0x7DF10, &mut self.engine.mapper.camera_yaw),
            0x7DF5C..=0x7DF5D => (0x7DF5C, &mut self.engine.mapper.angle),
            0x7DC54..=0x7DC55 => (0x7DC54, &mut self.engine.current_mark),
            0x7DCD4 => {
                self.engine.traversal_stamp = value;
                return Ok(());
            }
            0x7E554 if value <= 1 => {
                self.engine.accumulate = value != 0;
                return Ok(());
            }
            _ => return Err(invalid(0, address, 1)),
        };
        let shift = (address - base) * 8;
        *field = (*field & !(0xFFu16 << shift)) | (u16::from(value) << shift);
        Ok(())
    }
    /// Reads exactly the requested bytes from the reaching owner, preserving partial validity.
    pub fn read(&self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        check(pc, address, width)?;
        // The established native input kind is digital (PadInfoMode4);133C0 writes
        // its no-actuator flag. It is part of the mapper projection, not an SDK snapshot.
        if address == 0x7DED9
            && width == 1
            && self.engine.mapper.mode == 2
            && self
                .engine
                .words
                .bytes(address & !3)
                .get((address & 3) as usize)
                .is_none_or(Option::is_none)
        {
            return Ok(0);
        }
        if (0..u32::from(width)).any(|i| self.narrow_field(address.wrapping_add(i)).is_some()) {
            let mut value = 0;
            for lane in 0..u32::from(width) {
                let a = address + lane;
                let byte = match self.narrow_field(a) {
                    Some(v) => v,
                    None => self.engine.words.read(pc, a, 1)? as u8,
                };
                value |= u32::from(byte) << (lane * 8);
            }
            return Ok(value);
        }
        if (0x7F7B8..0x7F7E8).contains(&address) {
            return match width {
                2 => self
                    .engine
                    .sound_request
                    .half(address - 0x7F7B8)
                    .map(u32::from),
                4 => self.engine.sound_request.word(address - 0x7F7B8),
                _ => Err(invalid(pc, address, width)),
            };
        }
        if (0x7F7EC..0x7FBEC).contains(&address) {
            let offset = address.wrapping_sub(0x7F7EC);
            return match width {
                1 => self.vm_globals.u8(offset).map(u32::from),
                2 => self.vm_globals.u16(offset).map(u32::from),
                _ => self.vm_globals.u32(offset),
            };
        }
        if (INITIAL_CURRENT_ADDRESS..INITIAL_SAVED_ADDRESS).contains(&address) {
            let memory = self
                .level
                .initial_memory()
                .ok_or_else(|| invalid(pc, address, width))?;
            return match width {
                1 => memory.read_current_u8(address).map(u32::from),
                2 => memory.read_current_u16(address).map(u32::from),
                _ => memory.read_current_u32(address),
            }
            .map_err(|e| ActorError::Range(e.to_string()));
        }
        if (INITIAL_SAVED_ADDRESS..INITIAL_SAVED_ADDRESS + crate::level_state::INITIAL_GLOBAL_BYTES)
            .contains(&address)
        {
            let memory = self
                .level
                .initial_memory()
                .ok_or_else(|| invalid(pc, address, width))?;
            let mut value = 0;
            for i in 0..u32::from(width) {
                value |= u32::from(
                    memory
                        .read_saved_u8(address + i)
                        .map_err(|e| ActorError::Range(e.to_string()))?,
                ) << (8 * i);
            }
            return Ok(value);
        }
        if in_context(address) {
            let contexts = self
                .engine
                .ui_contexts
                .as_ref()
                .ok_or_else(|| invalid(pc, address, width))?;
            return match width {
                1 => contexts.read_byte(address).map(u32::from),
                2 => contexts.read_half(address).map(u32::from),
                _ => contexts.read_word(address),
            };
        }
        if address & !3 == 0x7E45C {
            let value = self.engine.word_7e45c.int("startup UI scalar 7E45C")? as u32;
            let mask = match width {
                1 => 0xFF,
                2 => 0xFFFF,
                _ => u32::MAX,
            };
            return Ok(value.wrapping_shr((address & 3) * 8) & mask);
        }
        if let Some(value) = self.word_field(address & !3) {
            let mask = match width {
                1 => 0xFF,
                2 => 0xFFFF,
                _ => u32::MAX,
            };
            return Ok((value.wrapping_shr((address & 3) * 8)) & mask);
        }
        if (0x7FBF4..0x7FBF8).contains(&address) {
            return Err(ActorError::Unsupported {
                what: format!("startup UI game counter at {pc:#x} requires the actual machine"),
                site: None,
            });
        }
        self.engine.words.read(pc, address, width)
    }
    /// Completes a store and only then reports it. Failed stores retain earlier completed effects.
    pub fn write(
        &mut self,
        pc: u32,
        address: u32,
        width: u8,
        value: u32,
        mut observe: impl FnMut(Store),
    ) -> Result<(), ActorError> {
        check(pc, address, width)?;
        if (0..u32::from(width)).any(|i| self.narrow_field(address.wrapping_add(i)).is_some()) {
            // The normalized accumulator field cannot represent an arbitrary source byte.
            if address <= 0x7E554
                && address + u32::from(width) > 0x7E554
                && (value >> ((0x7E554 - address) * 8)) & 0xFF > 1
            {
                return Err(invalid(pc, address, width));
            }
            for lane in 0..u32::from(width) {
                let a = address + lane;
                let byte = (value >> (lane * 8)) as u8;
                if self.narrow_field(a).is_some() {
                    self.write_narrow(a, byte)?;
                } else {
                    self.engine.words.write(pc, a, 1, u32::from(byte))?;
                }
            }
        } else if (0x7F7B8..0x7F7E8).contains(&address) {
            match width {
                2 => self.engine.sound_request.write_half(
                    pc,
                    address - 0x7F7B8,
                    value as u16,
                    |_| {},
                )?,
                4 => self
                    .engine
                    .sound_request
                    .write_word(pc, address - 0x7F7B8, value, |_| {})?,
                _ => return Err(invalid(pc, address, width)),
            }
        } else if (0x7F7EC..0x7FBEC).contains(&address) {
            let offset = address.wrapping_sub(0x7F7EC);
            match width {
                1 => self.vm_globals.set_u8(offset, value as u8),
                2 => self.vm_globals.set_u16(offset, value as u16),
                _ => self.vm_globals.set_u32(offset, value),
            }?;
        } else if (INITIAL_CURRENT_ADDRESS..INITIAL_SAVED_ADDRESS).contains(&address) {
            if let Some(history) = self.history.as_deref_mut() {
                history.write_native_current(
                    Store {
                        pc,
                        address,
                        width,
                        value,
                    },
                    self.level,
                )?;
            } else {
                let memory = self
                    .level
                    .initial_memory_mut()
                    .ok_or_else(|| invalid(pc, address, width))?;
                match width {
                    1 => memory.write_current_u8(address, value as u8),
                    2 => memory.write_current_u16(address, value as u16),
                    _ => memory.write_current_u32(address, value),
                }
                .map_err(|e| ActorError::Range(e.to_string()))?;
            }
        } else if (INITIAL_SAVED_ADDRESS
            ..INITIAL_SAVED_ADDRESS + crate::level_state::INITIAL_GLOBAL_BYTES)
            .contains(&address)
        {
            let memory = self
                .level
                .initial_memory_mut()
                .ok_or_else(|| invalid(pc, address, width))?;
            match width {
                1 => memory.write_saved_u8(address, value as u8),
                2 => memory.write_saved_u16(address, value as u16),
                _ => memory.write_saved_u32(address, value),
            }
            .map_err(|e| ActorError::Range(e.to_string()))?;
        } else if in_context(address) {
            self.engine
                .ui_contexts
                .as_mut()
                .ok_or_else(|| invalid(pc, address, width))?
                .write_observed(pc, address, width, value, |_| {})?;
        } else if address & !3 == 0x7E45C {
            let old = if width == 4 {
                0
            } else {
                self.engine.word_7e45c.int("startup UI scalar 7E45C")? as u32
            };
            let mask = match width {
                1 => 0xFF,
                2 => 0xFFFF,
                _ => u32::MAX,
            };
            let shift = (address & 3) * 8;
            self.engine.word_7e45c = crate::value::Value::Int(
                ((old & !mask.wrapping_shl(shift)) | (value & mask).wrapping_shl(shift)) as i32,
            );
        } else if let Some(old) = self.word_field(address & !3) {
            let mask = match width {
                1 => 0xFF,
                2 => 0xFFFF,
                _ => u32::MAX,
            };
            let shift = (address & 3) * 8;
            self.set_word_field(
                address & !3,
                (old & !mask.wrapping_shl(shift)) | (value & mask).wrapping_shl(shift),
            )?;
        } else {
            if (0x7FBF4..0x7FBF8).contains(&address) {
                return Err(ActorError::Unsupported {
                    what: format!(
                        "startup UI game-counter store at {pc:#x} requires the actual machine"
                    ),
                    site: None,
                });
            }
            self.engine.words.write(pc, address, width, value)?;
        }
        let mask = match width {
            1 => 0xFF,
            2 => 0xFFFF,
            _ => u32::MAX,
        };
        observe(Store {
            pc,
            address,
            width,
            value: value & mask,
        });
        Ok(())
    }
}

/// Required operations outside scalar UI state; no missing operation is treated as success.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Main-menu native text, sound and random operation.
    Menu(crate::startup_main_menu::Call),
    /// Sound call selected by the original dialogue service.
    Dialogue {
        /// Original JAL instruction.
        pc: u32,
        /// Actual sound call and its established arguments.
        call: crate::startup_dialogue::Call,
    },
    /// One original dialogue glyph draw (`197BC`).
    DialogueGlyph([u32; 4]),
    /// One source ASCII prompt converted by `393B4`, then drawn at x472/y222/style4.
    DialoguePrompt(u32),
    /// Actual1A240 choice label: text,y,selector,current,style,x.
    DialogueChoice([u32; 6]),
    /// Text, HUD, transition or sound operation selected by a UI gate.
    Gate(crate::startup_ui_gates::Call),
    /// Packet operation selected by a counter helper.
    Counter(crate::startup_ui_counters::Call),
    /// A pause-menu operation selected by the outer leaves.
    Outer(crate::startup_outer_leaves::Call),
    /// Text or drawing operation selected by the HUD frame.
    Hud(crate::startup_hud_frame::Call),
    /// Text or sprite builder selected by a native HUD leaf.
    HudLeaf(crate::startup_hud_leaves::Call),
    /// Drawing operation selected by the hidden HUD helper; local pointer arguments are offsets.
    HudHidden(crate::startup_hud_hidden::Call),
}
/// External actual machine, resource and rendering owners required by the UI prefix.
pub trait Service {
    /// Borrows the terminated ASCII payload of one native caller's private CPU frame.
    fn private_ascii(&self, _address: u32) -> Result<&[u8], ActorError> {
        Err(ActorError::Unsupported {
            what: "UI private ASCII frame".into(),
            site: None,
        })
    }
    /// Reads the actual machine counter; never a snapshot in `Engine.words`.
    fn game_counter(&mut self, pc: u32) -> Result<u32, ActorError>;
    /// Reads a checked resource word/string pointer outside the scalar scene owner.
    fn resource_read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError>;
    /// Executes the selected native operation using the same mutable scene state.
    fn call(&mut self, state: &mut State<'_>, call: Call) -> Result<u32, ActorError>;
    /// Converts one39394 ASCII unit through the bound resource font.
    fn ascii_unit(&mut self, _state: &mut State<'_>, _byte: u8) -> Result<u16, ActorError> {
        Err(ActorError::Unsupported {
            what: "UI39394 font mapping service".into(),
            site: None,
        })
    }
    /// Draws the caller's terminated private-frame UTF16 buffer through1A36C.
    fn plain_units(
        &mut self,
        _state: &mut State<'_>,
        _text: &[u16],
        _position: [u32; 2],
        _observe: &mut dyn FnMut(Store),
    ) -> Result<u32, ActorError> {
        Err(ActorError::Unsupported {
            what: "UI1A36C private text service".into(),
            site: None,
        })
    }
    /// Executes a nested service with the same completed-store observer as its scalar caller.
    /// Physical packet services override this to retain their stores in the source event order.
    fn call_observed(
        &mut self,
        state: &mut State<'_>,
        call: Call,
        _observe: &mut dyn FnMut(Store),
    ) -> Result<u32, ActorError> {
        self.call(state, call)
    }
}
/// Combined view for the source UI helpers; external storage has explicit address ranges.
pub struct Adapter<'a, 'state, S, O> {
    /// Actual scalar owners.
    pub state: State<'state>,
    /// Actual resource/machine/rendering services.
    pub service: &'a mut S,
    /// Completed scalar store observer.
    pub observe: O,
}
impl<S: Service, O: FnMut(Store)> Adapter<'_, '_, S, O> {
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        check(pc, address, width)?;
        if address == 0x7DBEC && width == 4 {
            return self.service.call_observed(
                &mut self.state,
                Call::Menu(crate::startup_main_menu::Call::Card(
                    crate::memcard::Request::Word(address),
                )),
                &mut self.observe,
            );
        }
        if address == 0x80208 && width == 4 {
            return self.service.call_observed(
                &mut self.state,
                Call::Menu(crate::startup_main_menu::Call::Card(
                    crate::memcard::Request::State,
                )),
                &mut self.observe,
            );
        }
        if address == 0x7FBF4 && width == 4 {
            return self.service.game_counter(pc);
        }
        if matches!(pc, 0x11224 | 0x11234) && self.state.engine.words.contains_key(&(address & !3))
        {
            return self.state.read(pc, address, width);
        }
        if matches!(
            pc,
            0x38DD8
                | 0x38E08
                | 0x38E20
                | 0x38E38
                | 0x38E50
                | 0x38E9C
                | 0x38EB4
                | 0x38ECC
                | 0x38EE4
                | 0x38F08
        ) {
            return self.service.resource_read(pc, address, width);
        }
        if matches!(
            pc,
            0x16088 | 0x160D8 | 0x164D8 | 0x16530 | 0x16158 | 0x28F2C | 0x28F44 | 0x28F5C
        ) {
            return self.service.resource_read(pc, address, width);
        }
        // These are the source's immutable progress table and loaded language string table.
        // All other external pointers remain explicit service operations, never scalar fallback.
        if (0x6FDC4..0x7017C).contains(&address)
            || (0x7CCBC..0x7CCC8).contains(&address)
            || (0x7D6B0..0x7D6BC).contains(&address)
            || (0x7CE4C..0x7CE52).contains(&address)
            || (0x7CE7C..0x7CECC).contains(&address)
            || (0x718F8..0x738F8).contains(&address) && matches!(pc, 0x39048 | 0x391CC)
            || matches!(
                pc,
                0x16F90
                    | 0x16FA8
                    | 0x16FC0
                    | 0x16FD8
                    | 0x16FF0
                    | 0x17020
                    | 0x17050
                    | 0x36C48
                    | 0x36C60
                    | 0x36C78
                    | 0x36C90
                    | 0x36CC4
                    | 0x36CDC
                    | 0x36D0C
                    | 0x36D3C
                    | 0x36DBC
                    | 0x36728
                    | 0x36740
                    | 0x36770
                    | 0x367A0
                    | 0x37CA0
                    | 0x37CB8
                    | 0x37CD0
                    | 0x37D6C
                    | 0x37D8C
                    | 0x37EB0
                    | 0x37EC8
                    | 0x37EE0
                    | 0x36FB0
                    | 0x3716C
                    | 0x36FE4
                    | 0x36FFC
                    | 0x3702C
                    | 0x3705C
                    | 0x35FEC
                    | 0x361F0
                    | 0x3621C
                    | 0x36234
                    | 0x3624C
                    | 0x36264
                    | 0x3627C
                    | 0x36370
                    | 0x36388
                    | 0x363A0
                    | 0x363CC
                    | 0x368E0
                    | 0x3691C
                    | 0x36934
                    | 0x36964
                    | 0x36994
                    | 0x37638
                    | 0x37650
                    | 0x37668
                    | 0x37688
                    | 0x376A0
                    | 0x376B8
                    | 0x377C0
                    | 0x377D8
                    | 0x39120
                    | 0x170DC
                    | 0x17108
                    | 0x17120
                    | 0x17138
                    | 0x17164
                    | 0x1717C
                    | 0x37404
                    | 0x3741C
                    | 0x37434
                    | 0x37820
                    | 0x37838
                    | 0x37850
                    | 0x37A0C
                    | 0x37A24
            )
            || matches!(pc, 0x11224 | 0x11234)
            || (0x738F8..0x73AF8).contains(&address)
            || (0x7D0B0..0x7D146).contains(&address)
            || address == 0x8034C
            || width == 4
                && matches!(
                    pc,
                    0x3614C
                        | 0x3616C
                        | 0x3618C
                        | 0x361BC
                        | 0x366F4
                        | 0x362A0
                        | 0x362C0
                        | 0x362F0
                        | 0x36320
                        | 0x36340
                        | 0x29104
                        | 0x291A0
                        | 0x291C0
                        | 0x29210
                        | 0x29250
                        | 0x2928C
                        | 0x283FC
                        | 0x2841C
                        | 0x28434
                        | 0x28530
                        | 0x285E4
                        | 0x28614
                        | 0x2F63C
                        | 0x2F66C
                        | 0x594E4
                        | 0x59510
                )
        {
            return self.service.resource_read(pc, address, width);
        }
        self.state.read(pc, address, width)
    }
    fn store(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.state
            .write(pc, address, width, value, &mut self.observe)
    }
}
impl<S: Service, O: FnMut(Store)> crate::startup_ui_primitives::Owner for Adapter<'_, '_, S, O> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.read(pc, address, 1).map(|v| v as u8)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }
    fn read_masked_word(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        check(pc, address, 4)?;
        self.state.read_masked_word(pc, address, mask)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.store(pc, address, width, value)
    }
}
impl<S: Service, O: FnMut(Store)> crate::startup_ui_counters::Owner for Adapter<'_, '_, S, O> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.read(pc, address, 1).map(|v| v as u8)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.store(pc, address, width, value)
    }
    fn call(&mut self, call: crate::startup_ui_counters::Call) -> Result<u32, ActorError> {
        match call {
            crate::startup_ui_counters::Call::Call2C5C8 { args, .. } => {
                crate::startup_ui_primitives::execute_2c5c8(self, args)
            }
            crate::startup_ui_counters::Call::Call2FA08 { .. } => {
                crate::startup_death_fade::execute(self)?;
                Ok(0) // 2FBB0 discards v0; a0 is not read by2FA08.
            }
        }
    }
}
impl<S: Service, O: FnMut(Store)> crate::startup_hud_init::GenericOwner for Adapter<'_, '_, S, O> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.read(pc, address, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.read(pc, address, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.store(pc, address, width, value)
    }
    fn call(&mut self, call: crate::startup_hud_init::Call) -> Result<(), ActorError> {
        use crate::startup_hud_init::Call;
        // Each source leaf is one SW zero followed by JR RA and a NOP delay slot.
        // The same owner performs the store; these are not successful service placeholders.
        let (pc, address) = match call {
            Call::Call2BBE4 => (0x2BBE4, 0x7D420),
            Call::Call2BC08 => (0x2BC08, 0x7D434),
            Call::Call2BC34 => (0x2BC34, 0x7D440),
            Call::Call2BC5C => (0x2BC5C, 0x7D448),
        };
        self.store(pc, address, 4, 0)
    }
}
impl<S: Service, O: FnMut(Store)> crate::startup_hud_frame::GenericOwner for Adapter<'_, '_, S, O> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.read(pc, address, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.read(pc, address, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        if (0x7AE1C..0x7AE3C).contains(&address) {
            return self.service.resource_read(pc, address, 4);
        }
        self.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.store(pc, address, width, value)
    }
    fn call(&mut self, call: crate::startup_hud_frame::Call) -> Result<u32, ActorError> {
        use crate::startup_hud_frame::Call;
        match call {
            Call::Call2DAE8 { .. } => crate::startup_hud_frame::execute_2dae8(self).map(|()| 0),
            Call::Call2D1F4 { .. } => {
                // CPU stack locals are a private native Block, rebased to offsets. They never
                // enter World scalar memory or the declared scene-store journal.
                crate::startup_hud_hidden::execute(
                    &mut HiddenHud {
                        outer: self,
                        local: crate::actor::Block::unknown(0x58, "hidden HUD local frame"),
                    },
                    0x58,
                )
                .map(|()| 0)
            }
            Call::Call2C714 { a0, .. } => {
                crate::startup_hud_init::execute_2c714(self, a0).map(|()| 0)
            }
            Call::Call2C7A0 { .. } => crate::startup_hud_init::execute_2c7a0(self).map(|()| 0),
            Call::Call2C420 { args, .. } => {
                crate::startup_hud_leaves::execute_2c420(self, args).map(|()| 0)
            }
            Call::Call2CA10 {
                args: [pointer, x, y],
                ..
            } => {
                let bytes = self.service.private_ascii(pointer)?.to_vec();
                crate::startup_hud_number::draw_digits(self, &bytes, [x, y])
            }
            Call::Call2CC7C { .. } => crate::startup_hud_leaves::execute_2cc7c(self).map(|()| 0),
            Call::Call2CE08 { .. } => crate::startup_hud_leaves::execute_2ce08(self).map(|()| 0),
            // 2C520 / 2C574: ([rec+5] - [rec+0xB] + 1) & ~1 or ([rec+8] - [rec+0xA] + 1) & ~1 of
            // texture record [0x80358] + 12 * ([0x7E000] + a0), with wrapping index arithmetic.
            Call::Call2D860 { args, .. } => {
                crate::startup_hud_leaves::execute_2d860(self, args).map(|()| 0)
            }
            Call::Call2C520 { a0, .. } => {
                texture_extent(self, a0, [0x2C524, 0x2C538, 0x2C554, 0x2C558])
            }
            Call::Call2C574 { a0, .. } => {
                texture_extent(self, a0, [0x2C578, 0x2C58C, 0x2C5A8, 0x2C5AC])
            }
            Call::Call2BBE4 { .. } => self.store(0x2BBE4, 0x7D420, 4, 0).map(|()| 0),
            Call::Call2BBC4 { pc, args } => crate::startup_hud_leaves::GenericOwner::call(
                self,
                crate::startup_hud_leaves::Call::Call2BBC4 { pc, args },
            ),
            Call::Call2BBF0 { args, .. } => {
                crate::startup_hud_leaves::store_2bbf0(self, args[0], args[1]).map(|()| 0)
            }
            Call::Call2BC08 { .. } => self.store(0x2BC08, 0x7D434, 4, 0).map(|()| 0),
            Call::Call2BC5C { .. } => self.store(0x2BC5C, 0x7D448, 4, 0).map(|()| 0),
            call => self.service.call_observed(
                &mut self.state,
                self::Call::Hud(call),
                &mut self.observe,
            ),
        }
    }
}
impl<S: Service, O: FnMut(Store)> crate::startup_hud_sprite::GenericOwner
    for Adapter<'_, '_, S, O>
{
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        if matches!(pc, 0x2BCF8 | 0x2BCFC | 0x2BD10 | 0x2BD14) {
            return self.service.resource_read(pc, address, 1).map(|v| v as u8);
        }
        self.read(pc, address, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        // TPSX records and the executable sine table have an immutable resource owner.
        // The descriptor and live packet reads continue through State, without fallback.
        if matches!(pc, 0x2C268 | 0x2C280 | 0x2C290)
            || matches!(
                pc,
                0x2BE14
                    | 0x2BE18
                    | 0x2BE44
                    | 0x2BE48
                    | 0x2BE74
                    | 0x2BE78
                    | 0x2BEA4
                    | 0x2BEA8
                    | 0x2BED4
                    | 0x2BED8
                    | 0x2BF04
                    | 0x2BF08
                    | 0x2BF34
                    | 0x2BF38
                    | 0x2BF64
                    | 0x2BF68
            )
        {
            return self.service.resource_read(pc, address, 2).map(|v| v as u16);
        }
        self.read(pc, address, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.store(pc, address, width, value)
    }
    fn read_masked_word(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        check(pc, address, 4)?;
        self.state.read_masked_word(pc, address, mask)
    }
}
impl<S: Service, O: FnMut(Store)> crate::startup_hud_leaves::GenericOwner
    for Adapter<'_, '_, S, O>
{
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        if (0x7CE54..0x7CE58).contains(&address) || (0x7D4E8..0x7D4F8).contains(&address) {
            return self.service.resource_read(pc, address, 1).map(|v| v as u8);
        }
        self.read(pc, address, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.read(pc, address, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        if matches!(pc, 0x2CCE4 | 0x2CD24 | 0x2CD9C) {
            return self.service.resource_read(pc, address, 4);
        }
        self.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.store(pc, address, width, value)
    }
    fn call(&mut self, call: crate::startup_hud_leaves::Call) -> Result<u32, ActorError> {
        use crate::startup_hud_leaves::Call;
        match call {
            Call::Call2C358 { args, .. } => {
                crate::startup_hud_leaves::execute_2c358(self, args).map(|()| 0)
            }
            Call::Call2BC68 { args, .. } => {
                crate::startup_hud_sprite::execute_2bc68(self, args).map(|()| 0)
            }
            Call::Call2BBC4 { args, .. } => {
                for (pc, address, value) in [
                    (0x2BBC8, 0x7D424, args[0]),
                    (0x2BBCC, 0x7D428, args[1]),
                    (0x2BBD0, 0x7D42C, args[2]),
                    (0x2BBD4, 0x7D430, args[3]),
                    (0x2BBD8, 0x7D420, 1),
                ] {
                    self.store(pc, address, 4, value)?;
                }
                Ok(1)
            }
            Call::Call2BC40 { args, .. } => {
                for (pc, address, value) in [
                    (0x2BC44, 0x7D44C, args[0]),
                    (0x2BC48, 0x7D450, args[1]),
                    (0x2BC4C, 0x7D454, args[2]),
                    (0x2BC50, 0x7D448, 1),
                ] {
                    self.store(pc, address, 4, value)?;
                }
                Ok(1)
            }
            Call::Call2BC14 { a0, .. } => {
                self.store(0x2BC20, 0x7D444, 4, 0x800u32.wrapping_sub(a0) & 0xFFF)?;
                self.store(0x2BC28, 0x7D440, 4, 1)?;
                Ok(1)
            }
            Call::Call2BBE4 { .. } => self.store(0x2BBE4, 0x7D420, 4, 0).map(|()| 0),
            Call::Call2C520 { a0, .. } => {
                texture_extent(self, a0, [0x2C524, 0x2C538, 0x2C554, 0x2C558])
            }
            Call::Call2C574 { a0, .. } => {
                texture_extent(self, a0, [0x2C578, 0x2C58C, 0x2C5A8, 0x2C5AC])
            }
            Call::Call2BC34 { .. } => self.store(0x2BC34, 0x7D440, 4, 0).map(|()| 0),
            Call::Call2BC5C { .. } => self.store(0x2BC5C, 0x7D448, 4, 0).map(|()| 0),
            call => self.service.call_observed(
                &mut self.state,
                self::Call::HudLeaf(call),
                &mut self.observe,
            ),
        }
    }
}
impl<S: Service, O: FnMut(Store)> crate::startup_ui_gates::Engine for Adapter<'_, '_, S, O> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.read(pc, address, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.read(pc, address, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        crate::startup_main_menu::Owner::write(self, pc, address, width, value)
    }
    fn call(&mut self, call: crate::startup_ui_gates::Call) -> Result<u32, ActorError> {
        match call {
            crate::startup_ui_gates::Call::Call30CCC => {
                crate::startup_options::select(self).map(u32::from)
            }
            crate::startup_ui_gates::Call::SettleInput => {
                for (pc, a) in [(0x131BC, 0x7DF90), (0x131C0, 0x7DF7C), (0x131C4, 0x7DF80)] {
                    self.store(pc, a, 4, 0)?;
                }
                self.service
                    .call_observed(&mut self.state, Call::Gate(call), &mut self.observe)
            }
            crate::startup_ui_gates::Call::Call30E04 { .. } => {
                crate::startup_options::ui(self).map(|_| 0)
            }
            crate::startup_ui_gates::Call::Call295FC { red, green, blue } => {
                crate::startup_frontend_packets::save_background(self, [red, green, blue])
                    .map(|_| 0)
            }
            crate::startup_ui_gates::Call::OptionsInit => {
                crate::startup_options::initialize(self).map(|_| 0)
            }
            crate::startup_ui_gates::Call::PauseTipInit => {
                crate::startup_options::pause_tip(self).map(|_| 0)
            }
            crate::startup_ui_gates::Call::ReleaseInput(mask) => {
                self.service.call_observed(
                    &mut self.state,
                    Call::Gate(crate::startup_ui_gates::Call::PollInput),
                    &mut self.observe,
                )?;
                crate::startup_options::release_input(self, mask).map(u32::from)
            }
            crate::startup_ui_gates::Call::CloseSelect => {
                crate::startup_dialogue::stop_584e8(self, 0x7E558)?;
                crate::startup_dialogue::stop_584e8(self, 0x7EBCC)?;
                if self.read(0x5859C, 0x7F1AC, 4)? != 0 {
                    crate::startup_options::close_select(self)?;
                }
                Ok(0)
            }
            crate::startup_ui_gates::Call::StopDialogue => {
                crate::startup_dialogue::stop_584e8(self, 0x7E558)?;
                crate::startup_dialogue::stop_584e8(self, 0x7EBCC)?;
                Ok(0)
            }
            crate::startup_ui_gates::Call::Feedback => {
                use crate::startup_main_menu::{Call as M, Owner};
                Owner::call(self, M::SoundSelect(1))?;
                Owner::call(self, M::SoundPlay)
            }
            crate::startup_ui_gates::Call::Call2E050 => {
                crate::startup_hud_frame::execute_2e050(self).map(|()| 0)
            }
            crate::startup_ui_gates::Call::Call2FD98 { value } => {
                crate::startup_ui_counters::execute_2fd98(self, value)
            }
            crate::startup_ui_gates::Call::Call2FBB0 => {
                crate::startup_ui_counters::execute_2fbb0(self)
            }
            call => {
                self.service
                    .call_observed(&mut self.state, Call::Gate(call), &mut self.observe)
            }
        }
    }
}
impl<S: Service, O: FnMut(Store)> crate::startup_outer_leaves::Engine for Adapter<'_, '_, S, O> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.read(pc, address, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.read(pc, address, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        self.store(pc, address, width, value)
    }
    fn call(&mut self, call: crate::startup_outer_leaves::Call) -> Result<(), ActorError> {
        match call {
            crate::startup_outer_leaves::Call::Call35EC8 => crate::startup_memory_menu::draw(self),
            crate::startup_outer_leaves::Call::Call26C0C => {
                crate::startup_memory_menu::input_post(self)
            }
            crate::startup_outer_leaves::Call::Call34A48 { a0, a1, a2, a3 } => {
                crate::startup_frontend_packets::card_icon(self, [a0, a1, a2, a3])
            }
            crate::startup_outer_leaves::Call::Call295FC { red, green, blue } => {
                crate::startup_frontend_packets::save_background(
                    self,
                    [u32::from(red), u32::from(green), u32::from(blue)],
                )
            }
            crate::startup_outer_leaves::Call::Call59060 { base, .. } => {
                crate::startup_dialogue::service_59060(self, base)
            }
        }
    }
}
/// Executes the source prefix `292C0..2930C` before the scheduler call at `2930C`.
impl<S: Service, O: FnMut(Store)> crate::startup_dialogue::Owner for Adapter<'_, '_, S, O> {
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        if pc == 0x584A4 {
            return self.service.resource_read(pc, address, 1).map(|v| v as u8);
        }
        self.read(pc, address, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.read(pc, address, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if (0x7E484..0x7E4B4).contains(&address) {
            return self
                .service
                .call_observed(
                    &mut self.state,
                    Call::Dialogue {
                        pc,
                        call: crate::startup_dialogue::Call::AuxiliaryStore {
                            pc,
                            offset: address - 0x7E484,
                            width,
                            value,
                        },
                    },
                    &mut self.observe,
                )
                .map(|_| ());
        }
        self.store(pc, address, width, value)
    }
    fn call(&mut self, pc: u32, call: crate::startup_dialogue::Call) -> Result<u32, ActorError> {
        self.service.call_observed(
            &mut self.state,
            Call::Dialogue { pc, call },
            &mut self.observe,
        )
    }
    fn parser_count(&mut self, _: u32, _: u32) { /* CPU-local count, outside the scene store journal. */
    }
}
impl<S: Service, O: FnMut(Store)> crate::startup_dialogue::UpdateOwner for Adapter<'_, '_, S, O> {
    fn glyph(&mut self, args: [u32; 4]) -> Result<u32, ActorError> {
        self.service.call_observed(
            &mut self.state,
            Call::DialogueGlyph(args),
            &mut self.observe,
        )
    }
    fn choice(&mut self, args: [u32; 6]) -> Result<(), ActorError> {
        self.service
            .call_observed(
                &mut self.state,
                Call::DialogueChoice(args),
                &mut self.observe,
            )
            .map(|_| ())
    }
    fn prompt(&mut self, ascii: u32) -> Result<(), ActorError> {
        self.service
            .call_observed(
                &mut self.state,
                Call::DialoguePrompt(ascii),
                &mut self.observe,
            )
            .map(|_| ())
    }
}
/// Executes the source prefix `292C0..2930C` before the scheduler call at `2930C`.
/// Source errors preserve the actual completed prefix. The owning outer driver must become
/// terminal on error; retrying this function would repeat already completed effects.
pub fn execute_prefix<S: Service, O: FnMut(Store)>(
    adapter: &mut Adapter<'_, '_, S, O>,
) -> Result<u32, ActorError> {
    let (gate, wait, suspended) = execute_prefix_step(adapter)?;
    if wait.is_some() || suspended {
        return crate::unsupported("UI input wait requires the retained VM continuation owner");
    }
    Ok(gate)
}
/// Executes292C0 through its source return or its typed input-poll suspension.
pub(crate) fn execute_prefix_step<S: Service, O: FnMut(Store)>(
    adapter: &mut Adapter<'_, '_, S, O>,
) -> Result<(u32, Option<crate::startup_ui_gates::PauseWait>, bool), ActorError> {
    crate::startup_outer_leaves::execute_13af4(adapter, |_| {})?;
    let gate = crate::startup_ui_gates::execute_2845c(adapter)?;
    if gate != 0 && crate::startup_ui_gates::execute_2fc7c(adapter)? {
        return Ok((gate, None, true));
    }
    crate::startup_outer_leaves::execute_29334(adapter, |_| {})?;
    crate::startup_outer_leaves::execute_28cfc(adapter)?;
    let wait = crate::startup_ui_gates::execute_28770(adapter, gate)?;
    if wait.is_none() {
        crate::startup_outer_leaves::execute_59684(adapter)?;
    }
    Ok((gate, wait, false))
}

struct HiddenHud<'a, 'b, 'state, S, O> {
    outer: &'a mut Adapter<'b, 'state, S, O>,
    local: crate::actor::Block,
}
impl<S: Service, O: FnMut(Store)> crate::startup_hud_hidden::GenericOwner
    for HiddenHud<'_, '_, '_, S, O>
{
    fn read8(&mut self, pc: u32, address: u32) -> Result<u8, ActorError> {
        self.outer.read(pc, address, 1).map(|v| v as u8)
    }
    fn read16(&mut self, pc: u32, address: u32) -> Result<u16, ActorError> {
        self.outer.read(pc, address, 2).map(|v| v as u16)
    }
    fn read32(&mut self, pc: u32, address: u32) -> Result<u32, ActorError> {
        if matches!(pc, 0x2D6E8 | 0x2D718 | 0x2D750 | 0x2D788) {
            return self.outer.service.resource_read(pc, address, 4);
        }
        self.outer.read(pc, address, 4)
    }
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError> {
        if address < 0x58 {
            check(pc, address, width)?;
            return match width {
                1 => self.local.set_u8(address, value as u8),
                2 => self.local.set_u16(address, value as u16),
                4 => self.local.set_u32(address, value),
                _ => Err(invalid(pc, address, width)),
            };
        }
        self.outer.store(pc, address, width, value)
    }
    fn call(&mut self, call: crate::startup_hud_hidden::Call) -> Result<u32, ActorError> {
        use crate::startup_hud_hidden::Call;
        match call {
            Call::Call393B4 {
                args: [mut source, mut target],
                ..
            } => {
                loop {
                    let byte = if source < 0x58 {
                        self.local.u8(source)?
                    } else {
                        self.outer.service.resource_read(0x393C8, source, 1)? as u8
                    };
                    if byte == 0 {
                        self.local.set_u16(target, 0)?;
                        break;
                    }
                    let unit = self.outer.service.ascii_unit(&mut self.outer.state, byte)?;
                    self.local.set_u16(target, unit)?;
                    source = source.wrapping_add(1);
                    target = target
                        .checked_add(2)
                        .ok_or_else(|| ActorError::Range("hidden HUD UTF16 destination".into()))?;
                    if target >= 0x58 {
                        return Err(ActorError::Range("hidden HUD UTF16 buffer overflow".into()));
                    }
                }
                Ok(0)
            }
            Call::Call1A36C {
                args: [mut source, x, y],
                ..
            } => {
                let mut text = Vec::new();
                loop {
                    let unit = self.local.u16(source)?;
                    text.push(unit);
                    if unit == 0 {
                        break;
                    }
                    source = source
                        .checked_add(2)
                        .ok_or_else(|| ActorError::Range("hidden HUD UTF16 source".into()))?;
                    if source >= 0x58 {
                        return Err(ActorError::Range("hidden HUD unterminated UTF16".into()));
                    }
                }
                self.outer.service.plain_units(
                    &mut self.outer.state,
                    &text,
                    [x, y],
                    &mut self.outer.observe,
                )
            }

            Call::Call2CC7C { .. } => {
                crate::startup_hud_leaves::execute_2cc7c(self.outer).map(|()| 0)
            }
            Call::Call2C420 { args, .. } => {
                // +1C is unread by 2C420; all seven consumed arguments are original values.
                let [a, b, c, d, e, f, g] = args;
                crate::startup_hud_leaves::execute_2c420(self.outer, [a, b, c, d, e, f, g, 0])
                    .map(|()| 0)
            }
            call => self.outer.service.call_observed(
                &mut self.outer.state,
                self::Call::HudHidden(call),
                &mut self.outer.observe,
            ),
        }
    }
}

/// Shared body of `2C520`/`2C574` on the actual scalar and texture-record owners.
fn texture_extent<S: Service, O: FnMut(Store)>(
    owner: &mut Adapter<'_, '_, S, O>,
    a0: u32,
    pcs: [u32; 4],
) -> Result<u32, ActorError> {
    let [base_pc, table_pc, high_pc, low_pc] = pcs;
    let base = owner.read(base_pc, 0x7E000, 4)?;
    let table = owner.read(table_pc, 0x80358, 4)?;
    let record = table
        .wrapping_add(base.wrapping_mul(12))
        .wrapping_add(a0.wrapping_mul(12));
    let (high_offset, low_offset) = if high_pc == 0x2C554 {
        (5, 0x0B)
    } else {
        (8, 0x0A)
    };
    let high = owner
        .service
        .resource_read(high_pc, record.wrapping_add(high_offset), 1)?;
    let low = owner
        .service
        .resource_read(low_pc, record.wrapping_add(low_offset), 1)?;
    Ok(high.wrapping_sub(low).wrapping_add(1) & !1)
}

impl<S: Service, O: FnMut(Store)> crate::startup_main_menu::Owner for Adapter<'_, '_, S, O> {
    fn resource(&mut self, p: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        self.service.resource_read(p, a, w)
    }
    fn read(&mut self, p: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        self.read(p, a, w)
    }
    fn masked(&mut self, p: u32, a: u32, m: u32) -> Result<u32, ActorError> {
        self.state.read_masked_word(p, a, m)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        if a == 0x80208 && w == 4 {
            self.service.call_observed(
                &mut self.state,
                Call::Menu(crate::startup_main_menu::Call::Card(
                    crate::memcard::Request::GameState(v),
                )),
                &mut self.observe,
            )?;
        }
        if (0x7E484..0x7E4B4).contains(&a) {
            return self
                .service
                .call_observed(
                    &mut self.state,
                    Call::Dialogue {
                        pc: p,
                        call: crate::startup_dialogue::Call::AuxiliaryStore {
                            pc: p,
                            offset: a - 0x7E484,
                            width: w,
                            value: v,
                        },
                    },
                    &mut self.observe,
                )
                .map(|_| ());
        }
        self.store(p, a, w, v)
    }
    fn call(&mut self, c: crate::startup_main_menu::Call) -> Result<u32, ActorError> {
        use crate::startup_main_menu::Call as M;
        match c {
            M::SelectSound(0x5861C, [number, selector]) => crate::startup_dialogue::voice_5861c(
                self,
                crate::ui_contexts::SECOND_CONTEXT,
                number,
                selector,
            )
            .map(|_| 0),
            M::SelectSound(0x58734, _) => {
                crate::startup_dialogue::status_58734(self, crate::ui_contexts::SECOND_CONTEXT)
            }
            M::SelectSound(0x584E8, _) => {
                crate::startup_dialogue::stop_584e8(self, crate::ui_contexts::SECOND_CONTEXT)
                    .map(|_| 0)
            }
            M::Clip(args) => crate::startup_frontend_packets::clip(self, args).map(|_| 0),
            M::OwnedCardSprite => crate::startup_frontend_packets::owned_card(self).map(|_| 0),
            M::StatusIcon(args) => {
                crate::startup_frontend_packets::status_icon(self, args).map(|_| 0)
            }
            M::StatusLine(args) => {
                crate::startup_frontend_packets::status_line(self, args).map(|_| 0)
            }
            M::CardGrid => crate::startup_frontend_packets::card_grid(self).map(|_| 0),
            M::SelectBorder => crate::startup_frontend_packets::select_border(self).map(|_| 0),
            M::PauseModulation(rgb) => {
                crate::startup_frontend_packets::save_background(self, rgb).map(|_| 0)
            }
            M::ResetCurrent(argument) => {
                crate::startup_main_menu::reset_current(self, argument).map(|_| 0)
            }
            M::ProgressReset => crate::startup_scene_select::reset_progress(self).map(|_| 0),
            M::ProgressReload => {
                crate::startup_scene_select::reset_runtime_progress(self).map(|_| 0)
            }
            M::ProgressReconcile => crate::startup_scene_select::reconcile(self).map(|_| 0),
            M::CardIcon(args) => crate::startup_frontend_packets::card_icon(self, args).map(|()| 0),
            M::CardSlots => crate::startup_memory_menu::slots(self).map(|()| 0),
            M::CardBook([x, y, sprite, opacity]) => {
                crate::startup_hud_leaves::execute_2c420(self, [x, y, sprite, opacity, 0, 0, 0, 0])
                    .map(|()| 0)
            }
            M::CardGate => crate::startup_ui_gates::execute_283bc(self, 110, 130),
            M::OptionsSprite(args) => crate::startup_hud_leaves::execute_2c420(
                self,
                [
                    args[0], args[1], args[2], args[3], args[4], args[5], args[6], 0,
                ],
            )
            .map(|_| 0),
            M::ViewReset => {
                crate::startup_view_offset::execute(
                    crate::startup_view_offset::GAME,
                    |p, a, v| {
                        if let Some(v) = v {
                            self.store(p, a, 2, v).map(|()| 0)
                        } else {
                            self.read(p, a, 2)
                        }
                    },
                )?;
                Ok(0)
            }
            M::InputSequences => crate::startup_input_sequences::execute(self, 0).map(|()| 0),
            M::InputEdges => {
                crate::startup_outer_leaves::execute_13af4(self, |_| {})?;
                let previous = self.read(0x13B20, 0x7DF98, 4)?;
                let actions = self.read(0x13B24, 0x7DF94, 4)?;
                let ticks = self.read(0x13B2C, 0x7E534, 4)?;
                self.store(0x13B38, 0x7DF8C, 4, !previous & actions)?;
                self.store(0x13B44, 0x7DF88, 4, previous & !actions)?;
                self.store(0x13B48, 0x7DF98, 4, actions)?;
                if ticks == 0 {
                    let previous = self.read(0x13B54, 0x7DFA8, 4)?;
                    let current = self.read(0x13B58, 0x7DFAC, 4)?;
                    self.store(0x13B64, 0x7DF64, 4, !previous & current)?;
                    self.store(0x13B68, 0x7DFA8, 4, current)?;
                }
                Ok(0)
            }
            M::CardHeader => crate::startup_memory_menu::card::header(self).map(|()| 0),
            M::LanguageGate => crate::startup_ui_gates::execute_283bc(self, 100, 120),
            M::Flag(args) => {
                let screen = self.state.engine.static_screen;
                crate::startup_language_flags::draw(self, screen, args).map(|()| 0)
            }
            M::GateAt([x, y]) => crate::startup_ui_gates::execute_283bc(self, x, y),
            M::Gate => crate::startup_ui_gates::execute_283bc(self, 170, 186),
            M::Background => crate::startup_frontend_packets::background(self),
            M::Decoration(color) => {
                crate::startup_frontend_packets::decoration(self, color).map(|_| 0)
            }
            M::FadeActive => self.read(0x299A8, 0x7D148, 4),
            M::Fade => crate::startup_fade_state::execute_select(self, 1, |_| {}).map(|_| 0),
            M::Unlock => {
                let flags = self.read(0x16D54, 0x84716, 1)?;
                self.store(0x16D64, 0x84716, 1, flags | 0x20)?;
                crate::startup_scene_select::reconcile(self)?;
                Ok(0)
            }
            other => {
                self.service
                    .call_observed(&mut self.state, Call::Menu(other), &mut self.observe)
            }
        }
    }
}
impl<S: Service, O: FnMut(Store)> crate::startup_scene_select::Owner for Adapter<'_, '_, S, O> {
    fn read(&mut self, p: u32, a: u32, w: u8) -> Result<u32, ActorError> {
        self.read(p, a, w)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.store(p, a, w, v)
    }
    fn call(&mut self, c: crate::startup_scene_select::Call) -> Result<u32, ActorError> {
        if let crate::startup_scene_select::Call::Query1755C(level, map) = c {
            return crate::startup_post_state::query_1755c(level, map, |p, a| self.read(p, a, 4));
        }
        Err(ActorError::Unsupported {
            what: format!("frontend scene select {c:?}"),
            site: None,
        })
    }
}
impl<S: Service, O: FnMut(Store)> crate::startup_fade_state::Owner for Adapter<'_, '_, S, O> {
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        self.read(p, a, 4)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.store(p, a, w, v)
    }
    fn call(&mut self, c: crate::startup_fade_state::Call) -> Result<u32, ActorError> {
        if let crate::startup_fade_state::Call::Sound52520 { a0, a1 } = c {
            return self.service.call_observed(
                &mut self.state,
                Call::Menu(crate::startup_main_menu::Call::VolumeRamp([a0, a1])),
                &mut self.observe,
            );
        }
        Err(ActorError::Unsupported {
            what: format!("frontend fade {c:?}"),
            site: None,
        })
    }
}

pub(crate) fn resume_after_select<S: Service, O: FnMut(Store)>(
    adapter: &mut Adapter<'_, '_, S, O>,
) -> Result<(), ActorError> {
    crate::startup_ui_counters::execute_2fbb0(adapter)?;
    crate::startup_outer_leaves::execute_29334(adapter, |_| {})?;
    crate::startup_outer_leaves::execute_28cfc(adapter)?;
    if crate::startup_ui_gates::execute_28770(adapter, 1)?.is_some() {
        return crate::unsupported("Select resumed into a Start release wait");
    }
    crate::startup_outer_leaves::execute_59684(adapter)
}
