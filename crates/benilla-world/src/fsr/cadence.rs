//! The frame-generation cadence: after a rendered frame the render thread presents once more.
//!
//! With frame generation on, every update still runs the game and renders the world, a *world
//! frame*. Its interface is drawn over the generated image, the one between the last real frame
//! and this one ([`super::framegen`]). Then, still on the render thread, the `Render` schedule
//! runs a second time with [`FsrHeld`] set and no extraction before it, a *held frame*: every
//! camera but the ones that present ([`PresentsHeldFrames`]) gets the empty [`HeldFrame`]
//! schedule, and the interface is drawn again from the same extracted data over the real frame
//! this world frame rendered. So two frames reach the screen for one that was rendered, generated
//! then real, the interface is never interpolated, and the game is not asked for anything twice:
//! the main world is already simulating the next frame while the held one is drawn.
//!
//! A held frame draws from the world frame's render phases, which only an extraction resets, so
//! the sets that build them stand down for it ([`HELD_SKIPS`], [`not_held`]): nothing is queued a
//! second time, and the frame costs the render thread the interface's draw and little more.
//!
//! The held frame is paced to the middle of the interval between two world frames
//! ([`held_spacing`]). A frame is held only once the history it interpolates from is valid: not
//! on the first frame after a reset (a resize, a new epoch, entering the world), and not while
//! something must see every frame's own pixels ([`FgBlocked`]) or a camera draws what a second
//! `Render` cannot repeat ([`BlocksHeldFrames`], the debug overlay).
//!
//! From tripleslash's benilla-bourbon, whose cadence also splits a pair over two browser
//! callbacks; this is its native half.

use bevy::core_pipeline::schedule::RootNonCameraView;
use bevy::ecs::schedule::ScheduleLabel;
use bevy::platform::time::Instant;
use bevy::prelude::*;
use bevy::render::camera::ExtractedCamera;
use bevy::render::extract_component::ExtractComponent;
use bevy::render::extract_resource::ExtractResource;
use bevy::render::view::screenshot::Screenshot;
use bevy::render::Render;
use bevy::window::PrimaryWindow;

use super::{FsrHeld, FsrView};

/// The `Render` sets a held frame skips. Each prepares or queues from the extraction, which a held
/// frame does not have a new one of: assets and meshes are prepared, pipelines specialized, and
/// the phases hold the world frame's items, sorted and batched. Run again they would queue every
/// sorted item a second time. The interface's own batching, `PrepareResources` proper, runs and
/// rewrites the same instances.
pub const HELD_SKIPS: [bevy::render::RenderSystems; 8] = {
    use bevy::render::RenderSystems as R;
    [
        R::PrepareAssets,
        R::PrepareMeshes,
        R::Specialize,
        R::Queue,
        R::PhaseSort,
        R::PrepareResourcesBatchPhases,
        R::PrepareResourcesWritePhaseBuffers,
        R::PrepareResourcesCollectPhaseBuffers,
    ]
};

/// The run condition of [`HELD_SKIPS`]: this `Render` is a world frame's.
pub(super) fn not_held(held: Res<FsrHeld>) -> bool {
    !held.0
}

/// The empty schedule a held frame gives every camera that does not present.
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct HeldFrame;

/// The render-world schedule after `Render` that presents the held frame ([`run_held_frame`]).
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct FgHeldRender;

/// A camera that still draws on a held frame: the interface's camera.
/// Extracted, since [`hold_cameras`] reads it in the render world.
#[derive(Component, Clone, Copy, Default, ExtractComponent)]
#[extract_app(bevy::render::RenderApp)]
pub struct PresentsHeldFrames;

/// A camera whose picture a held frame cannot repeat: while one is active no frame is held. The
/// debug overlay's: bevy_egui draws from a render entity it makes anew at every extraction, which
/// is gone by the second `Render`, where its own prepare step then fails.
#[derive(Component, Clone, Copy, Default)]
pub struct BlocksHeldFrames;

/// Whether frame generation is wanted; the app writes it. Off unless asked for.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub struct FrameGeneration(pub bool);

/// Frames that must render: a capture run, or anything else that reads every frame's pixels. The
/// app sets it; while set, no frame is held.
#[derive(Resource, Clone, Copy, Default, Debug)]
pub struct FgBlocked(pub bool);

/// Whether a held frame follows the world frame just extracted. Written by [`decide_holds`].
#[derive(Resource, Clone, Copy, Default, Debug, PartialEq, Eq, ExtractResource)]
#[extract_app(bevy::render::RenderApp)]
pub struct FgHolds(pub bool);

/// What the cadence sees each frame.
#[derive(Clone, Copy, Debug)]
pub struct FgInputs {
    pub wanted: bool,
    /// A world view with an upscaler exists.
    pub in_world: bool,
    pub blocked: bool,
    /// The window's physical size.
    pub window: UVec2,
    /// The upscaler's history epoch.
    pub epoch: u32,
}

/// The cadence's memory. Pure, so its rule is tested without an app.
#[derive(Resource, Clone, Copy, Debug, Default)]
pub struct FgCadence {
    /// World frames rendered since the history last reset.
    since_reset: u32,
    /// The window's physical size at the last world frame.
    window: UVec2,
    /// The upscaler's epoch at the last world frame.
    epoch: u32,
    /// The last verdict.
    holds: bool,
}

impl FgCadence {
    /// Whether a held frame follows this world frame. The FidelityFX SDK interpolates only from
    /// the second rendered frame of a history on, so a resize, a new epoch, leaving the world or
    /// switching off restarts the count, and the frame of the restart is followed by none.
    pub fn next(&mut self, i: FgInputs) -> bool {
        let reset = i.window != self.window || i.epoch != self.epoch || !i.wanted || !i.in_world;
        if reset {
            self.since_reset = 0;
        }
        self.since_reset = self.since_reset.saturating_add(1);
        self.window = i.window;
        self.epoch = i.epoch;
        self.holds = !reset && !i.blocked && self.since_reset >= 2;
        self.holds
    }

    /// Frames presented per update: two while a held frame follows, else one.
    pub fn presents_per_update(&self) -> u32 {
        1 + u32::from(self.holds)
    }
}

/// `Last`: decide whether the render thread presents a held frame after this update's world
/// frame, for the extraction that follows.
pub(super) fn decide_holds(
    wanted: Res<FrameGeneration>,
    blocked: Res<FgBlocked>,
    blockers: Query<&Camera, With<BlocksHeldFrames>>,
    screenshots: Query<(), With<Screenshot>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    views: Query<&FsrView>,
    mut cadence: ResMut<FgCadence>,
    mut holds: ResMut<FgHolds>,
) {
    let window = windows.iter().next().map_or(UVec2::ZERO, |w| {
        UVec2::new(w.physical_width(), w.physical_height())
    });
    let view = views.iter().find(|v| v.frame_generation);
    let next = cadence.next(FgInputs {
        wanted: wanted.0,
        in_world: view.is_some(),
        // A screenshot takes this frame's picture: it is to be the real frame, not a generated
        // one, so no held frame follows and the world frame presents what it rendered. Nor while
        // a camera draws what a second `Render` cannot repeat ([`BlocksHeldFrames`]).
        blocked: blocked.0
            || !screenshots.is_empty()
            || blockers.iter().any(|camera| camera.is_active),
        window,
        epoch: view.map_or(0, |v| v.epoch),
    });
    // Written on change only, so the extraction copies it on change only.
    if holds.0 != next {
        holds.0 = next;
    }
}

/// Render world, just before the cameras draw: on a held frame every camera that does not present
/// runs the empty [`HeldFrame`] schedule in place of its own, and so does every view that is no
/// camera's (a light's shadow map). The next extraction writes both again, so there is nothing to
/// restore.
pub(super) fn hold_cameras(
    held: Res<FsrHeld>,
    mut cameras: Query<&mut ExtractedCamera, Without<PresentsHeldFrames>>,
    mut auxiliary: Query<&mut RootNonCameraView>,
) {
    if !held.0 {
        return;
    }
    for mut camera in &mut cameras {
        camera.schedule = HeldFrame.intern();
    }
    for mut view in &mut auxiliary {
        view.0 = HeldFrame.intern();
    }
}

/// Frames presented since the frame journal last read it, held ones included; the journal counts
/// rendered frames itself, one per update.
pub static PRESENTED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// The intervals between presents since they were last taken ([`take_cadence`]): their count,
/// sum, sum of squares and the longest, in seconds, so evenness is read from numbers.
static CADENCE: std::sync::Mutex<(u32, f64, f64, f64)> = std::sync::Mutex::new((0, 0.0, 0.0, 0.0));

/// `(mean interval ms, coefficient of variation, longest interval ms)` of the presents since the
/// last call; `None` with fewer than two.
pub fn take_cadence() -> Option<(f64, f64, f64)> {
    let (n, sum, sq, max) = std::mem::take(
        &mut *CADENCE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner),
    );
    (n > 1).then(|| {
        let mean = sum / f64::from(n);
        let var = (sq / f64::from(n) - mean * mean).max(0.0);
        (mean * 1000.0, var.sqrt() / mean, max * 1000.0)
    })
}

/// The frame journal's row: the frames presented since its last row, and once there were three
/// the mean interval between two, the intervals' standard deviation and the longest one, in
/// milliseconds. Even pacing is a deviation near nothing; a held frame shown right after its
/// world frame is one near the mean.
pub fn take_presents() -> (u32, Option<(f64, f64, f64)>) {
    let presents = PRESENTED.swap(0, std::sync::atomic::Ordering::Relaxed);
    let intervals = take_cadence().map(|(mean, cv, longest)| (mean, cv * mean, longest));
    (presents, intervals)
}

/// The render thread's frame timings, for the held frame's pacing.
#[derive(Resource, Default)]
pub(super) struct FgPacing {
    /// When this world frame's `Render` began.
    world_start: Option<Instant>,
    /// World-frame `Render` start to start, smoothed, seconds: the rendered interval.
    interval: f32,
    /// One world frame's `Render`, smoothed, seconds.
    world_cost: f32,
    /// One held frame's `Render`, smoothed, seconds.
    held_cost: f32,
    /// Held frames drawn, for the debug line.
    held_frames: u32,
    /// When the last held frame's `Render` ended.
    held_end: Option<Instant>,
    /// When the extraction after it began ([`mark_extract`]).
    extract_start: Option<Instant>,
    /// How long the last held frame waited before it drew, seconds.
    waited: f32,
    /// The render thread's spare time in one interval, smoothed, seconds: what it idled before the
    /// main thread came to extract, plus what the held frame waited.
    slack: f32,
}

fn ease(old: f32, new: f32) -> f32 {
    if old == 0.0 {
        new
    } else {
        old * 0.9 + new * 0.1
    }
}

/// The share of the render thread's spare time a held frame may wait. Less than all of it, so
/// that some idle time is left to measure and a thread that has become the limit sees its wait
/// shrink by this factor each frame.
const SLACK_SHARE: f32 = 0.8;

/// How long after a world frame's present its held frame presents: half the interval between two
/// world frames, but waiting only inside the render thread's spare time (`slack`: what it would
/// have idled until the main thread's next extraction), so the wait never lengthens the interval
/// it is measured from, and never sooner than the held frame takes to draw. A render thread that
/// is the limit has no spare time and presents back to back.
pub fn held_spacing(interval: f32, slack: f32, held_cost: f32) -> f32 {
    let even = interval / 2.0;
    let room = held_cost + SLACK_SHARE * slack.max(0.0);
    even.min(room).max(held_cost)
}

/// What the render thread idles before the extraction begins although the main thread already
/// waited for it: the hand-over between the two threads. Measured at 0.4 to 0.6 ms; idle time up
/// to this is no spare time.
const HAND_OVER: f32 = 0.001;

/// The spare time of one interval, from what the render thread idled after its held frame until
/// the main thread came to extract and what that held frame had waited; smoothed fast, since the
/// wait follows it. The hand-over is taken off the idle time first: a wait does not shorten it,
/// so counted as spare it settled the wait at four times its length with the render thread the
/// limit, and each frame was that much longer.
fn spare(old: f32, idled: f32, waited: f32) -> f32 {
    (old + (idled - HAND_OVER).max(0.0) + waited) / 2.0
}

/// `ExtractSchedule`, in the render world on the main thread: the main thread has come for the
/// next frame. Until now the render thread idled.
pub(super) fn mark_extract(mut pacing: ResMut<FgPacing>) {
    pacing.extract_start = Some(Instant::now());
}

/// Render world, right after the frame was handed to the window: count the present and book the
/// time since the one before, for the journal.
pub(super) fn mark_present(mut last_present: Local<Option<Instant>>) {
    PRESENTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let now = Instant::now();
    if let Some(last) = last_present.replace(now) {
        let dt = now.duration_since(last).as_secs_f64();
        let mut c = CADENCE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        c.0 += 1;
        c.1 += dt;
        c.2 += dt * dt;
        c.3 = c.3.max(dt);
    }
}

/// Render world, first in `Render`: on a world frame book the interval since the last one.
pub(super) fn mark_render(held: Res<FsrHeld>, mut pacing: ResMut<FgPacing>) {
    if held.0 {
        return;
    }
    let now = Instant::now();
    if let Some(last) = pacing.world_start {
        let dt = now.duration_since(last).as_secs_f32().min(0.25);
        pacing.interval = ease(pacing.interval, dt);
    }
    pacing.world_start = Some(now);
    if let (Some(end), Some(extract)) = (pacing.held_end.take(), pacing.extract_start) {
        let idled = extract
            .saturating_duration_since(end)
            .as_secs_f32()
            .min(0.25);
        pacing.slack = spare(pacing.slack, idled, pacing.waited);
    }
}

/// The schedule after `Render` ([`FgHeldRender`]): the held frame after this world frame, a
/// `Render` with [`FsrHeld`] set and no extraction before it, so only the cameras that present
/// draw, over the real frame. It waits out [`held_spacing`] first.
pub(super) fn run_held_frame(world: &mut World) {
    if !world.resource::<FgHolds>().0 {
        return;
    }
    let now = Instant::now();
    let wait = {
        let mut pacing = world.resource_mut::<FgPacing>();
        let Some(start) = pacing.world_start else {
            return;
        };
        pacing.world_cost = ease(pacing.world_cost, now.duration_since(start).as_secs_f32());
        let wait = held_spacing(pacing.interval, pacing.slack, pacing.held_cost) - pacing.held_cost;
        pacing.waited = wait.max(0.0);
        wait
    };
    if wait > 0.0 {
        std::thread::sleep(std::time::Duration::from_secs_f32(wait));
    }
    world.resource_mut::<FsrHeld>().0 = true;
    let begun = Instant::now();
    world.run_schedule(Render);
    let cost = begun.elapsed().as_secs_f32();
    world.resource_mut::<FsrHeld>().0 = false;
    let mut pacing = world.resource_mut::<FgPacing>();
    pacing.held_cost = ease(pacing.held_cost, cost);
    pacing.held_end = Some(Instant::now());
    pacing.held_frames = pacing.held_frames.wrapping_add(1);
    if pacing.held_frames.is_multiple_of(256) {
        debug!(
            "frame generation: world frames {:.2} ms apart, a world frame's render {:.2} ms, a \
             held frame's {:.2} ms after a wait of {:.2} ms, spare {:.2} ms",
            pacing.interval * 1000.0,
            pacing.world_cost * 1000.0,
            pacing.held_cost * 1000.0,
            pacing.waited * 1000.0,
            pacing.slack * 1000.0
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(window: UVec2) -> FgInputs {
        FgInputs {
            wanted: true,
            in_world: true,
            blocked: false,
            window,
            epoch: 0,
        }
    }

    /// Once the history is valid each world frame is followed by a held one; a resize, a new
    /// epoch, a capture, leaving the world and switching off are followed by none.
    #[test]
    fn world_frames_are_followed_by_held_frames_once_the_history_is_valid() {
        let mut c = FgCadence::default();
        let w = UVec2::new(1600, 900);
        let seq: Vec<bool> = (0..5).map(|_| c.next(on(w))).collect();
        assert_eq!(seq, [false, true, true, true, true]);
        assert_eq!(c.presents_per_update(), 2);
        let resized = UVec2::new(1280, 720);
        assert!(!c.next(on(resized)));
        assert_eq!(c.presents_per_update(), 1);
        assert!(c.next(on(resized)));
        assert!(!c.next(FgInputs {
            epoch: 1,
            ..on(resized)
        }));
        assert!(c.next(FgInputs {
            epoch: 1,
            ..on(resized)
        }));
        let blocked = FgInputs {
            blocked: true,
            epoch: 1,
            ..on(resized)
        };
        assert!(!c.next(blocked));
        for off in [
            FgInputs {
                wanted: false,
                ..on(resized)
            },
            FgInputs {
                in_world: false,
                ..on(resized)
            },
        ] {
            assert!(!c.next(off));
            assert!(!c.next(off));
        }
    }

    /// The held frame presents at the middle of the interval where the render thread has the
    /// spare time; a thread with none presents back to back.
    #[test]
    fn held_spacing_stays_inside_the_spare_time() {
        // Main-bound: 16 ms frames, 10 ms spare: the even half.
        assert!((held_spacing(0.016, 0.010, 0.001) - 0.008).abs() < 1e-6);
        // A little spare time: the held frame's own cost and most of it.
        assert!((held_spacing(0.016, 0.002, 0.001) - 0.0026).abs() < 1e-6);
        // Render-bound: back to back.
        assert_eq!(held_spacing(0.011, 0.0, 0.001), 0.001);
    }

    /// One frame's loop as the two threads run it: the main thread needs `main` seconds a frame,
    /// the render thread `world` for a world frame, the wait, `held` for the held frame, and
    /// `extract` on both; the hand-over from the render thread to the extraction takes `hand`.
    /// Returns the interval and the wait once settled.
    fn settle(main: f32, world: f32, held: f32, extract: f32, hand: f32) -> (f32, f32) {
        let (mut interval, mut slack) = (main.max(world + held + extract), 0.0_f32);
        let mut wait = 0.0;
        for _ in 0..400 {
            wait = held_spacing(interval, slack, held) - held;
            let busy = world + wait + held;
            // The main thread comes to extract when it is done, or waits for the render thread.
            let idled = (main - extract - busy).max(hand);
            interval = busy + idled + extract;
            slack = spare(slack, idled, wait);
        }
        (interval, wait)
    }

    /// The wait uses only time the render thread would have idled: it never lengthens a frame,
    /// with the render thread the limit or the main thread, and whatever the extraction costs
    /// (the first rule, the interval less the world frame's render, counted the extraction as
    /// spare time and settled at twice the world frame's cost).
    #[test]
    fn the_wait_never_lengthens_the_frame() {
        // Render-bound: 5.5 ms world, 2.5 ms held, 1 ms extraction, a main thread of 5 ms.
        let (interval, wait) = settle(0.005, 0.0055, 0.0025, 0.001, 0.0);
        assert!((interval - 0.009).abs() < 1e-4, "{interval}");
        assert!(wait < 1e-4, "{wait}");
        // The same with half a millisecond of hand-over, as measured: the thread idles that long
        // whatever it waits, and it must not wait for it (it settled at 2 ms of wait).
        let (interval, wait) = settle(0.005, 0.0055, 0.0025, 0.001, 0.0005);
        assert!((interval - 0.0095).abs() < 1e-4, "{interval}");
        assert!(wait < 1e-4, "{wait}");
        // Main-bound: 12 ms of main thread; the held frame lands near the middle.
        let (interval, wait) = settle(0.012, 0.004, 0.001, 0.001, 0.0005);
        assert!((interval - 0.012).abs() < 1e-4, "{interval}");
        assert!(wait > 0.0035 && wait <= 0.005 + 1e-6, "{wait}");
        // Barely main-bound, 1.5 ms to spare: no frame gets longer, and the wait is short.
        let (interval, wait) = settle(0.008, 0.0045, 0.001, 0.001, 0.0005);
        assert!((interval - 0.008).abs() < 1e-4, "{interval}");
        assert!(wait < 0.0015, "{wait}");
    }
}
