use super::*;
use benilla_ui::script::UiScript;

/// The one logs folder of this test binary (the folder is a process-wide setting).
fn dir() -> &'static PathBuf {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("benilla-replay-tests-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        set_logs_dir(dir.clone());
        dir
    })
}

/// A stamped line as the combat log file writes it, at `second` past 11:12:00 on 11/16/2026 in a
/// zone six hours behind UTC.
fn at(second: u32, millis: u32, body: &str) -> String {
    format!(
        "{}{body}\n",
        crate::combat_file::stamp([2026, 11, 16, 11, 12, second], millis, -360)
    )
}

#[test]
fn a_stamp_reads_back_as_utc_milliseconds_and_its_body() {
    let text = at(48, 139, "SWING_DAMAGE,a,b");
    let (ms, body) = line::stamp(text.trim_end()).unwrap();
    // 2026-11-16 17:12:48.139 UTC.
    assert_eq!(ms, 1_794_849_168_139);
    assert_eq!(body, "SWING_DAMAGE,a,b");
    assert!(line::stamp("11/16/2026 11:12:48.139-6 one space").is_none());
    assert!(line::stamp("COMBAT_LOG_VERSION,9").is_none());
    let (late, _) = line::stamp("1/2/2027 00:00:00.000+2  X").unwrap();
    assert_eq!(late % 1000, 0);
}

#[test]
fn fields_split_outside_quotes_and_read_as_the_dll_reads_them() {
    let f = line::Fields::new(
        r#"ENCOUNTER_START,1084,"Ony, \"the\" Dragon",9,40,249,0x1f,-3.5e1,nil,12abc"#,
    );
    assert_eq!(f.count(), 10);
    assert_eq!(f.get(0), "ENCOUNTER_START");
    assert_eq!(f.int(1), 1084);
    assert!(f.quoted(2) && !f.quoted(1));
    assert_eq!(f.text(2), r#"Ony, "the" Dragon"#);
    assert_eq!(f.hex(6), 0x1f);
    assert!((f.float(7) + 35.0).abs() < 1e-6);
    assert_eq!(f.text(8), "");
    assert_eq!(f.int(9), 12);
    assert_eq!(f.int(42), 0);
    assert_eq!(f.get(42), "");
    assert_eq!(
        f.rest(2),
        r#""Ony, \"the\" Dragon",9,40,249,0x1f,-3.5e1,nil,12abc"#
    );
    assert!(line::is("ENCOUNTER_END,1", "ENCOUNTER_END"));
    assert!(!line::is("ENCOUNTER_ENDX,1", "ENCOUNTER_END"));
    assert!(!line::is("ENCOUNTER_END", "ENCOUNTER_END"));
    assert_eq!(line::Fields::new("").count(), 1);
}

#[test]
fn an_index_finds_each_encounter_its_end_or_the_next_header() {
    let name = "WoWCombatLog-111626_111200";
    let path = catalog::combat_path(dir(), name);
    let text = [
        at(0, 0, "COMBAT_LOG_VERSION,9,ADVANCED_LOG_ENABLED,1"),
        at(
            1,
            0,
            r#"ENCOUNTER_START,610,"Razorgore the Untamed",9,40,469"#,
        ),
        at(5, 500, "SWING_DAMAGE,x"),
        at(9, 0, r#"ENCOUNTER_END,610,"Razorgore the Untamed",9,40,1"#),
        at(10, 0, r#"ENCOUNTER_START,611,"Vaelastrasz",9,40,469"#),
        at(12, 0, "SPELL_DAMAGE,y"),
        at(20, 0, "COMBAT_LOG_VERSION,9,ADVANCED_LOG_ENABLED,1"),
        at(25, 0, r#"ENCOUNTER_START,612,"Broodlord",9,40,469"#),
        at(30, 250, "SWING_DAMAGE,z"),
    ]
    .concat();
    std::fs::write(&path, &text).unwrap();
    let index = catalog::build(dir(), name);
    assert!(index.ok);
    assert_eq!(index.size, text.len() as u64);
    assert_eq!(index.last_ms - index.first_ms, 30_250);
    let e = &index.encounters;
    assert_eq!(e.len(), 3);
    assert_eq!(
        (
            e[0].id,
            e[0].name.as_str(),
            e[0].difficulty,
            e[0].group_size,
            e[0].map
        ),
        (610, "Razorgore the Untamed", 9, 40, 469)
    );
    assert_eq!(
        (
            e[0].success,
            e[0].start_ms - index.first_ms,
            e[0].end_ms - index.first_ms
        ),
        (1, 1000, 9000)
    );
    // Ended by the next header, at the line before it.
    assert_eq!((e[1].success, e[1].end_ms - index.first_ms), (-1, 12_000));
    // Ended by the log's last line.
    assert_eq!((e[2].success, e[2].end_ms - index.first_ms), (-1, 30_250));
    assert!(!catalog::build(dir(), "WoWCombatLog-000000_000000").ok);
}

#[test]
fn the_list_takes_combat_logs_only_and_notes_their_movement_files() {
    let d = dir().join("list");
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("WoWCombatLog-010126_100000.txt"), "x").unwrap();
    std::fs::write(d.join("WoWMovementLog-010126_100000.txt"), "y").unwrap();
    std::fs::write(d.join("WoWCombatLog-010126_110000.txt"), "zz").unwrap();
    std::fs::write(d.join("WoWCombatLog.txt"), "1.12's own").unwrap();
    std::fs::write(d.join("WoWCombatLog-bad name.txt"), "").unwrap();
    let mut logs = catalog::list(&d);
    logs.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(logs.len(), 2);
    assert_eq!(
        (logs[0].name.as_str(), logs[0].size, logs[0].movement),
        ("WoWCombatLog-010126_100000", 1, true)
    );
    assert_eq!(
        (logs[1].name.as_str(), logs[1].movement),
        ("WoWCombatLog-010126_110000", false)
    );
    assert!(catalog::valid_name("WoWCombatLog-a_B-1"));
    assert!(!catalog::valid_name("WoWCombatLog-"));
    assert!(!catalog::valid_name("WoWCombatLog-../x"));
    assert_eq!(
        catalog::movement_path(&d, "WoWCombatLog-010126_100000"),
        d.join("WoWMovementLog-010126_100000.txt")
    );
}

#[test]
fn get_encounters_reads_on_a_worker_and_says_when_it_is_ready() {
    let name = "WoWCombatLog-111626_120000";
    std::fs::write(
        catalog::combat_path(dir(), name),
        [
            at(0, 0, "COMBAT_LOG_VERSION,9"),
            at(2, 0, r#"ENCOUNTER_START,663,"Lucifron",9,40,409"#),
            at(7, 500, r#"ENCOUNTER_END,663,"Lucifron",9,40,0"#),
        ]
        .concat(),
    )
    .unwrap();
    let script = UiScript::new().unwrap();
    crate::install(&script).unwrap();
    let lua = script.lua();
    script
        .run(&format!(
            r#"READY = {{}}
        local f = CreateFrame("Frame")
        f:RegisterEvent("COMBAT_LOG_REPLAY_ENCOUNTERS_READY")
        f:SetScript("OnEvent", function() table.insert(READY, arg1) end)
        assert(C_CombatLogReplay.GetEncounters("{name}") == nil)
        local ok, why = pcall(C_CombatLogReplay.GetEncounters, "../secret")
        assert(not ok and string.find(why, "Usage: C_CombatLogReplay.GetEncounters%(logName%)"), why)
        local found
        for _, log in ipairs(C_CombatLogReplay.GetLogs()) do
          if log.name == "{name}" then found = log end
        end
        assert(found and found.size > 0 and found.hasMovement == false and found.modified > 0)"#
        ))
        .unwrap();
    for _ in 0..500 {
        frame(lua);
        if script.run("assert(table.getn(READY) == 1)").is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    script
        .run(&format!(
            r#"assert(READY[1] == "{name}")
        local list, length = C_CombatLogReplay.GetEncounters("{name}")
        assert(length == 7.5 and table.getn(list) == 1, tostring(length))
        local e = list[1]
        assert(e.encounterID == 663 and e.encounterName == "Lucifron" and e.difficultyID == 9)
        assert(e.groupSize == 40 and e.mapID == 409 and e.success == false)
        assert(e.startTime == 2 and e.endTime == 7.5)"#
        ))
        .unwrap();
}

/// A creature that comes into view with an aura, begins a Fireball that a Kick stops (no
/// `SPELL_INTERRUPT` line: the server writes none for an interrupt that deals damage), gets Mark of
/// the Wild, dies and leaves view; and the player who kicked, who only the combat log names. A
/// campfire of the bear's stands by for four seconds, and two areas lie on the ground: the bear's
/// for two, one of nobody in view to the end. The clock shows noon half a second in, sixty game
/// minutes to the second.
fn write_fight(name: &str) {
    let bear = "Creature-0-0-1-0-2925-0000000001";
    let movement = [
        at(0, 0, "MOVEMENT_LOG_VERSION,6,BUILD_VERSION,5875,MAP_ID,1"),
        at(0, 500, "GAME_TIME,0.5000,60.0000"),
        at(
            1,
            0,
            &format!(
                "UNIT_INFO,{bear},100.00,200.00,10.00,1.0000,2.5000,7.0000,4.5000,4.7222,2.5000,\
                 1234,1234,0,1.0000,0x0,0x0,0,0,0,0x0,0x0,0x0,0x0,0x0,0x0"
            ),
        ),
        at(1, 0, &format!("UNIT_AURAS,{bear},8076,0,1")),
        at(
            1,
            0,
            &format!(
                "GAMEOBJECT_INFO,GameObject-0-0-1-0-181-0000000002,{bear},192,3,0,0x20,90.00,\
                 210.00,10.00,1.5708,0.0000,0.0000,0.7071,0.7071,2.0000,\"Campfire\""
            ),
        ),
        at(2, 0, &format!("UNIT_CAST,{bear},133,3000,0")),
        at(
            2,
            0,
            &format!(
                "DYNAMICOBJECT_INFO,DynamicObject-0-0-1-0-10-0000000003,{bear},10,0x112,8.0000,\
                 101.00,201.00,10.00,0.2500"
            ),
        ),
        at(3, 0, &format!("UNIT_CAST,{bear},0,0,0")),
        at(4, 0, "OBJECT_GONE,DynamicObject-0-0-1-0-10-0000000003"),
        at(
            4,
            0,
            "DYNAMICOBJECT_INFO,DynamicObject-0-0-1-0-11-0000000004,0000000000000000,11,0x2,\
             5.0000,102.00,202.00,10.00,0.0000",
        ),
        at(5, 0, "OBJECT_GONE,GameObject-0-0-1-0-181-0000000002"),
        at(6, 0, &format!("UNIT_GONE,{bear}")),
    ];
    std::fs::write(catalog::movement_path(dir(), name), movement.concat()).unwrap();
    let combat = [
        at(0, 0, "COMBAT_LOG_VERSION,9,ADVANCED_LOG_ENABLED,0"),
        at(0, 0, "ZONE_CHANGE,1,\"Darkshore\",0"),
        at(
            2,
            0,
            &format!(
                "SPELL_CAST_START,{bear},\"Rabid Thistle Bear\",0xa48,0x0,0000000000000000,nil,\
                 0x80000000,0x80000000,133,\"Fireball\",4"
            ),
        ),
        at(
            3,
            0,
            &format!(
                "SPELL_CAST_SUCCESS,Player-0-00000010,\"Zaphot\",0x511,0x0,{bear},\
                 \"Rabid Thistle Bear\",0xa48,0x0,1766,\"Kick\",1"
            ),
        ),
        at(
            4,
            0,
            &format!(
                "SPELL_AURA_APPLIED,Player-0-00000010,\"Zaphot\",0x511,0x0,{bear},\
                 \"Rabid Thistle Bear\",0xa48,0x0,1126,\"Mark of the Wild\",8,BUFF"
            ),
        ),
        at(
            5,
            0,
            &format!(
                "UNIT_DIED,0000000000000000,nil,0x80000000,0x80000000,{bear},\
                 \"Rabid Thistle Bear\",0xa48,0x0"
            ),
        ),
        at(
            8,
            0,
            &format!(
                "SPELL_DAMAGE,Player-0-00000010,\"Zaphot\",0x511,0x0,{bear},\
                 \"Rabid Thistle Bear\",0xa48,0x0,8921,\"Moonfire\",64,40,40,0,64,0,0,5,nil,nil,nil"
            ),
        ),
        at(
            8,
            200,
            &format!(
                "SPELL_PERIODIC_MISSED,Player-0-00000010,\"Zaphot\",0x511,0x0,{bear},\
                 \"Rabid Thistle Bear\",0xa48,0x0,8921,\"Moonfire\",64,ABSORB,nil,7,7"
            ),
        ),
        at(9, 0, "SWING_DAMAGE,Player-0-00000010,\"Zaphot\",0x511,0x0,0000000000000000,nil,0x80000000,0x80000000,5,5,0,1,0,0,0,nil,nil,nil"),
    ];
    std::fs::write(catalog::combat_path(dir(), name), combat.concat()).unwrap();
}

#[test]
fn a_loaded_stretch_holds_each_units_view_casts_auras_and_death() {
    let name = "WoWCombatLog-111626_130000";
    write_fight(name);
    let (start, _) = line::stamp(at(0, 0, "X").trim_end()).unwrap();
    let interrupts = std::collections::HashSet::from([1766]);
    let r = load::load(dir(), name, start, start + 10_000, &interrupts).unwrap();
    assert!(r.movement);
    assert_eq!(r.map, 1);
    assert_eq!(r.first_unit_ms, 1000);
    assert_eq!(r.units.len(), 2);
    let bear = &r.units[0];
    assert_eq!(bear.name, "Rabid Thistle Bear");
    assert_eq!(bear.creature_id, 2925);
    assert!(!bear.player && r.units[1].player);
    assert_eq!(
        bear.spans,
        vec![recording::Span {
            from: 1000,
            to: 6000
        }]
    );
    let place = recording::place_at(&r, bear, 1500).unwrap();
    assert_eq!((place.x, place.y, place.z), (100.0, 200.0, 10.0));
    assert!(recording::place_at(&r, bear, 6500).is_none());
    // The Fireball stopped at 3 s, two seconds before its end: interrupted, by the Kick's source.
    assert_eq!(bear.casts.len(), 1);
    let cast = bear.casts[0];
    assert_eq!(
        (cast.spell_id, cast.start, cast.end, cast.stop),
        (133, 2000, 5000, 3000)
    );
    assert!(cast.interrupted && !cast.channel);
    assert_eq!(cast.interrupter, 1);
    // Strength of Earth from the movement file (no caster), Mark of the Wild from the log; both end
    // when the bear leaves view.
    assert_eq!(bear.auras.len(), 2);
    assert_eq!(
        (
            bear.auras[0].spell_id,
            bear.auras[0].caster,
            bear.auras[0].from,
            bear.auras[0].to
        ),
        (8076, -1, 1000, 6000)
    );
    assert_eq!(
        (
            bear.auras[1].spell_id,
            bear.auras[1].caster,
            bear.auras[1].from,
            bear.auras[1].to
        ),
        (1126, 1, 4000, 6000)
    );
    assert!(!bear.auras[1].ended && bear.auras[1].renewed == 4000);
    // Dead at 5 s; its death ends when the corpse leaves view.
    assert_eq!(
        bear.deaths,
        vec![recording::Span {
            from: 5000,
            to: 6000
        }]
    );
    assert!(recording::dead_at(bear, 5500));
    // The swing at nothing at 9 s is an event; the cast start notes when it ended.
    let start_event = r
        .events
        .iter()
        .find(|e| e.kind == "SPELL_CAST_START")
        .unwrap();
    assert_eq!(
        (start_event.cast_end, start_event.cast_failed),
        (3000, true)
    );
    assert_eq!(r.events.last().unwrap().kind, "SWING_DAMAGE");
    // Without the interrupt facts the Kick names nobody.
    let bare = load::load(dir(), name, start, start + 10_000, &Default::default()).unwrap();
    assert_eq!(bare.units[0].casts[0].interrupter, -1);
}

#[test]
fn load_replay_runs_on_a_worker_and_the_getters_read_the_stretch() {
    let name = "WoWCombatLog-111626_140000";
    write_fight(name);
    set_spell_facts(SpellFacts {
        interrupts: HashSet::from([1766]),
        hidden: HashSet::from([8076]),
        durations: HashMap::new(),
    });
    let script = UiScript::new().unwrap();
    crate::install(&script).unwrap();
    let lua = script.lua();
    script
        .run(&format!(
            r#"LOADED = {{}}
        local f = CreateFrame("Frame")
        f:RegisterEvent("COMBAT_LOG_REPLAY_LOADED")
        f:SetScript("OnEvent", function() table.insert(LOADED, {{ arg1, arg2 }}) end)
        assert(C_CombatLogReplay.LoadReplay("{name}", 0, 10) == false)
        assert(C_CombatLogReplay.GetEncounters("{name}") == nil)
        assert(C_CombatLogReplay.GetReplayInfo() == nil)
        assert(table.getn(C_CombatLogReplay.GetUnits()) == 0)
        local ok, why = pcall(C_CombatLogReplay.GetUnitPosition, 1)
        assert(not ok and string.find(why, "GetUnitPosition%(unitIndex, time%)"), why)"#
        ))
        .unwrap();
    // The log's read first: the times count from its first line.
    for _ in 0..500 {
        frame(lua);
        if script
            .run(&format!(
                r#"assert(C_CombatLogReplay.GetEncounters("{name}"))"#
            ))
            .is_ok()
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    script
        .run(&format!(
            r#"assert(C_CombatLogReplay.LoadReplay("{name}", 0, 10) == true)
        assert(C_CombatLogReplay.LoadReplay("{name}", 5, 1) == false)"#
        ))
        .unwrap();
    for _ in 0..500 {
        frame(lua);
        if script.run("assert(table.getn(LOADED) == 1)").is_ok() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    script
        .run(&format!(
            r#"assert(LOADED[1][1] == "{name}" and LOADED[1][2] == true)
        local info = C_CombatLogReplay.GetReplayInfo()
        assert(info.logName == "{name}" and info.startTime == 0 and info.duration == 10)
        assert(info.mapID == 1 and info.hasMovement == true and info.firstUnitTime == 1)
        assert(info.numUnits == 2)
        local units = C_CombatLogReplay.GetUnits()
        assert(units[1].name == "Rabid Thistle Bear" and units[1].creatureID == 2925)
        assert(units[1].isPlayer == false and units[2].isPlayer == true)
        assert(units[2].guid == "Player-0-00000010" and units[2].name == "Zaphot")
        local x, y, z = C_CombatLogReplay.GetUnitPosition(1, 1.5)
        assert(x == 100 and y == 200 and z == 10, tostring(x))
        assert(C_CombatLogReplay.GetUnitPosition(1, 7) == nil)
        assert(C_CombatLogReplay.GetUnitPosition(3, 1) == nil)
        local spell, from, to, stop, channel, interrupted, by = C_CombatLogReplay.GetUnitCast(1, 2.5)
        assert(spell == 133 and from == 2 and to == 5 and stop == 3, tostring(to))
        assert(channel == false and interrupted == true and by == 2)
        local auras = C_CombatLogReplay.GetUnitAuras(1, 4.5)
        assert(table.getn(auras) == 2)
        assert(auras[1].spellID == 8076 and auras[1].isHidden == true and auras[1].sourceIndex == nil)
        assert(auras[2].spellID == 1126 and auras[2].isHidden == nil and auras[2].sourceIndex == 2)
        assert(auras[2].auraType == "BUFF" and auras[2].applied == 4)
        local deaths = C_CombatLogReplay.GetUnitDeaths(1)
        assert(table.getn(deaths) == 1 and deaths[1] == 5)
        local look = {{ C_CombatLogReplay.GetUnitLook(1, 1.5) }}
        assert(look[1] == 1234 and look[4] == 1 and look[9] == false)
        assert(table.getn({{ C_CombatLogReplay.GetUnitLook(1, 5.5) }}) == 12)
        local events = C_CombatLogReplay.GetEvents(2, 3.5)
        assert(table.getn(events) == 2)
        assert(events[1].event == "SPELL_CAST_START" and events[1].castTime == 1)
        assert(events[1].castFailed == true and events[1].sourceIndex == 1)
        assert(events[2].spellName == "Kick" and events[2].destIndex == 1)
        -- The meter: one session from the first hit between the group and an enemy.
        local before = C_CombatLogReplay.GetDamageMeterSession(0, 7.5)
        assert(table.getn(before.combatSources) == 0 and before.durationSeconds == nil)
        local s = C_CombatLogReplay.GetDamageMeterSession(0, 8.5)
        -- 40 and the 5 a shield took of it, then a tick that was absorbed whole.
        assert(table.getn(s.combatSources) == 1 and s.totalAmount == 52, tostring(s.totalAmount))
        local zaphot = s.combatSources[1]
        assert(zaphot.name == "Zaphot" and zaphot.isLocalPlayer == true and zaphot.totalAmount == 52)
        local taken = C_CombatLogReplay.GetDamageMeterSession(10, 8.5)
        assert(taken.combatSources[1].name == "Rabid Thistle Bear", taken.combatSources[1].name)
        local source = C_CombatLogReplay.GetDamageMeterSessionSource(0, 8.5, zaphot.sourceGUID)
        assert(source.combatSpells[1].spellID == 8921 and source.totalAmount == 52)
        -- Earlier again: fed anew.
        assert(table.getn(C_CombatLogReplay.GetDamageMeterSession(0, 7.5).combatSources) == 0)
        local ok, why = pcall(C_CombatLogReplay.GetDamageMeterSession)
        assert(not ok and string.find(why, "number expected, got no value"), why)"#
        ))
        .unwrap();
    script
        .run(
            r#"
        local replay = C_CombatLogReplay
        local objects = replay.GetGameObjects()
        assert(table.getn(objects) == 1 and objects[1].name == "Campfire", objects[1].name)
        assert(objects[1].gameObjectID == 181)
        assert(objects[1].guid == "GameObject-0-0-1-0-181-0000000002")
        local x, y, z, yaw, pitch, roll, scale, display, kind, state, flags, owner =
          replay.GetGameObjectInfo(1, 2)
        assert(x == 90 and y == 210 and z == 10 and scale == 2, tostring(x))
        assert(math.abs(yaw - math.pi / 2) < 0.001 and math.abs(pitch) < 0.001, yaw)
        assert(math.abs(roll) < 0.001 and display == 192 and kind == 3 and state == 0)
        assert(flags == 32 and owner == 1, tostring(owner))
        assert(replay.GetGameObjectInfo(1, 6) == nil and replay.GetGameObjectInfo(2, 2) == nil)
        local areas = replay.GetGroundAreas()
        assert(table.getn(areas) == 2)
        local first, second = areas[1], areas[2]
        assert(first.spellID == 10 and first.sourceIndex == 1 and first.radius == 8)
        assert(first.areaType == 18 and first.startTime == 2 and first.endTime == 4)
        assert(first.x == 101 and first.y == 201 and first.z == 10 and first.facing == 0.25)
        assert(second.spellID == 11 and second.sourceIndex == nil and second.endTime == nil)
        -- The clock runs on from its line, and back before it.
        local function near(got, want) assert(math.abs(got - want) < 1e-6, got) end
        near(replay.GetTimeOfDay(0.5), 0.5)
        near(replay.GetTimeOfDay(6.5), 0.75)
        near(replay.GetTimeOfDay(0), 0.5 - 30 / 1440)
        "#,
        )
        .unwrap();
}
