use super::totals::*;
use super::*;
use benilla_ui::script::{ScriptValue as V, UiScript, UnitGuids};

fn unit(key: u64, name: &str, ally: bool, enemy: bool) -> MeterUnit {
    MeterUnit {
        key,
        guid: format!("0x{key:016X}"),
        name: name.into(),
        ally,
        enemy,
        ..MeterUnit::default()
    }
}

fn actor(u: MeterUnit) -> Actor {
    Actor {
        unit: u,
        pet_name: String::new(),
    }
}

fn hit(at: i64, src: &MeterUnit, dst: &MeterUnit, spell: u32, amount: f64) -> MeterEvent {
    MeterEvent {
        time_ms: at,
        source: actor(src.clone()),
        dest: actor(dst.clone()),
        spell_id: spell,
        amount,
        ..MeterEvent::new(EventKind::Damage)
    }
}

#[test]
fn a_hit_fills_damage_done_and_enemy_damage_taken_and_names_the_session() {
    let me = unit(3, "Me", true, false);
    let ogre = unit(9, "Ogre", false, true);
    let mut m = Meter::default();
    assert_eq!(m.feed(&hit(0, &me, &ogre, 133, 50.0)), 0, "no session open");
    assert_eq!(m.open(1_000, ""), 1);
    let changed = m.feed(&hit(1_500, &me, &ogre, 133, 50.0));
    assert_eq!(
        changed,
        (1 << STORAGE_DAMAGE) | (1 << STORAGE_ENEMY_DAMAGE_TAKEN)
    );
    let s = m.current().unwrap();
    assert_eq!(s.name, "Ogre");
    assert_eq!(s.last_event_ms, 1_500);
    assert_eq!(s.totals.storages[STORAGE_DAMAGE][&3].total, 50.0);
    assert_eq!(
        s.totals.storages[STORAGE_ENEMY_DAMAGE_TAKEN][&9].total,
        50.0
    );
    // The ogre's hit back fills Damage taken alone; friendly fire nothing but Damage taken.
    let changed = m.feed(&hit(2_000, &ogre, &me, 6603, 20.0));
    assert_eq!(changed, 1 << STORAGE_DAMAGE_TAKEN);
    let friend = unit(4, "Friend", true, false);
    assert_eq!(
        m.feed(&hit(2_100, &friend, &me, 6603, 5.0)),
        1 << STORAGE_DAMAGE_TAKEN
    );
}

#[test]
fn healing_counts_its_effective_part_and_interrupts_count_one() {
    let me = unit(3, "Me", true, false);
    let mut m = Meter::default();
    m.open(0, "");
    let heal = MeterEvent {
        source: actor(me.clone()),
        dest: actor(me.clone()),
        spell_id: 5185,
        amount: 100.0,
        overhealing: 70.0,
        ..MeterEvent::new(EventKind::Heal)
    };
    m.feed(&heal);
    let kick = MeterEvent {
        source: actor(me.clone()),
        dest: actor(unit(9, "Ogre", false, true)),
        spell_id: 133,
        ..MeterEvent::new(EventKind::Interrupt)
    };
    m.feed(&kick);
    let t = &m.current().unwrap().totals;
    assert_eq!(t.storages[STORAGE_HEALING_AND_ABSORBS][&3].total, 30.0);
    assert_eq!(t.storages[STORAGE_INTERRUPTS][&3].total, 1.0);
}

#[test]
fn a_death_lists_the_last_five_hits_the_last_one_deadly_even_from_before_the_session() {
    let me = unit(3, "Me", true, false);
    let ogre = unit(9, "Ogre", false, true);
    let mut m = Meter::default();
    for i in 0..4 {
        m.feed(&hit(i, &ogre, &me, 6603, 10.0 + i as f64));
    }
    m.open(10, "");
    for i in 4..7 {
        m.feed(&hit(10 + i, &ogre, &me, 6603, 10.0 + i as f64));
    }
    let death = MeterEvent {
        time_ms: 2_500,
        dest: actor(me.clone()),
        death_recap_id: 4,
        ..MeterEvent::new(EventKind::Death)
    };
    assert_eq!(m.feed(&death), 1 << STORAGE_DEATHS);
    let d = &m.current().unwrap().totals.deaths[0];
    assert_eq!(d.hits.len(), DEATH_HITS);
    let amounts: Vec<f64> = d.hits.iter().map(|h| h.amount).collect();
    assert_eq!(amounts, [12.0, 13.0, 14.0, 15.0, 16.0]);
    assert!(d.hits[4].deadly && !d.hits[3].deadly);
    assert_eq!((d.death_ms, d.death_recap_id), (2_500, 4));
}

#[test]
fn overall_adds_the_ended_sessions_up_to_their_last_event_and_keeps_thirty() {
    let me = unit(3, "Me", true, false);
    let ogre = unit(9, "Ogre", false, true);
    let mut m = Meter::default();
    m.open(0, "");
    m.feed(&hit(4_000, &me, &ogre, 133, 1.0));
    m.close();
    m.open(10_000, "");
    m.feed(&hit(12_500, &me, &ogre, 133, 1.0));
    let v = m.view_of_type(SESSION_OVERALL, 20_000);
    assert_eq!(v.duration_ms, 4_000 + 2_500);
    assert!(!v.timed_deaths);
    assert_eq!(m.view_of_type(SESSION_CURRENT, 20_000).duration_ms, 10_000);
    assert!(
        m.view_of_type(2, 20_000).totals.is_none(),
        "Expired is empty"
    );
    for _ in 0..40 {
        m.open(0, "");
    }
    assert_eq!(m.sessions().len(), MAX_SESSIONS);
    assert_eq!(m.sessions().front().unwrap().id, 13);
    m.reset();
    assert_eq!(m.open(0, ""), 1);
}

const ME: u64 = 3;
const OGRE: u64 = 0xF130_0000_0100_0009;
const ALLY: u32 = 0x1 | 0x10 | 0x100 | 0x400;
const ENEMY: u32 = 0x8 | 0x40 | 0x200 | 0x800;

fn vm() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    crate::install(&script).unwrap();
    script.set_unit_guids(&UnitGuids {
        player: ME,
        held: std::collections::HashMap::from([(ME, 0)]),
        ..Default::default()
    });
    script
}

fn end(guid: u64, flags: u32) -> crate::combat_log::Unit {
    crate::combat_log::Unit {
        guid,
        name: Some(if guid == ME { "Me" } else { "Ogre" }.into()),
        flags,
        raid_flags: 0,
        controller: None,
    }
}

fn swing(from: (u64, u32), to: (u64, u32), amount: i64) -> Event {
    Event {
        subevent: "SWING_DAMAGE",
        source: Some(end(from.0, from.1)),
        dest: Some(end(to.0, to.1)),
        spell: None,
        values: vec![
            V::Int(amount),
            V::Int(-1),
            V::Int(1),
            V::Nil,
            V::Nil,
            V::Nil,
            V::Nil,
            V::Nil,
            V::Nil,
            V::Nil,
        ],
        dest_health: None,
    }
}

#[test]
fn a_pull_opens_a_session_and_the_api_reads_it_with_its_events_at_the_frame() {
    let script = vm();
    let lua = script.lua();
    script
        .run(
            r#"SENT = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("DAMAGE_METER_COMBAT_SESSION_UPDATED")
        f:RegisterEvent("DAMAGE_METER_CURRENT_SESSION_UPDATED")
        f:RegisterEvent("DAMAGE_METER_RESET")
        f:SetScript("OnEvent", function()
          table.insert(SENT, event .. (arg1 and ("/" .. arg1 .. "/" .. arg2) or ""))
        end)
        assert(C_DamageMeter.IsDamageMeterAvailable() == true)
        assert(table.getn(C_DamageMeter.GetAvailableCombatSessions()) == 0)
        SetCVar("damageMeterEnabled", "1")"#,
        )
        .unwrap();
    crate::combat_log::record(lua, swing((ME, ALLY), (OGRE, ENEMY), 40));
    crate::combat_log::record(lua, swing((ME, ALLY), (OGRE, ENEMY), 60));
    crate::combat_log::record(lua, swing((OGRE, ENEMY), (ME, ALLY), 25));
    frame(lua);
    script
        .run(
            r#"assert(table.concat(SENT, " ") == "DAMAGE_METER_CURRENT_SESSION_UPDATED"
          .. " DAMAGE_METER_COMBAT_SESSION_UPDATED/0/0 DAMAGE_METER_COMBAT_SESSION_UPDATED/0/1"
          .. " DAMAGE_METER_COMBAT_SESSION_UPDATED/1/0 DAMAGE_METER_COMBAT_SESSION_UPDATED/1/1"
          .. " DAMAGE_METER_COMBAT_SESSION_UPDATED/7/0 DAMAGE_METER_COMBAT_SESSION_UPDATED/7/1"
          .. " DAMAGE_METER_COMBAT_SESSION_UPDATED/10/0 DAMAGE_METER_COMBAT_SESSION_UPDATED/10/1",
          table.concat(SENT, " "))
        local sessions = C_DamageMeter.GetAvailableCombatSessions()
        assert(table.getn(sessions) == 1 and sessions[1].sessionID == 1 and sessions[1].name == "Ogre")
        local s = C_DamageMeter.GetCombatSessionFromType(Enum.DamageMeterSessionType.Current, 0)
        assert(table.getn(s.combatSources) == 1 and s.totalAmount == 100 and s.maxAmount == 100)
        local me = s.combatSources[1]
        assert(me.sourceGUID == "0x0000000000000003" and me.sourceCreatureID == nil, me.sourceGUID)
        assert(me.name == "Me" and me.isLocalPlayer and me.sourceDisplayType == 1)
        assert(me.classification == "" and me.specIconID == 0 and me.deathTimeSeconds == 0)
        local spells = C_DamageMeter.GetCombatSessionSourceFromID(1, 0, me.sourceGUID)
        assert(table.getn(spells.combatSpells) == 1 and spells.combatSpells[1].spellID == 6603)
        assert(spells.combatSpells[1].totalAmount == 100 and spells.combatSpells[1].isAvoidable == false)
        local taken = C_DamageMeter.GetCombatSessionFromID(1, Enum.DamageMeterType.EnemyDamageTaken)
        local ogre = taken.combatSources[1]
        assert(ogre.sourceGUID == nil and ogre.sourceCreatureID == 1 and ogre.classFilename == "")
        assert(ogre.sourceDisplayType == 0 and ogre.totalAmount == 100)
        local attackers = C_DamageMeter.GetCombatSessionSourceFromID(1, 10, nil, 1)
        assert(attackers.combatSpells[1].spellID == 0 and attackers.combatSpells[1].combatSpellDetails.unitName == "Me")
        local hurt = C_DamageMeter.GetCombatSessionSourceFromType(1, 7, me.sourceGUID)
        local line = hurt.combatSpells[1]
        assert(line.totalAmount == 25 and line.combatSpellDetails.isMob and line.combatSpellDetails.unitName == "Ogre")

        -- A refill writes into the caller's tables and clears what it lacks.
        local buf = C_DamageMeter.GetCombatSessionFromType(1, 0)
        local row = buf.combatSources[1]
        buf.combatSources[2] = {}
        assert(C_DamageMeter.GetCombatSessionFromType(1, 0, buf) == buf)
        assert(buf.combatSources[1] == row and buf.combatSources[2] == nil)

        local ok, why = pcall(C_DamageMeter.GetCombatSessionFromType, 1, 11)
        assert(not ok and string.find(why, "GetCombatSessionFromType%(sessionType, type%)"), why)
        ok, why = pcall(C_DamageMeter.GetSessionDurationSeconds, 3)
        assert(not ok and string.find(why, "GetSessionDurationSeconds"), why)
        assert(C_DamageMeter.GetCombatSessionFromType(2, 0).combatSources[1] == nil, "Expired is empty")
        SENT = {}
        SetCVar("damageMeterEnabled", "0")"#,
        )
        .unwrap();
    frame(lua);
    script
        .run(
            r#"assert(table.concat(SENT, " ") == "DAMAGE_METER_RESET", table.concat(SENT, " "))
        assert(table.getn(C_DamageMeter.GetAvailableCombatSessions()) == 0)
        SetCVar("damageMeterEnabled", "1")
        SENT = {}
        C_DamageMeter.ResetAllCombatSessions()"#,
        )
        .unwrap();
    frame(lua);
    script
        .run(r#"assert(table.concat(SENT, " ") == "DAMAGE_METER_RESET", table.concat(SENT, " "))"#)
        .unwrap();
}

#[test]
fn a_hit_between_two_allies_opens_no_session_and_an_off_meter_counts_nothing() {
    let script = vm();
    let lua = script.lua();
    crate::combat_log::record(lua, swing((ME, ALLY), (OGRE, ENEMY), 40));
    script.run(r#"SetCVar("damageMeterEnabled", "1")"#).unwrap();
    crate::combat_log::record(lua, swing((ME, ALLY), (ME, ALLY), 40));
    frame(lua);
    script
        .run(r#"assert(table.getn(C_DamageMeter.GetAvailableCombatSessions()) == 0)"#)
        .unwrap();
}

/// `ActorOf`: what a minion does counts for its controller, under the minion's own name in the
/// spell's row.
#[test]
fn a_minions_damage_is_its_controllers() {
    const TOTEM: u64 = 0xF130_0000_0200_0007;
    let script = vm();
    let lua = script.lua();
    script.run(r#"SetCVar("damageMeterEnabled", "1")"#).unwrap();
    let mut bolt = swing((TOTEM, ALLY), (OGRE, ENEMY), 40);
    let source = bolt.source.as_mut().unwrap();
    source.name = Some("Searing Totem".into());
    source.controller = Some((ME, Some("Me".into())));
    crate::combat_log::record(lua, bolt);
    frame(lua);
    script
        .run(
            r#"
        local s = C_DamageMeter.GetCombatSessionFromType(Enum.DamageMeterSessionType.Current, 0)
        assert(table.getn(s.combatSources) == 1 and s.totalAmount == 40)
        local me = s.combatSources[1]
        assert(me.name == "Me" and me.isLocalPlayer and me.sourceGUID == "0x0000000000000003", me.name)
        local spells = C_DamageMeter.GetCombatSessionSourceFromID(1, 0, me.sourceGUID).combatSpells
        assert(table.getn(spells) == 1 and spells[1].creatureName == "Searing Totem", spells[1].creatureName)
    "#,
        )
        .unwrap();
}

#[test]
fn a_logout_forgets_the_sessions() {
    let script = vm();
    let lua = script.lua();
    script.run(r#"SetCVar("damageMeterEnabled", "1")"#).unwrap();
    crate::combat_log::record(lua, swing((ME, ALLY), (OGRE, ENEMY), 40));
    let store = lua
        .app_data_ref::<session::SessionStore>()
        .map(|s| s.clone())
        .unwrap();
    logout(&store);
    script
        .run(r#"assert(table.getn(C_DamageMeter.GetAvailableCombatSessions()) == 0)"#)
        .unwrap();
}
