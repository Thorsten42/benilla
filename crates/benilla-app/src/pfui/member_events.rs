//! ClassicAPI's tail on a member record's compare (`0x5e5720`, after the stock raiser's own
//! signals, [`crate::ui_party::record_notices`]): the zone's change bit (`0x80`), which the stock
//! raiser reads nothing for, raises `UNIT_AREA_CHANGED` for the member. Both places that compare
//! a record call it: the stats packet's handler and the record built for a player coming into
//! view. The player's own record is never compared, so "player" gets none. The tail's generic
//! power events come from the layer's power snapshot instead (`pfui_host::units::set_powers`);
//! `UNIT_CONNECTION` from the unit events' snapshot.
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
