//! `frame/Alpha.cpp`: a frame draws at its own alpha times its parent's, and default nameplates
//! keep 1.12's rule but for the frames an addon lays over them.

use benilla_ui::script::{PlateGeometry, PlateState, UiScript};

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_screen_size(1024.0, 768.0);
    script
        .run(
            "function bytes(f)
                return math.floor(f:GetAlpha() * 255 + .5), math.floor(f:GetEffectiveAlpha() * 255 + .5)
            end
            function is(f, own, drawn)
                local o, d = bytes(f)
                assert(o == own and d == drawn, 'own ' .. o .. ', drawn ' .. d)
            end",
        )
        .unwrap();
    script
}

#[test]
fn a_frame_keeps_its_own_alpha_and_draws_at_it_times_its_parents() {
    let script = extended();
    script
        .run(
            "local parent = CreateFrame('Frame')
            local child = CreateFrame('Frame', nil, parent)
            local inside = CreateFrame('Frame', nil, child)
            child:SetAlpha(.5) is(child, 127, 127) is(inside, 255, 127)
            parent:SetAlpha(.5) is(child, 127, 63) is(inside, 255, 63)
            parent:SetAlpha(1) is(child, 127, 127)
            parent:SetAlpha(0)
            local late = CreateFrame('Frame', nil, parent) is(late, 255, 0)
            late:SetParent(nil) is(late, 255, 255)
            child:SetParent(late) is(child, 127, 127) is(inside, 255, 127)",
        )
        .unwrap();
}

/// A nameplate addon lays its frame over the plate and sets its alpha once: the fade between the
/// target's plate and the others leaves it alone, and the plate's own parts follow.
#[test]
fn a_plates_fade_leaves_an_addons_overlay_alone() {
    let mut script = extended();
    script
        .run(
            "WorldFrame = CreateFrame('WorldFrame', 'WorldFrame'); WorldFrame:SetAllPoints()
            local f = CreateFrame('Frame'); f:RegisterEvent('NAME_PLATE_CREATED')
            f:SetScript('OnEvent', function() plate = arg1; bar = plate:GetChildren() end)",
        )
        .unwrap();
    script.resolve();
    let geometry = PlateGeometry {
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
    let fade = |script: &mut UiScript, alpha| {
        let state = PlateState {
            key: 5,
            top_centre: (500., 400.),
            health: 40.,
            max_health: 50.,
            bar_colour: [1., 0., 0.],
            name: "Mob".into(),
            level: Some(8),
            skull: false,
            level_colour: [1., 1., 0.],
            raid_icon: None,
            alpha,
            lit: false,
            hovered: false,
        };
        script.sync_nameplates(geometry, &[state]);
    };
    fade(&mut script, 178);
    script
        .run(
            "overlay = CreateFrame('Button', nil, plate); follower = CreateFrame('Frame', nil, plate)
            is(plate, 178, 178) is(bar, 178, 178) is(overlay, 255, 255)
            overlay:SetAlpha(.8)",
        )
        .unwrap();
    fade(&mut script, 255);
    script
        .run("is(plate, 255, 255) is(bar, 255, 255) is(follower, 255, 255) is(overlay, 204, 204)")
        .unwrap();
    fade(&mut script, 178);
    script
        .run("is(bar, 178, 178) is(follower, 178, 178) is(overlay, 204, 204)")
        .unwrap();

    // A script's own write of the fade's two bytes stands for the two settings.
    script
        .run(
            "plate:SetAlpha(.5) is(plate, 127, 127)
            SetCVar('nameplateNotSelectedAlpha', '.2'); SetCVar('nameplateSelectedAlpha', '.9')
            plate:SetAlpha(.5) is(plate, 51, 51)
            plate:SetAlpha(1) is(plate, 229, 229)
            plate:SetAlpha(.7) is(plate, 178, 178)
            overlay:SetAlpha(.5) is(overlay, 127, 127)",
        )
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}
