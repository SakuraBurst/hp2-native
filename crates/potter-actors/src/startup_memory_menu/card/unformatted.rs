//! Source unformatted-card question, confirmation and formatting call.
use super::*;

fn dim(o: &mut impl Owner, table_pc: u32, pointer_pc: u32, offset: u32) -> Result<(), ActorError> {
    let table = o.read(table_pc, 0x8034C, 4)?;
    let pointer = o.read(pointer_pc, table.wrapping_add(offset), 4)?;
    o.call(Call::CardText([pointer, 224, 128, 256]))?;
    Ok(())
}
fn rows(o: &mut impl Owner, pcs: &[(u32, u32, u32)]) -> Result<(), ActorError> {
    for &(pc, off, y) in pcs {
        text(o, pc - 12, pc, off, y)?;
    }
    Ok(())
}
pub(super) fn frame(o: &mut impl Owner, s: u32) -> Result<(), ActorError> {
    match s {
        7 => {
            let edges = o.read(0x37C28, 0x7DFBC, 4)?;
            if edges & 0x4000 != 0 {
                sound(o, [0x37C50, 0x37C5C, 0x37C68], 1)?;
                if o.read(0x37C84, 0x7DC04, 4)? != 0 {
                    rows(
                        o,
                        &[
                            (0x37CA0, 0x1A8, 80),
                            (0x37CB8, 0x214, 100),
                            (0x37CD0, 0x218, 120),
                        ],
                    )?;
                    state(o, 0x37CE4, 8)?;
                    o.write(0x37CF0, 0x7DB94, 4, 1)?;
                } else {
                    if o.read(0x37D00, 0x7F454, 4)? != 14 {
                        o.write(0x37D14, 0x7DBE0, 4, 0)?;
                    }
                    state(o, 0x37D1C, 14)?;
                }
                let edges = o.read(0x37D24, 0x7DFBC, 4)?;
                o.write(0x37D34, 0x7DFBC, 4, edges & !0x4000)?;
                return Ok(());
            }
            poll(o)?;
            if o.read(0x37D4C, 0x7DBA0, 4)? != 0 {
                dim(o, 0x37D60, 0x37D6C, 0x314)?;
            } else {
                dim(o, 0x37D80, 0x37D8C, 0x2E0)?;
            }
            rows(
                o,
                &[
                    (0x16F90, 0x208, 80),
                    (0x16FA8, 0x20C, 98),
                    (0x16FC0, 0x210, 116),
                    (0x16FD8, 0x194, 150),
                    (0x16FF0, 0x198, 168),
                ],
            )?;
            let selected = o.read(0x17004, 0x7DC04, 4)?;
            let table = o.read(0x1700C, 0x8034C, 4)?;
            let yes = o.read(0x17020, table + 0x530, 4)?;
            o.call(Call::RawChoice([yes, 190, 1, selected, 5, 224]))?;
            let table = o.read(0x1703C, 0x8034C, 4)?;
            let no = o.read(0x17050, table + 0x230, 4)?;
            o.call(Call::RawChoice([no, 190, 0, selected, 4, 288]))?;
            let edges = o.read(0x37DA4, 0x7DFBC, 4)?;
            if edges & 0x80 != 0 && o.read(0x37DBC, 0x7DC04, 4)? == 0 {
                sound(o, [0x37DE0, 0x37DEC, 0x37DF8], 0)?;
                o.write(0x37E18, 0x7DC04, 4, 1)?;
            } else if edges & 0x20 != 0 && o.read(0x37E40, 0x7DC04, 4)? != 0 {
                sound(o, [0x37E64, 0x37E70, 0x37E7C], 0)?;
                o.write(0x37E98, 0x7DC04, 4, 0)?;
            }
        }
        8 => {
            rows(
                o,
                &[
                    (0x37EB0, 0x1A8, 80),
                    (0x37EC8, 0x214, 100),
                    (0x37EE0, 0x218, 120),
                ],
            )?;
            state(o, 0x37EF4, 10)?;
        }
        10 => {
            o.call(Call::CardSync(0))?;
            card(o, R::Format)?;
            o.call(Call::CardSync(0))?;
            o.write(0x37F30, 0x80208, 4, 15)?;
            o.write(0x37F38, 0x7DBF4, 4, 0)?;
            o.write(0x37F40, 0x7DB80, 4, 0)?;
            state(o, 0x37FAC, 0)?;
        }
        14 => {
            poll(o)?;
            text(o, 0x36FA8, 0x36FB0, 0x1DC, 80)?;
            if o.read(0x36FC0, 0x7DBA0, 4)? == 0 {
                text(o, 0x37164, 0x3716C, 0x524, 140)?;
                o.write(0x37184, 0x7DBE0, 4, 1)?;
                return Ok(());
            }
            dim(o, 0x36FD8, 0x36FE4, 0x314)?;
            text(o, 0x36FF4, 0x36FFC, 0x21C, 120)?;
            let selected = o.read(0x37010, 0x7DBE0, 4)?;
            let table = o.read(0x37018, 0x8034C, 4)?;
            let yes = o.read(0x3702C, table + 0x530, 4)?;
            o.call(Call::RawChoice([yes, 140, 1, selected, 5, 224]))?;
            let table = o.read(0x37048, 0x8034C, 4)?;
            let no = o.read(0x3705C, table + 0x230, 4)?;
            o.call(Call::RawChoice([no, 140, 0, selected, 4, 288]))?;
            let edges = o.read(0x3706C, 0x7DFBC, 4)?;
            if edges & 0x80 != 0 && o.read(0x37084, 0x7DBE0, 4)? == 0 {
                sound(o, [0x370A8, 0x370B4, 0x370C0], 0)?;
                o.write(0x37184, 0x7DBE0, 4, 1)?;
            } else if edges & 0x20 != 0 && o.read(0x370FC, 0x7DBE0, 4)? != 0 {
                sound(o, [0x37120, 0x3712C, 0x37138], 0)?;
                o.write(0x37154, 0x7DBE0, 4, 0)?;
            }
        }
        _ => return Err(unsupported("unformatted card frame")),
    }
    Ok(())
}
