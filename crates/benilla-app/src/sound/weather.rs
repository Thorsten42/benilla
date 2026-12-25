//! Weather sound: `SMSG_WEATHER.soundId` (a loop kit, 8533..8558, from vmangos
//! `Weather::GetSound`; 0 is clear) is an input to the one zone-ambience channel, not a loop of
//! its own. The selector `0x460bd0` returns the weather kit while the zonetext indoor bit
//! `[0xb06d44]` is clear (written 1 by the indoor area feeder `0x67e7d4`, 0 by the outdoor one
//! `0x67e919`) and the area's `AmbienceID` while set, each swap a 5.0 s crossfade (`0x460b00`):
//! rain is replaced indoors, not ducked. The packet's `grade` drives rendering only (`0x67baf0`).
//! The channel itself is `super::zone`'s.

use bevy::prelude::*;

use benilla_assets::WorldAssets;
use benilla_world::schedule::WorldStage;
use benilla_world::weather::{Thunderclap, WeatherMessage};

use super::kit::{self, SoundKits};
use super::{SoundConfig, SoundOutput};

/// The weather loop's SoundEntries kit from the last `SMSG_WEATHER`, 0 for clear skies.
#[derive(Resource, Default)]
pub(super) struct WeatherAmbience(pub(super) u32);

/// Track the wire's weather sound kit.
fn track_weather_kit(mut kit: ResMut<WeatherAmbience>, mut msgs: MessageReader<WeatherMessage>) {
    for m in msgs.read() {
        if kit.0 != m.sound_id {
            info!("weather sound kit {} (grade {:.2})", m.sound_id, m.grade);
            kit.0 = m.sound_id;
        }
    }
}

/// tortoise: the thunder's recordings, the game's own of the Blasted Lands' lightning.
const THUNDER: [&str; 4] = [
    r"Sound\Doodad\BlastedLandsLightningbolt01Stand-Bolt.wav",
    r"Sound\Doodad\BlastedLandsLightningbolt01Stand-Bolt1.wav",
    r"Sound\Doodad\BlastedLandsLightningbolt01Stand-Bolt2.wav",
    r"Sound\Doodad\BlastedLandsLightningbolt01Stand-Bolt3.wav",
];

/// tortoise: under a roof a thunder keeps this share of its loudness. The rain's loop is replaced
/// indoors by the room's own; a thunder is heard through the walls.
const INDOORS: f32 = 0.4;

/// tortoise: the strikes' thunders that arrived this frame, with the ambience's volume, muffled
/// when the player is `indoors` (the `thunder` CVar; without it no strike falls and nothing is
/// sent). The zone's ambience calls it: that system knows the room and holds the sound's output.
pub(super) fn play_thunder(
    claps: &mut MessageReader<Thunderclap>,
    kits: &mut SoundKits,
    assets: &WorldAssets,
    out: &mut SoundOutput,
    config: &SoundConfig,
    indoors: bool,
) {
    for clap in claps.read() {
        let path = THUNDER[usize::from(clap.variant) % THUNDER.len()];
        let loudness = clap.loudness * if indoors { INDOORS } else { 1.0 };
        match kit::play_file_on(
            kits,
            assets,
            out,
            config,
            path,
            kit::SoundCategory::Ambience,
            (kit::Bus::DEFAULT, loudness),
        ) {
            Ok(()) => debug!(
                "sound(thunder): {path} at {loudness:.2}{}",
                if indoors { ", indoors" } else { "" }
            ),
            Err(e) => debug!("sound(thunder): {path}: {e:#}"),
        }
    }
}

/// Registration hook for [`super::SoundPlugin`].
pub(super) fn plugin(app: &mut App) {
    app.init_resource::<WeatherAmbience>()
        .add_systems(Update, track_weather_kit.in_set(WorldStage::Present));
}
