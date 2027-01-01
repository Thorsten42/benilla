// tortoise: the tests of the fork's own settings of the view (`benilla_world::view::own`), part
// of `cvars::tests` (`include!`), so they use its client and its helpers.

/// Each of the fork's settings is registered with the value its table calls classic, and that is
/// the value a client without the session's variables starts at.
#[test]
fn the_fork_s_settings_are_registered_at_their_classic_values() {
    for setting in ViewDistance::own_settings() {
        let row = REGISTERED
            .iter()
            .find(|r| r.name == setting.cvar)
            .unwrap_or_else(|| panic!("{} has no row", setting.cvar));
        assert_eq!(row.default.parse::<f32>().ok(), Some(setting.classic));
        assert!(matches!(row.reference, table::Reference::Ours(_)));
    }
}

/// A write reaches its setting, held to the setting's range, by the CVar's name in any case.
#[test]
fn the_fork_s_settings_take_their_writes() {
    let mut app = cvar_app();
    // Every row of the table has its name in the video callback's arm: a write away from the
    // classic value moves it.
    for setting in ViewDistance::own_settings() {
        apply(&mut app, setting.cvar, if setting.classic == 0.0 { "1" } else { "0" });
        let now = setting.of(&res::<ViewDistance>(&app).own);
        assert_ne!(now, setting.classic, "{} has no arm", setting.cvar);
    }
    // One test client at a time: a client holds the settings' environment for itself.
    drop(app);
    let mut app = cvar_app();
    // tortoise: the far view's distance: 0 is off, anything else is held to its range.
    apply(&mut app, "horizonDistance", "6000");
    assert_eq!(res::<ViewDistance>(&app).horizon, 6000.0);
    apply(&mut app, "horizonDistance", "20000");
    assert_eq!(res::<ViewDistance>(&app).horizon, 8000.0);
    apply(&mut app, "horizonDistance", "300");
    assert_eq!(res::<ViewDistance>(&app).horizon, 1000.0);
    apply(&mut app, "horizonDistance", "0");
    assert_eq!(res::<ViewDistance>(&app).horizon, 0.0);
    // tortoise: the mist's strength: 0 is off, 2 is its most.
    apply(&mut app, "mistDensity", "1.25");
    assert_eq!(res::<ViewDistance>(&app).mist, 1.25);
    apply(&mut app, "mistdensity", "7");
    assert_eq!(res::<ViewDistance>(&app).mist, 2.0);
    apply(&mut app, "mistDensity", "-1");
    assert_eq!(res::<ViewDistance>(&app).mist, 0.0);
    // tortoise: the banks' share of the mist: 1 is the whole, 0 stills them.
    assert_eq!(res::<ViewDistance>(&app).drift, 1.0);
    apply(&mut app, "fogDrift", "0.5");
    assert_eq!(res::<ViewDistance>(&app).drift, 0.5);
    apply(&mut app, "fogdrift", "3");
    assert_eq!(res::<ViewDistance>(&app).drift, 1.0);
    apply(&mut app, "fogDrift", "0");
    assert_eq!(res::<ViewDistance>(&app).drift, 0.0);
    // tortoise: the mist's pace, a quarter to four times its own, and its small clouds.
    assert_eq!(res::<ViewDistance>(&app).drift_speed, 1.0);
    apply(&mut app, "fogDriftSpeed", "2.5");
    assert_eq!(res::<ViewDistance>(&app).drift_speed, 2.5);
    apply(&mut app, "fogdriftspeed", "9");
    assert_eq!(res::<ViewDistance>(&app).drift_speed, 4.0);
    apply(&mut app, "fogDriftSpeed", "0");
    assert_eq!(res::<ViewDistance>(&app).drift_speed, 0.25);
    assert_eq!(res::<ViewDistance>(&app).patches, 1.0);
    apply(&mut app, "fogPatches", "0");
    assert_eq!(res::<ViewDistance>(&app).patches, 0.0);
    apply(&mut app, "fogpatches", "5");
    assert_eq!(res::<ViewDistance>(&app).patches, 2.0);
    // tortoise: the wind in the ground cover and the lamps' brightness: 0 is off, 2 the most.
    assert_eq!(res::<ViewDistance>(&app).grass_wind, 0.0);
    apply(&mut app, "grassWind", "3");
    assert_eq!(res::<ViewDistance>(&app).grass_wind, 2.0);
    assert_eq!(res::<ViewDistance>(&app).lamp_light, 0.0);
    apply(&mut app, "lampLight", "1");
    assert_eq!(res::<ViewDistance>(&app).lamp_light, 1.0);
    apply(&mut app, "lamplight", "9");
    assert_eq!(res::<ViewDistance>(&app).lamp_light, 2.0);
    apply(&mut app, "lampLight", "0");
    assert_eq!(res::<ViewDistance>(&app).lamp_light, 0.0);
    // tortoise: the sunbeams' strength: 0 is off, 2 is its most.
    assert_eq!(res::<ViewDistance>(&app).sun_shafts, 0.0);
    apply(&mut app, "sunShafts", "1");
    assert_eq!(res::<ViewDistance>(&app).sun_shafts, 1.0);
    apply(&mut app, "sunshafts", "9");
    assert_eq!(res::<ViewDistance>(&app).sun_shafts, 2.0);
    apply(&mut app, "sunShafts", "0");
    assert_eq!(res::<ViewDistance>(&app).sun_shafts, 0.0);
    // tortoise: the switches.
    apply(&mut app, "lightTable", "1");
    assert!(res::<ViewDistance>(&app).light_table);
    apply(&mut app, "lighttable", "0");
    assert!(!res::<ViewDistance>(&app).light_table);
    apply(&mut app, "thunder", "1");
    assert!(res::<ViewDistance>(&app).thunder);
    apply(&mut app, "Thunder", "0");
    assert!(!res::<ViewDistance>(&app).thunder);
    apply(&mut app, "cloudBanks", "1");
    assert!(res::<ViewDistance>(&app).cloud_banks);
    apply(&mut app, "cloudbanks", "0");
    assert!(!res::<ViewDistance>(&app).cloud_banks);
    apply(&mut app, "cliffDetail", "1");
    assert!(res::<ViewDistance>(&app).cliff_detail);
    apply(&mut app, "cliffdetail", "0");
    assert!(!res::<ViewDistance>(&app).cliff_detail);
    // A switch reads its value as the record's integer: "0.5" is 0.
    apply(&mut app, "thunder", "0.5");
    assert!(!res::<ViewDistance>(&app).thunder);
    apply(&mut app, "waterDetail", "1.5");
    assert_eq!(res::<ViewDistance>(&app).water_detail, 1.5);
    apply(&mut app, "waterReflections", "2");
    assert_eq!(res::<ViewDistance>(&app).reflections, 2.0);
    apply(&mut app, "drawnShadows", "9");
    assert_eq!(res::<ViewDistance>(&app).shadows, 4.0);
}
