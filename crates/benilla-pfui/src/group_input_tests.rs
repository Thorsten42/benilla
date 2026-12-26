//! ClassicAPI's group verbs (`group/Invite.cpp`), its group events (`group/Membership.cpp`,
//! `group/RosterUpdate.cpp`) and its player input events (`player/InputEvents.cpp`).

use benilla_ui::script::pfui_host::input_events::{flag, PlayerInput, PlayerInputQuery};
use benilla_ui::script::pfui_host::{group_events, input_events, session};
use benilla_ui::script::{
    PartyMemberInfo, PartyRequest, PartyState, RaidMemberInfo, ScriptCall, UiScript, UnitGuids,
    UnitState,
};

fn layered() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script
}

/// The player (3, "Me", held) and one party member, Bob (7) in `party1`.
fn grouped(script: &mut UiScript) {
    script.set_unit_guids(&UnitGuids {
        player: 3,
        party: [7, 0, 0, 0],
        ..Default::default()
    });
    script.set_unit(
        "player",
        Some(UnitState {
            guid: 3,
            exists: true,
            has_object: true,
            name: Some("Me".into()),
            ..Default::default()
        }),
    );
    script.set_party(PartyState {
        members: vec![PartyMemberInfo {
            guid: 7,
            name: "Bob".into(),
        }],
        own_guid: 3,
        ..Default::default()
    });
}

#[test]
fn the_group_verbs_take_tokens_and_names_as_the_dll_does() {
    let mut script = layered();
    grouped(&mut script);
    script
        .run(
            r#"
            InviteUnit("Alice")
            InviteUnit("me")
            InviteUnit(nil)
            InviteUnit({})
            local ok, err = pcall(InviteUnit, string.rep("a", 49))
            assert(not ok and string.find(err, "Name too long"), tostring(err))
            InviteUnit(string.rep("b", 48))
            UninviteUnit("party1")
            UninviteUnit("party2")
            UninviteUnit("Carl")
            UninviteUnit("")
            PromoteToLeader("party1")
            PromoteToLeader("Bo")
            PromoteToLeader("Bo", true)
            PromoteToLeader("bob", 1)
            ok, err = pcall(PromoteToLeader, nil)
            assert(not ok and string.find(err, "Usage: PromoteToLeader%(name%)"), tostring(err))
            "#,
        )
        .unwrap();
    assert_eq!(
        script.take_ui_errors(),
        ["ERR_INVITE_SELF"],
        "the player's own name, case blind"
    );
    assert_eq!(
        script.take_calls_like(&ScriptCall::Uninvite("Carl".into())),
        1,
        "a name is kicked by name"
    );
    assert_eq!(
        script.take_party_requests(),
        [
            PartyRequest::InviteName("Alice".into()),
            PartyRequest::InviteName("b".repeat(48)),
            PartyRequest::UninviteGuid(7),
            PartyRequest::PromoteGuid(7),
            PartyRequest::PromoteGuid(7),
            PartyRequest::PromoteGuid(7),
        ]
    );
    // No active player: every verb does nothing (the usage still raises).
    script.set_unit_guids(&UnitGuids::default());
    script
        .run(r#"InviteUnit("Alice") UninviteUnit("Carl") PromoteToLeader("Bob")"#)
        .unwrap();
    assert!(script.take_party_requests().is_empty());
    assert_eq!(
        script.take_calls_like(&ScriptCall::Uninvite("Carl".into())),
        0
    );
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// `group/Info.cpp` and `group/Roster.cpp`: the counts take the player in, and a group type of 2 asks
/// for the instance group, which 1.12 has none of.
#[test]
fn the_group_queries_count_the_player_and_take_a_group_type() {
    let mut script = layered();
    let numbers = |script: &UiScript| -> String {
        script
            .eval(
                r#"
            local out = ""
            for _, kind in { "none", 1, 2, "2", true } do
                if kind == "none" then kind = nil end
                out = out .. tostring(IsInGroup(kind)) .. "," .. tostring(IsInRaid(kind)) .. ","
                    .. GetNumGroupMembers(kind) .. " "
            end
            return out
            "#,
            )
            .unwrap()
    };
    let row = |own: &str| format!("{own} {own} false,false,0 false,false,0 {own} ");
    assert_eq!(numbers(&script), row("false,false,0"));
    grouped(&mut script);
    assert_eq!(numbers(&script), row("true,false,2"));
    script
        .run(
            r#"
            assert(LE_PARTY_CATEGORY_HOME == 1 and LE_PARTY_CATEGORY_INSTANCE == 2)
            assert(NUM_LE_PARTY_CATEGORYS == 2)
            assert(UnitInAnyGroup("player") == true and UnitInAnyGroup("party1") == true)
            assert(UnitInAnyGroup("party2") == false and UnitInAnyGroup() == false)
            assert(UnitInAnyGroup("party1", 1) == true and UnitInAnyGroup("party1", 2) == false)
            local ok, err = pcall(UnitInAnyGroup, {})
            assert(not ok and string.find(err,
                "(Usage: local result = UnitInAnyGroup([unit, partyIndex]))", 1, true), err)
            "#,
        )
        .unwrap();
    assert!(group_events::is_member(script.lua(), 7) && !group_events::is_member(script.lua(), 3));

    // A raid of three: its roster has the player, and members of the other groups.
    let row_of = |guid| RaidMemberInfo {
        guid,
        ..Default::default()
    };
    script.set_party(PartyState {
        raid: vec![row_of(3), row_of(7), row_of(9)],
        own_guid: 3,
        ..Default::default()
    });
    assert_eq!(numbers(&script), row("true,true,3"));
    for guid in [3, 7, 9] {
        assert!(group_events::is_member(script.lua(), guid), "{guid}");
    }
    assert!(!group_events::is_member(script.lua(), 0));
}

fn watch_group(script: &UiScript) {
    script
        .run(
            r#"
            seen = {}
            local f = CreateFrame("Frame")
            for _, e in ipairs({"GROUP_JOINED", "GROUP_FORMED", "GROUP_LEFT", "GROUP_ROSTER_UPDATE",
                                "PARTY_MEMBERS_CHANGED", "RAID_ROSTER_UPDATE"}) do
              f:RegisterEvent(e)
            end
            f:SetScript("OnEvent", function(_, e, a, b)
              local grouped = (e == "GROUP_JOINED" or e == "GROUP_LEFT") and tostring(IsInGroup()) or ""
              table.insert(seen, e .. ":" .. tostring(a) .. ":" .. tostring(b) .. ":" .. grouped)
            end)
            function drain() local t = table.concat(seen, "|") seen = {} return t end
            "#,
        )
        .unwrap();
}

fn seen(script: &UiScript) -> String {
    script.eval::<String>("return drain()").unwrap()
}

#[test]
fn the_group_events_ride_the_roster_signals() {
    let store = session::SessionStore::default();
    let mut script = UiScript::new().unwrap();
    session::retain(script.lua(), store.clone());
    super::install(&script).unwrap();
    watch_group(&script);
    // A roster signal while solo: no membership edge, the roster update armed for the tick.
    script.fire_event("PARTY_MEMBERS_CHANGED", Vec::new());
    assert_eq!(seen(&script), "PARTY_MEMBERS_CHANGED:nil:nil:");
    group_events::frame(script.lua());
    assert_eq!(seen(&script), "GROUP_ROSTER_UPDATE:nil:nil:");
    group_events::frame(script.lua());
    assert_eq!(seen(&script), "", "once per armed frame");
    // A join: JOINED then FORMED, (1, nil), ahead of the signal's own handlers.
    grouped(&mut script);
    script.fire_event("PARTY_MEMBERS_CHANGED", Vec::new());
    script.fire_event("RAID_ROSTER_UPDATE", Vec::new());
    assert_eq!(
        seen(&script),
        "GROUP_JOINED:1:nil:true|GROUP_FORMED:1:nil:|PARTY_MEMBERS_CHANGED:nil:nil:|RAID_ROSTER_UPDATE:nil:nil:"
    );
    group_events::frame(script.lua());
    assert_eq!(
        seen(&script),
        "GROUP_ROSTER_UPDATE:nil:nil:",
        "two signals, one update"
    );
    // A /reload keeps the membership: the next VM's first signal joins nothing.
    drop(script);
    let mut script = UiScript::new().unwrap();
    session::retain(script.lua(), store.clone());
    super::install(&script).unwrap();
    watch_group(&script);
    grouped(&mut script);
    script.fire_event("PARTY_MEMBERS_CHANGED", Vec::new());
    assert_eq!(seen(&script), "PARTY_MEMBERS_CHANGED:nil:nil:");
    // A leave.
    script.set_party(PartyState::default());
    script.fire_event("PARTY_MEMBERS_CHANGED", Vec::new());
    assert_eq!(
        seen(&script),
        "GROUP_LEFT:1:nil:false|PARTY_MEMBERS_CHANGED:nil:nil:"
    );
    // A logout forgets a membership with no event; the next login's first signal joins again.
    grouped(&mut script);
    script.fire_event("PARTY_MEMBERS_CHANGED", Vec::new());
    assert_eq!(
        seen(&script),
        "GROUP_JOINED:1:nil:true|GROUP_FORMED:1:nil:|PARTY_MEMBERS_CHANGED:nil:nil:"
    );
    group_events::logout(&store);
    assert_eq!(seen(&script), "");
    script.fire_event("RAID_ROSTER_UPDATE", Vec::new());
    assert_eq!(
        seen(&script),
        "GROUP_JOINED:1:nil:true|GROUP_FORMED:1:nil:|RAID_ROSTER_UPDATE:nil:nil:"
    );
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// A host that answers the player's input with `self.0`.
struct Input(Option<PlayerInput>);

impl benilla_ui::script::LiveReader for Input {
    fn read_live(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(|_: &PlayerInputQuery| Some(self.0))
    }
}

fn tick(script: &mut UiScript, flags: u32, body_yaw: f32, camera_yaw: f32) -> String {
    let mut host = Input(Some(PlayerInput {
        flags,
        body_yaw,
        camera_yaw: Some(camera_yaw),
    }));
    script.reading(&mut host, |script| input_events::frame(script.lua()));
    seen(script)
}

#[test]
fn the_input_events_fire_on_the_world_ticks_edges() {
    let mut script = layered();
    script
        .run(
            r#"
            seen = {}
            local f = CreateFrame("Frame")
            for _, verb in ipairs({"STARTED", "STOPPED"}) do
              for _, what in ipairs({"MOVING", "TURNING", "LOOKING"}) do
                f:RegisterEvent("PLAYER_" .. verb .. "_" .. what)
              end
            end
            f:SetScript("OnEvent", function(_, e, a) table.insert(seen, e .. ":" .. tostring(a)) end)
            function drain() local t = table.concat(seen, "|") seen = {} return t end
            "#,
        )
        .unwrap();
    assert_eq!(tick(&mut script, 0, 1.0, 0.0), "");
    assert_eq!(
        tick(&mut script, flag::MOVE_FORWARD, 1.0, 0.0),
        "PLAYER_STARTED_MOVING:nil"
    );
    assert_eq!(tick(&mut script, flag::MOVE_FORWARD, 1.0, 0.0), "");
    // The right button turns once the body moves; with the left button too, the body runs.
    assert_eq!(
        tick(&mut script, flag::MOUSELOOK, 1.0, 0.0),
        "PLAYER_STOPPED_MOVING:nil"
    );
    assert_eq!(
        tick(&mut script, flag::MOUSELOOK | flag::FREE_LOOK, 1.5, 0.0),
        "PLAYER_STARTED_MOVING:nil|PLAYER_STARTED_TURNING:nil"
    );
    assert_eq!(
        tick(&mut script, 0, 1.5, 0.0),
        "PLAYER_STOPPED_MOVING:nil|PLAYER_STOPPED_TURNING:nil"
    );
    // The left button looks once the camera moves against the body.
    assert_eq!(tick(&mut script, flag::FREE_LOOK, 1.5, 0.0), "");
    assert_eq!(
        tick(&mut script, flag::FREE_LOOK, 1.5, 0.4),
        "PLAYER_STARTED_LOOKING:nil"
    );
    assert_eq!(tick(&mut script, flag::FREE_LOOK, 1.5, 0.4), "");
    assert_eq!(tick(&mut script, 0, 1.5, 0.4), "PLAYER_STOPPED_LOOKING:nil");
    // No player (or no host): the edges reset with no event.
    tick(&mut script, flag::AUTORUN, 1.5, 0.4);
    let mut gone = Input(None);
    script.reading(&mut gone, |script| input_events::frame(script.lua()));
    assert_eq!(seen(&script), "");
    assert_eq!(
        tick(&mut script, flag::AUTORUN, 1.5, 0.4),
        "PLAYER_STARTED_MOVING:nil"
    );
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

/// ClassicAPI's `UNIT_TARGETABLE_CHANGED` (`unit/Targetable.cpp`): a target that becomes
/// unselectable is cleared, and each flip fires once per token at the next drain, both ways.
#[test]
fn a_flip_of_the_not_selectable_bit_fires_per_token_and_drops_the_target() {
    let mut script = layered();
    script.set_unit_guids(&UnitGuids {
        player: 3,
        target: 9,
        ..Default::default()
    });
    script.set_unit(
        "target",
        Some(UnitState {
            guid: 9,
            exists: true,
            has_object: true,
            name: Some("Crab".into()),
            ..Default::default()
        }),
    );
    script
        .run(
            r#"
            SEEN = {}
            local f = CreateFrame("Frame")
            f:RegisterEvent("UNIT_TARGETABLE_CHANGED")
            f:SetScript("OnEvent", function() table.insert(SEEN, arg1 .. ":" .. tostring(arg2)) end)
            "#,
        )
        .unwrap();
    let lua = script.lua();
    benilla_ui::script::pfui_host::units::targetable_changed(lua, 9, true);
    benilla_ui::script::pfui_host::units::targetable_changed(lua, 9, false);
    script
        .run(r#"assert(table.getn(SEEN) == 0, "fired inside the flip")"#)
        .unwrap();
    benilla_ui::script::pfui_host::units::targetable_frame(script.lua());
    script
        .run(r#"local got = table.concat(SEEN, " ") assert(got == "target:nil", got)"#)
        .unwrap();
    assert_eq!(script.take_calls_like(&ScriptCall::ClearTarget), 1);
    // Losing the bit forgets nothing.
    benilla_ui::script::pfui_host::units::targetable_changed(script.lua(), 9, false);
    assert_eq!(script.take_calls_like(&ScriptCall::ClearTarget), 0);
    benilla_ui::script::pfui_host::units::targetable_frame(script.lua());
    benilla_ui::script::pfui_host::units::targetable_frame(script.lua());
    script
        .run(r#"local got = table.concat(SEEN, " ") assert(got == "target:nil target:nil", got)"#)
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}
