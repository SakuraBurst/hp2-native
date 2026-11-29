//! Create-new, fixed-boundary native cache. Incompatible/corrupt existing files are rejected.
use super::*;
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::PathBuf,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant, SystemTime},
};
const MAGIC: &[u8; 8] = b"HP2NCP42";
const SCHEMA: u32 = 1;
// Calibrated only from the complete ordinary native preparation and independently checked replay.
const EXPECTED_BODY_SHA256: &str =
    "b373e264b2335a766d2bfa781acf15959e9c5d8a1acd2c7b8efd496d9d150555";
// The complete Ron-duel native graph exceeds the older 64 MiB cache ceiling.
const MAX_BODY: u64 = 128 * 1024 * 1024;
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);
use crate::disc_identity::OFFICIAL_DIR_SHA256 as OFFICIAL_POTTER_DIR_SHA256;

fn validate_disc_digest(digest: String) -> Result<(), PlayerError> {
    if digest != OFFICIAL_POTTER_DIR_SHA256 {
        return Err(PlayerError::QuickStartImage {
            potter_dir_sha256: digest,
        });
    }
    Ok(())
}

fn require_official_disc(cue: &Path) -> Result<(), PlayerError> {
    let mut archive = hp2_potter_disc::PotterArchiveFiles::open(cue).map_err(error)?;
    let index = archive.read_index().map_err(error)?;
    validate_disc_digest(crate::hash::sha256_hex(&index))
}
fn error(e: impl std::fmt::Display) -> PlayerError {
    PlayerError::Continuation(format!("native checkpoint: {e}"))
}
fn digest(path: &Path) -> Result<String, PlayerError> {
    crate::hash::sha256_reader(File::open(path).map_err(error)?).map_err(error)
}
fn identities(cue: &Path) -> Result<(String, String), PlayerError> {
    let disc = hp2_potter_disc::Disc::open(cue).map_err(error)?;
    let bin = cue
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join(disc.bin_name());
    let asset = digest(&bin)?;
    let engine = digest(&std::env::current_exe().map_err(error)?)?;
    Ok((asset, engine))
}
fn base_root() -> Result<PathBuf, PlayerError> {
    hp2_potter_actors::user_paths::root(hp2_potter_actors::user_paths::Kind::Cache).map_err(error)
}
fn ordinary_directory(path: &Path) -> Result<(), PlayerError> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() && !m.file_type().is_symlink() => Ok(()),
        Ok(_) => Err(error(format!(
            "cache directory is not an ordinary directory: {}",
            path.display()
        ))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(path).map_err(error)
        }
        Err(e) => Err(error(e)),
    }
}
fn directory(asset: &str, engine: &str) -> Result<PathBuf, PlayerError> {
    let mut path = base_root()?;
    ordinary_directory(&path)?;
    for component in ["checkpoints", "v1", engine, asset] {
        path.push(component);
        ordinary_directory(&path)?;
    }
    Ok(path)
}

/// Completed removals of inactive checkpoint caches belonging to other binaries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pruned {
    /// Entire engine directories successfully removed.
    pub directories: usize,
    /// Sum of the regular files' lengths in those directories.
    pub bytes: u64,
}

const KEEP_RECENT: Duration = Duration::from_secs(60 * 60);

// A symlink anywhere makes the entire candidate ineligible, including the link itself.
fn tree_age_and_size(path: &Path) -> std::io::Result<Option<(SystemTime, u64)>> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() {
        return Ok(None);
    }
    let mut newest = metadata.modified()?;
    if metadata.is_file() {
        return Ok(Some((newest, metadata.len())));
    }
    if !metadata.is_dir() {
        return Ok(None);
    }
    let mut bytes = 0u64;
    for entry in fs::read_dir(path)? {
        let Some((modified, size)) = tree_age_and_size(&entry?.path())? else {
            return Ok(None);
        };
        newest = newest.max(modified);
        bytes = bytes
            .checked_add(size)
            .ok_or_else(|| std::io::Error::other("cache size overflow"))?;
    }
    Ok(Some((newest, bytes)))
}

fn remove_old_tree(path: &Path, now: SystemTime) -> std::io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink()
        || !now
            .duration_since(metadata.modified()?)
            .is_ok_and(|age| age > KEEP_RECENT)
    {
        return Err(std::io::Error::other(
            "cache became recent or contains a symlink",
        ));
    }
    if metadata.is_file() {
        fs::remove_file(path)
    } else if metadata.is_dir() {
        for entry in fs::read_dir(path)? {
            remove_old_tree(&entry?.path(), now)?;
        }
        fs::remove_dir(path)
    } else {
        Err(std::io::Error::other("cache contains a non-regular entry"))
    }
}

/// Removes old 64-hex engine directories from the supplied `checkpoints/v1` root.
///
/// The current executable, entries modified within an hour, and every tree containing a
/// symlink are preserved. One candidate's I/O failure is a warning; other candidates continue.
/// This function never runs implicitly while loading or probing a checkpoint.
pub fn prune_other_engines(root: &Path) -> Result<Pruned, PlayerError> {
    let engine = digest(&std::env::current_exe().map_err(error)?)?;
    let metadata = match fs::symlink_metadata(root) {
        Ok(metadata) => metadata,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Pruned::default()),
        Err(e) => return Err(error(e)),
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        return Err(error("checkpoint prune root is not an ordinary directory"));
    }
    let now = SystemTime::now();
    let mut pruned = Pruned::default();
    for entry in fs::read_dir(root).map_err(error)? {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                eprintln!("hp2-native: could not inspect old checkpoint cache: {e}");
                continue;
            }
        };
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.len() != 64
            || !name.bytes().all(|b| b.is_ascii_hexdigit())
            || name.eq_ignore_ascii_case(&engine)
        {
            continue;
        }
        let path = entry.path();
        let result = (|| -> std::io::Result<()> {
            let metadata = fs::symlink_metadata(&path)?;
            if !metadata.is_dir() || metadata.file_type().is_symlink() {
                return Ok(());
            }
            let Some((newest, bytes)) = tree_age_and_size(&path)? else {
                return Ok(());
            };
            if !now
                .duration_since(newest)
                .is_ok_and(|age| age > KEEP_RECENT)
            {
                return Ok(());
            }
            let directories = pruned
                .directories
                .checked_add(1)
                .ok_or_else(|| std::io::Error::other("cache count overflow"))?;
            let total = pruned
                .bytes
                .checked_add(bytes)
                .ok_or_else(|| std::io::Error::other("cache size overflow"))?;
            remove_old_tree(&path, now)?;
            pruned = Pruned {
                directories,
                bytes: total,
            };
            Ok(())
        })();
        if let Err(e) = result {
            eprintln!(
                "hp2-native: could not remove old checkpoint cache {}: {e}",
                path.display()
            );
        }
    }
    Ok(pruned)
}

/// Production-only post-load cleanup; warnings never interrupt a successfully loaded game.
pub fn prune_previous_engines() {
    let result = base_root().and_then(|root| prune_other_engines(&root.join("checkpoints/v1")));
    match result {
        Ok(Pruned { directories: 0, .. }) => {}
        Ok(pruned) => eprintln!(
            "hp2-native: removed {} old checkpoint caches ({:.1} GB)",
            pruned.directories,
            pruned.bytes as f64 / 1_000_000_000.0
        ),
        Err(e) => eprintln!("hp2-native: could not prune old checkpoint caches: {e}"),
    }
}
fn write_new(
    path: &Path,
    asset: &str,
    engine: &str,
    body: &[u8],
    expected: Option<&str>,
) -> Result<(), PlayerError> {
    let hash = crate::hash::sha256_hex(body);
    if expected.is_some_and(|expected| hash != expected) {
        return Err(error(format!(
            "prepared native boundary digest {hash} differs from the supported schema"
        )));
    }
    let nonce = NEXT_TEMP
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
        .map_err(|_| error("cache temporary-file sequence exhausted"))?;
    let temp = path.with_extension(format!("{}.{nonce}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(error)?;
    let result = (|| -> Result<(), PlayerError> {
        file.write_all(MAGIC).map_err(error)?;
        file.write_all(&SCHEMA.to_le_bytes()).map_err(error)?;
        file.write_all(asset.as_bytes()).map_err(error)?;
        file.write_all(engine.as_bytes()).map_err(error)?;
        file.write_all(&(body.len() as u64).to_le_bytes())
            .map_err(error)?;
        file.write_all(hash.as_bytes()).map_err(error)?;
        file.write_all(body).map_err(error)?;
        file.sync_all().map_err(error)?;
        match fs::hard_link(&temp, path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(error(e)),
        }
        #[cfg(unix)]
        File::open(path.parent().ok_or_else(|| error("cache parent"))?)
            .and_then(|f| f.sync_all())
            .map_err(error)?;
        // std cannot open directory handles for fsync on Windows. The payload is already synced.
        Ok(())
    })();
    drop(file);
    let cleanup = fs::remove_file(&temp).map_err(error);
    result?;
    cleanup
}
fn read(
    path: &Path,
    asset: &str,
    engine: &str,
    expected: Option<&str>,
) -> Result<Vec<u8>, PlayerError> {
    let metadata = fs::symlink_metadata(path).map_err(error)?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        return Err(error("cache is not an ordinary file"));
    }
    let mut file = File::open(path).map_err(error)?;
    let mut header = [0u8; 212];
    file.read_exact(&mut header).map_err(error)?;
    let mut d = Decoder::new(&header, &[]);
    if d.read(8).map_err(error)? != MAGIC {
        return Err(error("cache magic"));
    }
    if u32::decode(&mut d).map_err(error)? != SCHEMA {
        return Err(error("cache schema/version"));
    }
    if d.read(64).map_err(error)? != asset.as_bytes() {
        return Err(error("cache asset identity"));
    }
    if d.read(64).map_err(error)? != engine.as_bytes() {
        return Err(error("cache engine identity"));
    }
    let n = u64::decode(&mut d).map_err(error)?;
    let checksum = d.read(64).map_err(error)?;
    if n > MAX_BODY || metadata.len() != 212 + n {
        return Err(error("cache truncated, oversized or trailing bytes"));
    }
    if expected.is_some_and(|expected| checksum != expected.as_bytes()) {
        return Err(error(
            "cache is not the supported completed native boundary",
        ));
    }
    d.finish().map_err(error)?;
    let size = usize::try_from(n).map_err(error)?;
    let mut body = Vec::new();
    body.try_reserve_exact(size).map_err(error)?;
    body.resize(size, 0);
    file.read_exact(&mut body).map_err(error)?;
    if crate::hash::sha256_hex(&body).as_bytes() != checksum {
        return Err(error("cache payload checksum"));
    }
    Ok(body)
}
fn prepare(cue: &Path, start: Start) -> Result<PlayerPreview, PlayerError> {
    match start {
        Start::Courtyard => courtyard::run(cue),
        Start::Loader => Err(error("entry has no checkpoint")),
        Start::Boot => Err(error("boot has no checkpoint")),
        Start::Menu => menu::run(cue),
        Start::AfterAttic => preparation::run(cue),
        Start::AfterBarrels => barrels::run(cue),
        Start::AfterCard => card::run(cue),
        Start::AfterArthur => arthur::run(cue),
        Start::AfterGloves => gloves::run(cue),
        Start::AfterGarden => garden::run(cue),
        Start::AfterDuel => duel::run(cue),
        Start::AfterForest => forest::run(cue),
        Start::AfterGinny => ginny::run(cue),
        Start::AfterFloo => floo::run(cue),
        Start::AfterCar => car::run(cue),
        Start::AfterWillow => willow::run(cue),
        Start::AfterCastle => castle::run(cue),
        Start::AfterCommonRoom => common_room::run(cue),
        Start::AfterFrontDoor => front_door::run(cue),
        Start::AfterHerbology => herbology::run(cue),
        Start::AfterQuidditch => quidditch::run(cue),
        Start::AfterSlug => slug::run(cue),
        Start::AfterLockhart => lockhart::run(cue),
        Start::AfterDeathday => deathday::run(cue),
        Start::AfterPotions => potions::run(cue),
        Start::AfterBoomslang => boomslang::run(cue),
        Start::AfterMatchIntro => match_intro::run(cue),
        Start::AfterMatch => after_match::run(cue),
        Start::AfterApothecary => apothecary::run(cue),
        Start::AfterMenagerie => menagerie::run(cue),
        Start::AfterBrewing => brewing::run(cue),
        Start::AfterPolyjuice => polyjuice::run(cue),
        Start::AfterSlytherin => slytherin::run(cue),
        Start::AfterMyrtle => myrtle::run(cue),
        Start::AfterLumos => lumos::run(cue),
        Start::AfterDwarfChase => dwarf_chase::run(cue),
        Start::AfterSneak => sneak::run(cue),
        Start::AfterDarkForest => dark_forest::run(cue),
        Start::AfterAragog => aragog::run(cue),
        Start::AfterChamberEntry => chamber_entry::run(cue),
        Start::AfterChamberSlide => chamber_slide::run(cue),
        Start::AfterLockhartDuel => lockhart_duel::run(cue),
        Start::AfterChamberTunnels => chamber_tunnels::run(cue),
        Start::AfterCredits => credits::run(cue),
    }
}
fn validate(scene: &PlayerPreview, start: Start) -> Result<(), PlayerError> {
    match start {
        Start::Courtyard => courtyard::validate(scene),
        Start::Loader => Err(error("entry has no checkpoint")),
        Start::Boot => Err(error("boot has no checkpoint")),
        Start::Menu => menu::validate(scene),
        Start::AfterAttic => preparation::validate(scene),
        Start::AfterBarrels => barrels::validate(scene),
        Start::AfterCard => card::validate(scene),
        Start::AfterArthur => arthur::validate(scene),
        Start::AfterGloves => gloves::validate(scene),
        Start::AfterGarden => garden::validate(scene),
        Start::AfterDuel => duel::validate(scene),
        Start::AfterForest => forest::validate(scene),
        Start::AfterGinny => ginny::validate(scene),
        Start::AfterFloo => floo::validate(scene),
        Start::AfterCar => car::validate(scene),
        Start::AfterWillow => willow::validate(scene),
        Start::AfterCastle => castle::validate(scene),
        Start::AfterCommonRoom => common_room::validate(scene),
        Start::AfterFrontDoor => front_door::validate(scene),
        Start::AfterHerbology => herbology::validate(scene),
        Start::AfterQuidditch => quidditch::validate(scene),
        Start::AfterSlug => slug::validate(scene),
        Start::AfterLockhart => lockhart::validate(scene),
        Start::AfterDeathday => deathday::validate(scene),
        Start::AfterPotions => potions::validate(scene),
        Start::AfterBoomslang => boomslang::validate(scene),
        Start::AfterMatchIntro => match_intro::validate(scene),
        Start::AfterMatch => after_match::validate(scene),
        Start::AfterApothecary => apothecary::validate(scene),
        Start::AfterMenagerie => menagerie::validate(scene),
        Start::AfterBrewing => brewing::validate(scene),
        Start::AfterPolyjuice => polyjuice::validate(scene),
        Start::AfterSlytherin => slytherin::validate(scene),
        Start::AfterMyrtle => myrtle::validate(scene),
        Start::AfterLumos => lumos::validate(scene),
        Start::AfterDwarfChase => dwarf_chase::validate(scene),
        Start::AfterSneak => sneak::validate(scene),
        Start::AfterDarkForest => dark_forest::validate(scene),
        Start::AfterAragog => aragog::validate(scene),
        Start::AfterChamberEntry => chamber_entry::validate(scene),
        Start::AfterChamberSlide => chamber_slide::validate(scene),
        Start::AfterLockhartDuel => lockhart_duel::validate(scene),
        Start::AfterChamberTunnels => chamber_tunnels::validate(scene),
        Start::AfterCredits => credits::validate(scene),
    }
}
fn load_at(
    cue: &Path,
    start: Start,
    path: &Path,
    asset: &str,
    engine: &str,
) -> Result<PlayerPreview, PlayerError> {
    let result = (|| {
        let expected = (start == Start::AfterAttic).then_some(EXPECTED_BODY_SHA256);
        if !path.try_exists().map_err(error)? {
            eprintln!(
                "hp2-native: preparing {} for this build (first run: the chain of earlier starts is prepared once, up to ~20 min)",
                start.name()
            );
            let scene = prepare(cue, start)?;
            validate(&scene, start)?;
            let body = scene.native_checkpoint_bytes()?;
            write_new(path, asset, engine, &body, expected)?;
        }
        let body = read(path, asset, engine, expected)?;
        let mut scene = PlayerPreview::from_native_checkpoint(cue, &body)?;
        if scene.native_checkpoint_bytes()? != body {
            return Err(error(
                "restored native graph differs from complete captured boundary",
            ));
        }
        validate(&scene, start)?;
        scene.native_start = start;
        if start != Start::AfterAttic {
            scene.native_reset = Some(body);
        }
        Ok(scene)
    })();
    result.map_err(|e: PlayerError| error(format!("{} ({}): {e}", start.name(), path.display())))
}
pub(super) fn load(cue: &Path, start: Start) -> Result<PlayerPreview, PlayerError> {
    // Reject the image before creating a cache directory or replaying any earlier start.
    require_official_disc(cue)?;
    let started = Instant::now();
    let (asset, engine) = identities(cue)?;
    let path = directory(&asset, &engine)?.join(format!("{}.hp2", start.name()));
    let scene = load_at(cue, start, &path, &asset, &engine)?;
    eprintln!(
        "hp2-native: {} ready in {:.3}s; R restores this start; {}",
        start.name(),
        started.elapsed().as_secs_f64(),
        path.display()
    );
    Ok(scene)
}
