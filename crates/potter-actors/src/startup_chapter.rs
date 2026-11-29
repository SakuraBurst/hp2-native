//! Source mode10 synopsis entry28114, overlay293FC and post26874.
use crate::ui_contexts::SECOND_CONTEXT;
use crate::{
    ActorError,
    startup_main_menu::{self as menu, Call, Owner},
};
///28114 before280AC loads the frontend world.
pub fn before_level(o: &mut impl Owner) -> Result<(), ActorError> {
    let values = [
        o.read(0x28124, 0x844C1, 1)?,
        o.read(0x28128, 0x844C2, 1)?,
        o.read(0x2812C, 0x844C4, 1)?,
        o.read(0x28130, 0x844C3, 1)?,
    ];
    for ((pc, a), v) in [
        (0x28134, 0x844CA),
        (0x28138, 0x844CB),
        (0x2813C, 0x844CC),
        (0x28144, 0x844CD),
    ]
    .into_iter()
    .zip(values)
    {
        o.write(pc, a, 1, v)?;
    }
    menu::select_world(o)?;
    o.write(0x280B8, 0x7E160, 4, 0)
}
///28150..281A4, after the same ordinary level loader.
pub fn after_level(o: &mut impl Owner) -> Result<(), ActorError> {
    crate::startup_options::initialize(o)?;
    o.write(0x28194, 0x80348, 1, 0)?;
    o.call(Call::Image {
        name: 0x7D090,
        args: [0x100, 0x200, 0xF0, 0x300, 0x100, 0x200, 0xFB, 2],
    })?;
    o.call(Call::LoaderFade).map(|_| ())
}
struct Parser<'a, T>(&'a mut T);
impl<T: Owner> crate::startup_dialogue::Owner for Parser<'_, T> {
    fn read8(&mut self, p: u32, a: u32) -> Result<u8, ActorError> {
        self.0.resource(p, a, 1).map(|v| v as u8)
    }
    fn read16(&mut self, p: u32, a: u32) -> Result<u16, ActorError> {
        self.0.resource(p, a, 2).map(|v| v as u16)
    }
    fn read32(&mut self, p: u32, a: u32) -> Result<u32, ActorError> {
        self.0.resource(p, a, 4)
    }
    fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
        self.0.write(p, a, w, v)
    }
    fn call(&mut self, _p: u32, _c: crate::startup_dialogue::Call) -> Result<u32, ActorError> {
        Err(ActorError::Range("59750 parser sound call".into()))
    }
    fn parser_count(&mut self, _p: u32, _count: u32) {}
}
fn half(o: &mut impl Owner, p: u32, a: u32) -> Result<u16, ActorError> {
    o.resource(p, a, 2).map(|v| v as u16)
}
fn sound(o: &mut impl Owner, f: u32, args: [u32; 2]) -> Result<u32, ActorError> {
    o.call(Call::SelectSound(f, args))
}
//59750's reached flags1/2 branches. The copied CPU-local text is not given a fake guest address.
fn text(o: &mut impl Owner, flags: u32) -> Result<(), ActorError> {
    let rows = o.resource(0x29424, 0x7FBC0, 4)?;
    let number = o.read(0x2942C, 0x803F0, 2)? as u16 as i16 as i32 as u32;
    let encoded = o.resource(
        0x5979C,
        ((rows as i32 >> 12) as u32)
            .wrapping_add(number)
            .wrapping_shl(2),
        4,
    )?;
    if encoded == u32::MAX {
        return Ok(());
    }
    let table = o.resource(0x5989C, 0x7DFEC, 4)?;
    let index = (encoded as i32 / 3) as u32;
    let mut cursor = o.resource(0x598B0, table.wrapping_add(index.wrapping_mul(4)), 4)?;
    for row in (0..9).rev() {
        o.write(0x598B4, SECOND_CONTEXT + 4 + row * 0xA0, 2, 0)?;
    }
    let mut voice = 0;
    if half(o, 0x598C4, cursor)? == 0x23 {
        let (n, count) =
            crate::startup_dialogue::parse_58478(&mut Parser(o), cursor.wrapping_add(2))?;
        voice = n;
        cursor = cursor.wrapping_add(count.wrapping_mul(2));
    }
    if flags & 1 != 0 {
        if sound(o, 0x58734, [0, 0])? != 0 {
            sound(o, 0x584E8, [0, 0])?;
        }
        sound(o, 0x52B4C, [1, 1])?;
        if o.read(0x59924, SECOND_CONTEXT + 0x5E0, 4)? == 0 {
            o.call(Call::SelectActorSounds(true))?;
        }
        sound(o, 0x5861C, [voice, 4])?;
        if o.read(0x59948, SECOND_CONTEXT + 0x5B4, 4)? == u32::MAX {
            o.write(0x5995C, SECOND_CONTEXT + 0x5BC, 4, number)?;
            o.write(0x59960, SECOND_CONTEXT + 0x5B8, 4, 8)?;
        }
    }
    if flags & 2 == 0 {
        return Ok(());
    }
    if half(o, 0x5998C, cursor)? == 0x24 {
        cursor = cursor.wrapping_add(8);
    }
    let mut y = 32u32;
    let mut done = false;
    for _ in 0..512 {
        let mut line = Vec::new();
        let mut width = 0u32;
        let mut split = None;
        loop {
            let code = half(o, 0x599B8, cursor)?;
            if code == 0 {
                done = true;
            }
            if matches!(code, 0 | 10 | 32) {
                split = Some((cursor, line.len()));
            }
            width = width.wrapping_add(o.call(Call::GlyphWidth(code))?);
            line.push(code);
            cursor = cursor.wrapping_add(2);
            if width >= 416 || done {
                break;
            }
            if line.len() >= 256 {
                return Err(ActorError::Range(
                    "59750 CPU text line exceeds source buffer".into(),
                ));
            }
        }
        if let Some((at, n)) = split {
            cursor = at;
            line.truncate(n);
        }
        let mut x = 48u32;
        let skip = usize::from(line.first() == Some(&0x24)) * 4;
        for code in line.into_iter().skip(skip) {
            if code == 0x24 {
                return Err(ActorError::Unsupported {
                    what: "59750 synopsis consumes unestablished CPU highlight RGB in1A574".into(),
                    site: None,
                });
            }
            x = x.wrapping_add(o.call(Call::Glyph([u32::from(code), x, y, 0x002040]))?);
        }
        y = y.wrapping_add(17);
        if done {
            return Ok(());
        }
    }
    Err(ActorError::Range("59750 unterminated synopsis".into()))
}
///293FC after the complete ordinary292C0 world frame, skipping28D7C and its frame tail.
pub fn frame(o: &mut impl Owner) -> Result<(), ActorError> {
    if o.read(0x29410, 0x80348, 1)? == 0 {
        text(o, 1)?;
        o.write(0x29440, 0x80348, 1, 1)?;
    }
    text(o, 2)?;
    let table = o.resource(0x29460, 0x8034C, 4)?;
    let pointer = o.resource(0x29468, table.wrapping_add(0x6C), 4)?;
    o.call(Call::Centered { pointer, y: 224 })?;
    crate::startup_frontend_packets::sprite(
        o,
        [8, 0x3FF, 512, 240, 768, 256, 0, 0, 0, 512, 251, 0, 128],
    )
}
///26874; both input branches remain ordered, including simultaneous Triangle/Cross.
pub fn post(o: &mut impl Owner) -> Result<u32, ActorError> {
    if o.read(0x26878, 0x7DB58, 4)? == 0 {
        for (mask, pcs, next) in [
            (0x1000, [0x268B8, 0x268C4, 0x268D0, 0x268F4], 1),
            (0x4000, [0x2692C, 0x26938, 0x26944, 0x26964], 2),
        ] {
            if o.read(if next == 1 { 0x26890 } else { 0x26904 }, 0x7DFBC, 4)? & mask == 0 {
                continue;
            }
            o.write(pcs[0], 0x7E484, 4, 9)?;
            o.write(pcs[1], 0x7E492, 2, u32::MAX)?;
            o.write(pcs[2], 0x7E494, 4, 127)?;
            o.call(Call::SoundSelect(1))?;
            o.call(Call::SoundPlay)?;
            o.write(pcs[3], 0x7DBC0, 4, next)?;
            o.call(Call::Fade)?;
        }
    } else if o.call(Call::FadeActive)? != 0 {
        let values = [
            o.read(0x2698C, 0x844CA, 1)?,
            o.read(0x26990, 0x844CB, 1)?,
            o.read(0x26994, 0x844CC, 1)?,
            o.read(0x26998, 0x844CD, 1)?,
        ];
        let next = o.read(0x269A0, 0x7DBC0, 4)?;
        for ((pc, a, w), v) in [
            (0x269A4, 0x844C1, 1),
            (0x269A8, 0x844C2, 1),
            (0x269AC, 0x844C4, 2),
            (0x269B0, 0x844C3, 1),
        ]
        .into_iter()
        .zip(values)
        {
            o.write(pc, a, w, v)?;
        }
        o.write(0x269B8, 0x7DBB8, 4, next)?;
        return Ok(1);
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use std::collections::BTreeMap;
    #[derive(Default)]
    struct Memory {
        bytes: BTreeMap<u32, u8>,
        stores: Vec<(u32, u32, u8, u32)>,
        calls: Vec<Call>,
    }
    impl Memory {
        fn put(&mut self, a: u32, w: u8, v: u32) {
            for n in 0..u32::from(w) {
                self.bytes.insert(a + n, (v >> (n * 8)) as u8);
            }
        }
    }
    impl Owner for Memory {
        fn read(&mut self, _p: u32, a: u32, w: u8) -> Result<u32, ActorError> {
            let mut value = 0;
            for n in 0..u32::from(w) {
                value |= u32::from(
                    *self
                        .bytes
                        .get(&(a + n))
                        .ok_or_else(|| ActorError::Range("missing test lane".into()))?,
                ) << (n * 8);
            }
            Ok(value)
        }
        fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
            self.put(a, w, v);
            self.stores.push((p, a, w, v));
            Ok(())
        }
        fn call(&mut self, c: Call) -> Result<u32, ActorError> {
            self.calls.push(c);
            Ok(match c {
                Call::FadeActive => 1,
                Call::GlyphWidth(_) | Call::Glyph(_) => 8,
                _ => 0,
            })
        }
    }
    fn text_owner() -> Memory {
        let mut m = Memory::default();
        m.put(0x7FBC0, 4, 0x10000 << 10);
        m.put(0x803F0, 2, 0);
        m.put(0x10000, 4, 0);
        m.put(0x7DFEC, 4, 0x11000);
        m.put(0x11000, 4, 0x12000);
        m
    }
    #[test]
    fn signed_negative_row_reads_before_the_table_and_keeps_context_untouched() {
        let mut m = text_owner();
        m.put(0x803F0, 2, u16::MAX.into());
        assert!(text(&mut m, 2).is_err());
        assert!(m.stores.is_empty());
        assert!(m.calls.is_empty());
    }
    #[test]
    fn truncated_tag_keeps_the_completed_nine_context_clears() {
        let mut m = text_owner();
        m.put(0x12000, 2, 0x23);
        assert!(text(&mut m, 2).is_err());
        assert_eq!(m.stores.len(), 9);
        assert!(
            m.stores
                .iter()
                .all(|&(pc, _, w, v)| pc == 0x598B4 && w == 2 && v == 0)
        );
        assert!(m.calls.is_empty());
    }
    #[test]
    fn both_buttons_keep_the_source_order_and_cross_selects_play() {
        let mut m = Memory::default();
        m.put(0x7DB58, 4, 0);
        m.put(0x7DFBC, 4, 0x5000);
        assert_eq!(post(&mut m).unwrap(), 0);
        assert_eq!(m.read(0, 0x7DBC0, 4).unwrap(), 2);
        assert_eq!(m.calls.iter().filter(|&&c| c == Call::Fade).count(), 2);
    }
    #[test]
    fn finished_fade_restores_saved_bytes_before_selecting_the_next_mode() {
        let mut m = Memory::default();
        m.put(0x7DB58, 4, 1);
        m.put(0x844CA, 4, 0x00090101);
        m.put(0x7DBC0, 4, 2);
        assert_eq!(post(&mut m).unwrap(), 1);
        assert_eq!(m.read(0, 0x844C4, 2).unwrap(), 9);
        assert_eq!(m.stores.last(), Some(&(0x269B8, 0x7DBB8, 4, 2)));
    }
}
