//! The movement file, `Logs/WoWMovementLog-<the combat log's MMDDYY_HHMMSS>.txt`: written while the
//! combat log file is open, advanced logging is on and `advancedCombatLoggingMovement` is 1, with
//! the combat log's stamp; the header and a `GAME_TIME` on open and after each loading screen, a
//! `GAME_TIME` each time the clock leaves the last line's pace, and a line for every movement
//! packet received and every move the player sends ([`benilla_pfui::movement_file`]). The net
//! thread keeps the packets' bodies while the file is open; the main thread reads them each frame.
//!
//! Follows ClassicAPI's `combatlog/Movement.cpp`.

use std::collections::HashMap;
use std::io::Write as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Instant, SystemTime};

use benilla_pfui::combat_file::{self as cf, Kind};
use benilla_pfui::movement_file as mf;
use benilla_ui::script::UiScript;
use bevy::prelude::*;

use super::{era_stamp, open_file, ClassicLog, BUILD, FLUSH};

pub(super) fn register(app: &mut App) {
    app.init_resource::<MovementLog>()
        .add_systems(Last, write_movement.after(super::write_log));
    super::units::register(app);
    super::objects::register(app);
}

/// Whether the file is open: the net thread keeps bodies only then.
static OPEN: AtomicBool = AtomicBool::new(false);

/// One packet's body, received or sent, and when it crossed.
struct Raw {
    at: SystemTime,
    sent: bool,
    opcode: u16,
    body: Vec<u8>,
}

/// The bodies since the last frame.
static RAW: Mutex<Vec<Raw>> = Mutex::new(Vec::new());

fn keep(sent: bool, opcode: u16, body: &[u8]) {
    if let Ok(mut raw) = RAW.lock() {
        raw.push(Raw {
            at: SystemTime::now(),
            sent,
            opcode,
            body: body.to_vec(),
        });
    }
}

/// A received packet on the net thread (`Net::PacketDispatch`): kept while the file is open, if it
/// can give a line.
pub(crate) fn observe_received(opcode: u16, body: &[u8]) {
    if OPEN.load(Ordering::Relaxed) && mf::received_opcode(opcode) {
        keep(false, opcode, body);
    }
}

/// A sent packet on the writing thread (`Net::SendObserver`): the player's own move.
pub(crate) fn observe_sent(opcode: u16, body: &[u8]) {
    if OPEN.load(Ordering::Relaxed) && mf::sent_opcode(opcode) {
        keep(true, opcode, body);
    }
}

#[derive(Resource, Default)]
pub(super) struct MovementLog {
    file: Option<std::io::BufWriter<std::fs::File>>,
    /// The combat log file this one belongs to, 0 for none.
    session: u32,
    /// The combat log's loading screens this file has written a header for.
    entries: u32,
    /// The last `GAME_TIME` line's time of day and scale, and when it was written.
    clock: Option<(f32, f32, Instant)>,
    /// A unit's template id, kept from its first line until the next header, as the combat log
    /// keeps them.
    templates: HashMap<u64, u32>,
    flushed: Option<Instant>,
    /// Headers written so far: a new one writes every unit's lines again ([`super::units`]).
    headers: u32,
}

impl MovementLog {
    pub(super) fn is_open(&self) -> bool {
        self.file.is_some()
    }

    pub(super) fn headers(&self) -> u32 {
        self.headers
    }

    /// What `f` formats with the file's GUID context: a unit's template id kept from its
    /// first line until the next header, read from `live` while it is in view, else the GUID's
    /// packed one (a pet's none).
    pub(super) fn format<R>(
        &mut self,
        map: i64,
        live: &dyn Fn(u64) -> Option<u32>,
        f: impl FnOnce(&mut cf::Context) -> R,
    ) -> R {
        let templates = &mut self.templates;
        let mut template = |guid: u64, kind: Kind| -> u32 {
            if let Some(id) = templates.get(&guid) {
                return *id;
            }
            let id = match (live(guid).filter(|&e| e != 0), kind) {
                (Some(e), _) => e,
                (None, Kind::Pet) => 0,
                (None, _) => cf::packed_template(guid),
            };
            if id != 0 {
                templates.insert(guid, id);
            }
            id
        };
        let aoe = |_: u32| false;
        let max_power = |_: u64, _: i64| 0;
        let mut cx = cf::Context {
            map,
            realm: "",
            template: &mut template,
            aoe: &aoe,
            max_power: &max_power,
            advanced: None,
        };
        f(&mut cx)
    }

    pub(super) fn emit(&mut self, at: SystemTime, body: &str) {
        let Some(file) = self.file.as_mut() else {
            return;
        };
        if write!(file, "{}{body}\r\n", era_stamp(at)).is_err() {
            self.file = None;
        }
    }

    fn header(&mut self, map: i64) {
        self.templates.clear();
        self.headers = self.headers.wrapping_add(1);
        self.emit(SystemTime::now(), &mf::header(BUILD, map));
    }

    /// `GAME_TIME` after a header (`force`), else when the clock left the last line's pace or
    /// changed its scale.
    fn game_time(&mut self, force: bool, now: (f32, f32)) {
        if !force {
            if let Some((tod, scale, at)) = self.clock {
                let elapsed = at.elapsed().as_millis() as u64;
                if !mf::clock_moved((tod, scale), elapsed, now) {
                    return;
                }
            }
        }
        self.emit(SystemTime::now(), &mf::game_time(now.0, now.1));
        self.clock = Some((now.0, now.1, Instant::now()));
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn write_movement(
    script: Option<NonSend<UiScript>>,
    log: Res<ClassicLog>,
    map: Option<Res<benilla_world::world_map::CurrentMap>>,
    clock: Res<crate::net::ServerTime>,
    step: Res<benilla_world::frame_pace::FrameStep>,
    units: Query<(&crate::net::Guid, &crate::net::ObjectStore)>,
    mover: Query<&crate::net::Guid, With<crate::net::ActiveMover>>,
    me: Res<crate::net::SelfGuid>,
    mut mv: ResMut<MovementLog>,
) {
    let cvar_on = |name: &str| {
        script
            .as_ref()
            .and_then(|s| s.cvar(name))
            .and_then(|v| v.trim().parse::<f64>().ok())
            .is_some_and(|v| v != 0.0)
    };
    // `WantedSession`: the combat log file's, while advanced logging and the movement switch are on.
    let wanted = if log.file.is_some()
        && cvar_on("advancedCombatLogging")
        && cvar_on("advancedCombatLoggingMovement")
    {
        log.session
    } else {
        0
    };
    let map_id = map.as_ref().map_or(0, |m| i64::from(m.0));
    let tick = crate::net::clock_tick(&step);
    let now = (clock.0.phase(tick), clock.0.scale());
    if wanted != mv.session {
        if let Some(mut file) = mv.file.take() {
            let _ = file.flush();
        }
        mv.session = 0;
        if wanted != 0 {
            if let Some((file, _)) = open_file("WoWMovementLog", Some(&log.file_time)) {
                mv.file = Some(file);
                mv.session = wanted;
                mv.entries = log.entries;
                mv.flushed = Some(Instant::now());
                mv.header(map_id);
                mv.game_time(true, now);
            }
        }
    }
    OPEN.store(mv.file.is_some(), Ordering::Relaxed);
    let raw = RAW
        .lock()
        .map(|mut r| std::mem::take(&mut *r))
        .unwrap_or_default();
    if mv.file.is_none() {
        return;
    }
    // `OnEnterWorld`: the header again after each loading screen. The DLL writes a packet's line as
    // it is dispatched, so what arrived during the loading screen goes before that header.
    let entered = mv.entries != log.entries;
    if !entered {
        mv.game_time(false, now);
    }
    if !raw.is_empty() {
        // The active mover: the player, unless they control another unit.
        let mover = mover.iter().next().map(|g| g.0).or(me.0).unwrap_or(0);
        let live = |guid: u64| {
            units
                .iter()
                .find(|(g, _)| g.0 == guid)
                .and_then(|(_, store)| store.0.object_entry())
        };
        let lines = mv.format(map_id, &live, |cx| {
            let mut lines = Vec::with_capacity(raw.len());
            for r in &raw {
                if r.sent {
                    if let Some(line) = mf::sent(r.opcode, &r.body, mover) {
                        lines.push((r.at, mf::text(&line, cx)));
                    }
                } else {
                    for line in mf::received(r.opcode, &r.body) {
                        lines.push((r.at, mf::text(&line, cx)));
                    }
                }
            }
            lines
        });
        for (at, line) in lines {
            mv.emit(at, &line);
        }
    }
    if entered {
        mv.entries = log.entries;
        mv.header(map_id);
        mv.game_time(true, now);
    }
    let instant = Instant::now();
    if mv
        .flushed
        .is_none_or(|t| instant.duration_since(t) >= FLUSH)
    {
        mv.flushed = Some(instant);
        if let Some(file) = mv.file.as_mut() {
            let _ = file.flush();
        }
    }
}
