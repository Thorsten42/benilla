//! ClassicAPI's tail on a member record's compare (`0x5e5720`, after the stock raiser's own
//! signals, [`crate::ui_party::record_notices`]): the zone's change bit (`0x80`), which the stock
//! raiser reads nothing for, raises `UNIT_AREA_CHANGED` for the member. Both places that compare
//! a record call it: the stats packet's handler and the record built for a player coming into
//! view. The player's own record is never compared, so "player" gets none. The tail's generic
//! power events are raised here too ([`tail`]): a member out of view has no object for the
//! layer's power snapshot (`pfui_host::units::set_powers`) to read. `UNIT_CONNECTION` comes from
//! the unit events' snapshot.
//!
//! Follows ClassicAPI's `group/MemberEvents.cpp`.

use benilla_protocol::messages::PartyMemberStatsInfo;

use crate::field_watch::FieldNotice;
use crate::ui_party::GroupAsOf;

/// `UNIT_AREA_CHANGED` for `member` when its record's zone moved from `old` to `new`; an absent
/// zone is the record's zero.
// Deviation: only for a member of the party or raid as `group` stands. The DLL raises it for any
// record whose zone bit is set, and `ComparePartyRecord` compares every player that comes into
// view against an empty record off the roster, so a stranger whose token a listener holds (a
// nameplate's, the target's) gets the event, which ClassicAPI documents for group members alone
// (`CLASSICAPI-FINDINGS.md` 20).
pub(crate) fn area_changed(
    group: GroupAsOf<'_>,
    member: u64,
    old: &PartyMemberStatsInfo,
    new: &PartyMemberStatsInfo,
) -> Option<FieldNotice> {
    let in_group = member != 0
        && (group.cells.party_slots().any(|m| m.guid == member)
            || group.cells.raid_rows().any(|g| g == member));
    (in_group && old.zone.unwrap_or_default() != new.zone.unwrap_or_default())
        .then_some(FieldNotice::AreaChanged { guid: member })
}

/// Raise the notice's `UNIT_AREA_CHANGED`: through every token naming the member, its GUID
/// listeners included.
pub(crate) fn fire(lua: &benilla_ui::mlua::Lua, member: u64) {
    benilla_ui::script::pfui_host::fire_unit_event(lua, "UNIT_AREA_CHANGED", member, Vec::new());
}

/// The tail's notices for `member`'s record going from `old` to `new`, in `SignalChanges`' order:
/// the member's power events, its `UNIT_AREA_CHANGED`, then its pet's power events.
pub(crate) fn tail(
    group: GroupAsOf<'_>,
    member: u64,
    old: &PartyMemberStatsInfo,
    new: &PartyMemberStatsInfo,
) -> Vec<FieldNotice> {
    let (mut out, pet) = power_changed(member, old, new);
    out.extend(area_changed(group, member, old, new));
    out.extend(pet);
    out
}

/// `SignalChanges`' generic power events, the member's and then its pet's: a status change that
/// flips the dead or ghost bit signals the power and drops the power's own bit (3.80.2's raiser,
/// `0x141449210`); the power's bit (`0x10`) and the maximum's (`0x20`) each signal theirs; a pet
/// the new record names takes its own bits (`0x20000`, `0x40000`). The record's zero is an
/// absent field, as in the stock compare (`0x5e5510`).
fn power_changed(
    member: u64,
    old: &PartyMemberStatsInfo,
    new: &PartyMemberStatsInfo,
) -> (Vec<FieldNotice>, Vec<FieldNotice>) {
    use benilla_protocol::messages::member_status::{DEAD, GHOST};
    fn differ<T: PartialEq + Default + Copy>(a: Option<T>, b: Option<T>) -> bool {
        a.unwrap_or_default() != b.unwrap_or_default()
    }
    let power = |guid: u64, slot: Option<u8>, max: bool| FieldNotice::MemberPower {
        guid,
        slot: slot.unwrap_or(0),
        max,
    };
    let mut own = Vec::new();
    let mut current = differ(old.cur_power, new.cur_power);
    let flips = old.status.unwrap_or(0) ^ new.status.unwrap_or(0);
    if flips & (DEAD | GHOST) != 0 {
        own.push(power(member, new.power_type, false));
        current = false;
    }
    if current {
        own.push(power(member, new.power_type, false));
    }
    if differ(old.max_power, new.max_power) {
        own.push(power(member, new.power_type, true));
    }
    let mut pets = Vec::new();
    let pet = new.pet_guid.unwrap_or(0);
    if pet != 0 {
        if differ(old.pet_cur_power, new.pet_cur_power) {
            pets.push(power(pet, new.pet_power_type, false));
        }
        if differ(old.pet_max_power, new.pet_max_power) {
            pets.push(power(pet, new.pet_power_type, true));
        }
    }
    (own, pets)
}

/// Raise a [`FieldNotice::MemberPower`]: `Unit::PowerEvents::SignalPower` or `SignalMaxPower`
/// for the 1.12 power slot, the power's token as the payload (`Unit::Power::TypeToken`).
pub(crate) fn fire_power(lua: &benilla_ui::mlua::Lua, guid: u64, slot: u8, max: bool) {
    use benilla_ui::script::{pfui_host, ScriptValue};
    let token = match slot {
        0 => "MANA",
        1 => "RAGE",
        2 => "FOCUS",
        3 => "ENERGY",
        4 => "HAPPINESS",
        _ => "UNKNOWN",
    };
    let events: &[&str] = if max {
        &["UNIT_MAXPOWER"]
    } else {
        &["UNIT_POWER_UPDATE", "UNIT_POWER_FREQUENT"]
    };
    for event in events {
        pfui_host::fire_unit_event(lua, event, guid, vec![ScriptValue::Str(token.into())]);
    }
}

#[cfg(test)]
mod tests {
    use benilla_protocol::messages::{member_status, GroupMemberEntry, PartyMemberStatsInfo};

    use super::area_changed;
    use crate::field_watch::FieldNotice;
    use crate::ui_party::GroupState;

    const MEMBER: u64 = 0x1234;

    fn record(zone: Option<u16>) -> PartyMemberStatsInfo {
        PartyMemberStatsInfo {
            status: Some(member_status::ONLINE),
            zone,
            ..PartyMemberStatsInfo::default()
        }
    }

    /// The tail's power events follow `SignalChanges`: a power or maximum that moved signals its
    /// own, a death signals the power once and drops the power's own bit, and the pet's follow
    /// the member's.
    #[test]
    fn the_power_events_follow_a_records_power_status_and_pet() {
        let base = PartyMemberStatsInfo {
            status: Some(member_status::ONLINE),
            power_type: Some(3),
            cur_power: Some(100),
            max_power: Some(100),
            ..PartyMemberStatsInfo::default()
        };
        let power = |guid, slot, max| FieldNotice::MemberPower { guid, slot, max };
        let spent = PartyMemberStatsInfo {
            cur_power: Some(40),
            ..base.clone()
        };
        assert_eq!(
            super::power_changed(MEMBER, &base, &spent),
            (vec![power(MEMBER, 3, false)], vec![])
        );
        let died = PartyMemberStatsInfo {
            status: Some(member_status::ONLINE | member_status::DEAD),
            cur_power: Some(0),
            max_power: Some(120),
            ..base.clone()
        };
        assert_eq!(
            super::power_changed(MEMBER, &base, &died).0,
            vec![power(MEMBER, 3, false), power(MEMBER, 3, true)],
            "the death signals the power once"
        );
        let afk = PartyMemberStatsInfo {
            status: Some(member_status::ONLINE | member_status::AFK),
            ..base.clone()
        };
        assert_eq!(
            super::power_changed(MEMBER, &base, &afk),
            (vec![], vec![]),
            "another status bit signals nothing"
        );
        let with_pet = PartyMemberStatsInfo {
            pet_guid: Some(0x77),
            pet_power_type: Some(2),
            pet_cur_power: Some(50),
            pet_max_power: Some(90),
            ..base.clone()
        };
        assert_eq!(
            super::power_changed(MEMBER, &base, &with_pet),
            (vec![], vec![power(0x77, 2, false), power(0x77, 2, true)])
        );
        assert_eq!(super::power_changed(MEMBER, &base, &base), (vec![], vec![]));
    }

    /// A member's record whose zone moved raises it; a stranger's (an empty record against one
    /// built with the player's zone) or a record whose zone held does not.
    #[test]
    fn the_area_event_follows_a_members_zone_alone() {
        let mut g = GroupState::default();
        g.apply_list(
            0,
            0,
            vec![GroupMemberEntry {
                name: "Brisca".into(),
                guid: MEMBER,
                status: member_status::ONLINE,
                flags: 0,
            }],
            MEMBER,
            None,
            None,
        );
        let moved = Some(FieldNotice::AreaChanged { guid: MEMBER });
        let check = |guid, old, new| area_changed(g.as_of_now(), guid, &record(old), &record(new));
        assert_eq!(check(MEMBER, Some(12), Some(40)), moved);
        assert_eq!(
            check(MEMBER, None, Some(12)),
            moved,
            "a first record's zone"
        );
        assert_eq!(check(MEMBER, Some(12), Some(12)), None);
        assert_eq!(
            check(0x9999, None, Some(12)),
            None,
            "a stranger coming into view"
        );
    }
}
