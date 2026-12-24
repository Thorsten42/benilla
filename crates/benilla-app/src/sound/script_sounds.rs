//! ClassicAPI's sound handles on the app side: the plays an addon started by id or by file, each
//! with the handle its call returned, opened by the kit player; `StopSound`'s stops; the handle
//! states the getters read at the call ([`ScriptSoundsLive`]); and `C_Sound.PlayVocalErrorSound`'s
//! row lookup.
//!
//! Follows ClassicAPI's `sound/Play.cpp`, `sound/VocalError.cpp`.

use std::collections::HashMap;

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use benilla_assets::WorldAssets;
use benilla_ui::script::live::LiveAsk;
use benilla_ui::script::pfui_host::sounds::{
    HandleState, Handled, HandledSource, SoundChannel, SoundHandleQuery, VocalErrorKitQuery,
};

use super::kit::{self, KitRef, PlayExtras, SoundCategory, SoundKits, Volume};
use super::vocal::VocalUiSounds;
use super::{mixer, SoundConfig, SoundOutput};

/// The handles the kit player has seen: every handle up to `drained` was opened or refused, and
/// `live` holds the ones still sounding with their own volume, refreshed each drain.
#[derive(Resource, Default)]
pub(crate) struct ScriptSounds {
    drained: u32,
    live: HashMap<u32, f32>,
}

impl ScriptSounds {
    /// The live set off the mixer's channels now.
    pub(super) fn refresh(&mut self, out: &SoundOutput) {
        self.live = out
            .channels
            .iter()
            .filter_map(|c| Some((c.script_handle?, c.own_volume())))
            .collect();
    }

    fn state(&self, handle: u32) -> HandleState {
        match self.live.get(&handle) {
            Some(&volume) => HandleState::Playing(volume),
            None if handle <= self.drained => HandleState::Over,
            None => HandleState::Queued,
        }
    }
}

/// Open one handled play, 2D, and tag its channel with the handle.
///
/// Deviation: a play on "Master" sounds under the sound slider, as the kit player has no
/// uncategorized voice; a kit on "Ambience" does too, as in the DLL, and a file on "Ambience"
/// takes the ambience slider.
pub(super) fn play(
    handled: &Handled,
    kits: &mut SoundKits,
    assets: &WorldAssets,
    out: &mut SoundOutput,
    config: &SoundConfig,
    handles: &mut ScriptSounds,
) {
    handles.drained = handles.drained.max(handled.handle);
    let before = out.channels.len();
    let result = match &handled.source {
        HandledSource::Kit(id) => kit::play_kit_ext(
            kits,
            assets,
            out,
            config,
            Vec3::ZERO,
            KitRef::Id(*id),
            None,
            match handled.channel {
                SoundChannel::Music => SoundCategory::Music,
                _ => SoundCategory::Sfx,
            },
            PlayExtras {
                no_duplicates: handled.no_duplicates,
                volume_mult: Volume(handled.volume.unwrap_or(1.0)),
                ..default()
            },
        )
        .map(|_| ()),
        HandledSource::File(path) => kit::play_file(
            kits,
            assets,
            out,
            config,
            path,
            match handled.channel {
                SoundChannel::Music => SoundCategory::Music,
                SoundChannel::Ambience => SoundCategory::Ambience,
                _ => SoundCategory::Sfx,
            },
        ),
    };
    if let Err(e) = result {
        debug!("sound(ui): {handled:?} — {e:#}");
    }
    if out.channels.len() > before {
        if let Some(channel) = out.channels.last_mut() {
            channel.script_handle = Some(handled.handle);
        }
    }
}

/// `Sound::Stop2`: fade out over `fade_secs`, or release at once below 0.1 s.
pub(super) fn stop(out: &mut SoundOutput, handle: u32, fade_secs: f32) {
    let tween = if fade_secs >= 0.1 {
        mixer::fade((fade_secs * 1000.0) as u64)
    } else {
        mixer::declick()
    };
    out.channels.retain_mut(|c| {
        if c.script_handle == Some(handle) {
            c.stop_with(tween);
            false
        } else {
            true
        }
    });
}

/// What the sound getters read at the call.
#[derive(SystemParam)]
pub(crate) struct ScriptSoundsLive<'w, 's> {
    handles: Option<Res<'w, ScriptSounds>>,
    vocal: Option<Res<'w, VocalUiSounds>>,
    objects: crate::net::Objects<'w, 's>,
}

impl crate::script_calls::live::LiveFamily for ScriptSoundsLive<'_, '_> {
    fn answer(&mut self, ask: &mut LiveAsk<'_>) -> bool {
        ask.answer(|q: &SoundHandleQuery| {
            Some(
                self.handles
                    .as_deref()
                    .map_or(HandleState::Over, |h| h.state(q.0)),
            )
        }) || ask.answer(|q: &VocalErrorKitQuery| Some(self.vocal_kit(q.0)))
    }
}

impl ScriptSoundsLive<'_, '_> {
    /// `SoundForError`: the first `VocalUISounds` row of the error and the player's race, its
    /// ordinary recording in the player's sex.
    ///
    /// Deviation: race and sex come from the player's descriptor, where the DLL reads the
    /// login-time globals, so nothing answers before the player is in the world.
    fn vocal_kit(&self, error: i32) -> Option<u32> {
        let bytes = self.objects.player_fields()?.unit_bytes_0()?;
        let (race, sex) = (bytes & 0xff, (bytes >> 16) & 0xff);
        if race == 0 {
            return None;
        }
        let row = self
            .vocal
            .as_deref()?
            .0
            .rows()
            .iter()
            .find(|row| i64::from(row.line) == i64::from(error) && row.race == race)?;
        row.normal_kit(u32::from(sex != 0))
    }
}
