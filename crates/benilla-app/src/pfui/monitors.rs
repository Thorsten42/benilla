//! The host half of ClassicAPI's monitor list
//! ([`benilla_ui::script::pfui_host::monitors`]): the windowing system's monitors at the call,
//! each with its desktop size in physical pixels, its primary flag and its name.
// Deviation: the monitors are listed left to right, then top to bottom, by their desktop position,
// where the DLL takes `EnumDisplayMonitors`' order: bevy's monitor entities keep no enumeration
// order.
// Deviation: where the windowing system names no primary monitor, the first one listed is flagged
// primary, because index 1 is always the primary monitor on Windows and Wayland names none.

use benilla_ui::script::pfui_host::monitors::{MonitorRecord, MonitorsQuery};
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use bevy::window::{Monitor, PrimaryMonitor};

#[derive(SystemParam)]
pub(crate) struct MonitorsLive<'w, 's> {
    monitors: Query<'w, 's, (&'static Monitor, Has<PrimaryMonitor>)>,
}

impl MonitorsLive<'_, '_> {
    fn records(&self) -> Vec<MonitorRecord> {
        let mut monitors: Vec<_> = self.monitors.iter().collect();
        monitors.sort_by(|(a, _), (b, _)| {
            (a.physical_position.x, a.physical_position.y, &a.name).cmp(&(
                b.physical_position.x,
                b.physical_position.y,
                &b.name,
            ))
        });
        let unnamed = !monitors.iter().any(|(_, primary)| *primary);
        monitors
            .into_iter()
            .enumerate()
            .map(|(at, (monitor, primary))| MonitorRecord {
                width: monitor.physical_width,
                height: monitor.physical_height,
                primary: primary || (unnamed && at == 0),
                name: monitor.name.clone().unwrap_or_default(),
            })
            .collect()
    }
}

impl crate::script_calls::live::LiveFamily for MonitorsLive<'_, '_> {
    fn answer(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(|_: &MonitorsQuery| Some(self.records()))
    }
}

#[cfg(test)]
mod tests {
    use bevy::prelude::*;
    use bevy::window::{Monitor, PrimaryMonitor};

    fn monitor(name: Option<&str>, x: i32, width: u32, height: u32) -> Monitor {
        Monitor {
            name: name.map(str::to_string),
            physical_height: height,
            physical_width: width,
            physical_position: IVec2::new(x, 0),
            refresh_rate_millihertz: None,
            scale_factor: 1.0,
            video_modes: Vec::new(),
        }
    }

    /// With no monitor named primary, as Wayland names none, the first listed is the primary.
    #[test]
    fn the_first_monitor_stands_in_for_an_unnamed_primary() {
        let (mut app, _rx) = crate::pfui::test_support::fixture();
        app.world_mut()
            .spawn(monitor(Some("HDMI-A-1"), 2880, 1920, 1080));
        app.world_mut().spawn(monitor(Some("eDP-1"), 0, 2880, 1800));
        crate::pfui::test_support::run(
            &mut app,
            "assert(GetMonitorCount() == 3)
             assert(select(2, GetMonitorName(1)) == true)
             local name, primary = GetMonitorName(2)
             assert(name == 'eDP-1' and primary == true)
             name, primary = GetMonitorName(3)
             assert(name == 'HDMI-A-1' and primary == false)
             assert(math.abs(GetMonitorAspectRatio() - 1.6) < 1e-6)",
        );
    }

    /// The live list: slot 1 the primary's copy with no name, the monitors from 2 left to right.
    #[test]
    fn the_monitor_getters_read_the_windowing_systems_monitors() {
        let (mut app, _rx) = crate::pfui::test_support::fixture();
        app.world_mut()
            .spawn((monitor(Some("eDP-1"), 0, 2880, 1800), PrimaryMonitor));
        app.world_mut()
            .spawn(monitor(Some("HDMI-A-1"), -1920, 1920, 1080));
        crate::pfui::test_support::run(
            &mut app,
            "assert(GetMonitorCount() == 3)
             local name, primary = GetMonitorName(1)
             assert(name == nil and primary == true)
             name, primary = GetMonitorName(2)
             assert(name == 'HDMI-A-1' and primary == false)
             name, primary = GetMonitorName(3)
             assert(name == 'eDP-1' and primary == true)
             assert(GetMonitorName(4) == nil and select(2, GetMonitorName(4)) == false)
             assert(math.abs(GetMonitorAspectRatio() - 1.6) < 1e-6)
             assert(math.abs(GetMonitorAspectRatio(2) - 16 / 9) < 1e-6)
             assert(GetMonitorAspectRatio(0) == 1)",
        );
    }
}
