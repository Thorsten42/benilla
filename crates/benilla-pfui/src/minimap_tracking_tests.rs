//! The tracking functions on `C_Minimap` and their event
//! (`benilla_ui::script::pfui_host::minimap_tracking`), as VanillaMinimapTracking's README
//! documents them and its `MinimapBlips` add-on calls them.

use benilla_ui::script::pfui_host::minimap_tracking as host;
use benilla_ui::script::UiScript;

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script
}

#[test]
fn tracking_switches_types_and_signals_each_change() {
    let script = extended();
    script
        .run(
            r#"
        seen = {}
        local f = CreateFrame("Frame")
        f:RegisterEvent("MINIMAP_UPDATE_TRACKING")
        f:SetScript("OnEvent", function() table.insert(seen, arg1) end)
        assert(C_Minimap.IsTracked("vendor") == nil)
        C_Minimap.Track(Enum.MinimapBlip.Vendor, 1)
        assert(C_Minimap.IsTracked("VENDOR") == 1)
        -- The state it has already: no second event.
        C_Minimap.Track("vendor", 1)
        C_Minimap.Toggle(Enum.MinimapBlip.FlightMaster)
        C_Minimap.Toggle("no such type")
        local set = C_Minimap.GetTracked()
        assert(set.vendor == 1 and set["flight master"] == 1 and set.banker == nil)
        C_Minimap.Track("vendor", 0)
        assert(C_Minimap.IsTracked("vendor") == nil)
        C_Minimap.ClearAllTracking()
        C_Minimap.ClearAllTracking()
        assert(next(C_Minimap.GetTracked()) == nil)
        assert(table.concat(seen, "|") == "vendor|flight master|vendor|", table.concat(seen, "|"))
    "#,
        )
        .unwrap();
}

#[test]
fn the_icon_list_reads_in_menu_order() {
    let script = extended();
    script
        .run(
            r#"
        local list = C_Minimap.GetIconList()
        assert(table.getn(list) == 16, table.getn(list))
        assert(list[1].type == "auctioneer" and list[1].label == "Auctioneer")
        assert(list[4].type == Enum.MinimapBlip.FlightMaster and list[4].label == "Flight Master")
        assert(string.find(list[9].icon, "INV_Misc_Coin_02", 1, true) and list[9].type == "vendor")
        assert(list[14].type == "target" and list[15].type == "focus")
        assert(list[16].type == "raid mark" and list[16].label == "Raid Marks")
        for _, entry in ipairs(list) do
          assert(type(entry.icon) == "string" and entry.icon ~= "", entry.type)
        end
    "#,
        )
        .unwrap();
}

#[test]
fn the_app_reads_the_choice_and_a_file_restores_it() {
    let script = extended();
    let first = host::changed_since(script.lua(), None).expect("the layer holds the state");
    assert!(first.types.iter().all(|on| !on) && first.focus.is_none());
    assert!(host::changed_since(script.lua(), Some(first.generation)).is_none());
    assert!(host::take_unsaved(script.lua()).is_none());

    script
        .run(
            r#"C_Minimap.Track("mailbox", 1)
               C_Minimap.SetFocusByGUID("0x0000000000000007")"#,
        )
        .unwrap();
    let now = host::changed_since(script.lua(), Some(first.generation)).expect("changed");
    assert!(now.types[host::type_index("mailbox").unwrap()]);
    assert_eq!(now.focus, Some(7));
    assert_eq!(host::take_unsaved(script.lua()), Some(vec!["mailbox"]));
    assert!(host::take_unsaved(script.lua()).is_none(), "written once");

    // What the file holds is not the player's change: nothing is written back.
    host::restore(script.lua(), ["repair", " raid mark", "no such type"]);
    assert!(host::take_unsaved(script.lua()).is_none());
    let repair = host::type_index("repair").unwrap();
    let mark = host::type_index("raid mark").unwrap();
    host::set_visible(
        script.lua(),
        vec![(0xF130_0000_0000_0001, repair), (5, mark)],
    );
    script
        .run(
            r#"
        local t = C_Minimap.GetTracked()
        assert(t.repair == 1 and t["raid mark"] == 1 and t.mailbox == nil)
        local all = C_Minimap.ListVisibleGUIDs()
        assert(table.getn(all) == 2 and all[1] == "0xF130000000000001", all[1])
        assert(C_Minimap.ListVisibleGUIDs("raid mark")[1] == "0x0000000000000005")
        assert(table.getn(C_Minimap.ListVisibleGUIDs("no such type")) == 0)
        assert(not pcall(C_Minimap.SetFocusByGUID, "target"))
        assert(not pcall(C_Minimap.SetFocus, "target"), "no target to pin")
        C_Minimap.SetFocusByName("Nobody")
        C_Minimap.ClearFocus()
    "#,
        )
        .unwrap();
    let last = host::changed_since(script.lua(), Some(now.generation)).expect("changed again");
    assert_eq!(last.focus, None);
}
