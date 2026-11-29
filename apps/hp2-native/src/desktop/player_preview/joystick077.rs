//! Host gamepad transport; the native mapper owns all game semantics.
#[cfg(target_os = "linux")]
mod linux {
    //! Nonblocking Linux joydev transport; game semantics remain in the native pad mapper.
    use crate::player_preview::Pad;
    use std::{
        fs::File,
        io::{self, Read},
    };

    // joydev assigns event numbers in increasing ABS-code order. DualShock drivers can expose
    // trigger axes before ABS_RX/ABS_RY, so raw event2 is not necessarily the right stick.
    #[derive(Clone, Copy)]
    struct AxisMap {
        sticks: [Option<u8>; 4],
        hats: [Option<u8>; 2],
    }
    impl Default for AxisMap {
        fn default() -> Self {
            Self {
                sticks: [Some(0), Some(1), None, None],
                hats: [None, None],
            }
        }
    }
    impl AxisMap {
        fn from_mask(mask: u64) -> Self {
            let number = |code: u32| {
                (mask & (1u64 << code) != 0)
                    .then(|| (mask & ((1u64 << code) - 1)).count_ones() as u8)
            };
            let right = if number(3).is_some() && number(4).is_some() {
                [number(3), number(4)]
            } else {
                [number(2), number(5)]
            };
            Self {
                sticks: [number(0), number(1), right[0], right[1]],
                hats: [number(16), number(17)],
            }
        }
        fn read() -> Self {
            std::fs::read_to_string("/sys/class/input/js0/device/capabilities/abs")
                .ok()
                .and_then(|s| u64::from_str_radix(s.trim(), 16).ok())
                .map(Self::from_mask)
                .unwrap_or_default()
        }
    }

    pub(crate) struct Joystick {
        file: Option<File>,
        pending: Vec<u8>,
        pad: Pad,
        axes: AxisMap,
    }
    impl Joystick {
        pub(crate) fn open() -> Self {
            #[cfg(target_os = "linux")]
            let file = {
                use std::os::unix::fs::OpenOptionsExt;
                //Linux O_NONBLOCK, so an idle controller never stalls the event loop.
                std::fs::OpenOptions::new()
                    .read(true)
                    .custom_flags(0x800)
                    .open("/dev/input/js0")
                    .ok()
            };
            #[cfg(not(target_os = "linux"))]
            let file = None;
            let pad = Pad {
                axes: file.as_ref().map(|_| [128; 4]),
                ..Pad::default()
            };
            Self {
                axes: AxisMap::read(),
                file,
                pending: Vec::new(),
                pad,
            }
        }
        fn event(&mut self, event: [u8; 8]) {
            let value = i16::from_ne_bytes([event[4], event[5]]);
            match event[6] & !0x80 {
                2 => {
                    for (index, number) in self.axes.sticks.iter().enumerate() {
                        if *number == Some(event[7])
                            && let Some(axis) =
                                self.pad.axes.as_mut().and_then(|a| a.get_mut(index))
                        {
                            *axis = ((i32::from(value) + 32768) >> 8) as u8;
                        }
                    }
                    if self.axes.hats[0] == Some(event[7]) {
                        self.pad.left = value < 0;
                        self.pad.right = value > 0;
                    }
                    if self.axes.hats[1] == Some(event[7]) {
                        self.pad.up = value < 0;
                        self.pad.down = value > 0;
                    }
                }
                1 => {
                    let held = value != 0;
                    match event[7] {
                        0 => self.pad.cross = held,
                        1 => self.pad.circle = held,
                        2 => self.pad.triangle = held,
                        3 => self.pad.square = held,
                        5 => self.pad.r1 = held,
                        9 => self.pad.start = held,
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        pub(crate) fn merge(&mut self, mut keyboard: Pad) -> Pad {
            let mut bytes = [0u8; 64];
            for _ in 0..32 {
                let result = match &mut self.file {
                    Some(f) => f.read(&mut bytes),
                    None => break,
                };
                match result {
                    Ok(0) => {
                        self.file = None;
                        self.pad = Pad::default();
                        break;
                    }
                    Ok(n) => self.pending.extend_from_slice(&bytes[..n]),
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => {
                        self.file = None;
                        self.pad = Pad::default();
                        break;
                    }
                }
                while self.pending.len() >= 8 {
                    let Ok(event) = self.pending[..8].try_into() else {
                        break;
                    };
                    self.pending.drain(..8);
                    self.event(event);
                }
            }
            if self.file.is_some() {
                keyboard.axes = self.pad.axes;
                keyboard.cross |= self.pad.cross;
                keyboard.circle |= self.pad.circle;
                keyboard.triangle |= self.pad.triangle;
                keyboard.square |= self.pad.square;
                keyboard.r1 |= self.pad.r1;
                keyboard.start |= self.pad.start;
                keyboard.up |= self.pad.up;
                keyboard.down |= self.pad.down;
                keyboard.left |= self.pad.left;
                keyboard.right |= self.pad.right;
            }
            keyboard
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn sony_trigger_axes_do_not_replace_the_right_stick() {
            let map = AxisMap::from_mask(0x3003F);
            assert_eq!(map.sticks, [Some(0), Some(1), Some(3), Some(4)]);
            assert_eq!(map.hats, [Some(6), Some(7)]);
        }
        #[test]
        fn signed_axes_and_initial_events() {
            let mut joystick = Joystick {
                file: None,
                axes: AxisMap::default(),
                pending: Vec::new(),
                pad: Pad {
                    axes: Some([128; 4]),
                    ..Pad::default()
                },
            };
            for (value, want) in [(i16::MIN, 0), (0, 128), (i16::MAX, 255)] {
                let [a, b] = value.to_ne_bytes();
                joystick.event([0, 0, 0, 0, a, b, 0x82, 0]);
                assert_eq!(joystick.pad.axes.map(|a| a[0]), Some(want));
            }
            joystick.event([0, 0, 0, 0, 1, 0, 0x81, 9]);
            assert!(joystick.pad.start);
            joystick.event([0, 0, 0, 0, 1, 0, 0x81, 8]);
            assert!(!joystick.pad.select);
            joystick.event([0, 0, 0, 0, 0, 0, 1, 9]);
            assert!(!joystick.pad.start);
        }
    }
}
#[cfg(target_os = "linux")]
pub(super) use linux::Joystick;
#[cfg(not(target_os = "linux"))]
pub(super) struct Joystick;
#[cfg(not(target_os = "linux"))]
impl Joystick {
    pub(super) fn open() -> Self {
        Self
    }
    pub(super) fn merge(
        &mut self,
        keyboard: crate::player_preview::Pad,
    ) -> crate::player_preview::Pad {
        keyboard
    }
}
