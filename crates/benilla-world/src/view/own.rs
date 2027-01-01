//! tortoise: the fork's own settings of the view, in one table: each row is a CVar, the
//! variable that sets it for a session, the value at which it is the reference, and what it may
//! hold. [`ViewDistance`] holds them as [`OwnView`] and reads through to its fields, so a reader
//! writes `view.mist` as it writes `view.farclip`; the client's settings code takes a write by
//! the CVar's name ([`OwnView::write`]) and knows none of them itself.
//!
//! A new setting is a field here and a row in [`SETTINGS`], and its words for the player in the
//! app's `cvars::far`.

use super::ViewDistance;

/// The fork's own settings. Every one is the reference at its [`Setting::classic`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OwnView {
    /// The `cliffDetail` CVar: steep terrain takes its textures from the side (`terrain.wesl`),
    /// where the reference lays them straight down.
    pub cliff_detail: bool,
    /// The `lightTable` CVar: a player's own light tables light the world
    /// (`crate::lighting::OwnLightTables`), where there are any.
    pub light_table: bool,
    /// The `thunder` CVar: heavy rain strikes lightning and thunders (`crate::weather::Thunder`);
    /// the reference's rain never does.
    pub thunder: bool,
    /// The `cloudBanks` CVar: seas of cloud lie round the highest peaks (`crate::cloud_banks`).
    pub cloud_banks: bool,
    /// The `horizonDistance` CVar, how far lit and coloured terrain is drawn past `farclip`
    /// (`crate::far_view`), yards; 0, the reference, draws the flat `.wdl` hull there.
    pub horizon: f32,
    /// The `mistDensity` CVar, how thick the mist lies (`crate::mist`); 0, the reference, keeps
    /// its fog by distance.
    pub mist: f32,
    /// The `fogDrift` CVar, how much the mist's banks count (`benilla_farview::drift`); 0 lays
    /// the mist evenly and still. Without mist it changes nothing.
    pub drift: f32,
    /// The `fogDriftSpeed` CVar, how fast the mist's banks and small clouds travel against their
    /// own pace, from a quarter of it to four times; 1 is their own.
    pub drift_speed: f32,
    /// The `fogPatches` CVar, how much the mist's small clouds and the windows between them count
    /// (`benilla_farview::drift::octaves`); 0 leaves the banks alone.
    pub patches: f32,
    /// The `lampLight` CVar, how bright lamps, torches and lit windows light what is round them
    /// (`crate::lighting::LampTable`); 0, the reference, lights nothing.
    pub lamp_light: f32,
    /// The `grassWind` CVar, how far the wind lays the ground cover over (`crate::breeze`); 0,
    /// the reference, moves nothing.
    pub grass_wind: f32,
    /// The `sunShafts` CVar, how strong the sun's beams fall past what stands before it
    /// (`crate::sun_shafts`); 0, the reference, draws none.
    pub sun_shafts: f32,
    /// The `waterDetail` CVar, how much of the waves, the sky's mirror image and the sun's glitter
    /// the map's water shows (`liquid.wesl`); 0, the reference, shows none.
    pub water_detail: f32,
    /// The `waterReflections` CVar, where the water's mirror image comes from
    /// (`crate::water_mirror`): 0 what the picture shows already, 1 the world drawn a second time
    /// from under the water at half the picture's size each way, 2 at its full size. Without
    /// `waterDetail` it changes nothing.
    pub reflections: f32,
    /// The `drawnShadows` CVar, how much throws a drawn shadow and how far from the eye, in steps
    /// (`crate::shades`), the last of them asked of the world with rays; 0, the reference, draws
    /// none.
    pub shadows: f32,
    /// The `FoV` CVar, the camera's field-of-view parameter `[cam+0x40]` in radians
    /// ([`super::CAM_FOV`], π/2, is the reference's); a wider one shows more at the picture's
    /// sides and top, as SuperWoW's CVar of the same name and vanilla-tweaks' widescreen patch do.
    pub fov: f32,
}

/// What a setting may hold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Holds {
    /// On or off. Its variable arms it with `1`.
    Switch,
    /// On or off, and its variable arms it by being set at all: it names a folder.
    SwitchByName,
    /// A number held to these bounds; one that is no number is the reference's.
    Within(f32, f32),
    /// 0 or less for off, anything else held to these bounds.
    OffOrWithin(f32, f32),
}

/// One of the fork's own settings.
pub struct Setting {
    /// The CVar, as the console spells it.
    pub cvar: &'static str,
    /// The variable that sets it for a session.
    pub env: &'static str,
    /// Its value on a fresh install; for all but the mist's three shares, which change nothing
    /// without mist, the value at which the client is the reference.
    pub classic: f32,
    pub holds: Holds,
    get: fn(&OwnView) -> f32,
    put: fn(&mut OwnView, f32),
}

macro_rules! switch {
    ($cvar:literal, $env:literal, $holds:ident, $field:ident) => {
        Setting {
            cvar: $cvar,
            env: $env,
            classic: 0.0,
            holds: Holds::$holds,
            get: |own| f32::from(u8::from(own.$field)),
            put: |own, v| own.$field = v != 0.0,
        }
    };
}

macro_rules! amount {
    ($cvar:literal, $env:literal, $classic:literal, $holds:expr, $field:ident) => {
        Setting {
            cvar: $cvar,
            env: $env,
            classic: $classic,
            holds: $holds,
            get: |own| own.$field,
            put: |own, v| own.$field = v,
        }
    };
}

/// The table, in the order the settings came.
pub const SETTINGS: &[Setting] = &[
    switch!("cliffDetail", "WOW_CLIFF_DETAIL", Switch, cliff_detail),
    switch!("lightTable", "WOW_LIGHT_TABLE", SwitchByName, light_table),
    switch!("thunder", "WOW_THUNDER", Switch, thunder),
    switch!("cloudBanks", "WOW_CLOUDS", Switch, cloud_banks),
    amount!(
        "horizonDistance",
        "WOW_HORIZON_DISTANCE",
        0.0,
        Holds::OffOrWithin(1000.0, 8000.0),
        horizon
    ),
    amount!(
        "mistDensity",
        "WOW_MIST_DENSITY",
        0.0,
        Holds::Within(0.0, 2.0),
        mist
    ),
    amount!(
        "fogDrift",
        "WOW_MIST_DRIFT",
        1.0,
        Holds::Within(0.0, 1.0),
        drift
    ),
    amount!(
        "fogDriftSpeed",
        "WOW_MIST_SPEED",
        1.0,
        Holds::Within(0.25, 4.0),
        drift_speed
    ),
    amount!(
        "fogPatches",
        "WOW_MIST_PATCHES",
        1.0,
        Holds::Within(0.0, 2.0),
        patches
    ),
    amount!(
        "lampLight",
        "WOW_LAMP_LIGHT",
        0.0,
        Holds::Within(0.0, 2.0),
        lamp_light
    ),
    amount!(
        "grassWind",
        "WOW_GRASS_WIND",
        0.0,
        Holds::Within(0.0, 2.0),
        grass_wind
    ),
    amount!(
        "sunShafts",
        "WOW_SUN_SHAFTS",
        0.0,
        Holds::Within(0.0, 2.0),
        sun_shafts
    ),
    amount!(
        "waterDetail",
        "WOW_WATER_DETAIL",
        0.0,
        Holds::Within(0.0, 2.0),
        water_detail
    ),
    amount!(
        "waterReflections",
        "WOW_WATER_REFLECTIONS",
        0.0,
        Holds::Within(0.0, 2.0),
        reflections
    ),
    amount!(
        "drawnShadows",
        "WOW_SHADOWS",
        0.0,
        Holds::Within(0.0, 5.0),
        shadows
    ),
    amount!(
        "FoV",
        "WOW_FOV",
        1.5707964,
        Holds::Within(0.1, std::f32::consts::PI),
        fov
    ),
];

impl Setting {
    /// The value a write of `v` leaves it at; a switch goes by `flag`, the written value read as
    /// a whole number and found not 0, as the reference reads its own switches.
    fn held(&self, v: f32, flag: bool) -> f32 {
        match self.holds {
            Holds::Switch | Holds::SwitchByName => f32::from(u8::from(flag)),
            Holds::Within(low, high) if v.is_finite() => v.clamp(low, high),
            Holds::Within(..) => self.classic,
            Holds::OffOrWithin(low, high) if v > 0.0 => v.clamp(low, high),
            Holds::OffOrWithin(..) => 0.0,
        }
    }

    /// Its value in `own`: a switch's as 0 or 1.
    pub fn of(&self, own: &OwnView) -> f32 {
        (self.get)(own)
    }

    /// Its value in `own` as its CVar holds it.
    pub fn text(&self, own: &OwnView) -> String {
        match self.holds {
            Holds::Switch | Holds::SwitchByName => {
                if self.of(own) != 0.0 { "1" } else { "0" }.to_string()
            }
            Holds::Within(..) | Holds::OffOrWithin(..) => self.of(own).to_string(),
        }
    }

    /// What its variable sets it to for the session, where the variable is set and says so.
    fn of_session(&self) -> Option<f32> {
        match self.holds {
            Holds::SwitchByName => std::env::var_os(self.env).map(|_| 1.0),
            Holds::Switch => Some(f32::from(u8::from(std::env::var(self.env).ok()? == "1"))),
            Holds::Within(..) | Holds::OffOrWithin(..) => {
                std::env::var(self.env).ok()?.parse::<f32>().ok()
            }
        }
    }
}

/// The setting of the CVar `name`, whatever its case.
pub fn setting(name: &str) -> Option<&'static Setting> {
    SETTINGS.iter().find(|s| s.cvar.eq_ignore_ascii_case(name))
}

impl OwnView {
    /// Every setting at its [`Setting::classic`].
    pub fn classic() -> Self {
        let mut own = Self {
            cliff_detail: false,
            light_table: false,
            thunder: false,
            cloud_banks: false,
            horizon: 0.0,
            mist: 0.0,
            drift: 0.0,
            drift_speed: 0.0,
            patches: 0.0,
            lamp_light: 0.0,
            grass_wind: 0.0,
            sun_shafts: 0.0,
            water_detail: 0.0,
            reflections: 0.0,
            shadows: 0.0,
            fov: 0.0,
        };
        for setting in SETTINGS {
            (setting.put)(&mut own, setting.classic);
        }
        own
    }

    /// [`Self::classic`] with what the session's variables set.
    pub fn of_session() -> Self {
        let mut own = Self::classic();
        for setting in SETTINGS {
            if let Some(v) = setting.of_session() {
                (setting.put)(&mut own, setting.held(v, v != 0.0));
            }
        }
        own
    }

    /// Takes a write to the CVar `name`, whatever its case, held to what the setting may hold:
    /// `v` is the written number and `flag` the written value as the record's integer, not 0.
    /// False for a name that is none of these.
    pub fn write(&mut self, name: &str, v: f32, flag: bool) -> bool {
        let Some(setting) = setting(name) else {
            return false;
        };
        (setting.put)(self, setting.held(v, flag));
        true
    }
}

impl std::ops::Deref for ViewDistance {
    type Target = OwnView;
    fn deref(&self) -> &OwnView {
        &self.own
    }
}

impl std::ops::DerefMut for ViewDistance {
    fn deref_mut(&mut self) -> &mut OwnView {
        &mut self.own
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh install is the reference: every switch off, every strength 0, and the mist's
    /// three shares whole, which count for nothing without mist.
    #[test]
    fn a_fresh_install_is_the_reference() {
        let own = OwnView::classic();
        assert!(!(own.cliff_detail || own.light_table || own.thunder || own.cloud_banks));
        assert_eq!(
            (own.horizon, own.mist, own.lamp_light, own.grass_wind),
            (0.0, 0.0, 0.0, 0.0)
        );
        assert_eq!(
            (own.sun_shafts, own.water_detail, own.reflections),
            (0.0, 0.0, 0.0)
        );
        assert_eq!(own.shadows, 0.0);
        assert_eq!(own.fov, super::super::CAM_FOV);
        assert_eq!((own.drift, own.drift_speed, own.patches), (1.0, 1.0, 1.0));
        // No two rows share a CVar or a variable, and each is at its own classic.
        for (i, a) in SETTINGS.iter().enumerate() {
            assert_eq!(a.of(&own), a.classic, "{}", a.cvar);
            assert_eq!(a.held(a.classic, a.classic != 0.0), a.classic, "{}", a.cvar);
            for b in &SETTINGS[i + 1..] {
                assert!(!a.cvar.eq_ignore_ascii_case(b.cvar) && a.env != b.env);
            }
        }
    }

    /// A write is held to what its setting may hold, by the CVar's name in any case.
    #[test]
    fn a_write_is_held_to_its_range() {
        let mut own = OwnView::classic();
        assert!(own.write("horizonDistance", 6000.0, 6000.0 != 0.0));
        assert_eq!(own.horizon, 6000.0);
        assert!(own.write("horizondistance", 20000.0, 20000.0 != 0.0));
        assert_eq!(own.horizon, 8000.0);
        own.write("horizonDistance", 300.0, 300.0 != 0.0);
        assert_eq!(own.horizon, 1000.0);
        own.write("horizonDistance", 0.0, 0.0 != 0.0);
        assert_eq!(own.horizon, 0.0);
        own.write("horizonDistance", f32::NAN, true);
        assert_eq!(own.horizon, 0.0);
        own.write("MISTDENSITY", 7.0, 7.0 != 0.0);
        assert_eq!(own.mist, 2.0);
        own.write("mistDensity", -1.0, -1.0 != 0.0);
        assert_eq!(own.mist, 0.0);
        own.write("fogDriftSpeed", 0.0, 0.0 != 0.0);
        assert_eq!(own.drift_speed, 0.25);
        own.write("fogDriftSpeed", f32::INFINITY, true);
        assert_eq!(own.drift_speed, 1.0);
        own.write("fogDrift", f32::NAN, true);
        assert_eq!(own.drift, 1.0);
        own.write("lampLight", 9.0, 9.0 != 0.0);
        assert_eq!(own.lamp_light, 2.0);
        assert!(own.write("Thunder", 1.0, 1.0 != 0.0) && own.thunder);
        assert!(own.write("thunder", 0.0, 0.0 != 0.0) && !own.thunder);
        // A switch goes by the flag: "0.5" is the whole number 0.
        assert!(own.write("thunder", 0.5, false) && !own.thunder);
        assert!(!own.write("farclip", 1.0, true));
        let thunder = setting("thunder").expect("row");
        assert_eq!(thunder.text(&own), "0");
        let mist = setting("MISTDENSITY").expect("row");
        own.write("mistDensity", 1.25, 1.25 != 0.0);
        assert_eq!(mist.text(&own), "1.25");
    }
}
