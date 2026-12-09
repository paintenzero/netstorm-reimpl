//! Checks the readers against the original CD files (`../game` from the
//! repository, or `$NETSTORM_DIR`). Skipped when the data is absent.

use ns_formats::*;

fn data() -> Option<GameData> {
    let dir = find_game_dir()?;
    Some(GameData::load(dir, &[]).expect("original data loads"))
}

macro_rules! need_data {
    () => {
        match data() {
            Some(d) => d,
            None => {
                eprintln!("NetStorm data not found; set NETSTORM_DIR to run this test");
                return;
            }
        }
    };
}

#[test]
fn archive_directory_matches_cd() {
    let g = need_data!();
    let list = g.vfs.list();
    assert!(list.len() >= 258, "expected the 258 CD entries, got {}", list.len());
    let rescue = g.vfs.read_text("d/totherescue.english").unwrap();
    assert!(rescue.contains("myStartMoney = 4600"));
    let servers = g.vfs.read_text("d/rootservers.dat").unwrap();
    assert!(servers.starts_with("netstorm.activision.com:6800"));
}

#[test]
fn every_shape_bank_decodes() {
    let g = need_data!();
    assert_eq!(g.shapes.banks.len(), 101);
    let total: usize = g.shapes.banks.iter().map(|b| b.frames.len()).sum();
    let opaque = g.shapes.banks.iter().flat_map(|b| &b.frames).filter(|f| !f.is_empty()).count();
    assert!(total > 2700, "{total}");
    assert!(opaque > total * 9 / 10, "{opaque}/{total}");
    // Island tiles are 16x11 cells anchored at their bottom-right pixel.
    let isle = g.shapes.bank("isle").unwrap();
    let f = &isle.frames[0];
    assert_eq!((f.width, f.height, f.x0, f.y0), (16, 11, -15, -10));
}

#[test]
fn every_type_parses_and_matches_its_bank() {
    let g = need_data!();
    assert!(g.types.len() >= 120, "{}", g.types.len());
    assert!(g.problems.is_empty(), "{:#?}", g.problems);
    for name in SHAPE_BANK_TYPES {
        let u = g.unit(name).unwrap_or_else(|| panic!("type {name} missing"));
        assert!(u.bank.is_some(), "{name} has no bank");
    }
    let cannon = &g.unit("raincannon").unwrap().def;
    assert_eq!(cannon.string("description"), Some("Ice Cannon"));
    assert_eq!(cannon.int("maxHitPoints"), Some(600));
    assert_eq!(cannon.int("cost"), Some(600));
    assert_eq!(cannon.int("range"), Some(28));
    assert_eq!((cannon.int("foot_x"), cannon.int("foot_y")), (Some(3), Some(3)));
    let priest = &g.unit("priest").unwrap().def;
    assert!(priest.has_flag("priest"));
    assert_eq!(priest.side_frames(b'A').len(), 8);
    assert!(g.secondary_frame("priest", 0).is_some(), "priest has shadows");
}

#[test]
fn palettes_and_missions() {
    let g = need_data!();
    assert_ne!(g.palette, Palette::grayscale());
    // setup.cfg: battlePal = "gifcloud" (the minimap's yellow and green).
    assert_eq!((g.palette.rgb(218), g.palette.rgb(134)), ([239, 188, 45], [91, 129, 50]));
    let m = g.mission("totherescue", "english").unwrap();
    assert_eq!(m.title(), Some("To the Rescue!"));
    assert_eq!(m.ai_players().len(), 3);
    let missions = g.missions();
    assert_eq!(missions.len(), 17, "{missions:?}");
    let title = IndexedImage::decode_gif(&g.vfs.read("d/titleMenu.gif").unwrap()).unwrap();
    assert_eq!((title.width, title.height), (639, 480)); // as shipped
}

#[test]
fn every_mission_fort_decodes() {
    let g = need_data!();
    let forts: Vec<String> = g.vfs.list().into_iter().filter(|p| p.ends_with(".fort")).collect();
    assert!(forts.len() >= 23, "{forts:?}");
    for path in &forts {
        let name = path.trim_start_matches("d/").trim_end_matches(".fort");
        let fort = g.fort(name).unwrap().unwrap_or_else(|e| panic!("{name}: {e}"));
        // MyOnlineGame was saved without a type table by a later build.
        if !name.eq_ignore_ascii_case("myonlinegame") {
            assert!(fort.problems.is_empty(), "{name}: {:?}", fort.problems);
        }
    }
    let btg = g.fort("BridgeTheGap").unwrap().unwrap();
    assert_eq!(btg.territories.len(), 1);
    assert_eq!((btg.territories[0].chunk_x, btg.territories[0].chunk_y, btg.territories[0].chunks.len()), (1, 1, 4));
    let names: Vec<&str> = btg.objects.iter().map(|o| o.type_name.as_str()).collect();
    for want in ["windVortex", "residence", "priest"] {
        assert!(names.iter().any(|n| n.eq_ignore_ascii_case(want)), "{names:?}");
    }
    let noose = g.fort("TheNoose").unwrap().unwrap();
    let geysers = noose.objects.iter().filter(|o| o.type_name.eq_ignore_ascii_case("geyser")).count();
    assert_eq!(geysers, 35);
}
