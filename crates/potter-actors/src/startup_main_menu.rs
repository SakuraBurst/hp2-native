//! Source mode-one entry27D54, split at its ordinary27E88 level-loader call.
use crate::ActorError;
/// Original entry services; every argument is established by source instructions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    /// Source12C88 changes the current ordering-table draw area.
    Clip([u32; 4]),
    /// Source19EBC: text, x, y, red, green, blue, span, horizontal offset.
    ScrollText([u32; 8]),
    /// Source3302C.
    CardGrid,
    /// Source340D8/34394 reads and uploads REPORT.IMG and WIZPAGE.IMG.
    StatusImage,
    /// Source32F30 reads CARD%d.IMG for the original one-based resource number.
    OwnedCardImage(u32),
    /// Source332C4 owned-card sprite.
    OwnedCardSprite,
    /// Source3BB58/3BC1C save or restore actor sound groups in the second UI context.
    SelectActorSounds(bool),
    /// Original sound function address and its first two scalar arguments.
    SelectSound(u32, [u32; 2]),
    /// Source33E58 status icon: image, x, y, color/palette, semitransparency.
    StatusIcon([u32; 5]),
    /// Source1A574 state-zero text: pointer,x,y,color.
    StatusText([u32; 4]),
    /// Source2BACC line endpoints.
    StatusLine([u32; 4]),
    /// Source33B60.
    SelectBorder,
    /// Source32E10/32D18 reads TINYWIZ.IMG; zero means a suspended CD poll.
    TinyImage,
    /// Source1A36C, original language pointer,x,y.
    PlainText([u32; 3]),
    /// Source2D178 signed numerator/denominator and coordinates.
    HudPair([u32; 4]),
    /// Source295FC modulation over a paused scene.
    PauseModulation([u32; 3]),
    /// Source34930 reads and uploads the save-screen image.
    SaveImage,
    /// Reset current38900(a0,0).
    ResetCurrent(u32),
    /// HUD initialization2C7C8.
    Hud,
    /// Scene reset275A4.
    SceneReset,
    /// Original image119D0 arguments, including the executable filename pointer.
    Image {
        /// Checked executable filename pointer.
        name: u32,
        /// Original a1..a3 and five stack arguments.
        args: [u32; 8],
    },
    /// ClearImage5E760 with a caller-local rectangle and black color.
    Clear([u16; 4]),
    /// One shared rand62B7C result.
    Random(u32),
    /// Resume all drivers524D4.
    ResumeSound,
    /// Source10198(0), scanning button sequences and toggling7DBD8 bits.
    InputSequences,
    /// Set global flag53 and reconcile38250.
    Unlock,
    /// Menu gate283BC(170,186).
    Gate,
    ///1A200's original centered menu choice.
    Choice {
        /// Resolved original language text.
        pointer: u32,
        /// Vertical position.
        y: u32,
        /// Current row number.
        index: u32,
        /// Selected row number.
        current: u32,
    },
    ///12654 with its returned modulation color.
    Background,
    ///168A4 with the12654 return value.
    Decoration(u32),
    ///1A340(text,y).
    Centered {
        /// Resolved language text.
        pointer: u32,
        /// Vertical position.
        y: u32,
    },
    ///299A8.
    FadeActive,
    ///2B534(1).
    Fade,
    ///52C14(0, argument, 7E484).
    SoundSelect(u32),
    ///52B80(0,7E484).
    SoundPlay,
    ///52488.
    PauseSound,
    ///65074(mode,0,0), returning only the status.
    CardSync(u32),
    /// Reached libmcrd or BIOS file service on the same physical machine.
    Card(crate::memcard::Request),
    /// Source34A48 saving/book sprite.
    CardIcon([u32; 4]),
    /// Source38FD0 empty/occupied slot books.
    CardSlots,
    /// Source2C420(x,y,sprite,opacity,0,0,0).
    CardBook([u32; 4]),
    /// Source1A094 text,y,color,x (centered).
    CardText([u32; 4]),
    /// Source38FD0: saved completion word, play ticks, modulation color and column center.
    CardSlotText([u32; 4]),
    /// Source38334(1).
    ProgressReset,
    /// Source38334(0), after copying a card into current progress.
    ProgressReload,
    /// Source38250 on loaded current progress.
    ProgressReconcile,
    /// Source5254C(driver, signed volume, pan).
    CardVolume([u32; 3]),
    /// Source525EC(output mode).
    CardOutput(u32),
    /// Source13AF4 and13B20 input edge updates.
    InputEdges,
    ///283BC(110,130).
    CardGate,
    ///11220 view offsets.
    ViewReset,
    ///1A240 original text,y,selector,current,style,x arguments.
    RawChoice([u32; 6]),
    /// Source52520 target and signed step.
    VolumeRamp([u32; 2]),
    /// Original flag165A4 arguments a0..a3 and three stack words.
    Flag([u32; 7]),
    ///283BC(100,120) language gate.
    LanguageGate,
    /// Original107EC allocation at the supplied call instruction.
    Allocate {
        /// Original call instruction.
        pc: u32,
        /// Requested byte count.
        bytes: u32,
    },
    ///38694 memory-card header initialization.
    CardHeader,
    /// Source283BC with both original vertical arguments.
    GateAt([u32; 2]),
    /// Source2C6C4 UTF16 width on the actual loaded font.
    TextWidth(u32),
    /// Source197BC glyph with code, x, y and RGB.
    Glyph([u32; 4]),
    /// Source1970C glyph advance.
    GlyphWidth(u16),
    /// Source5260C output-mode query.
    OutputQuery,
    /// Source525A8 driver index and scale.
    VolumeQuery([u32; 2]),
    /// Source2C420 including the screen-center corner flags.
    OptionsSprite([u32; 7]),
    /// Loader fade275D0(2).
    LoaderFade,
}
/// Live source memory and native services; failed operations retain completed stores.
pub trait Owner {
    /// Unsigned scalar load at its instruction PC.
    fn read(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError>;
    /// Explicit resource-owner load, preserving the instruction PC and width.
    fn resource(&mut self, pc: u32, address: u32, width: u8) -> Result<u32, ActorError> {
        self.read(pc, address, width)
    }
    /// Consumed bits of a packet word, preserving unused byte validity.
    fn masked(&mut self, pc: u32, address: u32, mask: u32) -> Result<u32, ActorError> {
        self.read(pc, address, 4).map(|v| v & mask)
    }
    /// Completed scalar store at its instruction PC.
    fn write(&mut self, pc: u32, address: u32, width: u8, value: u32) -> Result<(), ActorError>;
    /// Execute one original callee.
    fn call(&mut self, call: Call) -> Result<u32, ActorError>;
}
/// Source27898: select the actual frontend WAD through current argument bytes.
pub fn select_world(o: &mut impl Owner) -> Result<(), ActorError> {
    o.write(0x278A4, 0x844C1, 1, 1)?;
    o.write(0x278A8, 0x844C2, 1, 0)?;
    let mode = o.read(0x278B0, 0x7DBB8, 4)?;
    let (pc, map) = match mode {
        8 => (0x278C8, 1),
        9 => (0x278DC, 2),
        10 => (0x278EC, 4),
        _ => (0x278F0, 0),
    };
    o.write(pc, 0x844C4, 2, map)?;
    o.write(0x27900, 0x844C3, 1, 3)
}
/// Source27D54 through280AC's store, immediately before27E88 executes.
pub fn before_level(o: &mut impl Owner) -> Result<(), ActorError> {
    for (pc, a, w) in [
        (0x27D68, 0x7F3C0, 1),
        (0x27D70, 0x803FC, 1),
        (0x27D78, 0x7E54C, 1),
        (0x27D80, 0x7F778, 2),
    ] {
        o.write(pc, a, w, 0)?;
    }
    o.call(Call::ResetCurrent(0x100))?;
    o.write(0x27DA0, 0x803F0, 2, u32::MAX)?;
    o.write(0x27DA4, 0x84AFC, 2, u32::MAX)?;
    o.write(0x27DAC, 0x844CF, 1, 0xFF)?;
    select_world(o)?;
    o.write(0x280B8, 0x7E160, 4, 0)
}
/// Source27608: initialize menu motion and load the original frontend textures.
pub fn prepare_images(o: &mut impl Owner) -> Result<(), ActorError> {
    for (pc, a, w, v) in [
        (0x27624, 0x7E464, 4, 100),
        (0x2762C, 0x7E468, 4, 0),
        (0x27634, 0x7F424, 1, 0),
        (0x2763C, 0x7E460, 4, 0),
    ] {
        o.write(pc, a, w, v)?;
    }
    let r = o.call(Call::Random(0x27648))?;
    o.write(0x27654, 0x7F6DC, 4, (r & 255) + 128)?;
    let r = o.call(Call::Random(0x27660))?;
    let enabled = o.read(0x27668, 0x8035C, 4)?;
    o.write(0x27674, 0x7F6E0, 4, (r & 127) + 64)?;
    if enabled == 0 {
        return Ok(());
    }
    let mode = if o.read(0x27680, 0x7E02C, 4)? == 0 {
        2
    } else {
        4
    };
    o.call(Call::Image {
        name: 0x7CF30,
        args: [0x100, 512, 240, 768, 0, 512, 250, mode],
    })?;
    o.call(Call::Image {
        name: 0x7CF40,
        args: [0x100, 512, 240, 768, 256, 512, 251, mode],
    })?;
    o.call(Call::Clear([768, 240, 256, 16]))?;
    o.call(Call::Clear([768, 496, 256, 16]))?;
    let y = if o.read(0x27780, 0x7DBB8, 4)? == 8 {
        122
    } else {
        378
    };
    o.call(Call::Image {
        name: 0x7CF50,
        args: [0x100, 218, 128, 576, y, 512, 255, 0],
    })?;
    if o.read(0x277EC, 0x7DBB8, 4)? != 8 {
        let language = o.read(0x2780C, 0x802D0, 4)?;
        o.call(Call::Image {
            name: 0x7CED0u32.wrapping_add(language.wrapping_mul(32)),
            args: [0x100, 320, 96, 512, 256, 512, 511, 1],
        })?;
    }
    o.call(Call::Image {
        name: 0x7CF60,
        args: [0x100, 96, 96, 720, 256, 512, 508, 0],
    })?;
    Ok(())
}
/// Source279F8, including its delay-slot clear before the optional sound call.
pub fn resume_sound(o: &mut impl Owner) -> Result<(), ActorError> {
    if o.read(0x279F8, 0x7CECC, 4)? != 0 {
        let enabled = o.read(0x27A0C, 0x8035C, 4)?;
        o.write(0x27A10, 0x7CECC, 4, 0)?;
        if enabled == 0 {
            o.call(Call::ResumeSound)?;
        }
    }
    Ok(())
}
/// Source27DB8..27E84, after the ordinary level loader has completed.
pub fn after_level(o: &mut impl Owner) -> Result<(), ActorError> {
    o.call(Call::Hud)?;
    o.call(Call::SceneReset)?;
    prepare_images(o)?;
    let intro = o.read(0x27DD4, 0x80408, 1)?;
    o.write(0x27DDC, 0x7E02C, 4, 0)?;
    o.write(0x27DE0, 0x7E030, 4, 0)?;
    o.write(0x27DE8, 0x8020C, 1, 1)?;
    if intro != 0 {
        o.write(0x27DF8, 0x80408, 1, 0)?;
        o.write(0x27E00, 0x7F770, 1, 0x50)?;
    }
    resume_sound(o)?;
    let mut ready = false;
    if o.read(0x27E10, 0x7F1D8, 1)? != 0 {
        let index = o.read(0x27E24, 0x802B0, 4)?;
        if index != u32::MAX {
            ready = o.read(
                0x27E48,
                0x83140u32.wrapping_add(index.wrapping_mul(0x680)),
                1,
            )? != 0;
        }
    }
    o.write(
        if ready { 0x27E5C } else { 0x27E6C },
        0x7F288,
        4,
        u32::from(ready),
    )?;
    o.call(Call::LoaderFade)?;
    Ok(())
}
/// Complete source38900(a0,0), including27904 and the three existing reset ranges.
/// This is a new reset executed on the live current owner, with no boundary inputs.
pub fn reset_current(o: &mut impl Owner, argument: u32) -> Result<(), ActorError> {
    o.write(0x3891C, 0x84A88, 4, 0)?;
    if argument != 0x100 {
        o.write(0x38934, 0x803F0, 2, u32::MAX)?;
        o.write(0x38938, 0x84AFC, 2, u32::MAX)?;
    }
    for (pc, a, w, v) in [
        (0x38948, 0x84A80, 4, 0x8000),
        (0x3894C, 0x84A7C, 4, 0x8000),
        (0x38950, 0x844D4, 2, 0),
        (0x38954, 0x844DC, 1, 0),
        (0x3895C, 0x7E160, 4, 0),
        (0x3896C, 0x844C6, 1, 0),
        (0x27910, 0x844C1, 1, 1),
        (0x27914, 0x844C6, 1, 1),
        (0x27918, 0x844CA, 1, 1),
        (0x2791C, 0x844C2, 1, 1),
        (0x27920, 0x844C7, 1, 1),
        (0x27924, 0x844CB, 1, 1),
        (0x2792C, 0x844C4, 2, 7),
        (0x27930, 0x844C8, 1, 7),
        (0x27934, 0x844CC, 1, 7),
        (0x27938, 0x844C3, 1, 0),
        (0x2793C, 0x844C9, 1, 0),
        (0x27944, 0x844CD, 1, 0),
    ] {
        o.write(pc, a, w, v)?;
    }
    for range in crate::progress_history::RESET_RANGES {
        for a in range.begin..range.end {
            o.write(crate::progress_history::RESET_STORE_PC, a, 1, 0)?;
        }
    }
    for (pc, a, w, v) in [
        (0x389B0, 0x84860, 4, 0),
        (0x389B4, 0x84864, 4, 0),
        (0x389B8, 0x84868, 4, 0),
        (0x389BC, 0x8486C, 4, 0),
        (0x389C0, 0x84854, 4, 0),
        (0x389C4, 0x84850, 4, 0),
        (0x389C8, 0x84858, 4, 0),
        (0x389CC, 0x8485C, 4, 0),
        (0x389D0, 0x84A84, 2, 0),
        (0x389D4, 0x844D2, 1, 1),
        (0x389D8, 0x844D3, 1, 1),
    ] {
        o.write(pc, a, w, v)?;
    }
    for row in 0..9 {
        for col in 0..9 {
            o.write(0x389EC, 0x84A98 + row * 10 + col, 1, 0)?;
        }
    }
    Ok(())
}

fn sound(o: &mut impl Owner, pcs: [u32; 3], argument: u32) -> Result<(), ActorError> {
    o.write(pcs[0], 0x7E484, 4, 9)?;
    o.write(pcs[1], 0x7E492, 2, u32::MAX)?;
    o.write(pcs[2], 0x7E494, 4, 0x7F)?;
    o.call(Call::SoundSelect(argument))?;
    o.call(Call::SoundPlay)?;
    Ok(())
}
fn card(
    o: &mut impl Owner,
    pc: u32,
    index_pc: u32,
    data_pc: u32,
) -> Result<Option<u32>, ActorError> {
    if o.read(pc, 0x7F1D8, 1)? == 0 {
        return Ok(None);
    }
    let index = o.read(index_pc, 0x802B0, 4)?;
    if index == u32::MAX {
        return Ok(None);
    }
    let base = 0x82F40u32.wrapping_add(index.wrapping_mul(0x680));
    Ok((o.read(data_pc, base.wrapping_add(0x200), 1)? != 0).then_some(base))
}
fn item(
    o: &mut impl Owner,
    table_pc: u32,
    pointer_pc: u32,
    offset: u32,
    y: u32,
    index: u32,
) -> Result<(), ActorError> {
    let current = o.read(table_pc - 4, 0x7F288, 4)?;
    let table = o.read(table_pc, 0x8034C, 4)?;
    let pointer = o.read(pointer_pc, table.wrapping_add(offset), 4)?;
    o.call(Call::Choice {
        pointer,
        y,
        index,
        current,
    })?;
    Ok(())
}
/// Source28F8C before its final292C0 level-frame call. The caller executes292C0 afterwards.
pub fn frame(o: &mut impl Owner) -> Result<(), ActorError> {
    let intro = o.read(0x28F90, 0x7F770, 1)?;
    if intro != 0 {
        o.write(0x28FC0, 0x7F770, 1, intro.wrapping_sub(1))?;
    }
    if o.read(0x28FC8, 0x7DF14, 4)? & 0xC00 != 0 {
        let edges = o.read(0x28FE0, 0x7DFBC, 4)? & !0xC00;
        o.write(0x28FF0, 0x7DFBC, 4, edges)?;
        if edges != 0 {
            o.call(Call::InputSequences)?;
        }
    }
    if o.read(0x29008, 0x7DBD8, 4)? & 2 != 0 && o.read(0x29020, 0x7E110, 1)? & 1 == 0 {
        o.call(Call::Unlock)?;
    }
    if o.call(Call::Gate)? == 0 && o.read(0x29060, 0x7F770, 1)? == 0 {
        let has_card = card(o, 0x29074, 0x29088, 0x290B4)?.is_some();
        let mut y = if has_card { 138u32 } else { 156 };
        if o.read(0x290CC, 0x7E110, 1)? & 1 != 0 {
            y = y.wrapping_sub(18);
        }
        let mut i = 0;
        item(o, 0x290F8, 0x29104, 0x288, y, i)?;
        o.write(0x29120, 0x7DC98 + i, 1, 5)?;
        y = y.wrapping_add(18);
        i += 1;
        if let Some(base) = card(o, 0x29128, 0x2913C, 0x29168)? {
            let offset = if o.read(0x29178, base.wrapping_add(0x460), 1)? & 0x40 != 0 {
                0x274
            } else {
                0x270
            };
            item(
                o,
                if offset == 0x274 { 0x29198 } else { 0x291B8 },
                if offset == 0x274 { 0x291A0 } else { 0x291C0 },
                offset,
                y,
                i,
            )?;
            o.write(0x291D0, 0x7DC98 + i, 1, 5)?;
            y = y.wrapping_add(18);
            i += 1;
        }
        if o.read(0x291E0, 0x7E110, 1)? & 1 != 0 {
            item(o, 0x29204, 0x29210, 0x27C, y, i)?;
            o.write(0x29230, 0x7DC98 + i, 1, 9)?;
            y = y.wrapping_add(18);
            i += 1;
        }
        item(o, 0x29244, 0x29250, 0x254, y, i)?;
        o.write(0x2926C, 0x7DC98 + i, 1, 4)?;
    }
    let color = o.call(Call::Background)?;
    o.call(Call::Decoration(color))?;
    let table = o.read(0x29284, 0x8034C, 4)?;
    let pointer = o.read(0x2928C, table.wrapping_add(0x134), 4)?;
    o.call(Call::Centered { pointer, y: 224 })?;
    Ok(())
}
/// Complete26024. A nonzero result selects the original outer leave and next entry.
pub fn post(o: &mut impl Owner) -> Result<u32, ActorError> {
    if o.read(0x26028, 0x7F770, 1)? != 0 {
        return Ok(0);
    }
    if o.read(0x26044, 0x7DB58, 4)? != 0 {
        if o.call(Call::FadeActive)? != 0 {
            let next = o.read(0x261F4, 0x7DBC0, 4)?;
            if next == 8 {
                o.write(0x262E8, 0x7DBB8, 4, next)?;
                return Ok(1);
            }
            let flags = o.read(0x26208, 0x7DBD8, 4)?;
            if flags & 8 != 0 {
                o.write(0x26228, 0x7DBD8, 4, flags & !8)?;
                for (pc, a, w, v) in [
                    (0x26238, 0x844C3, 1, 0),
                    (0x2623C, 0x844C1, 1, 1),
                    (0x26240, 0x844C2, 1, 1),
                    (0x26244, 0x844C4, 2, 0),
                    (0x26250, 0x7DBB8, 4, 2),
                ] {
                    o.write(pc, a, w, v)?;
                }
                return Ok(1);
            }
            if next == 3 {
                o.write(0x26278, 0x7DBB8, 4, 3)?;
                let i = o.read(0x2627C, 0x7CE78, 4)?;
                let e = 0x7CE7Cu32.wrapping_add(i.wrapping_shl(4));
                for (r, w, off, a, width) in [
                    (0x26290, 0x26298, 4, 0x844C1, 1),
                    (0x2629C, 0x262A4, 8, 0x844C2, 1),
                    (0x262A8, 0x262B0, 12, 0x844C4, 2),
                ] {
                    let v = o.read(r, e.wrapping_add(off), width)?;
                    o.write(w, a, width, v)?;
                }
                let kind = o.read(0x262B4, e, 1)?;
                let i = i.wrapping_add(1);
                o.write(0x262BC, 0x7CE78, 4, i)?;
                o.write(0x262C0, 0x844C3, 1, kind)?;
                if i == 5 {
                    o.write(0x262D0, 0x7CE78, 4, 0)?;
                }
                return Ok(1);
            }
            if matches!(next, 7 | 11) {
                o.write(0x262E8, 0x7DBB8, 4, next)?;
                return Err(unported("frontend mode 7/11 is not ported"));
            }
            let selected = o.read(0x262F8, 0x7F288, 4)?;
            if selected > 3 {
                return Ok(1);
            }
            let pc = match selected {
                0 => 0x26330,
                1 => 0x26350,
                2 => 0x26380,
                _ => 0x26390,
            };
            let mode = o.read(pc, 0x7DC98 + selected, 1)?;
            if selected == 0 {
                o.write(0x26338, 0x7DBA0, 4, 1)?;
                o.write(0x26340, 0x7E124, 1, 0)?;
            }
            o.write(
                if selected == 1 { 0x26358 } else { 0x26398 },
                0x7DBB8,
                4,
                mode,
            )?;
            if selected == 1 && mode == 5 {
                o.write(0x26368, 0x7DBA0, 4, selected)?;
                o.write(0x26370, 0x7E124, 1, selected)?;
            }
            return Ok(1);
        }
    } else {
        let now = o.read(0x26058, 0x7FBF4, 4)?;
        let previous = o.read(0x26060, 0x7DBC8, 4)?;
        if now.wrapping_sub(previous) >= 0xE11 {
            let now = o.read(0x2607C, 0x7FBF4, 4)?;
            o.write(0x26088, 0x7E460, 4, 0x6000)?;
            o.write(0x26090, 0x7DBC8, 4, now)?;
            o.call(Call::Fade)?;
            o.write(0x260A4, 0x7DBC0, 4, 3)?;
        } else {
            if o.read(0x260B4, 0x7DBD8, 4)? & 8 != 0 {
                o.call(Call::Fade)?;
                return Ok(0);
            }
            if o.read(0x260DC, 0x7DFBC, 4)? & 0x1000 != 0 {
                sound(o, [0x26104, 0x26110, 0x2611C], 2)?;
                o.call(Call::Fade)?;
                o.write(0x26144, 0x7DBC0, 4, 8)?;
            }
            if o.read(0x2614C, 0x7DFBC, 4)? & 0x4000 != 0 {
                let now = o.read(0x26174, 0x7FBF4, 4)?;
                o.write(0x26180, 0x7E460, 4, 0x6000)?;
                o.write(0x2618C, 0x7E484, 4, 9)?;
                o.write(0x26198, 0x7E492, 2, u32::MAX)?;
                o.write(0x261A4, 0x7E494, 4, 0x7F)?;
                o.write(0x261AC, 0x7DBC8, 4, now)?;
                o.call(Call::SoundSelect(1))?;
                o.call(Call::SoundPlay)?;
                o.call(Call::Fade)?;
                o.write(0x261D4, 0x7DBC0, 4, 2)?;
            }
        }
    }
    if o.read(0x263A8, 0x7DB58, 4)? != 0 {
        return Ok(0);
    }
    let mut count = if card(o, 0x263BC, 0x263D0, 0x263FC)?.is_some() {
        3u32
    } else {
        2
    };
    if o.read(0x26414, 0x7E110, 1)? & 1 != 0 {
        count += 1;
    }
    if o.read(0x26430, 0x7DFBC, 4)? & 0x10 != 0 {
        sound(o, [0x26458, 0x26464, 0x26470], 0)?;
        let now = o.read(0x2648C, 0x7FBF4, 4)?;
        let selected = o.read(0x26494, 0x7F288, 4)?;
        o.write(0x2649C, 0x7DBC8, 4, now)?;
        o.write(
            0x264B0,
            0x7F288,
            4,
            if selected == 0 {
                count - 1
            } else {
                selected.wrapping_sub(1)
            },
        )?;
    }
    if o.read(0x264B8, 0x7DFBC, 4)? & 0x40 != 0 {
        sound(o, [0x264E0, 0x264EC, 0x264F8], 0)?;
        let now = o.read(0x26514, 0x7FBF4, 4)?;
        let selected = o.read(0x2651C, 0x7F288, 4)?;
        o.write(0x26524, 0x7DBC8, 4, now)?;
        o.write(
            if selected < count - 1 {
                0x2653C
            } else {
                0x2654C
            },
            0x7F288,
            4,
            if selected < count - 1 {
                selected.wrapping_add(1)
            } else {
                0
            },
        )?;
    }
    Ok(0)
}
/// Source27904: reset selected/saved scene arguments before the next menu reload.
pub fn reset_arguments_27904(o: &mut impl Owner) -> Result<(), ActorError> {
    for (pc, a, w, v) in [
        (0x27910, 0x844C1, 1, 1),
        (0x27914, 0x844C6, 1, 1),
        (0x27918, 0x844CA, 1, 1),
        (0x2791C, 0x844C2, 1, 1),
        (0x27920, 0x844C7, 1, 1),
        (0x27924, 0x844CB, 1, 1),
        (0x2792C, 0x844C4, 2, 7),
        (0x27930, 0x844C8, 1, 7),
        (0x27934, 0x844CC, 1, 7),
        (0x27938, 0x844C3, 1, 0),
        (0x2793C, 0x844C9, 1, 0),
        (0x27944, 0x844CD, 1, 0),
    ] {
        o.write(pc, a, w, v)?;
    }
    Ok(())
}
/// Complete demo post26784: end-of-record or physical pad edges start the ordinary fade.
pub fn demo_post(o: &mut impl Owner) -> Result<u32, ActorError> {
    if o.read(0x26788, 0x7DB58, 4)? != 0 {
        if o.call(Call::FadeActive)? != 0 {
            o.write(0x26844, 0x7DBB8, 4, 1)?;
            o.write(0x2684C, 0x7DBC0, 4, 1)?;
            reset_arguments_27904(o)?;
            return Ok(1);
        }
        return Ok(0);
    }
    if o.read(0x267A0, 0x7DFBC, 4)? == 0 && (o.read(0x267B4, 0x7DFA0, 4)? as i32) >= 30 {
        return Ok(0);
    }
    o.call(Call::Fade)?;
    if o.read(0x267D4, 0x7DF14, 4)? != 0 {
        for (pc, a, w, v) in [
            (0x267F0, 0x7E484, 4, 9),
            (0x267FC, 0x7E492, 2, u32::MAX),
            (0x26810, 0x7E494, 4, 127),
        ] {
            o.write(pc, a, w, v)?;
        }
        o.call(Call::SoundSelect(1))?;
        o.call(Call::SoundPlay)?;
    }
    Ok(0)
}
fn unported(what: &str) -> ActorError {
    ActorError::Unsupported {
        what: what.into(),
        site: None,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing)]
    use super::*;
    use std::collections::BTreeMap;
    struct Memory {
        words: BTreeMap<u32, u32>,
        stores: Vec<(u32, u32, u8, u32)>,
        calls: Vec<Call>,
        fade: u32,
    }
    impl Memory {
        fn new() -> Self {
            Self {
                words: [
                    (0x7DBB8, 1),
                    (0x7F770, 0),
                    (0x7DB58, 0),
                    (0x7FBF4, 100),
                    (0x7DBC8, 100),
                    (0x7DBD8, 0),
                    (0x7DFBC, 0),
                    (0x7F1D8, 0),
                    (0x7E110, 0),
                    (0x7F288, 0),
                    (0x7DC98, 5),
                    (0x7DC99, 4),
                ]
                .into(),
                stores: vec![],
                calls: vec![],
                fade: 0,
            }
        }
    }
    impl Owner for Memory {
        fn read(&mut self, _: u32, a: u32, _: u8) -> Result<u32, ActorError> {
            self.words
                .get(&a)
                .copied()
                .ok_or_else(|| ActorError::Range(format!("missing {a:x}")))
        }
        fn write(&mut self, p: u32, a: u32, w: u8, v: u32) -> Result<(), ActorError> {
            self.stores.push((p, a, w, v));
            self.words.insert(a, v);
            Ok(())
        }
        fn call(&mut self, c: Call) -> Result<u32, ActorError> {
            self.calls.push(c);
            Ok(if c == Call::FadeActive { self.fade } else { 0 })
        }
    }
    #[test]
    fn entry_selects_frontend_arguments_and_source_reset_preserves_option_bytes() {
        let mut o = Memory::new();
        before_level(&mut o).unwrap();
        assert_eq!(
            [
                o.words[&0x844C1],
                o.words[&0x844C2],
                o.words[&0x844C4],
                o.words[&0x844C3]
            ],
            [1, 0, 0, 3]
        );
        assert_eq!(o.calls, [Call::ResetCurrent(0x100)]);
        assert!(o.stores.contains(&(0x280B8, 0x7E160, 4, 0)));
        let mut o = Memory::new();
        reset_current(&mut o, 0x100).unwrap();
        assert_eq!(o.words[&0x84A7C], 0x8000);
        assert!(!o.words.contains_key(&0x803F0));
        assert!(!o.words.contains_key(&0x844D6));
        assert!(o.stores.contains(&(0x2792C, 0x844C4, 2, 7)));
        for range in crate::progress_history::RESET_RANGES {
            assert!((range.begin..range.end).all(|a| o.words[&a] == 0));
        }
        assert!(!o.words.contains_key(&0x84AA1)); // tenth lane of the first row
    }
    #[test]
    fn cross_requests_two_then_completed_fade_selects_original_row_five() {
        let mut o = Memory::new();
        o.words.insert(0x7DFBC, 0x4000);
        assert_eq!(post(&mut o).unwrap(), 0);
        assert_eq!(o.words[&0x7DBC0], 2);
        assert!(
            o.calls
                .ends_with(&[Call::SoundSelect(1), Call::SoundPlay, Call::Fade])
        );
        o.words.insert(0x7DB58, 0x29A00);
        assert_eq!(post(&mut o).unwrap(), 0);
        o.fade = 1;
        assert_eq!(post(&mut o).unwrap(), 1);
        assert_eq!(o.words[&0x7DBB8], 5);
        assert_eq!(o.words[&0x7DBA0], 1);
        assert_eq!(o.words[&0x7E124], 0);
    }
    #[test]
    fn language_demo_and_options_transitions_preserve_source_order_and_missing_index_failure() {
        let mut o = Memory::new();
        o.words.insert(0x7DFBC, 0x1000);
        post(&mut o).unwrap();
        assert_eq!(o.words[&0x7DBC0], 8);
        o.words.insert(0x7DB58, 1);
        o.fade = 1;
        assert_eq!(post(&mut o).unwrap(), 1);
        assert_eq!(o.words[&0x7DBB8], 8);
        let mut o = Memory::new();
        o.words.insert(0x7FBF4, 100 + 0xE11);
        post(&mut o).unwrap();
        assert_eq!(o.words[&0x7DBC0], 3);
        o.words.insert(0x7DB58, 1);
        o.fade = 1;
        assert!(matches!(post(&mut o), Err(ActorError::Range(_))));
        assert_eq!(o.words[&0x7DBB8], 3);
        // Synthetic final table row: the source byte/halfword order and index wrap are observable.
        for (address, value) in [
            (0x7CE78, 4),
            (0x7CEBC, 6),
            (0x7CEC0, 9),
            (0x7CEC4, 8),
            (0x7CEC8, 7),
        ] {
            o.words.insert(address, value);
        }
        assert_eq!(post(&mut o).unwrap(), 1);
        assert_eq!(
            [
                o.words[&0x844C1],
                o.words[&0x844C2],
                o.words[&0x844C4],
                o.words[&0x844C3]
            ],
            [9, 8, 7, 6]
        );
        assert_eq!(o.words[&0x7CE78], 0);
        let mut o = Memory::new();
        o.words.insert(0x7DB58, 1);
        o.words.insert(0x7DBC0, 2);
        o.words.insert(0x7F288, 1);
        o.fade = 1;
        assert_eq!(post(&mut o).unwrap(), 1);
        assert_eq!(o.words[&0x7DBB8], 4);
    }
    #[test]
    fn missing_source_lane_is_typed_and_never_becomes_zero() {
        let mut o = Memory::new();
        o.words.remove(&0x7DBC8);
        assert!(matches!(post(&mut o), Err(ActorError::Range(_))));
        assert!(o.stores.is_empty());
        assert!(o.calls.is_empty());
    }
}
