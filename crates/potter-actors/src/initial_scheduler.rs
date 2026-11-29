//! Source-ordered primary and secondary scheduler entry gates.
//!
//! The helper only interprets one already selected object through the caller's live owner. It does
//! not remove objects, run animation/VM callbacks, perform caller cleanup or advance a list.

use crate::ActorError;
use crate::actor_bootstrap::ObjectId;
use crate::initial_objects::{PoolKind, PoolObject};
use crate::value::{Ptr, Value};

/// Borrowed live state needed by the entry gates. Every access is a complete 32-bit word.
pub trait GateOwner {
    /// Reads one object field at the instruction that performs the source load.
    fn read_word(&mut self, object: PoolObject, offset: u32, pc: u32) -> Result<Value, ActorError>;

    /// Writes one scalar object field at the instruction that performs the source store.
    fn write_word(
        &mut self,
        object: PoolObject,
        offset: u32,
        value: u32,
        pc: u32,
    ) -> Result<(), ActorError>;

    /// Reads global word `0x000803E4` at its source load.
    fn read_word_803e4(&mut self, pc: u32) -> Result<u32, ActorError>;

    /// Stores the entry next link in mutable global `0x0007E46C`.
    fn write_saved_next(&mut self, next: Option<PoolObject>, pc: u32) -> Result<(), ActorError>;

    /// Decodes an object link read at `pc` while walking `list`. The default treats `Ptr::Object`
    /// as an index in `list`'s pool; a live owner returns the target's own memory pool instead.
    fn decode_link(
        &mut self,
        value: Value,
        list: PoolKind,
        pc: u32,
    ) -> Result<Option<PoolObject>, ActorError> {
        object_pointer(value, list, pc)
    }
}

/// How a skipped object obtains its successor after the helper returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum AdvanceSource {
    /// Primary `0x0003AD9C` reloads the live saved-next global.
    LiveSavedNext,
    /// Secondary `0x0003AE18` uses the next link captured at entry instead.
    EntryNext,
}

/// The source gate that prevents callbacks for an object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum GateReason {
    /// One of the two object-flag visibility masks rejected the object.
    Visibility {
        /// Instruction that loaded or reloaded object flags.
        read_pc: u32,
        /// Conditional branch that selected the skip.
        branch_pc: u32,
        /// Mask whose all-set value selects the skip.
        mask: u32,
    },
    /// Global `0x000803E4` and a nonzero object `+0xA4` have no common bits.
    ObjectGate {
        /// Global load `0x0003AD4C`.
        global_pc: u32,
        /// Object `+0xA4` load `0x0003AD5C`.
        object_pc: u32,
        /// Conditional branch `0x0003AD70` that selected the skip.
        branch_pc: u32,
    },
}

/// Action required from the caller after a successful entry-gate pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub enum Decision {
    /// Call the real `0x0003A0C0` removal path later; this helper has not removed anything.
    Remove,
    /// Run the ordinary callback sequence later and then reload live saved next.
    Callbacks {
        /// Whether the sequence includes animation advance `0x0003A2B0`.
        animation: bool,
    },
    /// Skip callbacks and advance using the specified source.
    Skip {
        /// Exact source gate and PCs that selected the skip.
        reason: GateReason,
        /// Successor source required by this scheduler variant.
        advance: AdvanceSource,
    },
}

/// Entry link and decision for one already selected object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, hp2_checkpoint::Snapshot)]
pub struct Selection {
    /// Object `+0x0C` captured before any removal or callback decision.
    pub entry_next: Option<PoolObject>,
    /// Caller action selected by the source gates.
    pub decision: Decision,
}

/// Evaluates primary `0x0003ACC0..0x0003AD78` or secondary
/// `0x0003ADCC..0x0003AE1C` against the caller's live owner.
///
/// `pass` is the list walk that selected `object` (`0x0003ACC0` primary, `0x0003ADCC` secondary);
/// it chooses the gates. The object's own pool only identifies its storage: a primary object
/// linked into the secondary list gets the secondary gates.
pub fn select(
    owner: &mut impl GateOwner,
    object: PoolObject,
    pass: PoolKind,
) -> Result<Selection, ActorError> {
    match pass {
        PoolKind::Primary => select_primary(owner, object),
        PoolKind::Secondary => select_secondary(owner, object),
    }
}

fn scalar(value: Value, pc: u32) -> Result<u32, ActorError> {
    value
        .int(&format!("scheduler scalar read at {pc:#010x}"))
        .map(|value| value as u32)
}

pub(crate) fn object_pointer(
    value: Value,
    pool: PoolKind,
    pc: u32,
) -> Result<Option<PoolObject>, ActorError> {
    match value {
        Value::Int(0) => Ok(None),
        Value::Ptr(Ptr::Object(index)) => Ok(Some(PoolObject {
            pool,
            object: ObjectId(index),
        })),
        Value::Int(value) => Err(ActorError::Kind(format!(
            "scheduler object pointer at {pc:#010x}: expected null or Object, got {value:#x}"
        ))),
        Value::Ptr(pointer) => Err(ActorError::Kind(format!(
            "scheduler object pointer at {pc:#010x}: expected null or Object, got {pointer:?}"
        ))),
    }
}

fn select_primary(owner: &mut impl GateOwner, object: PoolObject) -> Result<Selection, ActorError> {
    let flags = scalar(owner.read_word(object, 0x9C, 0x0003_ACC0)?, 0x0003_ACC0)?;
    let next_value = owner.read_word(object, 0x0C, 0x0003_ACC4)?;
    let entry_next = owner.decode_link(next_value, PoolKind::Primary, 0x0003_ACC4)?;
    owner.write_saved_next(entry_next, 0x0003_ACD0)?;
    if flags & 4 != 0 {
        return Ok(Selection {
            entry_next,
            decision: Decision::Remove,
        });
    }

    let current = scalar(owner.read_word(object, 0xA0, 0x0003_ACEC)?, 0x0003_ACEC)?;
    if current & 0x4000_0000 != 0 {
        let parent_value = owner.read_word(object, 0xD8, 0x0003_AD08)?;
        let cleared = current & 0xFFFE_777F;
        owner.write_word(object, 0xA0, cleared, 0x0003_AD10)?;
        let parent_flags = match owner.decode_link(parent_value, PoolKind::Primary, 0x0003_AD14)? {
            Some(parent) => scalar(owner.read_word(parent, 0xA0, 0x0003_AD14)?, 0x0003_AD14)?,
            // A null guest parent still performs lw [0xA0], not a host null dereference.
            // This is the BIOS A0 export's `lui t0,0` instruction (0x3C080000):
            // ROM BFC10010 -> RAM 510 (BFC00448), then 510 -> A0 (BFC042C4).
            // Only its 0x18880 mask is consumed. In particular, an orphaned SquareShadow
            // must reach its own property-130/B3 termination after 39D7C clears the link.
            None => 0x3C08_0000,
        };
        owner.write_word(
            object,
            0xA0,
            cleared | (parent_flags & 0x0001_8880),
            0x0003_AD24,
        )?;
    }

    let current = scalar(owner.read_word(object, 0xA0, 0x0003_AD28)?, 0x0003_AD28)?;
    if current & 0x0001_8000 == 0x0001_8000 {
        return Ok(skip(
            entry_next,
            GateReason::Visibility {
                read_pc: 0x0003_AD28,
                branch_pc: 0x0003_AD34,
                mask: 0x0001_8000,
            },
            AdvanceSource::LiveSavedNext,
        ));
    }
    if current & 0x880 == 0x880 {
        return Ok(skip(
            entry_next,
            GateReason::Visibility {
                read_pc: 0x0003_AD28,
                branch_pc: 0x0003_AD40,
                mask: 0x880,
            },
            AdvanceSource::LiveSavedNext,
        ));
    }

    let global = owner.read_word_803e4(0x0003_AD4C)?;
    if global != 0 {
        let object_gate = scalar(owner.read_word(object, 0xA4, 0x0003_AD5C)?, 0x0003_AD5C)?;
        if global & object_gate == 0 && object_gate != 0 {
            return Ok(skip(
                entry_next,
                GateReason::ObjectGate {
                    global_pc: 0x0003_AD4C,
                    object_pc: 0x0003_AD5C,
                    branch_pc: 0x0003_AD70,
                },
                AdvanceSource::LiveSavedNext,
            ));
        }
    }
    Ok(Selection {
        entry_next,
        decision: Decision::Callbacks { animation: true },
    })
}

fn select_secondary(
    owner: &mut impl GateOwner,
    object: PoolObject,
) -> Result<Selection, ActorError> {
    let flags = scalar(owner.read_word(object, 0x9C, 0x0003_ADCC)?, 0x0003_ADCC)?;
    let next_value = owner.read_word(object, 0x0C, 0x0003_ADD0)?;
    let entry_next = owner.decode_link(next_value, PoolKind::Secondary, 0x0003_ADD0)?;
    owner.write_saved_next(entry_next, 0x0003_ADDC)?;
    if flags & 4 != 0 {
        return Ok(Selection {
            entry_next,
            decision: Decision::Remove,
        });
    }

    let current = scalar(owner.read_word(object, 0xA0, 0x0003_ADF8)?, 0x0003_ADF8)?;
    if current & 0x0001_8000 == 0x0001_8000 {
        return Ok(skip(
            entry_next,
            GateReason::Visibility {
                read_pc: 0x0003_ADF8,
                branch_pc: 0x0003_AE04,
                mask: 0x0001_8000,
            },
            AdvanceSource::EntryNext,
        ));
    }
    if current & 0x880 == 0x880 {
        return Ok(skip(
            entry_next,
            GateReason::Visibility {
                read_pc: 0x0003_ADF8,
                branch_pc: 0x0003_AE0C,
                mask: 0x880,
            },
            AdvanceSource::EntryNext,
        ));
    }
    Ok(Selection {
        entry_next,
        decision: Decision::Callbacks { animation: false },
    })
}

fn skip(next: Option<PoolObject>, reason: GateReason, advance: AdvanceSource) -> Selection {
    Selection {
        entry_next: next,
        decision: Decision::Skip { reason, advance },
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Operation {
        Read {
            object: PoolObject,
            offset: u32,
            pc: u32,
        },
        Write {
            object: PoolObject,
            offset: u32,
            value: u32,
            pc: u32,
        },
        ReadGlobal {
            pc: u32,
        },
        SaveNext {
            next: Option<PoolObject>,
            pc: u32,
        },
    }

    struct Mock {
        fields: Vec<(PoolObject, u32, Value)>,
        global: u32,
        operations: Vec<Operation>,
        fail_pc: Option<u32>,
    }

    impl Mock {
        fn new(object: PoolObject, next: Option<PoolObject>) -> Self {
            let mut mock = Self {
                fields: Vec::new(),
                global: 0,
                operations: Vec::new(),
                fail_pc: None,
            };
            mock.set(object, 0x9C, 0);
            mock.set_value(
                object,
                0x0C,
                next.map_or(Value::ZERO, |next| Value::Ptr(Ptr::Object(next.object.0))),
            );
            mock.set(object, 0xA0, 0);
            mock.set(object, 0xD8, 0);
            mock.set(object, 0xA4, 0);
            mock
        }

        fn set(&mut self, object: PoolObject, offset: u32, value: u32) {
            self.set_value(object, offset, Value::Int(value as i32));
        }

        fn set_value(&mut self, object: PoolObject, offset: u32, value: Value) {
            if let Some((_, _, current)) = self
                .fields
                .iter_mut()
                .find(|(candidate, at, _)| *candidate == object && *at == offset)
            {
                *current = value;
            } else {
                self.fields.push((object, offset, value));
            }
        }

        fn get(&self, object: PoolObject, offset: u32) -> u32 {
            self.fields
                .iter()
                .find(|(candidate, at, _)| *candidate == object && *at == offset)
                .and_then(|(_, _, value)| value.int("mock field").ok())
                .unwrap() as u32
        }

        fn fail(&mut self, operation: &Operation) -> Result<(), ActorError> {
            let pc = match operation {
                Operation::Read { pc, .. }
                | Operation::Write { pc, .. }
                | Operation::ReadGlobal { pc }
                | Operation::SaveNext { pc, .. } => *pc,
            };
            self.operations.push(operation.clone());
            if self.fail_pc == Some(pc) {
                return Err(ActorError::Range(format!("injected failure at {pc:#010x}")));
            }
            Ok(())
        }

        fn reads(&self) -> Vec<Operation> {
            self.operations.clone()
        }
    }

    impl GateOwner for Mock {
        fn read_word(
            &mut self,
            object: PoolObject,
            offset: u32,
            pc: u32,
        ) -> Result<Value, ActorError> {
            self.fail(&Operation::Read { object, offset, pc })?;
            self.fields
                .iter()
                .find(|(candidate, at, _)| *candidate == object && *at == offset)
                .map(|(_, _, value)| *value)
                .ok_or_else(|| ActorError::Range(format!("missing mock field +{offset:#x}")))
        }

        fn write_word(
            &mut self,
            object: PoolObject,
            offset: u32,
            value: u32,
            pc: u32,
        ) -> Result<(), ActorError> {
            self.fail(&Operation::Write {
                object,
                offset,
                value,
                pc,
            })?;
            self.set(object, offset, value);
            Ok(())
        }

        fn read_word_803e4(&mut self, pc: u32) -> Result<u32, ActorError> {
            self.fail(&Operation::ReadGlobal { pc })?;
            Ok(self.global)
        }

        fn write_saved_next(
            &mut self,
            next: Option<PoolObject>,
            pc: u32,
        ) -> Result<(), ActorError> {
            self.fail(&Operation::SaveNext { next, pc })
        }
    }

    fn object(pool: PoolKind) -> PoolObject {
        PoolObject {
            pool,
            object: ObjectId(17),
        }
    }

    fn next(pool: PoolKind) -> PoolObject {
        PoolObject {
            pool,
            object: ObjectId(23),
        }
    }

    fn parent() -> PoolObject {
        PoolObject {
            pool: PoolKind::Primary,
            object: ObjectId(9),
        }
    }

    fn read(object: PoolObject, offset: u32, pc: u32) -> Operation {
        Operation::Read { object, offset, pc }
    }

    fn write(object: PoolObject, offset: u32, value: u32, pc: u32) -> Operation {
        Operation::Write {
            object,
            offset,
            value,
            pc,
        }
    }

    fn save(next: Option<PoolObject>, pc: u32) -> Operation {
        Operation::SaveNext { next, pc }
    }

    #[test]
    fn removal_follows_saved_next_and_does_not_read_a0() {
        for (pool, read_pc, next_pc, save_pc) in [
            (PoolKind::Primary, 0x3ACC0, 0x3ACC4, 0x3ACD0),
            (PoolKind::Secondary, 0x3ADCC, 0x3ADD0, 0x3ADDC),
        ] {
            let object = object(pool);
            let next = next(pool);
            let mut mock = Mock::new(object, Some(next));
            mock.set(object, 0x9C, 4);
            mock.set(object, 0xA0, 0xFFFF_FFFF);
            assert_eq!(
                select(&mut mock, object, object.pool).unwrap(),
                Selection {
                    entry_next: Some(next),
                    decision: Decision::Remove,
                }
            );
            assert_eq!(
                mock.reads(),
                [
                    read(object, 0x9C, read_pc),
                    read(object, 0x0C, next_pc),
                    save(Some(next), save_pc),
                ]
            );
        }
    }

    #[test]
    fn primary_inheritance_clears_before_parent_read_then_rereads_current() {
        let object = object(PoolKind::Primary);
        let next = next(PoolKind::Primary);
        let parent = parent();
        let mut mock = Mock::new(object, Some(next));
        mock.set(object, 0xA0, 0x4002_8000);
        mock.set_value(object, 0xD8, Value::Ptr(Ptr::Object(parent.object.0)));
        mock.set(parent, 0xA0, 0x0000_8000);
        mock.set(object, 0xA4, 0);
        assert_eq!(
            select(&mut mock, object, object.pool).unwrap().decision,
            Decision::Callbacks { animation: true }
        );
        assert_eq!(mock.get(object, 0xA0), 0x4002_8000);
        assert_eq!(
            mock.reads(),
            [
                read(object, 0x9C, 0x3ACC0),
                read(object, 0x0C, 0x3ACC4),
                save(Some(next), 0x3ACD0),
                read(object, 0xA0, 0x3ACEC),
                read(object, 0xD8, 0x3AD08),
                write(object, 0xA0, 0x4002_0000, 0x3AD10),
                read(parent, 0xA0, 0x3AD14),
                write(object, 0xA0, 0x4002_8000, 0x3AD24),
                read(object, 0xA0, 0x3AD28),
                Operation::ReadGlobal { pc: 0x3AD4C },
            ]
        );
    }

    #[test]
    fn invalid_parent_is_rejected_at_dereference_after_the_clear_store() {
        let object = object(PoolKind::Primary);
        let next = next(PoolKind::Primary);
        let mut mock = Mock::new(object, Some(next));
        mock.set(object, 0xA0, 0x4002_8000);
        mock.set_value(object, 0xD8, Value::Ptr(Ptr::Heap(0x44)));
        let error = select(&mut mock, object, object.pool).unwrap_err();
        assert!(error.to_string().contains("0x0003ad14"), "{error}");
        assert_eq!(mock.get(object, 0xA0), 0x4002_0000);
        assert_eq!(
            mock.reads(),
            [
                read(object, 0x9C, 0x3ACC0),
                read(object, 0x0C, 0x3ACC4),
                save(Some(next), 0x3ACD0),
                read(object, 0xA0, 0x3ACEC),
                read(object, 0xD8, 0x3AD08),
                write(object, 0xA0, 0x4002_0000, 0x3AD10),
            ]
        );
    }

    #[test]
    fn null_parent_reads_the_source_bios_export_word_before_shadow_termination() {
        let object = object(PoolKind::Primary);
        let next = next(PoolKind::Primary);
        let mut mock = Mock::new(object, Some(next));
        mock.set(object, 0xA0, 0x4001_8880);
        mock.set(object, 0xD8, 0);
        mock.global = 0;
        let selected = select(&mut mock, object, object.pool).unwrap();
        assert!(matches!(selected.decision, Decision::Callbacks { .. }));
        assert_eq!(mock.get(object, 0xA0), 0x4000_0000);
        assert!(
            mock.reads()
                .contains(&write(object, 0xA0, 0x4000_0000, 0x3AD24))
        );
    }

    #[test]
    fn primary_visibility_skips_use_live_saved_next_and_exact_pcs() {
        for (flags, branch_pc, mask) in
            [(0x0001_8000, 0x3AD34, 0x0001_8000), (0x880, 0x3AD40, 0x880)]
        {
            let object = object(PoolKind::Primary);
            let next = next(PoolKind::Primary);
            let mut mock = Mock::new(object, Some(next));
            mock.set(object, 0xA0, flags);
            assert_eq!(
                select(&mut mock, object, object.pool).unwrap(),
                Selection {
                    entry_next: Some(next),
                    decision: Decision::Skip {
                        reason: GateReason::Visibility {
                            read_pc: 0x3AD28,
                            branch_pc,
                            mask,
                        },
                        advance: AdvanceSource::LiveSavedNext,
                    },
                }
            );
            assert_eq!(
                mock.reads(),
                [
                    read(object, 0x9C, 0x3ACC0),
                    read(object, 0x0C, 0x3ACC4),
                    save(Some(next), 0x3ACD0),
                    read(object, 0xA0, 0x3ACEC),
                    read(object, 0xA0, 0x3AD28),
                ]
            );
        }
    }

    #[test]
    fn secondary_visibility_skips_use_entry_next_without_global_read() {
        for (flags, branch_pc, mask) in
            [(0x0001_8000, 0x3AE04, 0x0001_8000), (0x880, 0x3AE0C, 0x880)]
        {
            let object = object(PoolKind::Secondary);
            let next = next(PoolKind::Secondary);
            let mut mock = Mock::new(object, Some(next));
            mock.set(object, 0xA0, flags);
            mock.global = 0xFFFF_FFFF;
            assert_eq!(
                select(&mut mock, object, object.pool).unwrap(),
                Selection {
                    entry_next: Some(next),
                    decision: Decision::Skip {
                        reason: GateReason::Visibility {
                            read_pc: 0x3ADF8,
                            branch_pc,
                            mask,
                        },
                        advance: AdvanceSource::EntryNext,
                    },
                }
            );
            assert_eq!(
                mock.reads(),
                [
                    read(object, 0x9C, 0x3ADCC),
                    read(object, 0x0C, 0x3ADD0),
                    save(Some(next), 0x3ADDC),
                    read(object, 0xA0, 0x3ADF8),
                ]
            );
        }
    }

    #[test]
    fn null_global_avoids_a4_and_primary_and_secondary_callbacks_differ() {
        let primary = object(PoolKind::Primary);
        let mut primary_mock = Mock::new(primary, None);
        primary_mock.set(primary, 0xA4, 0xFFFF_FFFF);
        assert_eq!(
            select(&mut primary_mock, primary, primary.pool)
                .unwrap()
                .decision,
            Decision::Callbacks { animation: true }
        );
        assert_eq!(
            primary_mock.reads(),
            [
                read(primary, 0x9C, 0x3ACC0),
                read(primary, 0x0C, 0x3ACC4),
                save(None, 0x3ACD0),
                read(primary, 0xA0, 0x3ACEC),
                read(primary, 0xA0, 0x3AD28),
                Operation::ReadGlobal { pc: 0x3AD4C },
            ]
        );

        let secondary = object(PoolKind::Secondary);
        let mut secondary_mock = Mock::new(secondary, None);
        secondary_mock.global = 0xFFFF_FFFF;
        secondary_mock.set(secondary, 0xA4, 0xFFFF_FFFF);
        assert_eq!(
            select(&mut secondary_mock, secondary, secondary.pool)
                .unwrap()
                .decision,
            Decision::Callbacks { animation: false }
        );
        assert_eq!(
            secondary_mock.reads(),
            [
                read(secondary, 0x9C, 0x3ADCC),
                read(secondary, 0x0C, 0x3ADD0),
                save(None, 0x3ADDC),
                read(secondary, 0xA0, 0x3ADF8),
            ]
        );
    }

    #[test]
    fn primary_global_gate_covers_skip_overlap_and_zero_object_gate() {
        for (object_gate, global, skip) in [(1, 2, true), (1, 1, false), (0, 0xFFFF_FFFF, false)] {
            let object = object(PoolKind::Primary);
            let next = next(PoolKind::Primary);
            let mut mock = Mock::new(object, Some(next));
            mock.set(object, 0xA4, object_gate);
            mock.global = global;
            let selection = select(&mut mock, object, object.pool).unwrap();
            if skip {
                assert_eq!(
                    selection.decision,
                    Decision::Skip {
                        reason: GateReason::ObjectGate {
                            global_pc: 0x3AD4C,
                            object_pc: 0x3AD5C,
                            branch_pc: 0x3AD70,
                        },
                        advance: AdvanceSource::LiveSavedNext,
                    }
                );
            } else {
                assert_eq!(selection.decision, Decision::Callbacks { animation: true });
            }
            assert_eq!(
                mock.reads(),
                [
                    read(object, 0x9C, 0x3ACC0),
                    read(object, 0x0C, 0x3ACC4),
                    save(Some(next), 0x3ACD0),
                    read(object, 0xA0, 0x3ACEC),
                    read(object, 0xA0, 0x3AD28),
                    Operation::ReadGlobal { pc: 0x3AD4C },
                    read(object, 0xA4, 0x3AD5C),
                ]
            );
        }
    }

    #[test]
    fn failed_parent_or_store_retains_completed_saved_next_and_clear_prefix() {
        let object = object(PoolKind::Primary);
        let next = next(PoolKind::Primary);
        let parent = parent();
        let mut mock = Mock::new(object, Some(next));
        mock.set(object, 0xA0, 0x4002_8000);
        mock.set_value(object, 0xD8, Value::Ptr(Ptr::Object(parent.object.0)));
        mock.set(parent, 0xA0, 0x0000_8000);
        mock.fail_pc = Some(0x3AD24);
        let error = select(&mut mock, object, object.pool).unwrap_err();
        assert!(error.to_string().contains("0x0003ad24"), "{error}");
        assert_eq!(mock.get(object, 0xA0), 0x4002_0000);
        assert_eq!(
            mock.reads(),
            [
                read(object, 0x9C, 0x3ACC0),
                read(object, 0x0C, 0x3ACC4),
                save(Some(next), 0x3ACD0),
                read(object, 0xA0, 0x3ACEC),
                read(object, 0xD8, 0x3AD08),
                write(object, 0xA0, 0x4002_0000, 0x3AD10),
                read(parent, 0xA0, 0x3AD14),
                write(object, 0xA0, 0x4002_8000, 0x3AD24),
            ]
        );
    }

    #[test]
    fn invalid_entry_next_reports_its_load_pc_without_saved_next_write() {
        for (pool, pc) in [(PoolKind::Primary, 0x3ACC4), (PoolKind::Secondary, 0x3ADD0)] {
            let object = object(pool);
            let mut mock = Mock::new(object, None);
            mock.set_value(object, 0x0C, Value::Int(1));
            let error = select(&mut mock, object, object.pool).unwrap_err();
            assert!(
                error.to_string().contains(&format!("{pc:#010x}")),
                "{error}"
            );
            assert_eq!(mock.reads().len(), 2);
            assert!(
                !mock
                    .reads()
                    .iter()
                    .any(|operation| matches!(operation, Operation::SaveNext { .. }))
            );
        }
    }
}
