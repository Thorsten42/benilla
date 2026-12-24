//! ClassicAPI's frame-rate caps (`gx/MaxFps.cpp`, after the 3.80.2 Classic client): `useMaxFPS`
//! / `maxFPS` in the foreground, `useMaxFPSBk` / `maxFPSBk` in the background, the chosen cap
//! never below 8 and none when its switch is off. The wait runs at the head of the frame, before
//! the clock step (3.80.2's limiter ahead of its frame-time step), so the world and the interface
//! advance by the real frame time: sleep to the deadline, then move the deadline on by one
//! interval so the rate does not drift; a frame past its deadline starts a new one.
//! Follows ClassicAPI's `gx/MaxFps.cpp` and `gx/MaxFpsLoading.cpp`.

// Deviation: `maxFPSLoading` (`gx/MaxFpsLoading.cpp`) spaces out the loading screen's repaints
// during a synchronous load; benilla's loads repaint nothing in between (the interface's load
// holds one frame, the world streams on its own clock), so the CVar is stored and nothing reads it.

use std::time::{Duration, Instant};

use benilla_ui::script::UiScript;
use bevy::prelude::*;
use bevy::window::PrimaryWindow;

/// 3.80.2's floor of the chosen cap.
const MIN_FPS: u32 = 8;

/// The cap the interval was computed for, the interval, and the next deadline.
#[derive(Default)]
struct Pace {
    cap: Option<u32>,
    interval: Duration,
    deadline: Option<Instant>,
}

/// The cap for this frame: the foreground pair while the window has the focus, else the
/// background pair; `None` when that pair's switch is off.
fn cap(script: &UiScript, foreground: bool) -> Option<u32> {
    let int = |name: &str| {
        script
            .cvar(name)
            .and_then(|v| v.trim().parse::<f64>().ok())
            .map_or(0, |v| v as i64)
    };
    let (switch, value) = if foreground {
        ("useMaxFPS", "maxFPS")
    } else {
        ("useMaxFPSBk", "maxFPSBk")
    };
    (int(switch) != 0).then(|| {
        // Unsigned like 3.80.2's: a negative value reads as no cap at all.
        let v = int(value);
        if v < 0 {
            u32::MAX
        } else {
            (v as u32).max(MIN_FPS)
        }
    })
}

fn limit(
    script: Option<NonSend<UiScript>>,
    window: Query<&Window, With<PrimaryWindow>>,
    mut pace: Local<Pace>,
) {
    let Some(script) = script else { return };
    let foreground = window.single().map_or(true, |w| w.focused);
    let cap = cap(&script, foreground);
    if cap != pace.cap {
        pace.cap = cap;
        pace.interval = cap.map_or(Duration::ZERO, |c| Duration::from_secs(1) / c);
        pace.deadline = Some(Instant::now() + pace.interval);
    }
    if pace.interval.is_zero() {
        return;
    }
    let now = Instant::now();
    match pace.deadline {
        Some(deadline) if now < deadline => {
            sleep_until(deadline);
            pace.deadline = Some(deadline + pace.interval);
        }
        _ => pace.deadline = Some(now + pace.interval),
    }
}

/// 3.80.2's wait: sleep a millisecond short of the deadline, then spin to it.
fn sleep_until(deadline: Instant) {
    let left = deadline.saturating_duration_since(Instant::now());
    if left > Duration::from_millis(1) {
        std::thread::sleep(left - Duration::from_millis(1));
    }
    while Instant::now() < deadline {
        std::hint::spin_loop();
    }
}

pub(super) fn register(app: &mut App) {
    app.add_systems(First, limit.before(bevy::time::TimeSystems));
}
