use super::*;
pub(super) fn verify(
    construction: &mut Construction,
    session: &mut Session<GraphicsDevice>,
    level: &LevelState,
    foreign: &LevelState,
) {
    let report = construction.main_init().unwrap().pool.unwrap();
    let pool = construction
        .physical()
        .unwrap()
        .view(report.base, report.bytes)
        .unwrap();
    let data = |base: u32, bytes: u32| {
        session
            .inspect(|p| {
                (base..base + bytes)
                    .map(|a| p.globals.bytes(a & !3)[(a & 3) as usize])
                    .collect::<Vec<_>>()
            })
            .unwrap()
    };
    let nodes = data(0x70938, 48 * 84);
    let ui = [data(0x7E558, 0x5F4), data(0x7EBCC, 0x5F4)];
    let stores = construction.stores().to_vec();
    let journal = construction
        .pools()
        .unwrap()
        .initial()
        .startup_journal()
        .events()
        .to_vec();
    assert!(
        construction
            .adopt_runtime_objects(session, foreign)
            .unwrap_err()
            .to_string()
            .contains("foreign")
    );
    assert!(construction.runtime_objects().is_none());
    let head = session
        .update(|p| Ok(p.globals.remove(&0x7DA40).unwrap()))
        .unwrap();
    assert!(construction.adopt_runtime_objects(session, level).is_err());
    assert_eq!(
        construction
            .physical()
            .unwrap()
            .view(report.base, report.bytes)
            .unwrap(),
        pool
    );
    session
        .update(|p| {
            p.globals.insert(0x7DA40, head);
            Ok(())
        })
        .unwrap();
    construction.adopt_runtime_objects(session, level).unwrap();
    let objects = construction.runtime_objects().unwrap();
    let effects = objects.effects();
    assert_eq!(effects.guest_base, report.base);
    assert_eq!(
        effects
            .pool
            .guest_snapshot(report.base, |_| panic!("no active owners"))
            .unwrap(),
        pool
    );
    let (actual, used, free, template) = effects
        .nodes
        .guest_snapshot(|_| panic!("no active owners"))
        .unwrap();
    assert_eq!(actual, nodes);
    assert_eq!(used, 0);
    assert_eq!(free, 0x70938 + 47 * 84);
    assert_eq!(template, None);
    assert!(effects.nodes.descriptor(47).is_err());
    assert!(
        effects
            .nodes
            .to_guest(|_| panic!("no active owners"))
            .is_err()
    );
    for (base, bytes) in [0x7E558, 0x7EBCC].into_iter().zip(&ui) {
        for (offset, byte) in bytes.iter().enumerate() {
            let actual = objects.ui().read_byte(base + offset as u32);
            match byte {
                Some(v) => assert_eq!(actual.unwrap(), *v),
                None => assert!(actual.is_err()),
            }
        }
    }
    assert!(
        construction
            .physical()
            .unwrap()
            .view(report.base, report.bytes)
            .is_err()
    );
    for (base, bytes) in [
        (0x70938, 48 * 84),
        (0x7DA30, 20),
        (0x7DA44, 68),
        (0x7E558, 0x5F4),
        (0x7EBCC, 0x5F4),
    ] {
        session
            .inspect(|p| {
                for a in (base..base + bytes).step_by(4) {
                    assert_eq!(p.globals.bytes(a), [None; 4]);
                }
            })
            .unwrap();
    }
    assert!(construction.adopt_runtime_objects(session, level).is_err());
    assert_eq!(construction.stores(), stores);
    assert_eq!(
        construction
            .pools()
            .unwrap()
            .initial()
            .startup_journal()
            .events(),
        journal
    );
    eprintln!(
        "native effects/UI transfer:17000pool bytes/4032node bytes/3048UI bytes with exact partial validity; source unknown node descriptors remain errors; old physical/scalar owners retired, no reset/journal change"
    );
}
