//! Shared source system services used by the fresh US.GAM root.
use super::*;
use hp2_potter_actors::{
    engine_globals::Globals,
    sound_init::{SoundAllocatorState, SoundInitAllocator},
    sound_native_clock::Clock,
    sound_native_machine::{CdCall, Error as MachineError},
    sound_pending::Pending,
    sound_sdk_vsync,
    sound_spu_allocator::{SpuAllocator, SpuAllocatorInput, SpuAllocatorSnapshot},
    sound_video_config::{self as video, DispEnv, ModePrefix},
    startup_graphics_device::Operation,
    startup_language_text::LanguageText,
    startup_loading_service::{LoadingFont, Parts as LoadingParts},
};
use hp2_potter_archive::ArchiveIndex;
use hp2_potter_disc::{Disc, PotterArchiveFiles};
use hp2_potter_language_frame::{
    text::FontTables,
    usgam::{Tables, UsGam},
};
use hp2_psx_gpu_subset::{Device, DitherSetting, Vram};
const LIMITS: sound_sdk_vsync::Limits = sound_sdk_vsync::Limits {
    timer_pairs: 2,
    parity_reads: 2,
    counter_reads: 32769,
};
struct Display {
    clock: Clock,
    mode: u32,
}
impl video::Backend for Display {
    type Error = ActorError;
    fn report_60d9c(&mut self, _: u32, _: u32, _: &DispEnv) -> Result<(), Self::Error> {
        Err(error("unexpected display diagnostic 60D9C"))
    }
    fn read_video_mode_67a08(&mut self, _: u32) -> Result<u32, Self::Error> {
        Ok(self.mode)
    }
    fn write_gp1(&mut self, _: u32, command: u32) -> Result<(), Self::Error> {
        self.clock.gp1(command).map_err(|e| error(format!("{e:?}")))
    }
}
fn word(exe: &Executable, address: u32) -> Result<u32, ActorError> {
    let b = exe.bytes_at(address, 4).map_err(error)?;
    Ok(u32::from_le_bytes(b.try_into().map_err(error)?))
}
/// System construction before the root selects its first scene.
pub(super) struct Common {
    pub(super) executable: Executable,
    pub(super) source: Vec<u8>,
    pub(super) loading_bar: Vec<u8>,
    pub(super) reflection: hp2_potter_actors::startup_reflection_image::ReflectionImage,
    pub(super) font_tables: FontTables,
    pub(super) table: LiveTable,
    pub(super) services: SoundServices,
    pub(super) language: Vec<u8>,
    pub(super) no_save_transitions: Vec<u8>,
}
pub(super) fn common(cue: &Path) -> Result<Common, ActorError> {
    let mut disc = Disc::open(cue).map_err(error)?;
    let file = disc.root_file(b"US.GAM;1").map_err(error)?;
    let source = disc.read_file(&file).map_err(error)?;
    let executable = Executable::parse(&source).map_err(error)?;
    let mut files = PotterArchiveFiles::new(disc).map_err(error)?;
    let dir = files.read_index().map_err(error)?;
    let index = ArchiveIndex::parse(&dir).map_err(error)?;
    let offset = |name: &std::ffi::CStr| {
        index
            .lookup(name)
            .map(|r| r.data_offset())
            .ok_or_else(|| error(format!("resource missing {name:?}")))
    };
    let reflection = read_reflection(&mut files, &index)?;
    let language_offset = offset(c"AMERICAN.BIN")?;
    let length = files
        .read_data(u64::from(language_offset), 4)
        .map_err(error)?;
    let length = u32::from_le_bytes(length.as_slice().try_into().map_err(error)?);
    let language = files
        .read_data(
            u64::from(language_offset) + 4,
            usize::try_from(length).map_err(error)?,
        )
        .map_err(error)?;
    let loading_bar = files
        .read_data(u64::from(offset(c"FE2_LBAR.IMG")?), 336)
        .map_err(error)?;
    let no_save_transitions = files
        .read_data(u64::from(offset(c"FE1_NONS.TXT")?), 0x2000)
        .map_err(error)?;
    let font_tables =
        FontTables::from(&Tables::read(&UsGam::parse(&source).map_err(error)?).map_err(error)?);
    let mut display = Display {
        clock: Clock::native_epoch(),
        mode: word(&executable, 0x75614)?,
    };
    display.clock.gp1(0).map_err(|e| error(format!("{e:?}")))?;
    let mut env =
        DispEnv::construct_62bcc(0, 256, 512, 240, |_| {}).map_err(|e| error(format!("{e:?}")))?;
    ModePrefix::from_us_gam(&source)
        .map_err(|e| error(format!("{e:?}")))?
        .execute_full(&mut env, &mut display, |_| {})
        .map_err(|e| error(format!("{e:?}")))?;
    let mut services = Services::from_us_gam(
        &source,
        display.clock,
        0x807FFED8,
        LIMITS,
        (|_| {}) as fn(sound_sdk_platform::Event),
    )
    .map_err(error)?;
    services
        .initialize_cd(
            crate::native_sound::DiscSource::open(cue).map_err(error)?,
            64,
        )
        .map_err(error)?;
    // Accepted CPU allocator entry is external; every following allocation uses this same owner.
    let mut table = hp2_potter_actors::sound_native_table::Table::from_us_gam(
        &source,
        SoundInitAllocator::new_cleared_native_epoch(SoundAllocatorState {
            min: 0,
            max: 0x200000,
            cursor: 0x8DC58 + 2 * 0x1D40,
        }),
        SpuAllocator::new(SpuAllocatorInput {
            guest_base: 0x7D918,
            snapshot: SpuAllocatorSnapshot {
                min: 0,
                max: 0,
                cursor: 0,
                limit: 0,
            },
        }),
        Pending::unknown(),
    )
    .map_err(error)?;
    table.construct(&mut services, &mut |_| {}).map_err(error)?;
    for driver in 0..3 {
        table
            .set_driver_volume_5254c([driver, 0x7F, 0x80], 64, |_| {})
            .map_err(error)?;
    }
    table.set_output_mode_525ec(1, |_| {}).map_err(error)?;
    table.adopt_loader().map_err(error)?;
    let mut table = table
        .into_live()
        .map_err(|e| error(format!("sound handoff {:?}", e.error)))?;
    let mut archive = hp2_potter_actors::startup_archive_state::State::from_us_gam(&source)?;
    archive.install_index_boundary(
        &dir,
        // Fresh crt0/60BD4 publishes the BSS end.
        0x8C074,
        files.data_record().extent_lba(),
    )?;
    services
        .install_archive(&mut table, archive)
        .map_err(error)?;
    services
        .with_graphics_clock(&mut table, |c| c.register_dma_callback(3, 0x10968))
        .map_err(error)?;
    services
        .cd_call(&mut table, CdCall::SectorCallback(0x108C4), 64)
        .map_err(error)?;
    services
        .cd_call(
            &mut table,
            CdCall::Complete {
                command: 14,
                parameters: Some(hp2_potter_actors::sound_sdk_cd::Parameters::Known {
                    address: 0x1FF000,
                    bytes: &[0x80],
                }),
            },
            64,
        )
        .map_err(error)?;
    services.start_memcard(&mut table).map_err(error)?;
    Ok(Common {
        executable,
        source,
        loading_bar,
        reflection,
        font_tables,
        table,
        services,
        language,
        no_save_transitions,
    })
}
pub(super) fn system_session(
    services: &mut SoundServices,
    table: &mut LiveTable,
    source: &[u8],
    globals: Globals,
    language: &[u8],
    language_base: u32,
) -> Result<Session<GraphicsDevice>, ActorError> {
    let mut device = Device::new(Vram::new(), DitherSetting::GameDependent);
    device.write_control(0).map_err(error)?;
    let mut parts = LoadingParts {
        globals,
        text: LoadingFont::Pending { dirty: false },
        // Original190F0 allocation coordinates and335 source-derived pointers, not prior RAM.
        language: LanguageText::from_loaded_payload(
            language,
            language_base,
            language_base + 0x53C,
        )?,
        graphics: GraphicsDevice::new(device, LIMITS),
        stores: Vec::new(),
    };
    services
        .with_graphics_clock(table, |clock| {
            for op in [
                Operation::Reset(0),
                Operation::DiagnosticLevel(0),
                Operation::InitDrawEnv([0x7DDF0, 0, 0, 512, 240]),
                Operation::InitDisplayEnv([0x7DDB0, 0, 256, 512, 240]),
                Operation::InitDrawEnv([0x7DE4C, 0, 256, 512, 240]),
                Operation::InitDisplayEnv([0x7DDC4, 0, 0, 512, 240]),
                Operation::AreaPacket {
                    packet: 0x7DDD8,
                    rectangle: 0x7DDF0,
                },
                Operation::AreaPacket {
                    packet: 0x7DDE4,
                    rectangle: 0x7DE4C,
                },
                Operation::OffsetPacket {
                    packet: 0x7DD98,
                    coordinates: 0x7DDF8,
                },
                Operation::OffsetPacket {
                    packet: 0x7DDA4,
                    coordinates: 0x7DE54,
                },
            ] {
                parts
                    .graphics
                    .execute(&mut parts.globals, clock, op)
                    .map_err(|e| MachineError::Loading(Box::new(e)))?;
            }
            Ok(())
        })
        .map_err(error)?;
    let mut session = Session::new(parts);
    services
        .install_loading_service(session.callback()?)
        .map_err(error)?;
    services
        .install_pad(
            table,
            hp2_potter_actors::startup_sdk_pad::State::from_boundary(
                source,
                hp2_potter_actors::startup_sdk_pad::Boundary {
                    modes: [0, 1],
                    counters: [0, 0],
                },
                hp2_potter_actors::startup_sdk_pad::Polling::CompletedNativePoll,
            )?,
        )
        .map_err(error)?;
    services
        .begin_timing(
            table,
            hp2_potter_actors::sound_spu_cursor::InitialOwedSamples::Three,
        )
        .map_err(error)?;
    services.enable_physical_io_progress(table).map_err(error)?;
    Ok(session)
}

fn read_reflection(
    files: &mut PotterArchiveFiles<std::fs::File>,
    index: &ArchiveIndex<'_>,
) -> Result<hp2_potter_actors::startup_reflection_image::ReflectionImage, ActorError> {
    use hp2_potter_actors::startup_reflection_image::{BYTE_LEN, ReflectionImage};
    let record = index
        .lookup(c"FE0_REFL.IMG")
        .ok_or_else(|| error("10688..106A4 resource missing FE0_REFL.IMG"))?;
    ReflectionImage::from_bytes(
        files
            .read_data(u64::from(record.data_offset()), BYTE_LEN)
            .map_err(error)?,
    )
}

pub(super) fn reopen_reflection(
    cue: &Path,
) -> Result<hp2_potter_actors::startup_reflection_image::ReflectionImage, ActorError> {
    let mut files = PotterArchiveFiles::new(Disc::open(cue).map_err(error)?).map_err(error)?;
    let directory = files.read_index().map_err(error)?;
    let index = ArchiveIndex::parse(&directory).map_err(error)?;
    read_reflection(&mut files, &index)
}
