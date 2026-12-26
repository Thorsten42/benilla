//! `event/Dispatch.cpp`: a registration changed while its event is handed out waits for the end.

use benilla_ui::script::{ScriptValue, UiScript};

fn extended() -> UiScript {
    let script = UiScript::new().unwrap();
    super::install(&script).unwrap();
    script
}

/// Three listeners of `PLAYER_ALIVE` in the order A, B, C, each logging its name and then running
/// its entry of `does`.
fn three() -> UiScript {
    let mut script = extended();
    script
        .run(
            r#"
        log, does = {}, {}
        for _, name in ipairs({ "A", "B", "C", "Late" }) do
          local name, frame = name, CreateFrame("Frame", "Dispatch" .. name)
          setglobal(name, frame)
          frame:SetScript("OnEvent", function()
            table.insert(log, name)
            if does[name] then does[name]() end
          end)
          if name ~= "Late" then frame:RegisterEvent("PLAYER_ALIVE") end
        end
        function heard() local s = table.concat(log, " ") log = {} return s end
    "#,
        )
        .unwrap();
    script
}

fn raise(script: &mut UiScript, event: &str) {
    script.fire_event(event, Vec::<ScriptValue>::new());
}

/// The walk passes a frame whose removal waits, wherever it stands, and reaches the ones after it.
#[test]
fn a_frame_unregistered_during_the_event_hears_no_more_of_it() {
    let mut script = three();
    script
        .run(
            r#"
        does.A = function()
          B:UnregisterEvent("PLAYER_ALIVE")
          assert(B:IsEventRegistered("PLAYER_ALIVE"), "it leaves the list at the end")
        end
    "#,
        )
        .unwrap();
    raise(&mut script, "PLAYER_ALIVE");
    script
        .run(r#"assert(heard() == "A C" and not B:IsEventRegistered("PLAYER_ALIVE")); does = {}"#)
        .unwrap();
    raise(&mut script, "PLAYER_ALIVE");
    script.run(r#"assert(heard() == "A C")"#).unwrap();
}

/// A frame registered during the event hears the next one; both changes on one frame cancel out.
#[test]
fn a_frame_registered_during_the_event_hears_the_next_one() {
    let mut script = three();
    script
        .run(
            r#"
        does.A = function()
          Late:RegisterEvent("player_alive")
          assert(not Late:IsEventRegistered("PLAYER_ALIVE"))
          C:UnregisterEvent("PLAYER_ALIVE"); C:RegisterEvent("PLAYER_ALIVE")
        end
    "#,
        )
        .unwrap();
    raise(&mut script, "PLAYER_ALIVE");
    script
        .run(r#"local s = heard() assert(s == "A B C", s); does = {}"#)
        .unwrap();
    raise(&mut script, "PLAYER_ALIVE");
    script
        .run(r#"local s = heard() assert(s == "A B C Late", s)"#)
        .unwrap();
}

/// Only the event being handed out waits: another event's list changes at once.
#[test]
fn another_events_registration_changes_at_once() {
    let mut script = three();
    script
        .run(
            r#"
        B:RegisterEvent("PLAYER_DEAD")
        does.A = function()
          B:UnregisterEvent("PLAYER_DEAD")
          Late:RegisterEvent("PLAYER_DEAD")
          assert(not B:IsEventRegistered("PLAYER_DEAD") and Late:IsEventRegistered("PLAYER_DEAD"))
        end
    "#,
        )
        .unwrap();
    raise(&mut script, "PLAYER_ALIVE");
    script.run(r#"assert(heard() == "A B C")"#).unwrap();
}

/// `UnregisterAllEvents` in a handler takes a frame off every other event at once and off this one
/// at the end; `RegisterAllEvents` after it keeps the frame, which hears the rest.
#[test]
fn unregister_all_and_register_all_during_the_event() {
    let mut script = three();
    script
        .run(
            r#"
        B:RegisterEvent("PLAYER_DEAD")
        C:RegisterEvent("PLAYER_DEAD")
        does.A = function()
          B:UnregisterAllEvents()
          assert(not B:IsEventRegistered("PLAYER_DEAD") and B:IsEventRegistered("PLAYER_ALIVE"))
          C:UnregisterAllEvents(); C:RegisterAllEvents()
        end
    "#,
        )
        .unwrap();
    raise(&mut script, "PLAYER_ALIVE");
    script
        .run(
            r#"
        assert(heard() == "A C")
        assert(not B:IsEventRegistered("PLAYER_ALIVE") and C:IsEventRegistered("PLAYER_ALIVE"))
        assert(C:IsEventRegistered("PLAYER_DEAD"))
    "#,
        )
        .unwrap();
}

/// The same event raised again inside a handler shares the queue, which the outer walk applies.
#[test]
fn an_inner_walk_of_the_same_event_leaves_the_changes_to_the_outer_one() {
    let mut script = three();
    script
        .run(
            r#"
        local inner = false
        does.B = function()
          if inner then return end
          inner = true
          C:UnregisterEvent("PLAYER_ALIVE")
          Late:RegisterEvent("PLAYER_ALIVE")
          raiseAgain()
          assert(C:IsEventRegistered("PLAYER_ALIVE") and not Late:IsEventRegistered("PLAYER_ALIVE"))
        end
    "#,
        )
        .unwrap();
    let again = script
        .lua()
        .create_function(|lua, ()| {
            benilla_ui::script::pfui_host::fire_pfui_event(lua, "PLAYER_ALIVE", Vec::new());
            Ok(())
        })
        .unwrap();
    script.lua().globals().set("raiseAgain", again).unwrap();
    raise(&mut script, "PLAYER_ALIVE");
    script
        .run(
            r#"
        local s = heard() assert(s == "A B A B", s)
        assert(not C:IsEventRegistered("PLAYER_ALIVE") and Late:IsEventRegistered("PLAYER_ALIVE"))
    "#,
        )
        .unwrap();
}

/// `RegisterUnitEvent` during the event knows it: a waiting register, and one that only cancelled
/// a removal, is no unknown event, and both changed something.
#[test]
fn a_unit_event_registered_during_its_own_event_is_known() {
    let mut script = three();
    script
        .run(
            r#"
        A:UnregisterEvent("PLAYER_ALIVE")
        A:RegisterEvent("UNIT_HEALTH"); B:RegisterEvent("UNIT_HEALTH")
        does.A = function()
          assert(Late:RegisterUnitEvent("UNIT_HEALTH", "player"), "the register waits")
          B:UnregisterAllEvents()
          assert(B:RegisterUnitEvent("UNIT_HEALTH", "player"), "the removal is cancelled")
          assert(not pcall(B.RegisterUnitEvent, B, "NO_SUCH_EVENT", "player"))
        end
    "#,
        )
        .unwrap();
    script.fire_event("UNIT_HEALTH", vec![ScriptValue::Str("player".into())]);
    script
        .run(r#"local s = heard() assert(s == "A B", s); does = {}"#)
        .unwrap();
    script.fire_event("UNIT_HEALTH", vec![ScriptValue::Str("target".into())]);
    script
        .run(r#"local s = heard() assert(s == "A", s)"#)
        .unwrap();
    script.fire_event("UNIT_HEALTH", vec![ScriptValue::Str("player".into())]);
    script
        .run(r#"local s = heard() assert(s == "A B Late", s)"#)
        .unwrap();
}
