//! D5's unit, player, PvP, friend-list, faction, death, chat and character-list families: the
//! PvP flag's timer, the login and world status, the reputation change window, the system line,
//! the glue character order, and the readers' answers with nothing in view.

use benilla_ui::script::pfui_host::{items, player_status, units};
use benilla_ui::script::{
    GlueCharacter, GlueRequest, PlayerRecord, PvpCall, ScriptCall, UiScript, UnitGuids, UnitState,
};

const PLAYER: u64 = 3;
const PVP_DESIRED: u32 = 0x200;
const UNIT_FLAG_PVP: u32 = 0x1000;

fn fixture() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_unit_guids(&UnitGuids {
        player: PLAYER,
        ..Default::default()
    });
    script
}

fn player_state(script: &UiScript, player_flags: u32, flags: u32) {
    units::set_unit_states(
        script.lua(),
        [(
            PLAYER,
            UnitState {
                exists: true,
                has_object: true,
                is_player: true,
                is_connected: true,
                player_flags,
                flags,
                ..Default::default()
            },
            0,
        )],
    );
}

#[test]
fn the_level_is_the_character_lists_until_the_player_exists() {
    let level = |s: &UiScript, unit: &str| {
        s.eval::<i64>(&format!("return UnitLevel('{unit}')"))
            .unwrap()
    };
    let mut s = fixture();
    units::select_character(s.lua(), PLAYER, 23);
    assert_eq!(level(&s, "player"), 23);
    assert_eq!(level(&s, "target"), 0);
    s.set_unit(
        "player",
        Some(UnitState {
            exists: true,
            has_object: true,
            level: 24,
            ..Default::default()
        }),
    );
    assert_eq!(level(&s, "player"), 24, "the object's own from then on");

    let stock = UiScript::new().unwrap();
    units::select_character(stock.lua(), PLAYER, 23);
    assert_eq!(
        level(&stock, "player"),
        0,
        "1.12 answers 0 without an object"
    );
}

#[test]
fn the_pvp_timer_runs_from_clearing_the_wish_while_flagged_until_the_flag_drops() {
    let mut s = fixture();
    s.run(
        r#"
        timer_updates = 0
        local f = CreateFrame("Frame")
        f:RegisterEvent("PVP_TIMER_UPDATE")
        f:SetScript("OnEvent", function(_, _, unit) timer_updates = timer_updates + 1; last_unit = unit end)
    "#,
    )
    .unwrap();
    // The first state is no edge.
    player_state(&s, PVP_DESIRED, UNIT_FLAG_PVP);
    assert!(s.eval::<bool>("return GetPVPDesired()").unwrap());
    assert!(!s.eval::<bool>("return IsPVPTimerRunning()").unwrap());
    assert_eq!(s.eval::<i64>("return GetPVPTimer()").unwrap(), 301_000);
    // The wish cleared while the server still flags us: the countdown.
    player_state(&s, 0, UNIT_FLAG_PVP);
    assert!(s.eval::<bool>("return IsPVPTimerRunning()").unwrap());
    assert_eq!(
        s.eval::<String>("return timer_updates .. ':' .. last_unit")
            .unwrap(),
        "1:player"
    );
    let left = s.eval::<i64>("return GetPVPTimer()").unwrap();
    assert!((1_000..=301_000).contains(&left), "{left}");
    // The flag dropped: stopped, and announced.
    player_state(&s, 0, 0);
    assert!(!s.eval::<bool>("return IsPVPTimerRunning()").unwrap());
    assert_eq!(s.eval::<i64>("return timer_updates").unwrap(), 2);
    // SetPVP sends the state byte; a number counts by value, anything else by truth.
    s.run("SetPVP(1) C_PvP.SetPVP(nil) SetPVP(0) SetPVP('x')")
        .unwrap();
    let sets: Vec<bool> = s
        .take_script_calls()
        .into_iter()
        .filter_map(|c| match c {
            ScriptCall::Pvp(PvpCall::Set(on)) => Some(on),
            _ => None,
        })
        .collect();
    assert_eq!(sets, [true, false, false, true]);
    // Off a PvP map: no arena, no battleground slot.
    assert_eq!(
        s.eval::<String>(
            "local a, r = IsActiveBattlefieldArena() return tostring(a) .. tostring(r) .. tostring(UnitInBattleground('player'))"
        )
        .unwrap(),
        "falsefalsenil"
    );
}

#[test]
fn the_login_and_world_status_follow_the_cascade_and_the_leave() {
    let s = fixture();
    assert!(!s.eval::<bool>("return IsLoggedIn()").unwrap());
    assert!(!s.eval::<bool>("return IsPlayerInWorld()").unwrap());
    player_status::world_entering(s.lua());
    assert!(s.eval::<bool>("return IsPlayerInWorld()").unwrap());
    assert!(!s.eval::<bool>("return IsLoggedIn()").unwrap());
    player_status::login_firing(s.lua());
    assert!(s.eval::<bool>("return IsLoggedIn()").unwrap());
    player_status::world_left(s.lua());
    assert!(!s.eval::<bool>("return IsPlayerInWorld()").unwrap());
    // No session behind the VM: not logging out; no player stats: 0.
    assert!(!s.eval::<bool>("return IsLoggingOut()").unwrap());
    assert_eq!(
        s.eval::<f64>("return GetCritChance() + GetRangedCritChance()")
            .unwrap(),
        0.0
    );
}

#[test]
fn the_last_standing_change_answers_inside_its_event_only() {
    let s = fixture();
    s.run(
        r#"
        local f = CreateFrame("Frame")
        f:RegisterEvent("FACTION_STANDING_CHANGED")
        f:SetScript("OnEvent", function()
          inside = table.concat({ C_Reputation.GetLastStandingChange() }, ",")
        end)
    "#,
    )
    .unwrap();
    items::state_events::standing_changed(s.lua(), 72, 3100, 25);
    assert_eq!(s.eval::<String>("return inside").unwrap(), "72,3100,25");
    assert_eq!(
        s.eval::<i64>("return select('#', C_Reputation.GetLastStandingChange())")
            .unwrap(),
        0
    );
    // The stock index verbs under the namespace, and the usage errors of the ID verbs.
    assert!(s
        .eval::<bool>("return C_Reputation.ToggleFactionAtWar == FactionToggleAtWar")
        .unwrap());
    let e = s
        .eval::<String>("local ok, e = pcall(GetFactionParentID) return e")
        .unwrap();
    assert!(e.contains("Usage: GetFactionParentID(factionID)"), "{e}");
    assert_eq!(
        s.eval::<i64>("return select('#', GetFactionIDByIndex(1))")
            .unwrap(),
        0,
        "no rows: nil"
    );
}

#[test]
fn a_system_message_is_a_local_system_line() {
    let s = fixture();
    s.run(
        r#"
        local f = CreateFrame("Frame")
        f:RegisterEvent("CHAT_MSG_SYSTEM")
        f:SetScript("OnEvent", function(_, _, text) line = text end)
        SendSystemMessage("Hello there")
    "#,
    )
    .unwrap();
    assert_eq!(s.eval::<String>("return line").unwrap(), "Hello there");
    let e = s
        .eval::<String>("local ok, e = pcall(SendSystemMessage, {}) return e")
        .unwrap();
    assert!(e.contains("Usage: SendSystemMessage"), "{e}");
}

#[test]
fn the_readers_answer_with_nothing_in_view() {
    let s = fixture();
    // The player held, no self-resurrection: an empty list; the friend list is empty.
    assert_eq!(
        s.eval::<i64>("return #C_DeathInfo.GetSelfResurrectOptions()")
            .unwrap(),
        0
    );
    assert!(!s
        .eval::<bool>("return C_FriendList.IsFriend('Somebody')")
        .unwrap());
    assert!(!s
        .eval::<bool>("return C_FriendList.IsIgnoredByGuid('0x0000000000000004')")
        .unwrap());
    assert!(!s.eval::<bool>("return C_FriendList.IsIgnored('')").unwrap());
    // A location naming nobody answers nothing.
    assert_eq!(
        s.eval::<i64>("return select('#', C_PlayerInfo.GetName({ unit = 'target' }))")
            .unwrap(),
        0
    );
    // A non-texture first argument returns nothing.
    assert_eq!(
        s.eval::<i64>("return select('#', SetUnitCursorTexture({}, 'player'))")
            .unwrap(),
        0
    );
}

/// `PlayerGuid()` (`unit/Identity.cpp`): `"player"` is the character the world is entered with
/// while the addons load, by token and back, and its class, race and sex are the ones chosen on
/// the character screen; the unit itself is not there yet.
#[test]
fn the_player_is_known_by_guid_before_the_world_is_entered() {
    let mut s = fixture();
    s.set_unit_guids(&UnitGuids::default());
    assert!(s
        .eval::<bool>("return UnitGUID('player') == nil and C_PlayerInfo.IsConnected() == nil")
        .unwrap());
    units::select_character(s.lua(), 0x2A, 23);
    s.set_player_record(PlayerRecord {
        name: "Zed".into(),
        race: Some(("Nachtelf".into(), "NightElf".into())),
        class: Some(("Druide".into(), "DRUID".into())),
        sex: 3,
    });
    s.run(
        r#"
        C_CreatureInfo = {
          GetClassInfo = function(id) if id == 11 then return { classFile = "DRUID" } end end,
          GetRaceInfo = function(id) if id == 4 then return { clientFileString = "NightElf" } end end,
        }
        local guid = "0x000000000000002A"
        assert(UnitGUID("player") == guid and UnitGUID("PLAYER") == guid)
        assert(UnitTokenFromGUID(guid) == "player")
        assert(UnitGUID("target") == nil and UnitGUID("pet") == nil and UnitGUID("playertarget") == nil)
        assert(UnitExists("player") == nil and UnitName("player") == "Zed")
        local info, me = C_PlayerInfo, { unit = "player" }
        local name, file, id = info.GetClass(me)
        assert(name == "Druide" and file == "DRUID" and id == 11, tostring(id))
        assert(info.GetRace(me) == 4 and info.GetSex({ guid = guid }) == 3)
        assert((info.GetName(me)) == nil and info.IsConnected() == false)
        "#,
    )
    .unwrap();
    // In the world the active player answers, whoever the list named.
    s.set_unit_guids(&UnitGuids {
        player: PLAYER,
        ..Default::default()
    });
    assert_eq!(
        s.eval::<String>("return UnitGUID('player')").unwrap(),
        format!("0x{PLAYER:016X}")
    );
    assert!(s
        .eval::<bool>("return UnitTokenFromGUID('0x000000000000002A') == nil")
        .unwrap());
}

/// `C_PlayerInfo`'s location getters (`player/LocationInfo.cpp`): the unit a `unit` token or a
/// `guid` string names, a field a location class answers through its metatable included; a unit
/// out of view has no name, class, race or sex; `GetSex` is `UnitSex`'s answer, 1 for a creature
/// with neither.
#[test]
fn the_location_getters_read_the_unit_they_name() {
    const BEAST: u64 = 0x22;
    const FAR: u64 = 0x33;
    let mut s = fixture();
    s.set_unit_guids(&UnitGuids {
        player: PLAYER,
        target: BEAST,
        ..Default::default()
    });
    let unit = |name: &str, sex: u8, race_id: u8| UnitState {
        exists: true,
        has_object: true,
        is_connected: true,
        name: Some(name.into()),
        sex,
        race_id,
        ..Default::default()
    };
    units::set_unit_states(
        s.lua(),
        [
            (
                PLAYER,
                UnitState {
                    class: Some("Mage".into()),
                    class_file: Some("MAGE".into()),
                    ..unit("Me", 3, 4)
                },
                0,
            ),
            (BEAST, unit("Wolf", 1, 0), 0),
            (
                FAR,
                UnitState {
                    has_object: false,
                    ..unit("Far", 2, 1)
                },
                0,
            ),
        ],
    );
    s.run(
        r#"
        C_CreatureInfo = { GetClassInfo = function(id)
          if id == 8 then return { classFile = "MAGE" } end
        end }
        local info = C_PlayerInfo
        local function none(...) assert(arg.n == 0, tostring(arg[1])) end
        local me, wolf = { unit = "player" }, { unit = "target" }
        assert(info.GetName(me) == "Me" and info.GetRace(me) == 4 and info.GetSex(me) == 3)
        local name, file, id = info.GetClass(me)
        assert(name == "Mage" and file == "MAGE" and id == 8, tostring(id))
        assert(info.GetName(wolf) == "Wolf" and info.GetSex(wolf) == 1)
        none(info.GetRace(wolf)) none(info.GetClass(wolf))
        -- By GUID, and a field a class's metatable answers.
        local class = { guid = "0x0000000000000022" }
        class.__index = class
        assert(info.GetName(setmetatable({}, class)) == "Wolf")
        -- Out of view: connected by the roster, no object to read.
        local far = { guid = "0x0000000000000033" }
        none(info.GetName(far)) none(info.GetRace(far)) none(info.GetSex(far))
        assert(info.IsConnected(far) == true and info.IsConnected() == true)
        assert(info.IsConnected({ guid = "0x0000000000000044" }) == false)
        none(info.GetSex({})) none(info.GetSex("player")) none(info.IsConnected({ unit = "" }))
        "#,
    )
    .unwrap();
    // A record not filled yet reads as `UnitSex` does.
    units::set_unit_states(s.lua(), [(PLAYER, unit("Me", 0, 4), 0)]);
    assert_eq!(
        s.eval::<i64>("return C_PlayerInfo.GetSex({ unit = 'player' })")
            .unwrap(),
        2
    );
}

fn character(guid: u64, name: &str) -> GlueCharacter {
    GlueCharacter {
        guid,
        name: name.into(),
        race: "Night Elf".into(),
        class: "Druid".into(),
        level: 15,
        zone: None,
        file_string: "NightElf".into(),
        gender: 1,
        flags: 0,
        model: false,
    }
}

#[test]
fn the_glue_character_order_saves_a_full_order_only() {
    let mut glue = UiScript::new_glue().unwrap();
    super::install_glue(&glue).unwrap();
    glue.load_glue_roster(vec![character(10, "Alpha"), character(20, "Beta")]);
    let _ = glue.take_glue_requests();
    let orders = |glue: &mut UiScript| -> Vec<Vec<u64>> {
        glue.take_glue_requests()
            .into_iter()
            .filter_map(|r| match r {
                GlueRequest::SaveCharacterOrder(order) => Some(order),
                _ => None,
            })
            .collect()
    };
    glue.run("SaveCharacterOrder({ 2, 1 })").unwrap();
    assert_eq!(orders(&mut glue), [vec![20, 10]]);
    // One index missing or out of range: nothing saved.
    glue.run("SaveCharacterOrder({ 2 }) SaveCharacterOrder({ 2, 3 })")
        .unwrap();
    assert!(orders(&mut glue).is_empty());
    // The name-keyed form: named first, the rest in roster order.
    glue.run("SetSavedCharacterOrder('realm', 'Beta')").unwrap();
    assert_eq!(orders(&mut glue), [vec![20, 10]]);
    assert_eq!(
        glue.eval::<String>("return GetSavedCharacterOrder('realm')")
            .unwrap(),
        ""
    );
    assert!(!glue.eval::<bool>("return IsLoggedIn()").unwrap());
}
