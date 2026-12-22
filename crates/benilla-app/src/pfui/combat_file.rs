//! The Classic combat log file, `Logs/WoWCombatLog-<MMDDYY_HHMMSS>.txt`, written beside 1.12's
//! `WoWCombatLog.txt` while `LoggingCombat` is on and `classicCombatLogging` is 1: a new file each
//! time logging turns on, named for the local time it started; the header line and a
//! `ZONE_CHANGE` at its start, again after every loading screen and on a changed
//! `advancedCombatLogging`, and a `ZONE_CHANGE` for a new zone entered without a loading screen;
//! then a line for each event the
//! combat log records ([`benilla_pfui::combat_file::pack`]) and an `EMOTE` for each raid boss
//! emote, stamped as Era stamps it, the buffer flushed once a second.
//!
//! Follows ClassicAPI's `combatlog/File.cpp`, `combatlog/LogFile.cpp` and `combatlog/Emote.cpp`.
//!
//! Deviation: the file lives in `benilla-config/Logs/`, as 1.12's log does here, because the
//! install is read-only.

use std::collections::HashMap;
use std::io::Write as _;
use std::time::{Duration, Instant, SystemTime};

use benilla_pfui::combat_file::{self as cf, Kind};
use benilla_protocol::{SessionEvent, SessionEventKind};
use benilla_ui::script::UiScript;
use bevy::prelude::*;

use crate::net::NetHandlerApp;

pub(crate) mod movement;
mod objects;
mod units;

pub(super) fn register(app: &mut App) {
    movement::register(app);
    app.init_resource::<ClassicLog>()
        .init_resource::<BossEmotes>()
        .init_resource::<GroupTalents>()
        .add_systems(Last, write_log);
    app.net_handler(SessionEventKind::Chat, boss_emote);
    // `Turtle::Detected()`: elsewhere the request would reach guild chat.
    if cfg!(feature = "pfui-turtle") {
        app.add_systems(Last, ask_talents.before(write_log));
        app.net_handler(SessionEventKind::Chat, talent_answer);
    }
}

/// Other group members' talent points per tree, for `COMBATANT_INFO`, as ClassicAPI's
/// `combatlog/Talents.cpp` collects them: a 1.12 server sends nobody another player's talents, so
/// each member's own client is asked the way Turtle's inspect talent tab asks,
/// `SendAddonMessage("TW_CHAT_MSG_WHISPER<name>", "INSTalentShow", "GUILD")`, which the server
/// passes on to that one player; the stock `Turtle_General` addon answers with one
/// `INSTalentTabInfo;tree;name;pointsSpent;numTalents` line per tree and `INSTalentEND;`. Every
/// answer is kept, also one another addon asked for. Each member is asked once while the file is
/// written and no encounter is on, again after each encounter and each time logging turns on, one
/// request at a time, the next after the answer's end, the server's `CantFindPlayer`, or
/// [`TALENT_WAIT`]; offline raid members are not asked. A member who leaves is forgotten.
#[derive(Resource, Default)]
struct GroupTalents {
    members: HashMap<u64, TalentMember>,
    /// The tree lines of answers whose end has not come yet, by sender.
    incoming: HashMap<u64, [u32; 3]>,
    /// The member asked and its name, while a request waits.
    asking: Option<(u64, String, Instant)>,
    was_logging: bool,
    was_encounter: bool,
}

#[derive(Default)]
struct TalentMember {
    points: [u32; 3],
    /// Has answered.
    known: bool,
    /// Asked (or answered) since the last refresh.
    asked: bool,
}

/// How long a request waits for its answer (the DLL's `kAnswerWaitMs`).
const TALENT_WAIT: Duration = Duration::from_secs(10);

const TW_WHISPER: &str = "TW_CHAT_MSG_WHISPER";
const TAB_INFO: &str = "INSTalentTabInfo;";
const TALENT_END: &str = "INSTalentEND;";
const CANT_FIND: &str = "Error:CantFindPlayer:";

impl GroupTalents {
    /// A member's points, `None` for one who has not answered.
    fn points(&self, guid: u64) -> Option<[u32; 3]> {
        self.members
            .get(&guid)
            .filter(|m| m.known)
            .map(|m| m.points)
    }
}

/// `OnTabInfo`: `tree;name;pointsSpent;numTalents` after the prefix, the tree 1 to 3.
fn tab_info(body: &str) -> Option<(usize, u32)> {
    let mut parts = body.strip_prefix(TAB_INFO)?.split(';');
    let tree: usize = parts.next()?.parse().ok()?;
    let _name = parts.next()?;
    let spent: u32 = parts.next()?.parse().ok()?;
    (1..=3).contains(&tree).then_some((tree, spent))
}

/// `OnTick`: refresh after an encounter and when logging turns on, then ask the first member not
/// asked since.
fn ask_talents(
    script: Option<NonSend<UiScript>>,
    log: Res<ClassicLog>,
    group: Option<Res<crate::ui_party::GroupState>>,
    net: Option<Res<crate::net::NetCommands>>,
    mut talents: ResMut<GroupTalents>,
) {
    let (Some(script), Some(group), Some(net)) = (script, group, net) else {
        return;
    };
    let logging = log.file.is_some();
    let encounter = benilla_ui::script::pfui_host::units::encounter::active(script.lua());
    if (logging && !talents.was_logging) || (talents.was_encounter && !encounter) {
        for m in talents.members.values_mut() {
            m.asked = false;
        }
    }
    talents.was_logging = logging;
    talents.was_encounter = encounter;
    if !logging || encounter {
        return;
    }
    if let Some((_, _, since)) = &talents.asking {
        if since.elapsed() < TALENT_WAIT {
            return;
        }
        talents.asking = None;
    }
    let raid: Vec<u64> = group.raid_rows().collect();
    let party: Vec<u64> = group.party_slots().map(|m| m.guid).collect();
    talents
        .members
        .retain(|guid, _| raid.contains(guid) || party.contains(guid));
    // The raid's rows, us among them; our own row has no member entry. Outside a raid, the party
    // slots.
    let entry = |guid: u64| group.members.iter().find(|m| m.guid == guid && guid != 0);
    let candidates: Vec<(u64, String)> = if group.raid_held() {
        raid.iter()
            .filter_map(|&g| entry(g))
            .filter(|m| m.listed_online())
            .map(|m| (m.guid, m.name.clone()))
            .collect()
    } else {
        group
            .party_slots()
            .filter(|m| m.guid != 0)
            .map(|m| (m.guid, m.name.clone()))
            .collect()
    };
    for (guid, name) in candidates {
        let member = talents.members.entry(guid).or_default();
        if member.asked {
            continue;
        }
        if name.is_empty() {
            continue;
        }
        member.asked = true;
        let _ = net.0.send(crate::net::ClientCommand::AddonMessage {
            distribution: benilla_ui::script::AddonDistribution::Guild,
            text: format!("{TW_WHISPER}<{name}>\tINSTalentShow"),
        });
        talents.asking = Some((guid, name, Instant::now()));
        return;
    }
}

/// `OnChat`: a guild addon line `TW_CHAT_MSG_WHISPER` TAB body, the body after the request's own
/// tab: a tree's points, an answer's end, or the server's `CantFindPlayer` for the member asked.
fn talent_answer(
    In(event): In<SessionEvent>,
    me: Res<crate::net::SelfGuid>,
    mut talents: ResMut<GroupTalents>,
) {
    let SessionEvent::Chat(message) = event else {
        return;
    };
    if message.chat_type != benilla_protocol::messages::CHAT_MSG_GUILD
        || message.language != benilla_protocol::messages::LANGUAGE_ADDON
        || message.sender_guid == 0
    {
        return;
    }
    let sender = message.sender_guid;
    let Some(rest) = message.text.strip_prefix(TW_WHISPER) else {
        return;
    };
    if !rest.starts_with('\t') {
        return;
    }
    let body = rest.trim_start_matches(['\t', ' ']);
    if body.starts_with(TAB_INFO) {
        let Some((tree, spent)) = tab_info(body) else {
            return;
        };
        let answer = talents.incoming.entry(sender).or_default();
        if tree == 1 {
            *answer = [0; 3];
        }
        answer[tree - 1] = spent;
    } else if body.starts_with(TALENT_END) {
        if let Some(points) = talents.incoming.remove(&sender) {
            let member = talents.members.entry(sender).or_default();
            member.points = points;
            member.known = true;
            member.asked = true;
        }
        if talents.asking.as_ref().is_some_and(|a| a.0 == sender) {
            talents.asking = None;
        }
    } else if let Some(name) = body.strip_prefix(CANT_FIND) {
        if me.0 == Some(sender)
            && talents
                .asking
                .as_ref()
                .is_some_and(|a| a.1.eq_ignore_ascii_case(name))
        {
            talents.asking = None;
        }
    }
}

/// One raid boss emote as it arrived: the speaker, its name, the target and its name, the text.
struct BossEmote {
    at: SystemTime,
    speaker: u64,
    name: String,
    target: u64,
    target_name: Option<String>,
    text: String,
}

/// The raid boss emotes since the writer last ran.
#[derive(Resource, Default)]
struct BossEmotes(Vec<BossEmote>);

/// `SMSG_MESSAGECHAT` of type `CHAT_MSG_RAID_BOSS_EMOTE` (`combatlog/Emote.cpp`'s `OnPacket`): the
/// message names its speaker but carries no GUID for it, so the speaker is the one creature in view
/// with that name, 0 when none or several have it; the target's name is the unit's own in view, else
/// a player's from the name cache.
fn boss_emote(
    In(event): In<SessionEvent>,
    units: Query<(&crate::net::Guid, &crate::net::ObjectStore)>,
    names: Option<Res<crate::names::NameCache>>,
    mut emotes: ResMut<BossEmotes>,
) {
    use crate::query_cache::Ask;
    let SessionEvent::Chat(message) = event else {
        return;
    };
    if message.chat_type != benilla_protocol::messages::CHAT_MSG_RAID_BOSS_EMOTE {
        return;
    }
    let Some(names) = names else { return };
    let name = message.sender_name.unwrap_or_default();
    let mut speaker = 0;
    let mut count = 0;
    for (guid, store) in &units {
        if cf::kind(guid.0) != Kind::Creature {
            continue;
        }
        if names.resolve_unit(guid.0, Some(store), Ask::Read) == Some(name.as_str()) {
            speaker = guid.0;
            count += 1;
            if count == 2 {
                break;
            }
        }
    }
    let target = message.target_guid;
    let target_name = (target != 0)
        .then(|| match units.iter().find(|(g, _)| g.0 == target) {
            Some((_, store)) => names.resolve_unit(target, Some(store), Ask::Read),
            None if cf::kind(target) == Kind::Player => names.resolve_player(target, Ask::Read),
            None => None,
        })
        .flatten()
        .map(str::to_owned);
    emotes.0.push(BossEmote {
        at: SystemTime::now(),
        speaker: if count == 1 { speaker } else { 0 },
        name,
        target,
        target_name,
        text: message.text,
    });
}

const FLUSH: Duration = Duration::from_secs(1);

#[derive(Resource, Default)]
struct ClassicLog {
    file: Option<std::io::BufWriter<std::fs::File>>,
    /// `ADVANCED_LOG_ENABLED` of the last header.
    advanced: bool,
    /// The map and zone the last `ZONE_CHANGE` named.
    map: Option<i64>,
    zone: String,
    /// The template id in each GUID string written since the last header, kept from the first
    /// line so a unit's string stays the same after it leaves view.
    templates: HashMap<u64, u32>,
    flushed: Option<Instant>,
    /// The world map the file named last, and whether a header asks for it again.
    ui_map: Option<i64>,
    map_due: bool,
    /// Files opened so far, the one open the last; its name's time; and the loading screens
    /// ended while it was open, which the movement file follows.
    session: u32,
    file_time: String,
    entries: u32,
    /// After a loading screen onto another map, the last map's zone text, which the zone text
    /// still reads until the new zone commits (`g_mapPending`): the header named `UNKNOWN AREA`,
    /// and the zone's `ZONE_CHANGE` and the `MAP_CHANGE` wait for the new zone.
    stale_zone: Option<String>,
}

impl ClassicLog {
    fn emit(&mut self, at: SystemTime, body: &str) {
        let Some(file) = self.file.as_mut() else {
            return;
        };
        if write!(file, "{}{body}\r\n", era_stamp(at)).is_err() {
            self.file = None;
        }
    }

    fn close(&mut self) {
        if let Some(mut file) = self.file.take() {
            let _ = file.flush();
        }
        self.map = None;
    }

    /// The header, then the `ZONE_CHANGE` that follows each one.
    fn header(&mut self, advanced: bool, map: i64, zone: &str, difficulty: i64) {
        self.advanced = advanced;
        self.templates.clear();
        self.map_due = true;
        self.stale_zone = None;
        let now = SystemTime::now();
        self.emit(now, &cf::header(advanced, BUILD));
        self.zone_change(map, zone, difficulty);
    }

    fn zone_change(&mut self, map: i64, zone: &str, difficulty: i64) {
        self.map = Some(map);
        self.zone = zone.to_string();
        self.emit(SystemTime::now(), &cf::zone_change(map, zone, difficulty));
    }

    /// `OnEnterWorld`: the header again; onto another map, Era's `UNKNOWN AREA`, as the zone
    /// text is still the last map's until the new zone commits.
    fn entered(&mut self, advanced: bool, map: i64, zone: &str, difficulty: i64) {
        self.entries = self.entries.wrapping_add(1);
        if self.map == Some(map) {
            self.header(advanced, map, zone, difficulty);
            return;
        }
        let last = std::mem::take(&mut self.zone);
        self.header(advanced, map, UNKNOWN_AREA, difficulty);
        self.stale_zone = Some(last);
        self.map_due = false;
    }
}

/// The client's `GetBuildInfo` version.
const BUILD: &str = "1.12.1";

/// Era's `UNKNOWN AREA`, for an empty zone text.
const UNKNOWN_AREA: &str = "UNKNOWN AREA";

#[allow(clippy::too_many_arguments)]
fn write_log(
    script: Option<NonSend<UiScript>>,
    logs: Option<Res<crate::ui_chat::logging::ChatLogFiles>>,
    map: Option<Res<benilla_world::world_map::CurrentMap>>,
    units: Query<(&crate::net::Guid, &crate::net::ObjectStore)>,
    spells: Option<Res<crate::ui_action::Spells>>,
    positions: crate::pfui::unit_position::UnitPositionLive,
    committed: Option<Res<crate::area::CommittedZone>>,
    areas: Option<Res<crate::area::AreaTableRes>>,
    maps: Option<Res<benilla_assets::MapCatalogRes>>,
    combatants: Combatants,
    mut emotes: ResMut<BossEmotes>,
    mut log: ResMut<ClassicLog>,
) {
    let Some(script) = script else { return };
    let lua = script.lua();
    let cvar_on = |name: &str, default: bool| {
        script
            .cvar(name)
            .and_then(|v| v.trim().parse::<f64>().ok())
            .map_or(default, |v| v != 0.0)
    };
    let logging =
        logs.as_ref().is_some_and(|l| l.combat_on()) && cvar_on("classicCombatLogging", true);
    // `File::Session()`: an emote is written only while a file is open.
    let emotes = std::mem::take(&mut emotes.0);
    if !logging {
        cf_feed(lua, false);
        log.close();
        return;
    }
    let call = |name: &str| cf::global_text(lua, name);
    let zone = {
        let z = call("GetRealZoneText");
        if z.is_empty() {
            UNKNOWN_AREA.to_string()
        } else {
            z
        }
    };
    let map_id = map.as_ref().map_or(0, |m| i64::from(m.0));
    let difficulty = 0;
    let advanced = cvar_on("advancedCombatLogging", false);
    let entered = benilla_pfui::combat_log::take_world_entry(lua);
    if log.file.is_none() {
        let Some((file, time)) = open_file("WoWCombatLog", None) else {
            cf_feed(lua, false);
            return;
        };
        log.file = Some(file);
        log.session = log.session.wrapping_add(1);
        log.file_time = time;
        log.flushed = Some(Instant::now());
        log.header(advanced, map_id, &zone, difficulty);
    } else if entered {
        log.entered(advanced, map_id, &zone, difficulty);
    } else if log.advanced != advanced {
        log.header(advanced, map_id, &zone, difficulty);
    } else if log.stale_zone.as_deref() == Some(zone.as_str()) {
        // The last map's zone text, until the new zone commits.
    } else if zone != log.zone {
        if log.stale_zone.take().is_some() {
            // The commit's `MAP_CHANGE` follows its `ZONE_CHANGE`.
            log.map_due = true;
        }
        log.zone_change(map_id, &zone, difficulty);
    }
    // `MAP_CHANGE` (`combatlog/MapChange.cpp`): the player's zone on its AreaTable row's map
    // names Era's world map, written when it changes or a header asks for it.
    let ui = committed.as_ref().and_then(|z| z.0).and_then(|zone| {
        let zone = zone & 0xFFFF;
        let map = areas.as_ref()?.0.get(zone)?.map_id;
        cf::ui_map(map, zone)
    });
    let ui_id = ui.map(|m| m.id);
    if log.stale_zone.is_none() && (log.map_due || ui_id != log.ui_map) {
        if let Some(m) = ui {
            let name = if m.zone != 0 {
                areas
                    .as_ref()
                    .and_then(|a| a.0.name(m.zone))
                    .map(str::to_string)
            } else {
                maps.as_ref()
                    .and_then(|c| c.0.name(m.map))
                    .map(str::to_string)
            };
            let line = cf::map_change(m, name.as_deref());
            log.emit(SystemTime::now(), &line);
        }
        log.ui_map = ui_id;
        log.map_due = false;
    }
    let realm = call("GetRealmName");
    // The lines follow the last header's ADVANCED_LOG_ENABLED.
    let log_advanced = log.advanced;
    let events = cf_feed(lua, true);
    if !events.is_empty() || !emotes.is_empty() {
        let ClassicLog { templates, .. } = &mut *log;
        let mut template = |guid: u64, kind: Kind| -> u32 {
            if let Some(id) = templates.get(&guid) {
                return *id;
            }
            let live = units
                .iter()
                .find(|(g, _)| g.0 == guid)
                .and_then(|(_, store)| store.0.object_entry())
                .filter(|&e| e != 0);
            let id = match (live, kind) {
                (Some(e), _) => e,
                (None, Kind::Pet) => 0,
                (None, _) => cf::packed_template(guid),
            };
            if id != 0 {
                templates.insert(guid, id);
            }
            id
        };
        let aoe = |id: u32| {
            spells
                .as_ref()
                .and_then(|s| s.catalog.get(id))
                .is_some_and(aoe_tag)
        };
        let max_power = |guid: u64, power: i64| -> i64 {
            let Some(slot) = slot_of(power) else { return 0 };
            units
                .iter()
                .find(|(g, _)| g.0 == guid)
                .and_then(|(_, store)| store.0.unit_max_power(slot))
                .map_or(0, i64::from)
        };
        let facts =
            |guid: u64| advanced_facts(&units, &positions, &combatants, ui_id.unwrap_or(0), guid);
        let mut lines = Vec::with_capacity(events.len());
        {
            let mut cx = cf::Context {
                map: map_id,
                realm: &realm,
                template: &mut template,
                aoe: &aoe,
                max_power: &max_power,
                advanced: log_advanced.then_some(&facts as &dyn Fn(u64) -> Option<cf::Advanced>),
            };
            let instance_type = maps
                .as_ref()
                .and_then(|c| c.0.instance_type(map_id as u32))
                .unwrap_or(0);
            for (at, fed) in &events {
                match fed {
                    cf::Fed::Event(event) => {
                        for line in cf::pack(event, &mut cx) {
                            lines.push((*at, line));
                        }
                    }
                    cf::Fed::Start(e) => {
                        let difficulty = cf::difficulty(instance_type, e.group_size);
                        lines.push((*at, cf::encounter_start(e, difficulty, map_id)));
                        // `Combatant::WriteGroup` right after the start.
                        for (i, &guid) in e.group.iter().enumerate() {
                            if let Some(c) = combatants.of(lua, &units, guid, i == 0) {
                                lines.push((*at, cf::combatant_info(&c, &mut cx)));
                            }
                        }
                    }
                    cf::Fed::End(e, success) => {
                        let difficulty = cf::difficulty(instance_type, e.group_size);
                        lines.push((*at, cf::encounter_end(e, difficulty, *success)));
                    }
                }
            }
            for e in &emotes {
                let line = cf::emote(
                    e.speaker,
                    &e.name,
                    e.target,
                    e.target_name.as_deref(),
                    &e.text,
                    &mut cx,
                );
                lines.push((e.at, line));
            }
        }
        for (at, line) in lines {
            log.emit(at, &line);
        }
    }
    let now = Instant::now();
    if log.flushed.is_none_or(|t| now.duration_since(t) >= FLUSH) {
        log.flushed = Some(now);
        if let Some(file) = log.file.as_mut() {
            let _ = file.flush();
        }
    }
}

/// What `COMBATANT_INFO` reads beyond the unit's own fields: the race's side and the item records.
#[derive(bevy::ecs::system::SystemParam)]
struct Combatants<'w> {
    teams: Option<Res<'w, crate::chr_classes::RacePvpTeams>>,
    items: Option<Res<'w, crate::items::Items>>,
    net: Option<Res<'w, crate::net::NetCommands>>,
    talents: Res<'w, GroupTalents>,
    trees: Option<Res<'w, crate::ui_talent::Talents>>,
    actions: Option<Res<'w, crate::ui_action::PlayerActions>>,
    lines: Option<Res<'w, crate::ui_spellbook::SkillLines>>,
}

impl Combatants<'_> {
    /// An item record's level, `None` while the record is missing, after asking for it
    /// (`Item::Data::RecordOrRequest`).
    fn item_level(&self, item: u32) -> Option<u32> {
        let items = self.items.as_ref()?;
        let ask = self
            .net
            .as_deref()
            .map_or(crate::query_cache::Ask::Read, crate::query_cache::Ask::New);
        items.template(item, 0, ask).map(|record| record.item_level)
    }

    /// The player's points in each talent tree (`TabInfo`'s `pointsSpent`, as `Combatant.cpp`
    /// reads its own), off the known spells: no script call is running, so no getter answers.
    fn own_talents(&self, fields: &benilla_protocol::messages::ObjectFields) -> [u32; 3] {
        let mut out = [0; 3];
        if let (Some(trees), Some(actions)) = (&self.trees, &self.actions) {
            let spent = crate::ui_talent::points_by_tab(
                trees,
                &actions.spells,
                self.lines.as_deref(),
                fields.unit_race().unwrap_or(0),
                fields.unit_class().unwrap_or(0),
            );
            for (slot, points) in out.iter_mut().zip(spent) {
                *slot = points;
            }
        }
        out
    }

    /// The average item level Era writes in a player's advanced block (`File.cpp`'s
    /// `ItemLevel`): the 16 equipment slots but shirt, tabard and ranged, an empty off hand
    /// counting the main hand again, rounded down; 0 while an item's record is missing.
    fn average_item_level(&self, fields: &benilla_protocol::messages::ObjectFields) -> i64 {
        // Visible item slots, 0-based: shirt 3, main hand 15, off hand 16, ranged 17, tabard 18.
        const SKIP: [u8; 4] = [3, 16, 17, 18];
        let mut complete = true;
        let mut level = |slot: u8| -> u64 {
            match fields.player_visible_item_entry(slot).filter(|&e| e != 0) {
                None => 0,
                Some(item) => self.item_level(item).map_or_else(
                    || {
                        complete = false;
                        0
                    },
                    u64::from,
                ),
            }
        };
        let mut sum: u64 = (0..19u8)
            .filter(|s| !SKIP.contains(s))
            .map(&mut level)
            .sum();
        let off_hand = fields.player_visible_item_entry(16).is_some_and(|e| e != 0);
        sum += level(if off_hand { 16 } else { 15 });
        if complete {
            (sum / 16) as i64
        } else {
            0
        }
    }

    /// One player's line facts (`Combatant::Write`), `None` for a player not in view. `own` is the
    /// local player, whose stats, armor and talents the client knows.
    fn of(
        &self,
        lua: &benilla_pfui::Lua,
        units: &Query<(&crate::net::Guid, &crate::net::ObjectStore)>,
        guid: u64,
        own: bool,
    ) -> Option<cf::Combatant> {
        let (_, store) = units.iter().find(|(g, _)| g.0 == guid)?;
        let fields = &store.0;
        let faction = fields
            .unit_race()
            .zip(self.teams.as_ref())
            .is_some_and(|(race, teams)| teams.team(race) == 1);
        let mut stats = [0; 5];
        let mut armor = 0;
        if own {
            for (i, stat) in stats.iter_mut().enumerate() {
                *stat = i64::from(fields.unit_stat(i as u8).unwrap_or(0));
            }
            armor = i64::from(fields.unit_resistance(0).unwrap_or(0));
        }
        // Another member's points come from its answer ([`GroupTalents`]), 0 until it answered,
        // as the DLL writes them.
        let talents = if own {
            self.own_talents(fields)
        } else {
            self.talents.points(guid).unwrap_or([0; 3])
        };
        let gear = (0..19u8)
            .map(|slot| {
                let item = fields.player_visible_item_entry(slot)?;
                // `RecordOrRequest`: an uncached record reads level 0 and is asked for.
                let level = self.item_level(item).unwrap_or(0);
                Some(cf::Gear {
                    item,
                    level,
                    permanent: fields.player_visible_item_enchant(slot, 0).unwrap_or(0),
                    temporary: fields.player_visible_item_enchant(slot, 1).unwrap_or(0),
                })
            })
            .collect();
        // The helpful slots (0-31), each with the caster `Aura::Source` names.
        let casters = benilla_ui::script::pfui_host::auras::source_casters(lua, guid);
        let auras = fields
            .unit_auras()
            .filter(|a| a.slot < 32)
            .map(|a| (casters.get(&a.slot).copied().unwrap_or(0), a.spell_id))
            .collect();
        Some(cf::Combatant {
            guid,
            faction: u8::from(faction),
            stats,
            armor,
            talents,
            gear,
            auras,
        })
    }
}

/// The advanced block's facts for a unit in view (`AdvancedBlock`).
fn advanced_facts(
    units: &Query<(&crate::net::Guid, &crate::net::ObjectStore)>,
    positions: &crate::pfui::unit_position::UnitPositionLive,
    combatants: &Combatants,
    ui_map: i64,
    guid: u64,
) -> Option<cf::Advanced> {
    let (_, store) = units.iter().find(|(g, _)| g.0 == guid)?;
    let fields = &store.0;
    let (at, _) = positions.in_view(guid)?;
    let player = cf::kind(guid) == Kind::Player;
    let owner = [
        fields.unit_charmed_by(),
        fields.unit_created_by(),
        fields.unit_summoned_by(),
    ]
    .into_iter()
    .flatten()
    .find(|&g| g != 0)
    .unwrap_or(0);
    let slot = fields.unit_power_type();
    let power = (player && slot < 5).then(|| {
        (
            if slot == 4 { 27 } else { i64::from(slot) },
            i64::from(fields.unit_power(slot).unwrap_or(0)),
            i64::from(fields.unit_max_power(slot).unwrap_or(0)),
        )
    });
    Some(cf::Advanced {
        owner,
        player,
        health: fields.unit_health().unwrap_or(0),
        max_health: fields.unit_max_health().unwrap_or(0),
        power,
        x: at[0],
        y: at[1],
        // The player's world map, as 3.80.2's line writer reads it for every unit.
        ui_map,
        facing: positions.facing(guid).unwrap_or(0.0),
        level: if player {
            combatants.average_item_level(fields)
        } else {
            i64::from(fields.unit_level().unwrap_or(0))
        },
    })
}

/// Era's `AOE` tag: a damage effect with a radius that aims at no single unit.
fn aoe_tag(spell: &benilla_formats::SpellDisplay) -> bool {
    /// The implicit targets that name one unit (`kSingleUnitTargets`).
    const SINGLE: [u32; 8] = [5, 6, 21, 25, 27, 35, 45, 57];
    (0..3).any(|i| {
        spell.effects[i] != 0
            && spell.effect_radius_index[i] != 0
            && !SINGLE.contains(&spell.effect_implicit_target_a[i])
    })
}

/// The 1.12 power slot of an `Enum.PowerType`: mana, rage, focus, energy, happiness (27).
fn slot_of(power: i64) -> Option<u8> {
    match power {
        0..=3 => Some(power as u8),
        27 => Some(4),
        _ => None,
    }
}

/// Open the feed while `open` and take what it holds.
fn cf_feed(lua: &benilla_pfui::Lua, open: bool) -> Vec<(SystemTime, cf::Fed)> {
    benilla_pfui::combat_log::take_file_feed(lua, open)
}

/// A new file `<prefix>-<time>.txt` in the logs folder, `time` the local time now unless given, and
/// that time.
fn open_file(
    prefix: &str,
    time: Option<&str>,
) -> Option<(std::io::BufWriter<std::fs::File>, String)> {
    let dir = crate::local_state::logs_dir()?;
    let time = time.map_or_else(
        || {
            let (c, _, _) = local_now(SystemTime::now());
            format!(
                "{:02}{:02}{:02}_{:02}{:02}{:02}",
                c[1],
                c[2],
                c[0] % 100,
                c[3],
                c[4],
                c[5]
            )
        },
        str::to_string,
    );
    let path = dir.join(format!("{prefix}-{time}.txt"));
    let file = std::fs::create_dir_all(&dir)
        .and_then(|()| {
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
        })
        .map_err(|e| warn!("combat log: cannot open {}: {e}", path.display()))
        .ok()?;
    info!("combat log: {prefix} at {}", path.display());
    Some((std::io::BufWriter::with_capacity(0x10000, file), time))
}

/// `[year, month, day, hour, minute, second]` of `at` in the system's zone, its milliseconds and
/// the zone's offset from UTC in minutes.
fn local_now(at: SystemTime) -> ([u32; 6], u32, i32) {
    let since = at
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = since.as_secs() as i64;
    let (c, _) = benilla_ui::civil::local(secs);
    let local_secs = days_from_civil(c.year, c.month, c.day) * 86_400
        + i64::from(c.hour) * 3600
        + i64::from(c.min) * 60
        + i64::from(c.sec);
    let offset = ((local_secs - secs) / 60) as i32;
    (
        [c.year as u32, c.month, c.day, c.hour, c.min, c.sec],
        since.subsec_millis(),
        offset,
    )
}

/// Days since the epoch of a civil date (Howard Hinnant's `days_from_civil`).
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = i64::from(if m > 2 { m - 3 } else { m + 9 });
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn era_stamp(at: SystemTime) -> String {
    let (c, millis, offset) = local_now(at);
    cf::stamp(c, millis, offset)
}

#[cfg(test)]
mod talent_tests {
    use super::tab_info;

    #[test]
    fn a_tree_line_gives_its_tree_and_points() {
        assert_eq!(
            tab_info("INSTalentTabInfo;2;Feral Combat;31;18"),
            Some((2, 31))
        );
        assert_eq!(tab_info("INSTalentTabInfo;4;Extra;1;1"), None);
        assert_eq!(tab_info("INSTalentTabInfo;1;Balance"), None);
        assert_eq!(tab_info("INSTalentEND;"), None);
    }
}
