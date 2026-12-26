use super::*;
use crate::pfui::test_support::{fixture, run, HEAL};
use benilla_protocol::messages::{ACTION_KIND_MACRO, ACTION_KIND_SPELL};

fn words(text: &str) -> Vec<(u32, u8, u32)> {
    let words = from_text(text);
    words.iter().map(|(&a, w)| (a, w.kind, w.action)).collect()
}

/// A spell, a character's macro, whose kind byte is 0x41, and an item, line for line.
#[test]
fn the_files_text_reads_back_as_it_was_written() {
    let text = "# ClassicAPI action slots 121-360: <slot> <action word>\n\
                121 0x00000074\n\
                150 0x41000001\n\
                360 0x80000076\n";
    let read = from_text(text);
    let kinds: Vec<_> = read.values().map(|w| (w.kind, w.action)).collect();
    assert_eq!(
        kinds,
        [
            (ACTION_KIND_SPELL, 116),
            (ACTION_KIND_MACRO | 1, 1),
            (ACTION_KIND_ITEM, 118)
        ]
    );
    assert_eq!(to_text(&read), text);
}

/// Each line stands alone: a comment, a slot outside 121 to 360, a word that is no spell's, item's
/// or macro's, and a line that does not read are left out, and the last line of a slot stands.
#[test]
fn a_line_that_names_no_slot_or_word_of_ours_is_left_out() {
    let text = "# 121 0x00000074\n120 0x74\n361 0x74\n\nnonsense\n122\n123 0x20000001\n\
                124 0x00000000\n125 116\n126 0X00000074 later\n126 0x000000CD\n";
    assert_eq!(words(text), [(125, 0, 116), (126, 0, 205)]);
}

/// Another character's entry forgets the last one's words, a missing file leaving none.
#[test]
fn a_character_without_a_file_has_none() {
    let mut slots = ExtraSlots::default();
    slots.set(121, 116);
    slots.load(Some(std::env::temp_dir().join("benilla-no-such-slots.txt")));
    assert_eq!(slots.iter().count(), 0);
}

/// `UseAction` on one of them casts what it holds, as a slot of the bar does.
#[test]
fn a_press_casts_the_slots_spell() {
    let (mut app, rx) = fixture();
    let world = app.world_mut();
    world.resource_mut::<ActionSlots>().extra.set(121, HEAL);
    let slot = benilla_ui::script::ActionSlot {
        action: HEAL,
        ..Default::default()
    };
    world.non_send_mut::<UiScript>().set_action(121, Some(slot));
    run(&mut app, "UseAction(122) UseAction(121)");
    let cast = |c| match c {
        crate::net::ClientCommand::CastSpell { spell_id, .. } => Some(spell_id),
        _ => None,
    };
    assert_eq!(rx.try_iter().filter_map(cast).collect::<Vec<_>>(), [HEAL]);
}
