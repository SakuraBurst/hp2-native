//! Source530F0..534E8 on the live DPSX, request, driver and context owners.
use super::*;
use crate::value::{Ptr, Value};

fn read(world: &World, address: u32) -> Result<u32, ActorError> {
    world.dpsx_u32(
        address
            .checked_sub(world.guest.dpsx_base)
            .ok_or_else(|| failure(format!("foreign sound zone {address:X}"), None))?,
    )
}
fn write(
    world: &mut World,
    pc: u32,
    address: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), ActorError> {
    let offset = address
        .checked_sub(world.guest.dpsx_base)
        .ok_or_else(|| failure(format!("foreign sound zone {address:X}"), None))?;
    world.store(Ptr::Dpsx(offset), Value::Int(value as i32))?;
    observe(Event::Zone(crate::effect_nodes::Store {
        pc,
        address,
        width: 4,
        value,
    }));
    Ok(())
}
fn request(
    world: &mut World,
    pc: u32,
    offset: u32,
    value: u32,
    observe: &mut dyn FnMut(Event),
) -> Result<(), ActorError> {
    world
        .engine
        .sound_request
        .write_word(pc, offset, value, |s| {
            observe(Event::Start(StartEvent::Request(s)))
        })
}
impl NativeSound {
    pub(super) fn zones_frame(
        &mut self,
        world: &mut World,
        half: u16,
        observe: &mut dyn FnMut(Event),
    ) -> Result<crate::sound_native_table::FrameServiceReport, ActorError> {
        let first = self
            .table
            .resource_word(0x530D0, 0x7DA18)
            .map_err(|e| failure(e, None))?;
        let second = if first == 0 {
            None
        } else {
            Some(
                self.table
                    .resource_word(0x530E0, 0x7DA1C)
                    .map_err(|e| failure(e, None))?,
            )
        };
        if first == 0 || second == Some(0) {
            return self
                .table
                .frame_service_53088(Some(half), |e| {
                    observe(Event::Start(StartEvent::Context(e)))
                })
                .map_err(|e| failure(e, None));
        }
        // Read the signed source count from its actual DPSX allocation. The bounds of every
        // row remain checked by read/write; no reference rows or guessed payload are supplied.
        let count = read(world, first)? as i32;
        for i in 0..count {
            let row = first
                .wrapping_add(4)
                .wrapping_add((i as u32).wrapping_mul(0x28));
            write(world, 0x5311C, row.wrapping_add(0x20), 0, observe)?;
            let dx = (read(world, row)? as i32).wrapping_sub(world.engine.camera_eye[0]) >> 6;
            let dz = (read(world, row.wrapping_add(8))? as i32)
                .wrapping_sub(world.engine.camera_eye[2])
                >> 6;
            let distance = world
                .tables
                .sqrt(dx.wrapping_mul(dx).wrapping_add(dz.wrapping_mul(dz)))?
                .wrapping_shl(1) as u32;
            let id = read(world, row.wrapping_add(0x18))?;
            write(world, 0x53134, row.wrapping_add(0xC), distance, observe)?;
            if id & 0x10000 == 0 && distance < read(world, row.wrapping_add(0x14))? {
                for j in 0..count {
                    let other = first
                        .wrapping_add(4)
                        .wrapping_add((j as u32).wrapping_mul(0x28));
                    if id == read(world, other.wrapping_add(0x18))? {
                        let mask =
                            read(world, other.wrapping_add(0x20))? | 1u32.wrapping_shl(i as u32);
                        write(world, 0x53190, other.wrapping_add(0x20), mask, observe)?;
                    }
                }
            }
        }
        let mut reverb = [u32::from(half & 0x7F00) >> 8; 2];
        for i in 0..count {
            let row = first
                .wrapping_add(4)
                .wrapping_add((i as u32).wrapping_mul(0x28));
            request(world, 0x53204, 0, 2, observe)?;
            let inner = read(world, row.wrapping_add(0x10))?;
            request(world, 0x53210, 0x20, inner, observe)?;
            let outer = read(world, row.wrapping_add(0x14))?;
            request(world, 0x53224, 0x24, outer, observe)?;
            let distance = read(world, row.wrapping_add(0xC))?;
            crate::startup_object_sound::apply_52f64(
                &mut world.engine.sound_request,
                distance,
                0,
                &mut |e| match e {
                    crate::startup_object_sound::Event::Store(s) => {
                        observe(Event::Start(StartEvent::Request(s)))
                    }
                    crate::startup_object_sound::Event::Sound(e) => observe(e),
                },
            )?;
            let id = read(world, row.wrapping_add(0x18))?;
            if id & 0x10000 != 0 {
                let gain = read(world, row.wrapping_add(0x1C))? as i32;
                for (channel, offset) in reverb.iter_mut().zip([0x14, 0x18]) {
                    // MULT/MFLO, then signed division by127 (compiler magic81020409).
                    let v =
                        (world.engine.sound_request.word(offset)? as i32).wrapping_mul(gain) / 127;
                    if (*channel as i32).wrapping_abs() < v.wrapping_abs() {
                        *channel = v as u32;
                    }
                }
                continue;
            }
            world
                .engine
                .sound_request
                .write_half(0x53318, 0xE, u16::MAX, |s| {
                    observe(Event::Start(StartEvent::Request(s)))
                })?;
            let group = read(world, row.wrapping_add(0x24))?;
            request(world, 0x53320, 8, group, observe)?;
            let mut nearer = false;
            for j in 0..count {
                let other = first
                    .wrapping_add(4)
                    .wrapping_add((j as u32).wrapping_mul(0x28));
                if read(world, other.wrapping_add(0x18))? == id
                    && read(world, other.wrapping_add(0xC))? < distance
                {
                    nearer = true;
                }
            }
            if nearer {
                continue;
            }
            let active = read(world, row.wrapping_add(0x20))? != 0;
            let status = self
                .table
                .query_52dc0(0, &mut world.engine.sound_request, |s| {
                    observe(Event::Start(StartEvent::Request(s)))
                })
                .map_err(|e| failure(e, None))?;
            if !active {
                if status != 0 {
                    self.table
                        .stop_52d8c(0, &world.engine.sound_request, &mut |s| {
                            observe(Event::Group(s))
                        })
                        .map_err(|e| failure(e, None))?;
                }
            } else if status != 0 {
                self.services
                    .adjust_with_source(
                        &mut self.table,
                        0,
                        &mut world.engine.sound_request,
                        self.inputs.parameter_address,
                        self.inputs.io_budget,
                        Some(crate::sound_native_table::DpsxMapping {
                            base: world.guest.dpsx_base,
                            source: &world.dpsx,
                            writes: &world.dpsx_state,
                        }),
                        &mut |e| observe(Event::Start(e)),
                    )
                    .map_err(|e| failure(e, None))?;
            } else {
                let mut group = group;
                if group == 0 {
                    let n = read(
                        world,
                        second.ok_or_else(|| failure("missing second sound table", None))?,
                    )?;
                    group = self
                        .table
                        .construct_group_52cb0(0, n, &mut |s| observe(Event::Group(s)))
                        .map_err(|e| failure(e, None))?
                        .returned;
                    write(world, 0x533D8, row.wrapping_add(0x24), group, observe)?;
                }
                let flags = world.engine.sound_request.word(0)? | 9;
                request(world, 0x533F4, 0, flags, observe)?;
                let header = self
                    .table
                    .resource_word(0x533E8, 0x7DA08)
                    .map_err(|e| failure(e, None))?;
                request(world, 0x533FC, 4, header, observe)?;
                world
                    .engine
                    .sound_request
                    .write_half(0x53408, 0xC, id as u16, |s| {
                        observe(Event::Start(StartEvent::Request(s)))
                    })?;
                request(world, 0x53414, 8, group, observe)?;
                let volume = read(world, row.wrapping_add(0x1C))?;
                request(world, 0x53420, 0x10, volume, observe)?;
                self.services
                    .start_zone(
                        &mut self.table,
                        &mut world.engine.sound_request,
                        self.inputs.parameter_address,
                        self.inputs.io_budget,
                        crate::sound_native_table::DpsxMapping {
                            base: world.guest.dpsx_base,
                            source: &world.dpsx,
                            writes: &world.dpsx_state,
                        },
                        &mut |e| observe(Event::Start(e)),
                    )
                    .map_err(|e| failure(e, None))?;
                for j in 0..count {
                    let other = first
                        .wrapping_add(4)
                        .wrapping_add((j as u32).wrapping_mul(0x28));
                    if read(world, other.wrapping_add(0x18))? == id {
                        write(world, 0x53468, other.wrapping_add(0x24), group, observe)?;
                    }
                }
            }
        }
        self.table
            .frame_reverb(reverb, |e| observe(Event::Start(StartEvent::Context(e))))
            .map_err(|e| failure(e, None))?;
        Ok(crate::sound_native_table::FrameServiceReport {
            environment_volume: u32::from(half & 0x7F00) >> 8,
            first_table: first,
            second_table: second,
        })
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    fn pan(inner: u32, outer: u32, distance: u32, angle: i32) -> Vec<(u32, u32, u32)> {
        let mut request = crate::startup_sound_request::Scratch::unknown();
        request.write_word(0, 0x20, inner, |_| {}).unwrap();
        request.write_word(0, 0x24, outer, |_| {}).unwrap();
        let mut stores = Vec::new();
        crate::startup_object_sound::apply_52f64(&mut request, distance, angle as u32, &mut |e| {
            if let crate::startup_object_sound::Event::Store(s) = e {
                stores.push((s.pc, s.address - 0x7F7B8, s.value))
            }
        })
        .unwrap();
        stores
    }
    #[test]
    fn attenuation_unsigned_boundaries_and_all_pan_quadrants() {
        for (distance, volume) in [(0, 127), (100, 127), (150, 63), (200, 0), (201, 0)] {
            let stores = pan(100, 200, distance, 0);
            assert_eq!(stores.last().unwrap().2, volume);
        }
        let final_channels = |angle| {
            let mut channels = [0; 2];
            for (_, offset, value) in pan(0, 100, 0, angle) {
                channels[((offset - 0x14) / 4) as usize] = value as i32;
            }
            channels
        };
        assert_eq!(final_channels(0), [127, 127]);
        assert_eq!(final_channels(512), [127, 63]);
        assert_eq!(final_channels(1024), [-127, 0]);
        assert_eq!(final_channels(1536), [-127, 63]);
        assert_eq!(final_channels(2048), [127, -127]);
        assert_eq!(final_channels(2560), [63, -127]);
        assert_eq!(final_channels(3072), [0, 127]);
        assert_eq!(final_channels(3584), [63, 127]);
        assert_eq!(pan(100, 100, 100, 0).last().unwrap().2, 127);
        assert_eq!(pan(0, 0xFFFF_FFFF, 0, 0).last().unwrap().2, 0);
    }
}
