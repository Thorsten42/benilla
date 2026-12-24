//! The addon profiler behind `C_AddOnProfiler`: how much of every frame each addon's scripts take.
//! It is always on, as in ClassicAPI.
//!
//! There is a record per addon, made when the addon first makes an object while it loads, and two
//! more: the application (whole frames) and the overall (every timed run). The records live as
//! long as the process ([`session`]), so a `/reload` keeps the numbers.
//!
//! An object belongs to the addon loading as it is made, else to the one being timed then, else to
//! nobody: a frame ([`Times::stamp`]), an animation object, a function container and a timer
//! ([`owner`]). A run of its script, or of the container or the timer, is timed when nothing is
//! being timed, nothing is loading and its owner is a user addon, one that is neither secure nor
//! one of ClassicAPI's own. So a run inside a timed run counts for the outer one's addon, and a
//! texture's or a font string's scripts for its frame's.
//!
//! A run is summed in the VM's own [`Times`] and settled into the records once a frame and before
//! each read, so it costs two clock reads and no lock.
//!
//! Follows ClassicAPI's `profile/AddOnProfiler.cpp` and `profile/AddOnProfilerApi.cpp`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use mlua::{Lua, Value};

use super::client_errors::bad_argument;
use super::{session, units::encounter};
use crate::script::addon::AddonSecurity;
use crate::script::binding_abi::{is_number, optional_string};
use crate::script::Model;
use crate::widget::RegionHandle;

/// The frames the recent time covers.
const RING: usize = 60;
/// The thresholds the `CountTimeOver` metrics count, in milliseconds.
const THRESHOLDS_MS: [f64; 7] = [1.0, 5.0, 10.0, 50.0, 100.0, 500.0, 1000.0];
/// The last value of `Enum.AddOnProfilerMetric`.
const METRIC_MAX: u32 = 11;
/// The clock's ticks per second: nanoseconds.
const TICKS_PER_SECOND: f64 = 1e9;
/// ClassicAPI's own addons, which count as the client's.
const EMBEDDED: [&str; 5] = [
    "!!!ClassicAPI",
    "ClassicAPI_DamageMeter",
    "ClassicAPI_DebugTools",
    "ClassicAPI_EventTrace",
    "ClassicAPI_Replay",
];

/// Time in the clock's ticks, and the part of it an encounter was on for.
#[derive(Clone, Copy, Default)]
struct Spent {
    all: i64,
    encounter: i64,
}

impl Spent {
    fn add(&mut self, ticks: i64, encounter: bool) {
        self.all += ticks;
        if encounter {
            self.encounter += ticks;
        }
    }
}

/// One record (`AddOnProfilerData`).
#[derive(Clone)]
struct Record {
    session: i64,
    session_ticks: u64,
    recent: i64,
    ring: [i64; RING],
    encounter: i64,
    encounter_ticks: u64,
    peak: i64,
    over: [u64; THRESHOLDS_MS.len()],
}

impl Default for Record {
    fn default() -> Self {
        Record {
            session: 0,
            session_ticks: 1,
            recent: 0,
            ring: [0; RING],
            encounter: 0,
            encounter_ticks: 1,
            peak: 0,
            over: [0; THRESHOLDS_MS.len()],
        }
    }
}

fn ms(ticks: i64) -> f64 {
    ticks as f64 * (1000.0 / TICKS_PER_SECOND)
}

fn slot(tick: u64) -> usize {
    (tick % RING as u64) as usize
}

impl Record {
    fn charge(&mut self, tick: u64, spent: Spent) {
        self.session += spent.all;
        self.recent += spent.all;
        self.ring[slot(tick)] += spent.all;
        self.encounter += spent.encounter;
    }

    /// The end of frame `tick`: its time against the peak and the thresholds, then the slot the
    /// next frame takes leaves the recent time.
    fn advance(&mut self, tick: u64, encounter: bool) {
        let frame = self.ring[slot(tick)];
        self.peak = self.peak.max(frame);
        for (over, threshold) in self.over.iter_mut().zip(THRESHOLDS_MS) {
            if ms(frame) >= threshold {
                *over += 1;
            }
        }
        self.session_ticks += 1;
        let next = &mut self.ring[slot(tick + 1)];
        self.recent -= *next;
        *next = 0;
        if encounter {
            self.encounter_ticks += 1;
        }
    }

    fn read(&self, tick: u64, metric: u32) -> f64 {
        match metric {
            0 => ms(self.session) / self.session_ticks as f64,
            1 => ms(self.recent) / RING as f64,
            2 => ms(self.encounter) / self.encounter_ticks as f64,
            3 => ms(self.ring[slot(tick.wrapping_sub(1))]),
            4 => ms(self.peak),
            _ => self
                .over
                .get(metric as usize - 5)
                .map_or(0.0, |&n| n as f64),
        }
    }
}

/// The process's records, the addons' in the order made.
#[derive(Default)]
struct Records {
    tick: u64,
    addons: Vec<(String, Record)>,
    application: Record,
    overall: Record,
}

impl Records {
    fn addon(&mut self, name: &str) -> &mut Record {
        let at = match self.addons.iter().position(|(n, _)| n == name) {
            Some(at) => at,
            None => {
                self.addons.push((name.to_string(), Record::default()));
                self.addons.len() - 1
            }
        };
        &mut self.addons[at].1
    }

    /// The end of a frame that took `elapsed` seconds.
    fn frame(&mut self, elapsed: f32, encounter: bool) {
        let tick = self.tick;
        let mut whole = Spent::default();
        whole.add((TICKS_PER_SECOND as f32 * elapsed) as i64, encounter);
        self.application.charge(tick, whole);
        for (_, record) in &mut self.addons {
            record.advance(tick, encounter);
        }
        self.overall.advance(tick, encounter);
        self.application.advance(tick, encounter);
        self.tick += 1;
    }
}

/// An addon this VM has charged, or that made an object here.
struct Addon {
    name: String,
    spent: Spent,
}

/// An addon inside its own load call.
struct Loading {
    name: String,
    /// It is a user addon, whose runs are timed.
    user: bool,
}

/// The VM's side: what is being timed, what loads, whose each frame is, and the time not settled
/// yet. An owner is a number into `addons` plus one, 0 for nobody and for an addon never timed.
#[derive(Default)]
pub(crate) struct Times {
    timing: Cell<u32>,
    started: Cell<Option<Instant>>,
    encounter: Cell<bool>,
    loading: RefCell<Vec<Loading>>,
    addons: RefCell<Vec<Addon>>,
    overall: Cell<Spent>,
    /// Each frame's owner, by its id.
    frames: RefCell<Vec<u32>>,
}

/// `IsUserAddOn`: neither secure nor embedded in the DLL.
fn is_user(name: &str, security: AddonSecurity) -> bool {
    security != AddonSecurity::Secure && !EMBEDDED.iter().any(|e| e.eq_ignore_ascii_case(name))
}

impl Times {
    /// Addon `name` starts its load call.
    pub(super) fn enter(&self, name: &str, security: AddonSecurity) {
        self.loading.borrow_mut().push(Loading {
            name: name.to_string(),
            user: is_user(name, security),
        });
    }

    /// The innermost load call ends.
    pub(super) fn leave(&self) {
        self.loading.borrow_mut().pop();
    }

    /// Whom an object made now belongs to (`Owner`): the addon on top of the loading stack, whose
    /// record starts with its first object, else the one being timed.
    fn owner(&self) -> u32 {
        let loading = self.loading.borrow();
        let Some(top) = loading.last() else {
            return self.timing.get();
        };
        let mut addons = self.addons.borrow_mut();
        let at = match addons.iter().position(|a| a.name == top.name) {
            Some(at) => at,
            None => {
                addons.push(Addon {
                    name: top.name.clone(),
                    spent: Spent::default(),
                });
                addons.len() - 1
            }
        };
        if top.user {
            at as u32 + 1
        } else {
            0
        }
    }

    /// Frame `id` is made.
    pub(crate) fn stamp(&self, id: u32) {
        let owner = self.owner();
        if owner == 0 {
            return;
        }
        let mut frames = self.frames.borrow_mut();
        let at = id as usize;
        if frames.len() <= at {
            frames.resize(at + 1, 0);
        }
        frames[at] = owner;
    }

    fn of_frame(&self, id: u32) -> u32 {
        self.frames.borrow().get(id as usize).copied().unwrap_or(0)
    }

    /// Start timing `owner`; false when a run is timed already, something loads or it is nobody.
    fn begin(&self, owner: u32) -> bool {
        if owner == 0 || self.timing.get() != 0 || !self.loading.borrow().is_empty() {
            return false;
        }
        self.timing.set(owner);
        self.started.set(Some(Instant::now()));
        true
    }

    fn finish(&self) {
        let ticks = self
            .started
            .take()
            .map_or(0, |at| at.elapsed().as_nanos() as i64);
        let owner = self.timing.replace(0);
        let encounter = self.encounter.get();
        let mut addons = self.addons.borrow_mut();
        let Some(addon) = (owner as usize)
            .checked_sub(1)
            .and_then(|at| addons.get_mut(at))
        else {
            return;
        };
        addon.spent.add(ticks, encounter);
        let mut overall = self.overall.get();
        overall.add(ticks, encounter);
        self.overall.set(overall);
    }

    /// Hand the time since the last call to the records.
    fn settle(&self, records: &mut Records) {
        let tick = records.tick;
        for addon in self.addons.borrow_mut().iter_mut() {
            let spent = std::mem::take(&mut addon.spent);
            records.addon(&addon.name).charge(tick, spent);
        }
        records.overall.charge(tick, self.overall.take());
    }
}

/// A run being timed; it ends when dropped, so an unwind still closes it.
pub(crate) struct Run(Rc<Times>);

impl Drop for Run {
    fn drop(&mut self) {
        self.0.finish();
    }
}

/// Whose script or callback runs.
#[derive(Clone, Copy)]
pub(crate) enum Of {
    /// A frame's, by its id.
    Frame(u32),
    /// A texture's or a font string's, which count for their frame's.
    Region(RegionHandle),
    /// An object's of the layer's own, by the [`owner`] it was made with.
    Owner(Option<u32>),
}

/// Whom an object made now belongs to; `None` for nobody.
pub(super) fn owner(lua: &Lua) -> Option<u32> {
    let owner = lua.app_data_ref::<Rc<Times>>()?.owner();
    (owner != 0).then_some(owner)
}

/// Time a run until the answer is dropped; `None` when it is not one to time.
pub(crate) fn run(lua: &Lua, of: Of) -> Option<Run> {
    let times = lua.app_data_ref::<Rc<Times>>()?;
    let owner = match of {
        Of::Frame(id) => times.of_frame(id),
        Of::Region(rh) => {
            let model = lua.app_data_ref::<Model>()?;
            let frame = model.arena.region(rh)?.owner;
            times.of_frame(model.frame_to_id.get(&frame).copied()?)
        }
        Of::Owner(owner) => owner?,
    };
    times.begin(owner).then(|| Run(times.clone()))
}

/// An encounter starts or ends.
pub(super) fn encounter_changed(lua: &Lua, on: bool) {
    if let Some(times) = lua.app_data_ref::<Rc<Times>>() {
        times.encounter.set(on);
    }
}

/// The end of a frame's pass (`Tick`), `elapsed` seconds after the last.
pub(crate) fn frame(lua: &Lua, elapsed: f32) {
    let Some(times) = lua.app_data_ref::<Rc<Times>>() else {
        return;
    };
    session::with(lua, |records: &mut Records| {
        times.settle(records);
        records.frame(elapsed, times.encounter.get());
    });
}

/// Run `f` on the records with every finished run in them.
fn settled<R>(lua: &Lua, f: impl FnOnce(&Records) -> R) -> R {
    session::with(lua, |records: &mut Records| {
        if let Some(times) = lua.app_data_ref::<Rc<Times>>() {
            times.settle(records);
        }
        f(records)
    })
}

/// The metric argument (`Arg::Enum`): a number, or a string that reads as one, whose whole part is
/// 0 to 11.
fn metric_arg(lua: &Lua, v: Value, slot: usize, usage: &str) -> mlua::Result<u32> {
    is_number(lua, v)
        .map(f64::trunc)
        .filter(|n| (0.0..=f64::from(METRIC_MAX)).contains(n))
        .map(|n| n as u32)
        .ok_or_else(|| bad_argument(slot, None, None, usage))
}

const ADDON_USAGE: &str = "local result = C_AddOnProfiler.GetAddOnMetric(name, metric)";
const APPLICATION_USAGE: &str = "local result = C_AddOnProfiler.GetApplicationMetric(metric)";
const OVERALL_USAGE: &str = "local result = C_AddOnProfiler.GetOverallMetric(metric)";
const TOP_USAGE: &str = "local results = C_AddOnProfiler.GetTopKAddOnsForMetric(metric, k)";

/// Start the VM's profiler and install `C_AddOnProfiler`.
pub fn install(lua: &Lua) -> mlua::Result<()> {
    let times = Rc::new(Times::default());
    times.encounter.set(encounter::active(lua));
    if let Some(mut model) = lua.app_data_mut::<Model>() {
        model.addon_times = Some(times.clone());
    }
    lua.set_app_data(times);

    let api = lua.create_table()?;
    api.set("IsEnabled", lua.create_function(|_, ()| Ok(true))?)?;
    api.set(
        "GetTicksPerSecond",
        lua.create_function(|_, ()| Ok(TICKS_PER_SECOND))?,
    )?;
    api.set(
        "GetAddOnMetric",
        lua.create_function(|lua, (name, metric): (Value, Value)| {
            let Some(name) = optional_string(lua, &name) else {
                return Err(bad_argument(1, None, None, ADDON_USAGE));
            };
            let metric = metric_arg(lua, metric, 2, ADDON_USAGE)?;
            let name = name.split('\0').next().unwrap_or_default();
            Ok(settled(lua, |records| {
                let record = records.addons.iter().find(|(n, _)| n == name);
                record.map_or(0.0, |(_, r)| r.read(records.tick, metric))
            }))
        })?,
    )?;
    api.set(
        "GetApplicationMetric",
        lua.create_function(|lua, metric: Value| {
            let metric = metric_arg(lua, metric, 1, APPLICATION_USAGE)?;
            Ok(settled(lua, |r| r.application.read(r.tick, metric)))
        })?,
    )?;
    api.set(
        "GetOverallMetric",
        lua.create_function(|lua, metric: Value| {
            let metric = metric_arg(lua, metric, 1, OVERALL_USAGE)?;
            Ok(settled(lua, |r| r.overall.read(r.tick, metric)))
        })?,
    )?;
    api.set(
        "GetTopKAddOnsForMetric",
        lua.create_function(|lua, (metric, k): (Value, Value)| {
            let metric = metric_arg(lua, metric, 1, TOP_USAGE)?;
            if k.is_nil() {
                return Err(bad_argument(2, None, None, TOP_USAGE));
            }
            const RANGE: &str = "outside of expected range -2147483648 to 2147483647";
            let k = is_number(lua, k)
                .filter(|n| (f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(n))
                .ok_or_else(|| bad_argument(2, None, Some(RANGE), TOP_USAGE))?
                as i32;
            let mut rows: Vec<(String, f64)> = settled(lua, |records| {
                let read =
                    |(name, r): &(String, Record)| (name.clone(), r.read(records.tick, metric));
                records.addons.iter().map(read).collect()
            });
            // Largest first, equal ones in the order their records were made; a negative number
            // keeps them all.
            rows.sort_by(|a, b| b.1.total_cmp(&a.1));
            if let Ok(k) = usize::try_from(k) {
                rows.truncate(k);
            }
            let results = lua.create_table()?;
            for (i, (name, value)) in rows.into_iter().enumerate() {
                let row = lua.create_table()?;
                row.set("addOnName", name)?;
                row.set("metricValue", value)?;
                results.set(i + 1, row)?;
            }
            Ok(results)
        })?,
    )?;
    lua.globals().set("C_AddOnProfiler", api)
}

#[cfg(test)]
mod tests {
    use super::{ms, Addon, Record, Records, Spent, Times, RING};
    use crate::script::addon::AddonSecurity;

    const MS: i64 = 1_000_000;

    fn spent(ticks: i64) -> Spent {
        Spent {
            all: ticks,
            encounter: 0,
        }
    }

    #[test]
    fn a_record_keeps_the_last_sixty_frames_apart_from_the_session() {
        let mut r = Record::default();
        for tick in 0..100 {
            r.charge(tick, spent(MS));
            r.advance(tick, false);
        }
        // Slots 41 to 99 are whole, and the one frame 100 will take is empty.
        assert_eq!(r.recent, (RING as i64 - 1) * MS);
        assert_eq!(r.session, 100 * MS);
        assert_eq!(r.session_ticks, 101);
        assert!((r.read(100, 0) - 100.0 / 101.0).abs() < 1e-9);
        assert!((r.read(100, 1) - 59.0 / 60.0).abs() < 1e-9);
        assert_eq!(r.read(100, 3), 1.0);
        assert_eq!(r.read(100, 4), 1.0);
        // Every frame reached one millisecond, none five.
        assert_eq!(r.read(100, 5), 100.0);
        assert_eq!(r.read(100, 6), 0.0);
        // No encounter ran.
        assert_eq!(r.read(100, 2), 0.0);
        assert_eq!(r.encounter_ticks, 1);
    }

    #[test]
    fn a_long_frame_sets_the_peak_and_every_count_it_reached() {
        let mut r = Record::default();
        r.charge(0, spent(120 * MS));
        r.advance(0, true);
        r.charge(1, spent(2 * MS));
        r.advance(1, false);
        assert_eq!(r.read(2, 4), 120.0);
        assert_eq!(r.over, [2, 1, 1, 1, 1, 0, 0]);
        assert_eq!(r.read(2, 3), 2.0);
        assert_eq!(r.encounter_ticks, 2);
    }

    #[test]
    fn the_application_takes_the_whole_frame() {
        let mut records = Records::default();
        records.frame(0.016, true);
        records.frame(0.008, false);
        let app = &records.application;
        assert!((ms(app.session) - 24.0).abs() < 1e-3);
        assert!((ms(app.encounter) - 16.0).abs() < 1e-3);
        assert!((app.read(records.tick, 3) - 8.0).abs() < 1e-3);
        assert_eq!(records.overall.session, 0);
    }

    #[test]
    fn only_the_outermost_run_of_a_user_addon_is_timed() {
        let times = Times::default();
        times.enter("One", AddonSecurity::Insecure);
        times.stamp(5);
        // Nothing is timed while something loads.
        assert!(!times.begin(times.of_frame(5)));
        // A dependency loads inside: its objects are its own.
        times.enter("Two", AddonSecurity::Insecure);
        times.stamp(6);
        times.leave();
        times.enter("Signed", AddonSecurity::Secure);
        times.stamp(7);
        times.leave();
        times.enter("!!!classicapi", AddonSecurity::Insecure);
        times.stamp(8);
        times.leave();
        times.leave();
        let owners: Vec<u32> = (4..9).map(|id| times.of_frame(id)).collect();
        assert_eq!(owners, [0, 1, 2, 0, 0]);
        // Everyone who made something has a record, timed or not.
        let names: Vec<String> = {
            let addons = times.addons.borrow();
            addons.iter().map(|a: &Addon| a.name.clone()).collect()
        };
        assert_eq!(names, ["One", "Two", "Signed", "!!!classicapi"]);

        assert!(times.begin(times.of_frame(6)));
        // Inside it, another addon's script is the outer one's time, and what is made is its.
        assert!(!times.begin(times.of_frame(5)));
        times.stamp(9);
        times.finish();
        assert_eq!(times.of_frame(9), 2);
        times.stamp(10);
        assert_eq!(times.of_frame(10), 0);
        assert!(!times.begin(0));

        let mut records = Records::default();
        times.settle(&mut records);
        let names: Vec<&str> = records.addons.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, ["One", "Two", "Signed", "!!!classicapi"]);
        assert_eq!(records.addons[0].1.session, 0);
        assert_eq!(records.addons[1].1.session, records.overall.session);
        // Settled once: a second call adds nothing.
        let before = records.overall.session;
        times.settle(&mut records);
        assert_eq!(records.overall.session, before);
    }
}
