use super::*;
use hp2_potter_actors::visibility::PortStampOwner;
pub(super) fn verify(
    construction: &mut Construction,
    session: &mut Session<GraphicsDevice>,
    level: &LevelState,
    foreign: &LevelState,
    executable: &Executable,
) {
    let pools = construction.pools().unwrap();
    let loaded = pools.loaded();
    let dpsx_base = loaded.dpsx().allocation;
    let dpsx_len = loaded.geometry().bytes().len() as u32;
    let port_base = loaded.port().report().base;
    let port_len = loaded.port().bytes().len() as u32;
    let geometry = loaded.geometry().parsed();
    let portals = hp2_potter_actors::visibility::PortChunk::parse(loaded.port().bytes()).unwrap();
    let (zones_base, cells) = loaded.port().zones_allocation().unwrap();
    let (marks_base, marks_bytes) = loaded.geometry().marks_allocation().unwrap();
    assert_eq!(cells as usize, geometry.grid.cells.len());
    assert_eq!(marks_bytes, cells * 2);
    let texture_base = session
        .inspect(|p| p.globals.get(&0x80358).unwrap())
        .unwrap();
    let texture_len =
        hp2_potter_static_world::tpsx::TexturePages::parse(loaded.textures().bytes(), executable)
            .unwrap()
            .records_range
            .len() as u32;
    let expected_spans = [
        (dpsx_base, dpsx_len),
        (texture_base, texture_len),
        (port_base, port_len),
        (zones_base, cells),
        (marks_base, marks_bytes),
    ];
    let expected = expected_spans
        .iter()
        .map(|&(a, n)| {
            loaded
                .physical()
                .view(a, n)
                .unwrap()
                .into_iter()
                .collect::<Option<Vec<_>>>()
                .unwrap()
        })
        .collect::<Vec<_>>();
    let journal = pools.initial().startup_journal().events().to_vec();
    let stores = construction.stores().to_vec();
    let allocation_events = construction.allocations().to_vec();
    assert!(
        construction
            .adopt_resources(session, foreign, executable)
            .unwrap_err()
            .to_string()
            .contains("foreign")
    );
    assert!(construction.resources().is_none());
    // Missing scalar, and valid-but-foreign selector addresses cannot retire any old bytes.
    for (address, replacement) in [
        (0x7E51C, None),
        (0x7E4C8, Some(dpsx_base)),
        (0x80354, Some(zones_base)),
        (0x80358, Some(texture_base + 4)),
    ] {
        let old = session
            .update(|p| {
                let old = p.globals.remove(&address).unwrap();
                if let Some(v) = replacement {
                    p.globals.insert(address, v);
                }
                Ok(old)
            })
            .unwrap();
        let error = construction
            .adopt_resources(session, level, executable)
            .unwrap_err();
        eprintln!("loaded resource transfer rejected selector{address:X}: {error}");
        assert!(construction.resources().is_none());
        for ((a, n), bytes) in expected_spans.iter().zip(&expected) {
            assert_eq!(
                construction.physical().unwrap().view(*a, *n).unwrap(),
                bytes.iter().copied().map(Some).collect::<Vec<_>>()
            );
        }
        session
            .update(|p| {
                p.globals.insert(address, old);
                Ok(())
            })
            .unwrap();
    }
    construction
        .adopt_resources(session, level, executable)
        .unwrap();
    let resources = construction.resources().unwrap();
    assert_eq!(resources.spans(), expected_spans);
    assert_eq!(resources.dpsx(), expected[0]);
    let header = resources.decoded().world_header;
    assert_eq!(
        resources.decoded().world_header_bytes,
        expected[0][header..header + 0x98]
    );
    assert_eq!(
        resources
            .textures()
            .iter()
            .flat_map(|r| r.words.iter().flat_map(|v| v.to_le_bytes()))
            .collect::<Vec<_>>(),
        expected[1]
    );
    assert_eq!(&*resources.visibility().zones, &expected[3]);
    assert_eq!(
        resources
            .cell_marks()
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>(),
        expected[4]
    );
    let expected_stamps = portals
        .sectors
        .iter()
        .enumerate()
        .map(|(i, _)| expected[2][portals.sector_offset(i)])
        .collect::<Vec<_>>();
    assert_eq!(
        *resources.visibility().stamp_owner.borrow(),
        PortStampOwner::Native(expected_stamps)
    );
    assert_eq!(resources.visibility().port, portals);
    assert_eq!(resources.materials().count(), 0);
    // Every actual relocated pointer and all byte changes survive, with no shadow physical owner.
    let source = construction.pools().unwrap().loaded().geometry().bytes();
    let changed = resources
        .dpsx()
        .iter()
        .zip(source)
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        changed > 1000,
        "test must not compare a reloaded original image"
    );
    for &(a, n) in &expected_spans {
        assert!(
            construction
                .physical()
                .unwrap()
                .view(a, n)
                .unwrap_err()
                .to_string()
                .contains("moved")
        );
    }
    assert!(
        construction
            .adopt_resources(session, level, executable)
            .is_err()
    );
    assert_eq!(
        construction
            .pools()
            .unwrap()
            .initial()
            .startup_journal()
            .events(),
        journal
    );
    assert_eq!(construction.stores(), stores);
    assert_eq!(construction.allocations(), allocation_events);
    eprintln!(
        "actual loaded resources moved once: {dpsx_len}DPSX bytes/{changed}changed bytes; {texture_len}texture bytes/{port_len}PORT bytes/{cells}zones/{marks_bytes}mark bytes; failed selectors preserve every span"
    );
}
