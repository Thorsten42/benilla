//! The layer's auto-loot through the whole client's host: a cast that opens its own window decides
//! as it goes off, ahead of the response behind it in the same packets.

use benilla_protocol::SessionEvent;

use super::call_tests::{client, feed, packets, row, run, sent, Loot, CORPSE, LINEN, ME};
use super::{AutoLootByte, LootLatch};
use crate::net::ClientCommand;
use crate::script_calls::with_hosted_vm;

const PICK_POCKET: u32 = 921;
/// The loot type a picked pocket answers with.
const PICKPOCKETING: u8 = 2;

/// [`client`] with the layer in its VM and Pick Pocket in the spell store.
fn layered() -> Loot {
    let mut l = client();
    let world = l.app.world_mut();
    world.insert_resource(crate::ui_action::Spells {
        catalog: benilla_formats::SpellCatalog::from_displays(
            [(
                PICK_POCKET,
                benilla_formats::SpellDisplay {
                    effects: [71, 0, 0],
                    ..Default::default()
                },
            )]
            .into(),
        ),
        ..crate::ui_action::Spells::empty_for_tests()
    });
    with_hosted_vm(world, |s| benilla_pfui::install(s.expect("a VM"))).expect("the layer installs");
    l
}

fn goes_off(caster: u64) -> SessionEvent {
    SessionEvent::SpellGo {
        caster,
        spell_id: PICK_POCKET,
        cast_flags: 0x100,
        hits: vec![],
        misses: vec![],
        target: Some(CORPSE),
        go_target: None,
        target_mask: 2,
        source: None,
        dest: None,
        ammo_display_id: None,
        item_caster: None,
        unit_caster: caster,
    }
}

/// Whether a pocket picked by `caster` is swept, `left` being the byte of the loot before it.
fn swept(l: &mut Loot, caster: u64, left: bool) -> bool {
    l.app.world_mut().resource_mut::<AutoLootByte>().0 = left;
    l.app.world_mut().resource_mut::<LootLatch>().0 = Some(CORPSE);
    let _ = sent(l);
    packets(
        l,
        vec![
            goes_off(caster),
            SessionEvent::LootResponse {
                guid: CORPSE,
                loot_type: PICKPOCKETING,
                gold: 0,
                items: vec![row(0, LINEN)],
            },
        ],
    );
    feed(l);
    sent(l)
        .iter()
        .any(|c| matches!(c, ClientCommand::AutostoreLootItem { slot: 0 }))
}

#[test]
fn a_casts_window_is_decided_as_the_cast_goes_off() {
    for wants in [true, false] {
        let mut l = layered();
        run(&mut l, &format!("C_AutoLoot.SetUseAutoLootToggle({wants})"));
        assert_eq!(swept(&mut l, ME, !wants), wants);
    }
    // Another player's cast decides nothing here: the byte that stands sweeps.
    let mut l = layered();
    run(&mut l, "C_AutoLoot.SetUseAutoLootToggle(false)");
    assert!(swept(&mut l, 0x99, true));
}
