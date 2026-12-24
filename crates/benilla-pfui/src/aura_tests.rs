use benilla_ui::script::{
    pfui_host::{
        auras::{self, Aura},
        units,
    },
    AuraState, UiScript, UnitGuids, UnitState,
};
use std::collections::HashMap;

fn fixture() -> UiScript {
    let mut script = UiScript::new().unwrap();
    crate::install(&script).unwrap();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        pet: 4,
        target: 5,
        ..Default::default()
    });
    script
}

fn aura(slot: u8, spell: u32, helpful: bool, crowd_control: bool) -> Aura {
    Aura {
        slot,
        crowd_control,
        source_guid: None,
        self_only: false,
        applies_aura: false,
        immunities: Vec::new(),
        state: AuraState {
            spell_id: spell,
            name: Some(format!("Aura{spell}")),
            helpful,
            ..Default::default()
        },
    }
}

/// Feeds `auras` as the host does, each one's caster and timing first published as its slot's
/// source, as the combat log's publisher does in the client.
pub(crate) fn feed_sourced(lua: &mlua::Lua, guid: u64, list: Vec<auras::Aura>) {
    let sources = list
        .iter()
        .filter(|a| a.source_guid.is_some() || a.state.expiration_time > 0.0)
        .map(|a| {
            (
                a.slot,
                auras::Source {
                    spell: a.state.spell_id,
                    caster: a.source_guid.unwrap_or(0),
                    duration: a.state.duration,
                    expires: a.state.expiration_time,
                },
            )
        })
        .collect();
    auras::set_sources(lua, guid, sources);
    auras::set_auras(lua, guid, Some(list));
}

#[test]
fn crowd_control_filters_cover_indexed_and_buffered_queries_including_overflow_and_negation() {
    let script = fixture();
    let mut stun = aura(32, 1, false, true);
    stun.source_guid = Some(4);
    stun.state.debuff_type = Some("Magic".into());
    feed_sourced(
        script.lua(),
        5,
        vec![
            stun,
            aura(5, 2, false, true),
            aura(33, 3, false, false),
            aura(0, 4, true, false),
        ],
    );
    script.run(r#"
        -- A by-index getter has one range: HELPFUL unless the filter names HARMFUL alone.
        assert(C_UnitAuras.GetAuraDataByIndex('target',1,'CROWD_CONTROL')==nil)
        assert(C_UnitAuras.GetAuraDataByIndex('target',1,'!CROWD_CONTROL').spellId==4)
        assert(C_UnitAuras.GetAuraDataByIndex('target',1).spellId==4)
        assert(C_UnitAuras.GetAuraDataByIndex('target',1,'HELPFUL|HARMFUL').spellId==4)
        assert(C_UnitAuras.GetAuraDataByIndex('target',2,'HELPFUL|HARMFUL')==nil)
        assert(C_UnitAuras.UnitAura('target',1,'PLAYER')==nil)
        assert(C_UnitAuras.UnitAura('target',1,'')=='Aura4')
        assert(C_UnitAuras.GetAuraDataByIndex('target',1,'HARMFUL|!CROWD_CONTROL').spellId==3)
        assert(C_UnitAuras.GetAuraDataByIndex('target',2,'HARMFUL|CROWD_CONTROL').spellId==2)
        assert(C_UnitAuras.GetAuraDataByIndex('target',3,'HARMFUL|CROWD_CONTROL')==nil)
        -- A leading `!` on a range token means nothing.
        assert(C_UnitAuras.GetAuraDataByIndex('target',1,'!HELPFUL !CROWD_CONTROL').spellId==4)
        assert(C_UnitAuras.GetAuraDataByIndex('target',1,'HARMFUL|PLAYER|CROWD_CONTROL|DISPELLABLE').spellId==1)
        assert(C_UnitAuras.GetAuraDataByIndex('target',1,'HARMFUL|!PLAYER|CROWD_CONTROL').spellId==2)
        assert(C_UnitAuras.GetAuraDataByIndex('target',1,'helpful|!crowd_control').spellId==4)
        assert(C_UnitAuras.GetAuraDataByIndex('target',1,'HELPFUL|CROWD_CONTROL')==nil)
        -- GetAuraSlots takes the same one range; its token is the 1-based ordinal to resume at.
        local slots={}
        assert(select('#',C_UnitAuras.GetAuraSlots('target','CROWD_CONTROL'))==1)
        local token,count=C_UnitAuras.GetAuraSlots('target','HARMFUL|CROWD_CONTROL',1,nil,slots)
        assert(token==2)
        assert(token~=nil and count==1 and slots[1]==32)
        token,count=C_UnitAuras.GetAuraSlots('target','HARMFUL|CROWD_CONTROL',1,token,slots)
        assert(token==nil and count==1 and slots[1]==5)
        assert(C_UnitAuras.UnitAuraBySlot('target',slots[1])=='Aura2')
        assert(C_UnitAuras.GetAuraDataBySlot('target',slots[1]).isHarmful)
        assert(C_UnitAuras.GetAuraDataByIndex('target',1,'HELPFUL|CROWD_CONTROL_EXTRA').spellId==4)
    "#).unwrap();
}

#[test]
fn a_published_source_is_readable_during_its_event_and_survives_unchanged_snapshots() {
    let script = fixture();
    let incoming = aura(32, 1, false, false);
    auras::set_auras(script.lua(), 5, Some(vec![incoming.clone()]));
    script
        .run(
            r#"
        updates=0
        local f=CreateFrame('Frame'); f:RegisterUnitEvent('UNIT_AURA','target')
        f:SetScript('OnEvent',function(self,event,unit)
            updates=updates+1
            current=C_UnitAuras.GetAuraDataByIndex(unit,1,'HARMFUL|PLAYER')
        end)
        assert(C_UnitAuras.GetAuraDataByIndex('target',1,'HARMFUL|PLAYER')==nil)
    "#,
        )
        .unwrap();
    auras::set_sources(
        script.lua(),
        5,
        HashMap::from([(
            32,
            auras::Source {
                spell: 1,
                caster: 3,
                duration: 10.0,
                expires: 12.0,
            },
        )]),
    );
    script
        .run("assert(updates==1 and current.sourceUnit=='player' and current.expirationTime==12)")
        .unwrap();
    auras::set_auras(script.lua(), 5, Some(vec![incoming.clone()]));
    auras::set_sources(
        script.lua(),
        5,
        HashMap::from([(
            32,
            auras::Source {
                spell: 1,
                caster: 3,
                duration: 10.0,
                expires: 12.0,
            },
        )]),
    );
    script.run("assert(updates==1 and C_UnitAuras.GetAuraDataBySlot('target',32).sourceUnit=='player')").unwrap();
    auras::set_sources(
        script.lua(),
        5,
        HashMap::from([(
            32,
            auras::Source {
                spell: 1,
                caster: 3,
                duration: 15.0,
                expires: 20.0,
            },
        )]),
    );
    script
        .run("assert(updates==2 and current.duration==15 and current.expirationTime==20)")
        .unwrap();
    auras::set_auras(script.lua(), 5, None);
    auras::set_sources(script.lua(), 5, HashMap::new());
    auras::set_auras(script.lua(), 5, Some(vec![incoming]));
    script
        .run("assert(C_UnitAuras.GetAuraDataBySlot('target',32).sourceGUID==nil)")
        .unwrap();
}

#[test]
fn player_duration_packets_remain_authoritative_and_sources_resolve_through_focus() {
    let mut script = fixture();
    let caster = UnitState {
        guid: 99,
        exists: true,
        has_object: true,
        ..Default::default()
    };
    units::set_unit_states(script.lua(), [(99, caster.clone(), 0)]);
    script.set_unit_by_guid(99, Some(caster));
    script.run("FocusUnit('0x0000000000000063')").unwrap();
    let mut player = aura(0, 1, true, false);
    player.state.duration = 55.0;
    player.state.expiration_time = 60.0;
    auras::set_auras(script.lua(), 3, Some(vec![player.clone()]));
    auras::set_sources(
        script.lua(),
        3,
        HashMap::from([(
            0,
            auras::Source {
                spell: 1,
                caster: 99,
                duration: 10.0,
                expires: 12.0,
            },
        )]),
    );
    script
        .run(
            r#"
        local a=C_UnitAuras.GetAuraDataBySlot('player',0)
        assert(a.duration==55 and a.expirationTime==60 and a.sourceUnit=='focus')
        assert(a.sourceGUID=='0x0000000000000063')
    "#,
        )
        .unwrap();
    script
        .run(
            r#"
        durationUpdates=0
        local f=CreateFrame('Frame');f:RegisterUnitEvent('UNIT_AURA','player')
        f:SetScript('OnEvent',function()
            durationUpdates=durationUpdates+1
            assert(C_UnitAuras.GetAuraDataBySlot('player',0).expirationTime==70)
        end)
    "#,
        )
        .unwrap();
    player.state.expiration_time = 70.0;
    auras::set_auras(script.lua(), 3, Some(vec![player.clone()]));
    player.state.expiration_time += 1e-10;
    auras::set_auras(script.lua(), 3, Some(vec![player]));
    script.run("assert(durationUpdates==1)").unwrap();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        party_pets: [99, 0, 0, 0],
        ..Default::default()
    });
    script
        .run("assert(C_UnitAuras.GetAuraDataBySlot('player',0).sourceUnit=='partypet1')")
        .unwrap();
}

#[test]
fn a_player_auras_duration_is_what_was_left_when_its_expiry_was_first_read() {
    let mut script = fixture();
    let mut buff = aura(0, 1126, true, false);
    // No host to ask here: the getters fall back to the snapshot's expiry.
    buff.state.expiration_time = 1900.0;
    auras::set_auras(script.lua(), 3, Some(vec![buff.clone()]));
    script.set_now(100.0);
    script
        .run(
            r#"
        local _, _, _, _, duration, expiration = C_UnitAuras.UnitAuraBySlot("player", 0)
        assert(duration == 1800 and expiration == 1900, tostring(duration))
    "#,
        )
        .unwrap();
    script.set_now(400.0);
    script
        .run(
            r#"
        local data = C_UnitAuras.GetAuraDataByIndex("player", 1, "HELPFUL")
        assert(data.duration == 1800 and data.expirationTime == 1900, tostring(data.duration))
    "#,
        )
        .unwrap();
    // A recast's new expiry starts a new span.
    buff.state.expiration_time = 2200.0;
    auras::set_auras(script.lua(), 3, Some(vec![buff]));
    script
        .run(
            r#"
        local _, _, _, _, duration, expiration = C_UnitAuras.UnitAuraBySlot("player", 0)
        assert(duration == 1800 and expiration == 2200, tostring(duration))
    "#,
        )
        .unwrap();
}

#[test]
fn the_getters_list_own_auras_then_what_the_player_could_apply_then_the_rest() {
    let script = fixture();
    units::set_known_spells(script.lua(), [3]);
    // Slot order: a stranger's, a spell the player knows, a self-only one, the pet's, and an own
    // debuff that stays behind every buff.
    let other = aura(0, 1, true, false);
    let mut known = aura(1, 3, true, false);
    known.applies_aura = true;
    let mut own = aura(2, 4, true, false);
    own.self_only = true;
    let mut pets = aura(3, 5, true, false);
    pets.source_guid = Some(4);
    let mut unknown = aura(4, 6, true, false);
    unknown.applies_aura = true;
    feed_sourced(
        script.lua(),
        3,
        vec![other, known, own, pets, unknown, aura(32, 7, false, false)],
    );
    script
        .run(
            r#"
        local ids = {}
        for i = 1, 5 do ids[i] = C_UnitAuras.GetAuraDataByIndex('player', i, 'HELPFUL').spellId end
        assert(table.concat(ids, ',') == '4,5,3,1,6', table.concat(ids, ','))
        assert(C_UnitAuras.GetAuraDataByIndex('player', 1, 'HELPFUL|PLAYER').spellId == 4)
        assert(C_UnitAuras.GetAuraDataByIndex('player', 2, 'HELPFUL|PLAYER').spellId == 5)
        assert(C_UnitAuras.GetAuraDataByIndex('player', 3, 'HELPFUL|PLAYER') == nil)
    "#,
        )
        .unwrap();
}

#[test]
fn unit_aura_lists_filter_sort_reverse_and_cut() {
    let script = fixture();
    let timed = |slot, spell, name: &str, expiration_time: f64, helpful| {
        let mut a = aura(slot, spell, helpful, false);
        a.state.name = Some(name.into());
        a.state.expiration_time = expiration_time;
        a.state.duration = if expiration_time > 0.0 { 30.0 } else { 0.0 };
        a
    };
    let mut mine = timed(2, 12, "Blessing", 20.0, true);
    mine.source_guid = Some(3);
    feed_sourced(
        script.lua(),
        5,
        vec![
            timed(0, 10, "Zeal", 50.0, true),
            timed(1, 11, "arcane", 0.0, true),
            mine,
            timed(16, 13, "Curse", 40.0, false),
        ],
    );
    script
        .run(
            r#"local A = C_UnitAuras
        local function names(list) local t = {} for i, a in ipairs(list) do t[i] = a.name end return table.concat(t, ",") end
        local function check(got, want) assert(got == want, got .. " for " .. want) end
        check(names(A.GetUnitAuras("target", "")), "Blessing,Zeal,arcane,Curse")
        check(names(A.GetUnitAuras("target", "HELPFUL")), "Blessing,Zeal,arcane")
        check(names(A.GetUnitAuras("target", "HARMFUL")), "Curse")
        check(names(A.GetUnitAuras("target", "!HELPFUL")), "Curse")
        check(names(A.GetUnitAuras("target", "PLAYER")), "Blessing")
        local E = Enum.UnitAuraSortRule
        check(names(A.GetUnitAuras("target", "", nil, E.NameOnly)), "arcane,Blessing,Curse,Zeal")
        check(names(A.GetUnitAuras("target", "", nil, E.ExpirationOnly)), "Blessing,Curse,Zeal,arcane")
        check(names(A.GetUnitAuras("target", "", nil, E.Default)), "Blessing,Zeal,arcane,Curse")
        check(names(A.GetUnitAuras("target", "", 2, E.ExpirationOnly, Enum.UnitAuraSortDirection.Reverse)), "arcane,Zeal")
        assert(table.getn(A.GetUnitAuras("target", "", 0)) == 0)
        assert(not pcall(A.GetUnitAuras, "target", "", nil, 7))
        assert(not pcall(A.GetUnitAuraInstanceIDs, "target", "", nil, nil, "x"))
        local ids = A.GetUnitAuraInstanceIDs("target", "HELPFUL")
        assert(table.getn(ids) == 3, table.getn(ids))
        assert(A.GetAuraDataByAuraInstanceID("target", ids[1]).name == "Blessing")
        assert(A.GetUnitAuraBySpellID("target", 13).name == "Curse")
        assert(A.GetUnitAuraBySpellID("target", 99) == nil)
        assert(A.GetBuffDataByIndex("target", 3).name == "arcane")
        assert(A.GetDebuffDataByIndex("target", 1).name == "Curse")
        assert(table.getn(A.GetUnitAuras("nobody", "")) == 0)"#,
        )
        .unwrap();
}

/// `C_UnitAuras.UnitBuff` / `UnitDebuff` (`aura/Api.cpp`): `UnitAura`'s tuple with the range
/// locked, whatever range the filter names, and its other words still selecting.
#[test]
fn unit_buff_and_unit_debuff_lock_the_range_and_keep_the_filters_other_words() {
    let script = fixture();
    let mut mine = aura(33, 102, false, false);
    mine.source_guid = Some(3);
    feed_sourced(
        script.lua(),
        5,
        vec![aura(0, 100, true, false), aura(32, 101, false, false), mine],
    );
    script
        .run(
            r#"
        assert(C_UnitAuras.UnitBuff('target', 1) == 'Aura100')
        assert(C_UnitAuras.UnitBuff('target', 1, 'HARMFUL') == 'Aura100', 'the range is locked')
        assert(C_UnitAuras.UnitBuff('target', 2) == nil)
        -- The player's own debuff leads, as in every getter's list.
        assert(C_UnitAuras.UnitDebuff('target', 1, 'HELPFUL') == 'Aura102')
        assert(C_UnitAuras.UnitDebuff('target', 2) == 'Aura101')
        assert(C_UnitAuras.UnitDebuff('target', 1, 'PLAYER') == 'Aura102')
        assert(C_UnitAuras.UnitDebuff('target', 2, 'PLAYER') == nil, 'PLAYER still selects')
        assert(select('#', C_UnitAuras.UnitDebuff('target', 2)) == 16)
        assert(C_UnitAuras.UnitDebuff('target', 3) == nil)
    "#,
        )
        .unwrap();
}

/// `CancelUnitBuff` (`aura/Api.cpp`): the player's aura at the index the getters give for the
/// filter, cancelled when its slot is cancelable or its spell a channel's; another unit, a
/// slot past the list, or an aura that may not be cancelled send nothing; a bad call raises.
#[test]
fn cancel_unit_buff_cancels_the_players_indexed_aura_through_the_dlls_gate() {
    let mut script = fixture();
    script.keep_calls();
    let mut buff = aura(0, 1126, true, false);
    buff.state.cancelable = true;
    let fixed = aura(1, 2, true, false);
    let mut channel = aura(32, 4, false, false);
    channel.state.channeled = true;
    auras::set_auras(script.lua(), 3, Some(vec![buff, fixed, channel]));
    auras::set_auras(script.lua(), 5, Some(vec![aura(0, 9, true, false)]));
    script
        .run(
            r#"
        CancelUnitBuff('target', 1)
        CancelUnitBuff('player', 2)
        CancelUnitBuff('player', 3)
        CancelUnitBuff('player', 1)
        CancelUnitBuff('player', 1, 'HARMFUL')
        assert(not pcall(CancelUnitBuff, 'player'))
        assert(not pcall(CancelUnitBuff, nil, 1))
    "#,
        )
        .unwrap();
    assert_eq!(script.take_cancel_aura_requests(), vec![1126, 4]);
}

/// ClassicAPI's `C_LossOfControl` over the player's debuffs (`lossofcontrol/Info.cpp`): one entry
/// per control-loss effect, its type by the effect's aura type and its text by the effect's
/// mechanic, else the spell's; a full-screen effect goes before one that is not, and an aura that
/// leaves takes its entry with it.
#[test]
fn loss_of_control_lists_the_players_control_debuffs_in_3802s_order() {
    use std::collections::BTreeMap;
    let mut script = fixture();
    let control = |name: &str, aura: f64, effect_mechanic: f64, mechanic: u32| {
        let mut effects = vec![BTreeMap::new(); 3];
        effects[0].insert("effect", 6.0);
        effects[0].insert("auraName", aura);
        effects[0].insert("mechanic", effect_mechanic);
        crate::spell::Spell {
            name: name.into(),
            rank: String::new(),
            icon: Some(format!("Interface\\Icons\\{name}")),
            created_item: 0,
            dispel: 0,
            attributes: 0,
            reagents: Vec::new(),
            effects,
            cast_time: 0,
            min_range: 0.0,
            max_range: 0.0,
            cost: 0,
            power_type: 0,
            funnel: false,
            swing: None,
            school: 0,
            mechanic,
            prevention_type: 0,
            enchant_target: None,
            record: Default::default(),
        }
    };
    crate::spell::Catalog(BTreeMap::from([
        (100, control("Hammer", 12.0, 12.0, 0)),
        (101, control("Roots", 26.0, 0.0, 7)),
        (102, control("Shout", 0.0, 0.0, 0)),
    ]))
    .install(script.lua())
    .unwrap();
    script
        .run(
            r#"
        seen = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("LOSS_OF_CONTROL_ADDED")
        f:RegisterEvent("LOSS_OF_CONTROL_UPDATE")
        f:SetScript("OnEvent", function() table.insert(seen, event .. ":" .. tostring(arg2)) end)
        "#,
        )
        .unwrap();
    let mut stun = aura(17, 100, false, true);
    stun.state.duration = 10.0;
    stun.state.expiration_time = 1000.0;
    feed_sourced(
        script.lua(),
        3,
        vec![
            aura(16, 101, false, false),
            stun.clone(),
            aura(18, 102, false, false),
        ],
    );
    script.tick(0.1);
    script
        .run(
            r#"
        assert(C_LossOfControl.GetActiveLossOfControlDataCount() == 2)
        local first, second = C_LossOfControl.GetActiveLossOfControlData(1),
          C_LossOfControl.GetActiveLossOfControlData(2)
        assert(first.locType == "STUN" and first.spellID == 100, first.locType)
        assert(first.displayText == "LOSS_OF_CONTROL_DISPLAY_STUN" and first.priority == 5)
        assert(first.displayType == 2 and first.iconTexture == "Interface\\Icons\\Hammer")
        assert(first.duration == 10 and first.startTime == 990 and first.auraInstanceID)
        assert(second.locType == "ROOT" and second.displayType == 0 and second.priority == 1)
        assert(second.displayText == "LOSS_OF_CONTROL_DISPLAY_ROOT", second.displayText)
        assert(second.startTime == nil and second.lockoutSchool == 0)
        assert(table.concat(seen, ",") == "LOSS_OF_CONTROL_ADDED:1,LOSS_OF_CONTROL_ADDED:1,"
          .. "LOSS_OF_CONTROL_UPDATE:nil", table.concat(seen, ","))
        seen = {}
        "#,
        )
        .unwrap();
    // The expiry read again off its two clocks, a rounding error later: no new effect.
    let mut reread = stun.clone();
    reread.state.expiration_time += 0.005;
    feed_sourced(
        script.lua(),
        3,
        vec![
            aura(16, 101, false, false),
            reread,
            aura(18, 102, false, false),
        ],
    );
    script.tick(0.1);
    script
        .run("assert(table.getn(seen) == 0, table.concat(seen, \",\"))")
        .unwrap();
    feed_sourced(script.lua(), 3, vec![stun.clone()]);
    script.tick(0.1);
    script
        .run(
            r#"
        assert(C_LossOfControl.GetActiveLossOfControlDataCount() == 1)
        assert(C_LossOfControl.GetActiveLossOfControlData(1).locType == "STUN")
        assert(table.concat(seen, ",") == "LOSS_OF_CONTROL_UPDATE:nil", table.concat(seen, ","))
        seen = {}
        "#,
        )
        .unwrap();
    // An entry is keyed by its aura slot: the same stun in another slot is a new entry.
    stun.slot = 20;
    feed_sourced(script.lua(), 3, vec![stun]);
    script.tick(0.1);
    script
        .run(
            r#"
        assert(C_LossOfControl.GetActiveLossOfControlDataCount() == 1)
        assert(table.concat(seen, ",") == "LOSS_OF_CONTROL_ADDED:1,LOSS_OF_CONTROL_UPDATE:nil",
          table.concat(seen, ","))
        "#,
        )
        .unwrap();
}
