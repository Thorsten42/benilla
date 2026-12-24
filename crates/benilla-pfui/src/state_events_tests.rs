use benilla_ui::script::{
    pfui_host::{items, units},
    InvSlotView, InventorySlots, UiScript, UnitGuids,
};

fn watching(player: u64) -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_unit_guids(&UnitGuids {
        player,
        ..Default::default()
    });
    script
        .run(
            r#"
        seen = {}
        local frame = CreateFrame("Frame")
        for _, name in ipairs({"UPDATE_SHAPESHIFT_FORM", "UPDATE_INVENTORY_DURABILITY", "FACTION_STANDING_CHANGED"}) do
          frame:RegisterEvent(name)
        end
        frame:SetScript("OnEvent", function(_, name, a, b, c)
          local form = name == "UPDATE_SHAPESHIFT_FORM" and GetShapeshiftFormID() or ""
          local worn = name == "UPDATE_INVENTORY_DURABILITY" and (GetInventoryItemDurability(5) or "none") or ""
          seen[#seen + 1] = name .. ":" .. tostring(a) .. ":" .. tostring(b) .. ":" .. tostring(c) .. ":" .. form .. worn
        end)
        function drain() local text = table.concat(seen, "|") seen = {} return text end
    "#,
        )
        .unwrap();
    script
}

fn form(script: &UiScript, guid: u64, form: u8) {
    units::set_raw_units(
        script.lua(),
        [(
            guid,
            units::RawUnit {
                health: Some(1),
                form,
                mount_display: 0,
                sheath: 0,
                stealthed: false,
                stand_state: 0,
                channel_spell: 0,
                channel_object: 0,
                auras: Vec::new(),
                applications: Vec::new(),
            },
        )],
    );
}

fn seen(script: &UiScript) -> String {
    script.eval::<String>("return drain()").unwrap()
}

#[test]
fn a_bonus_bar_update_announces_a_form_byte_that_moved() {
    let mut script = watching(3);
    // No player held: the byte reads unresolved and nothing fires.
    script.fire_event("UPDATE_BONUS_ACTIONBAR", Vec::new());
    assert_eq!(seen(&script), "");
    form(&script, 3, 0);
    script.fire_event("UPDATE_BONUS_ACTIONBAR", Vec::new());
    assert_eq!(
        seen(&script),
        "UPDATE_SHAPESHIFT_FORM:nil:nil:nil:0",
        "the first read differs from the unread -1"
    );
    script.fire_event("UPDATE_BONUS_ACTIONBAR", Vec::new());
    assert_eq!(seen(&script), "", "the same byte is no change");
    form(&script, 3, 17);
    assert_eq!(seen(&script), "", "only the bonus bar's update reads it");
    script.fire_event("UPDATE_BONUS_ACTIONBAR", Vec::new());
    assert_eq!(seen(&script), "UPDATE_SHAPESHIFT_FORM:nil:nil:nil:17");
}

#[test]
fn every_alerts_recompute_is_followed_by_the_durability_event() {
    let mut script = watching(3);
    script
        .run(
            r#"
        local alerts = CreateFrame("Frame")
        alerts:RegisterEvent("UPDATE_INVENTORY_ALERTS")
        alerts:SetScript("OnEvent", function() seen[#seen + 1] = "ALERTS" end)
    "#,
        )
        .unwrap();
    script.set_inventory_slots({
        let mut slots: InventorySlots = Default::default();
        slots[5] = Some(InvSlotView {
            item_id: 10,
            durability: Some((41, 50)),
            ..Default::default()
        });
        slots
    });
    for _ in 0..2 {
        script.fire_event("UPDATE_INVENTORY_ALERTS", Vec::new());
        assert_eq!(
            seen(&script),
            "ALERTS|UPDATE_INVENTORY_DURABILITY:nil:nil:nil:41",
            "after the alerts' walk, with no change check"
        );
    }
}

#[test]
fn a_standing_change_reports_the_faction_its_total_and_the_change() {
    let script = watching(3);
    items::state_events::standing_changed(script.lua(), 69, 3175, 75);
    items::state_events::standing_changed(script.lua(), 72, 475, -25);
    assert_eq!(
        seen(&script),
        "FACTION_STANDING_CHANGED:69:3175:75:|FACTION_STANDING_CHANGED:72:475:-25:"
    );
}
