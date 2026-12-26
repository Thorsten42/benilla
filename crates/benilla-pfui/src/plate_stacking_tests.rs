//! What stacking nameplates ask of the widget layer (`nameplate/Stacking.cpp`,
//! `nameplate/DrawOrder.cpp`): the box of what a plate draws, `SetStackingBoundsFrame`, the draw
//! order and which plate takes the mouse.

use benilla_ui::script::pfui_host::{PlateBox, PlateDepth};
use benilla_ui::script::{PlateGeometry, PlateState, UiScript};

const GEOMETRY: PlateGeometry = PlateGeometry {
    width: 128.,
    height: 32.,
    bar_off_x: 4.,
    bar_off_y: 4.,
    bar_width: 103.,
    bar_height: 9.,
    level_off_x: 12.,
    level_off_y: 9.,
    skull_size: 13.,
    raid_size: 26.,
    name_height: 13.,
    level_height: 11.,
    shadow_offset: 1.,
};

fn plate(key: u64, x: f32, y: f32) -> PlateState {
    PlateState {
        key,
        top_centre: (x, y),
        health: 40.,
        max_health: 50.,
        bar_colour: [1., 0., 0.],
        name: format!("Mob{key}"),
        level: Some(8),
        skull: false,
        level_colour: [1., 1., 0.],
        raid_icon: None,
        alpha: 255,
        lit: false,
        hovered: false,
    }
}

/// A layer VM with `states` plated; `plates[n]` is the nth created, `nameplateN`'s.
fn plated(states: &[PlateState]) -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_screen_size(1024.0, 768.0);
    script
        .run(
            "WorldFrame = CreateFrame('WorldFrame', 'WorldFrame'); WorldFrame:SetAllPoints()
            plates = {}
            local f = CreateFrame('Frame'); f:RegisterEvent('NAME_PLATE_CREATED')
            f:SetScript('OnEvent', function() tinsert(plates, arg1) end)
            function strip(plate)
                for _, r in ipairs({plate:GetRegions()}) do r:Hide() end
                for _, c in ipairs({plate:GetChildren()}) do c:Hide() end
            end",
        )
        .unwrap();
    script.resolve();
    script.sync_nameplates(GEOMETRY, states);
    script.resolve();
    script
}

#[test]
fn a_plates_box_is_what_it_draws() {
    let mut script = plated(&[plate(5, 500., 400.)]);
    let whole = script.nameplate_box(5).expect("1.12's plate draws");
    assert!(whole.right - whole.left > 100.0, "{whole:?}");
    assert_eq!(script.nameplate_box(6), None, "no plate");
    script.run("strip(plates[1])").unwrap();
    script.resolve();
    assert_eq!(script.nameplate_box(5), None, "it draws nothing");

    // An addon's own art, at any depth: a texture counts once it has an image, a font string once
    // it has text, neither while hidden.
    script
        .run(
            "local own = CreateFrame('Frame', 'Own', plates[1])
            own:SetPoint('TOP', plates[1], 'TOP', 0, 10); own:SetWidth(60); own:SetHeight(50)
            local inner = CreateFrame('Frame', nil, own); inner:SetAllPoints(own)
            art = inner:CreateTexture(nil, 'ARTWORK'); art:SetAllPoints(inner)
            words = inner:CreateFontString(nil, 'ARTWORK'); words:SetAllPoints(inner)",
        )
        .unwrap();
    script.resolve();
    assert_eq!(script.nameplate_box(5), None, "no image and no text");
    script.run("art:SetTexture(1, 1, 1)").unwrap();
    script.resolve();
    let own = PlateBox {
        left: -30.,
        right: 30.,
        bottom: -40.,
        top: 10.,
    };
    assert_eq!(script.nameplate_box(5), Some(own));
    script.run("art:Hide()").unwrap();
    script.resolve();
    assert_eq!(script.nameplate_box(5), None, "hidden");

    // The frame a script names, while it is the plate's child.
    script
        .run(
            "art:Show()
            Bounds = CreateFrame('Frame', nil, plates[1])
            Bounds:SetPoint('TOP', plates[1], 'TOP', 0, 0); Bounds:SetWidth(20); Bounds:SetHeight(8)
            local t = Bounds:CreateTexture(); t:SetTexture(0, 0, 0); t:SetAllPoints(Bounds)
            plates[1]:SetStackingBoundsFrame(Bounds)",
        )
        .unwrap();
    script.resolve();
    let named = PlateBox {
        left: -10.,
        right: 10.,
        bottom: -8.,
        top: 0.,
    };
    assert_eq!(script.nameplate_box(5), Some(named));
    script.run("Bounds:SetParent(WorldFrame)").unwrap();
    script.resolve();
    assert_eq!(script.nameplate_box(5), Some(own), "no child of the plate");
    script
        .run(
            "local function refused(object, frame)
                local ok, err = pcall(object.SetStackingBoundsFrame, object, frame)
                assert(not ok and string.find(err, 'Usage: self:SetStackingBoundsFrame(frame)', 1, true), err)
            end
            refused(plates[1]) refused(plates[1], 'Bounds') refused(plates[1], art)
            refused(CreateFrame('Button'), Bounds)
            assert(not Bounds.SetStackingBoundsFrame, 'a button method')",
        )
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

#[test]
fn a_plates_number_is_its_tokens() {
    let mut script = plated(&[plate(5, 300., 400.), plate(6, 700., 400.)]);
    assert_eq!(script.nameplate_number(5), Some(1));
    assert_eq!(script.nameplate_number(6), Some(2));
    script.sync_nameplates(GEOMETRY, &[plate(6, 700., 400.), plate(7, 300., 400.)]);
    assert_eq!(script.nameplate_number(5), None);
    assert_eq!(script.nameplate_number(7), Some(1), "the lowest free one");
}

/// The unit whose plate draws last, by the plate each quad hangs under.
fn front(script: &UiScript) -> u64 {
    let names: Vec<String> = script
        .extract()
        .iter()
        .filter_map(|q| script.target_owner_name(q.target))
        .filter(|name| name.starts_with("Mark"))
        .collect();
    // Each plate's own quads are together: none draws between another's.
    let mut runs = names.clone();
    runs.dedup();
    assert_eq!(runs.len(), 2, "{names:?}");
    names.last().unwrap()[4..].parse().unwrap()
}

#[test]
fn a_covering_plate_draws_over_the_one_it_covers_and_takes_the_mouse() {
    let mut script = plated(&[plate(5, 500., 400.), plate(6, 520., 395.)]);
    // An addon's frames on two levels of each plate, named by the unit.
    script
        .run(
            "for i, plate in ipairs(plates) do
                strip(plate)
                local low = CreateFrame('Frame', 'Mark' .. (i + 4), plate); low:SetAllPoints(plate)
                low:CreateTexture(nil, 'OVERLAY'):SetTexture(1, 1, 1)
                local high = CreateFrame('Frame', nil, low); high:SetAllPoints(low)
                high:CreateTexture(nil, 'BACKGROUND'):SetTexture(1, 1, 1)
                for _, r in ipairs({low:GetRegions(), high:GetRegions()}) do r:SetAllPoints(low) end
            end
            levels = {plates[1]:GetFrameLevel(), Mark5:GetFrameLevel(), Mark6:GetFrameLevel()}",
        )
        .unwrap();
    // A new plate draws from the next frame on.
    script.tick(0.0);
    script.resolve();
    let depth = |guid, focus, distance_sq| PlateDepth {
        guid,
        focus,
        distance_sq,
    };
    let hover = |script: &mut UiScript| {
        script.mouse_move(10., 10.);
        // Both plates hold the point.
        script.mouse_move(510., 385.);
        script.hovered_nameplate()
    };
    // The nearer one in front; at one distance the higher number; the target over both.
    for (depths, want) in [
        ([depth(5, 0, 100.), depth(6, 0, 400.)], 5),
        ([depth(5, 0, 400.), depth(6, 0, 100.)], 6),
        ([depth(5, 0, 100.), depth(6, 0, 100.)], 6),
        ([depth(5, 4, 400.), depth(6, 3, 100.)], 5),
    ] {
        script.order_nameplates(depths.to_vec());
        assert_eq!(front(&script), want, "{depths:?}");
        assert_eq!(hover(&mut script), Some(want), "{depths:?}");
    }
    script
        .run(
            "assert(plates[1]:GetFrameLevel() == levels[1] and Mark5:GetFrameLevel() == levels[2]
                and Mark6:GetFrameLevel() == levels[3], 'a script reads the frames\\' own levels')",
        )
        .unwrap();

    // Apart, neither is raised: they share their levels, so their quads mix again.
    script.sync_nameplates(GEOMETRY, &[plate(5, 300., 400.), plate(6, 700., 400.)]);
    script.resolve();
    let owners = |script: &UiScript| {
        let mut names: Vec<_> = script
            .extract()
            .iter()
            .filter_map(|q| script.target_owner_name(q.target))
            .filter(|name| name.starts_with("Mark"))
            .collect();
        names.dedup();
        names.len()
    };
    assert!(owners(&script) > 2, "not raised");
    // Off, and together again: 1.12's one level for all.
    script.order_nameplates(Vec::new());
    script.sync_nameplates(GEOMETRY, &[plate(5, 500., 400.), plate(6, 520., 395.)]);
    script.resolve();
    assert!(owners(&script) > 2, "1.12's order");
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}
