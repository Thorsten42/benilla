//! The layer's getters read the world as they are called, through the lent host: an event's
//! handler runs as its packet lands, so it reads what that packet left, where the layer's own
//! copies hold the last frame's. ClassicAPI's getters read the object they resolve.

use benilla_protocol::field::{
    FIELD_ITEM_STACK_COUNT, FIELD_OBJECT_ENTRY, FIELD_PLAYER_FLAGS, FIELD_PLAYER_INV_SLOT_HEAD,
    FIELD_UNIT_BYTES_1, FIELD_UNIT_HEALTH, FIELD_UNIT_MOUNTDISPLAYID,
};
use benilla_protocol::messages::{
    member_status, GroupMemberEntry, ObjectType, PartyMemberStatsInfo,
};
use benilla_protocol::{ObjectFields, SessionEvent};
use benilla_ui::script::UiScript;
use bevy::prelude::*;

use super::unit_view_tests::{client, frame, values};

const ME: u64 = 0x7;
const WOLF: u64 = 0xF130_0000_0044_0001;
/// A party member no object of whom is held.
const MATE: u64 = 0x22;
/// `UNIT_FIELD_POWER1`, `UNIT_MOD_CAST_SPEED`, `UNIT_CREATED_BY_SPELL` and the fire school of
/// `PLAYER_FIELD_MOD_DAMAGE_DONE_POS`.
const MANA: u16 = 23;
const CAST_SPEED: u16 = 145;
const CREATED_BY_SPELL: u16 = 146;
const FIRE_DAMAGE: u16 = 1201 + 2;
/// The creep bit of `UNIT_FIELD_BYTES_1`'s fourth byte.
const CREEP: u32 = 0x2 << 24;

/// [`client`] with the layer, its spy hearing `event` alone: a line of the event's first argument
/// and what the Lua expressions `read` give inside each handler.
fn layer_client(event: &str, read: &str) -> App {
    let mut app = client();
    let script = app.world_mut().non_send_mut::<UiScript>();
    benilla_pfui::install(&script).unwrap();
    benilla_pfui::spell::Catalog(Default::default())
        .install(script.lua())
        .unwrap();
    script
        .run(&format!(
            r#"
            Spy = CreateFrame("Frame")
            Spy:RegisterEvent("{event}")
            Spy:SetScript("OnEvent", function()
                local out = {{}}
                local function add(...)
                    for i = 1, arg.n do out[i] = tostring(arg[i]) end
                end
                add(arg1, {read})
                table.insert(Seen, "spy " .. table.concat(out, " "))
            end)
            "#
        ))
        .unwrap();
    app
}

/// What the layer's spy heard in a frame of `packets`, less the raw GUID's walk Nampower adds to a
/// unit event.
fn heard(app: &mut App, packets: Vec<SessionEvent>) -> Vec<String> {
    let seen = frame(app, packets);
    let lines = seen.iter().filter_map(|line| line.strip_prefix("spy "));
    lines
        .filter(|line| !line.starts_with("0x"))
        .map(str::to_string)
        .collect()
}

/// `chunk` with the host lent, as every handler runs.
fn hosted<T: benilla_ui::mlua::FromLuaMulti>(app: &mut App, chunk: &str) -> T {
    crate::script_calls::with_hosted_vm(app.world_mut(), |s| {
        s.expect("a VM").eval(chunk).expect("runs")
    })
}

/// Two packets of one frame, each heard by its `PLAYER_FLAGS_CHANGED` with its own values: the away
/// flag, the mount, the stealth, the mana, the casting speed as haste and the fire damage.
#[test]
fn a_handler_reads_the_player_as_its_own_packet_left_them() {
    let mut app = layer_client(
        "PLAYER_FLAGS_CHANGED",
        "UnitIsAFK('player'), IsMounted(), IsStealthed(), UnitPower('player'), \
         math.floor(UnitSpellHaste('player') + 0.5), GetSpellBonusDamage(3)",
    );
    let state = |flags, mount, creep, mana, speed: f32, fire| {
        values(
            ME,
            &[
                (MANA, mana),
                (FIELD_UNIT_MOUNTDISPLAYID, mount),
                (FIELD_UNIT_BYTES_1, creep),
                (CAST_SPEED, speed.to_bits()),
                (FIELD_PLAYER_FLAGS, flags),
                (FIRE_DAMAGE, fire),
            ],
        )
    };
    let seen = heard(
        &mut app,
        vec![
            state(0x2, 207, CREEP, 37, 0.8, 40),
            state(0, 0, 0, 90, 1.0, 0),
        ],
    );
    let expected = [
        "player true true true 37 25 40",
        "player false false false 90 0 0",
    ];
    assert_eq!(seen, expected);
}

/// The target's own values, and the raid mark that names it as `mark1`: two packets of one frame,
/// each heard with what it wrote.
#[test]
fn a_handler_reads_another_unit_and_its_mark_as_its_own_packet_left_them() {
    const SUMMON: u32 = 688;
    let mut app = layer_client("UNIT_HEALTH", "UnitCreatedBySpell('target')");
    let state = |health, spell| {
        values(
            WOLF,
            &[(FIELD_UNIT_HEALTH, health), (CREATED_BY_SPELL, spell)],
        )
    };
    let seen = heard(&mut app, vec![state(60, SUMMON), state(50, 0)]);
    assert_eq!(seen, ["target 688", "target nil"]);

    let mut app = layer_client(
        "RAID_TARGET_UPDATE",
        "UnitExists('mark1') and 'marked' or 'none', UnitHealth('mark1')",
    );
    let mark = |guid| SessionEvent::RaidTargetSet { icon: 0, guid };
    let seen = heard(&mut app, vec![mark(WOLF), mark(0)]);
    assert_eq!(seen, ["nil marked 100", "nil none 0"]);
}

/// The stack in the backpack's first slot, whose own object the layer's item getters read.
#[test]
fn a_handler_reads_a_stack_as_its_own_packet_left_it() {
    const POTIONS: u64 = 0x4000_0000_0000_0043;
    const POTION: u32 = 118;
    /// The backpack's first seat, after the worn slots and the bags.
    const FIRST: u16 = FIELD_PLAYER_INV_SLOT_HEAD + 2 * 23;
    let mut app = layer_client("BAG_UPDATE", "C_Container.GetContainerItemCharges(0, 1)");
    let world = app.world_mut();
    world.resource_mut::<crate::items::Items>().insert_template(
        POTION,
        Some(benilla_protocol::messages::ItemInfo {
            stackable: 20,
            ..crate::items::test_template("Potion")
        }),
    );
    let potions = ObjectFields::from_pairs(&[
        (2, 0x3),
        (FIELD_OBJECT_ENTRY, POTION),
        (6, ME as u32),
        (8, ME as u32),
        (FIELD_ITEM_STACK_COUNT, 5),
    ]);
    let put = [(FIRST, POTIONS as u32), (FIRST + 1, (POTIONS >> 32) as u32)];
    heard(
        &mut app,
        vec![
            SessionEvent::ItemCreate {
                guid: POTIONS,
                container: false,
                fields: potions.into_created(ObjectType::Item),
            },
            values(ME, &put),
        ],
    );
    let stack = |count| values(POTIONS, &[(FIELD_ITEM_STACK_COUNT, count)]);
    assert_eq!(heard(&mut app, vec![stack(4), stack(3)]), ["0 4", "0 3"]);
}

/// A spell the packet teaches is known to its handler, and what the mana left by a packet allows
/// is what its handler reads.
#[test]
fn a_handler_reads_the_book_and_the_usable_state_as_its_own_packet_left_them() {
    const DUAL_WIELD: u32 = 674;
    const BOLT: u32 = 90_001;
    let row = |id: u32, name: &str, cost| benilla_formats::SpellDisplay {
        id,
        name: name.into(),
        mana_cost: cost,
        ..Default::default()
    };
    let teach = |app: &mut App| {
        let mut spells = crate::ui_action::Spells::empty_for_tests();
        spells.catalog = benilla_formats::SpellCatalog::from_displays(
            [row(DUAL_WIELD, "Dual Wield", 0), row(BOLT, "Bolt", 50)]
                .map(|spell| (spell.id, spell))
                .into(),
        );
        app.insert_resource(spells);
    };
    let mut app = layer_client("SPELLS_CHANGED", "CanDualWield()");
    teach(&mut app);
    assert!(!hosted::<bool>(&mut app, "return CanDualWield()"));
    let learned = SessionEvent::SpellLearned {
        spell_id: DUAL_WIELD,
    };
    assert_eq!(heard(&mut app, vec![learned]), ["nil true"]);

    let mut app = layer_client("UNIT_MANA", "C_Spell.IsSpellUsable(90001)");
    teach(&mut app);
    app.world_mut()
        .resource_mut::<crate::ui_action::PlayerActions>()
        .spells
        .insert(BOLT);
    let mana = |left| values(ME, &[(MANA, left)]);
    assert_eq!(
        heard(&mut app, vec![mana(60), mana(10)]),
        ["player true false", "player false true"]
    );
}

/// A party member out of view: no object of whom is held, so the group's record answers, for a
/// token of the layer's own too, and the focus stays on them.
#[test]
fn a_member_out_of_view_can_be_focused_and_is_read_off_the_groups_record() {
    let mut app = layer_client("PARTY_MEMBERS_CHANGED", "1");
    frame(
        &mut app,
        vec![
            SessionEvent::GroupList {
                group_type: 0,
                own_flags: 0,
                members: vec![GroupMemberEntry {
                    name: "Mate".into(),
                    guid: MATE,
                    status: member_status::ONLINE,
                    flags: 0,
                }],
                leader: ME,
                loot: None,
            },
            SessionEvent::PartyMemberStats {
                guid: MATE,
                full: true,
                info: Box::new(PartyMemberStatsInfo {
                    status: Some(member_status::ONLINE),
                    cur_hp: Some(60),
                    max_hp: Some(80),
                    level: Some(15),
                    ..Default::default()
                }),
            },
        ],
    );
    let read = "UnitExists('focus') and 'held' or 'none', UnitHealth('focus'), \
                UnitHealthMax('focus'), UnitLevel('focus'), UnitIsConnected('focus') and 'on' or 'off'";
    let seen: (String, i64, i64, i64, String) =
        hosted(&mut app, &format!("FocusUnit('party1') return {read}"));
    assert_eq!(seen, ("held".into(), 60, 80, 15, "on".into()));
}

/// A catalog of `spells` by ID and name.
fn known_spells(app: &mut App, spells: &[(u32, &str)]) {
    let mut known = crate::ui_action::Spells::empty_for_tests();
    let rows = spells.iter().map(|&(id, name)| {
        let row = benilla_formats::SpellDisplay {
            id,
            name: name.into(),
            // What `UnitBuff` answers first.
            icon: Some(format!("Interface\\Icons\\{name}")),
            ..Default::default()
        };
        (id, row)
    });
    known.catalog = benilla_formats::SpellCatalog::from_displays(rows.collect());
    app.insert_resource(known);
}

const BUFFS: &str = r#"(function(unit)
    local s = ""
    for i = 1, 40 do
        local a = C_UnitAuras.GetAuraDataByIndex(unit, i, "HELPFUL")
        if not a then return s .. "." end
        s = s .. a.name .. (a.auraInstanceID and '#' or '')
    end
end)"#;

/// Two packets of one frame move the auras of the player and of the target: each `UNIT_AURA`
/// reads what its own packet left, as `UnitBuff` does, with instance IDs.
#[test]
fn a_handler_reads_the_auras_as_its_own_packet_left_them() {
    // `UNIT_FIELD_FLAGS` with the bit that lets `UnitBuff` list an enemy's buffs, `UNIT_FIELD_AURA`,
    // and the flags of the first eight slots.
    const VISIBLE: (u16, u32) = (46, 0x0800_0000);
    const AURA: u16 = 47;
    const FLAGS: u16 = 95;
    for (guid, token) in [(ME, "player"), (WOLF, "target")] {
        let read = format!("{BUFFS}('{token}'), UnitBuff('{token}', 1) and 1 or 0");
        let mut app = layer_client("UNIT_AURA", &read);
        known_spells(&mut app, &[(1126, "Mark"), (17, "Shield")]);
        let wears = |first, second| {
            values(
                guid,
                &[VISIBLE, (AURA, first), (AURA + 1, second), (FLAGS, 0x99)],
            )
        };
        let mut seen = heard(&mut app, vec![wears(1126, 17), wears(0, 17), wears(0, 0)]);
        // The first packet also turns the visible bit on, which raises the event once more.
        seen.dedup();
        let want = ["Mark#Shield#. 1", "Shield#. 1", ". 0"].map(|line| format!("{token} {line}"));
        assert_eq!(seen[..3], want, "{seen:?}");
    }
}

/// A member out of view wears what the group's record lists, with no instance ID, and the
/// record's next word replaces it.
#[test]
fn a_member_out_of_view_wears_the_records_auras() {
    let mut app = layer_client("PARTY_MEMBERS_CHANGED", "1");
    known_spells(&mut app, &[(1126, "Mark"), (17, "Shield")]);
    let stats = |auras| SessionEvent::PartyMemberStats {
        guid: MATE,
        full: true,
        info: Box::new(PartyMemberStatsInfo {
            status: Some(member_status::ONLINE),
            auras: Some(auras),
            ..Default::default()
        }),
    };
    let mate = GroupMemberEntry {
        name: "Mate".into(),
        guid: MATE,
        status: member_status::ONLINE,
        flags: 0,
    };
    let list = SessionEvent::GroupList {
        group_type: 0,
        own_flags: 0,
        members: vec![mate],
        leader: ME,
        loot: None,
    };
    let read = format!("return {BUFFS}('party1')");
    frame(&mut app, vec![list, stats(vec![(0, 1126), (1, 17)])]);
    assert_eq!(hosted::<String>(&mut app, &read), "MarkShield.");
    frame(&mut app, vec![stats(vec![(1, 17)])]);
    assert_eq!(hosted::<String>(&mut app, &read), "Shield.");
}

/// An item the server does not know ends the load an addon waits on, with `false`, at the
/// refusal's own packet and once.
#[test]
fn a_refused_item_record_ends_the_load_waiting_on_it() {
    const NO_SUCH_ITEM: u32 = 4_243;
    let mut app = layer_client("ITEM_DATA_LOAD_RESULT", "arg2");
    let refusal = || SessionEvent::ItemTemplate {
        entry: NO_SUCH_ITEM,
        info: None,
    };
    hosted::<()>(&mut app, "C_Item.RequestLoadItemDataByID(4243)");
    assert!(heard(&mut app, Vec::new()).is_empty(), "in flight");
    assert_eq!(heard(&mut app, vec![refusal()]), ["4243 false"]);
    assert!(heard(&mut app, vec![refusal()]).is_empty(), "nobody waits");
}
