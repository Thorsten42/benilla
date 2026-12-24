//! `OnModelLoaded` and `OnAnimStarted` (`model/ModelScripts.cpp`): when a model pane runs them.

use benilla_ui::script::{UiScript, UnitGuids};
use benilla_ui::widget::{ModelFileFacts, SequenceFacts};

const FILE: &str = r"Creature\Wolf\Wolf.mdx";

/// A layer VM in which `pane(type, name)` makes a pane with both handlers, `note(pane, script)`
/// sets one, and `took()` answers what ran since it was asked last.
fn panes() -> UiScript {
    let mut script = UiScript::new().unwrap();
    super::install(&script).unwrap();
    script.set_screen_size(800.0, 600.0);
    script
        .run(
            r#"FILE = "Creature\\Wolf\\Wolf.mdx"
        local ran = ""
        function took() local r = ran ran = "" return r end
        function note(m, name)
            local word = name == "OnModelLoaded" and "loaded " or "started "
            m:SetScript(name, function(self, extra)
                assert(self == m and this == m and extra == nil, "no arguments")
                ran = ran .. word
            end)
        end
        function pane(kind, name)
            local m = CreateFrame(kind, name, UIParent)
            m:SetWidth(90) m:SetHeight(90) m:SetPoint("CENTER", 0, 0)
            note(m, "OnModelLoaded")
            note(m, "OnAnimStarted")
            return m
        end"#,
        )
        .unwrap();
    script
}

fn facts(ids: &[u16]) -> ModelFileFacts {
    ModelFileFacts {
        sequences: ids
            .iter()
            .map(|&anim_id| SequenceFacts {
                anim_id,
                duration_ms: 1000,
                looping: true,
            })
            .collect(),
        bbox: ([0.0; 3], [1.0; 3]),
        cameras: 0,
        motion: None,
    }
}

/// What ran since the last look.
fn took(script: &UiScript, expected: &str, why: &str) {
    script
        .run(&format!(
            "local r = took() assert(r == {expected:?}, {why:?} .. ': ' .. r)"
        ))
        .unwrap();
}

#[test]
fn a_resident_file_runs_its_loaded_script_inside_set_model() {
    let mut script = panes();
    script.set_model_facts(FILE, facts(&[0, 4]));
    script
        .run(
            r#"m = pane("Model", "Wolf")
        m:SetModel(FILE)
        assert(took() == "loaded ", "in the call, with no start for the Stand the file made")
        m:SetSequence(4)
        assert(took() == "", "a play waits for the frame")"#,
        )
        .unwrap();
    script.tick(0.01);
    took(&script, "started ", "the play");
    script.run("m:SetSequence(9)").unwrap();
    script.tick(0.01);
    took(&script, "", "a sequence the file lacks starts nothing");
    script.run("m:SetModel(FILE)").unwrap();
    took(&script, "loaded ", "the same file is a new model");
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

#[test]
fn a_streamed_file_starts_stand_and_the_play_it_deferred_and_is_loaded_then() {
    let mut script = panes();
    script
        .run(r#"m = pane("Model", "Wolf") m:SetModel(FILE) m:SetSequence(4)"#)
        .unwrap();
    script.tick(0.01);
    took(&script, "", "nothing before the file is there");
    script.set_model_facts(FILE, facts(&[0, 4]));
    took(&script, "", "the load runs no script itself");
    script.tick(0.01);
    took(
        &script,
        "started started loaded ",
        "Stand, the play, the load",
    );
    script.set_model_facts(FILE, facts(&[0, 4]));
    script.tick(0.01);
    took(&script, "", "the same facts again are no load");
}

#[test]
fn a_characters_copy_loads_and_then_starts_its_stand() {
    let mut script = panes();
    script.set_unit_guids(&UnitGuids {
        player: 1,
        held: [(1, 0)].into_iter().collect(),
        ..Default::default()
    });
    script
        .run(r#"m = pane("PlayerModel", "Me") m:SetUnit("player")"#)
        .unwrap();
    let h = script.frame_handle("Me").unwrap();
    let build = |s: &UiScript| s.character_pane(h).unwrap().builds;
    let first = build(&script);
    script.character_copy_built(h, first);
    script.tick(0.01);
    took(&script, "", "the copy is still loading");
    script.character_copy_owns(h, first, vec![0, 11, 12]);
    script.tick(0.01);
    took(&script, "loaded started ", "the copy, then its Stand");
    script.tick(0.01);
    took(&script, "", "once");

    script.run("m:SetRotation(1)").unwrap();
    script.tick(0.01);
    took(&script, "started ", "the turn");
    let arm = script.character_pane(h).unwrap().copy.unwrap().arm;
    script.character_arm_finished(h, first, arm.serial);
    script.tick(0.01);
    took(&script, "started ", "Stand after the end");

    // A play on the copy that a new build replaces before the next frame.
    script.run("m:SetSequence(12) m:SetUnit('player')").unwrap();
    let second = build(&script);
    assert_ne!(first, second);
    script.character_copy_built(h, second);
    script.tick(0.01);
    took(
        &script,
        "started ",
        "the old copy's play, the new one still loading",
    );
    script.character_copy_owns(h, second, vec![0]);
    script.tick(0.01);
    took(&script, "loaded started ", "the new copy");
}

#[test]
fn a_script_is_raised_for_the_handler_the_pane_has_then() {
    let mut script = panes();
    script.set_model_facts(FILE, facts(&[0, 4]));
    script
        .run(
            r#"m = CreateFrame("Model", "Wolf", UIParent)
        m:SetModel(FILE) m:SetSequence(4)
        note(m, "OnAnimStarted")"#,
        )
        .unwrap();
    script.tick(0.01);
    took(&script, "", "the handler came after the play");
    script
        .run(r#"m:SetSequence(4) m:SetScript("OnAnimStarted", nil)"#)
        .unwrap();
    script.tick(0.01);
    took(&script, "", "the handler went before the frame");
    script.run(r#"note(m, "OnAnimStarted")"#).unwrap();
    script.tick(0.01);
    took(&script, "", "and the play with it");
    script
        .run(
            r#"m:SetSequence(4)
        m:SetScript("OnAnimStarted", nil)
        note(m, "OnAnimStarted")"#,
        )
        .unwrap();
    script.tick(0.01);
    took(&script, "started ", "the handler of the frame runs");
}

#[test]
fn what_a_handler_raises_waits_for_the_next_frame() {
    let mut script = panes();
    script.set_model_facts(FILE, facts(&[0, 4]));
    script
        .run(
            r#"m = CreateFrame("Model", "Wolf", UIParent)
        plays, loads = 0, 0
        m:SetScript("OnAnimStarted", function() plays = plays + 1 this:SetSequence(4) end)
        m:SetScript("OnModelLoaded", function() loads = loads + 1 this:SetModel(FILE) end)
        m:SetModel(FILE)
        assert(loads == 1, loads)"#,
        )
        .unwrap();
    script.tick(0.01);
    script
        .run("assert(loads == 2 and plays == 0) m:SetSequence(4)")
        .unwrap();
    script.tick(0.01);
    script
        .run("assert(loads == 3 and plays == 1, plays)")
        .unwrap();
    script.tick(0.01);
    script
        .run("assert(loads == 4 and plays == 2, plays)")
        .unwrap();
    assert!(script.errors().is_empty(), "{:?}", script.errors());
}

#[test]
fn every_model_type_takes_the_two_names_and_no_other_frame_does() {
    let script = panes();
    let xml = r#"<Ui>
        <Model name="Sheep">
            <Scripts>
                <OnModelLoaded>sheep = (sheep or 0) + 1</OnModelLoaded>
            </Scripts>
        </Model>
    </Ui>"#;
    let doc = benilla_ui::framexml::parse(xml).expect("parses");
    let report = benilla_ui::loader::load(&script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "load: {:?}", report.errors);
    script
        .run(
            r#"assert(Sheep:GetScript("onmodelloaded"))
        for _, kind in ipairs({ "Model", "PlayerModel", "DressUpModel", "TabardModel" }) do
            local m = CreateFrame(kind)
            assert(m:HasScript("OnModelLoaded") and m:HasScript("OnAnimStarted"), kind)
        end
        local plain = CreateFrame("Frame")
        assert(not plain:HasScript("OnModelLoaded"))
        assert(not pcall(plain.SetScript, plain, "OnAnimStarted", function() end))"#,
        )
        .unwrap();
}
