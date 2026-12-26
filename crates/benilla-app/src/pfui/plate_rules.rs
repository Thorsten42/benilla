//! ClassicAPI's nameplate CVars on the plate gate and the plate's look: `nameplate/Filter.cpp`
//! (which units get a plate, by side and kind), `frame/Alpha.cpp` (the alphas the plate's fade
//! writes) and `nameplate/NameColor.cpp` (a friendly player's resting name in its class colour).
//! The soft driver reads the CVars once a frame ([`PlateRules::read`]) and publishes them on
//! [`super::soft_target::SoftView`], which the frame's gate and the packets' gate read.
//!
//! Follows ClassicAPI's `nameplate/Filter.cpp`, `nameplate/NameColor.cpp` and `frame/Alpha.cpp`.

use benilla_protocol::ObjectFields as Fields;
use benilla_ui::mlua;
use benilla_ui::script::pfui_host::soft_targets::SoftPicks;
use benilla_ui::script::UiScript;

use super::plate_stacking::StackRules;
use crate::net::ObjectStore;
use crate::vplates::gate::Judge;
use crate::vplates::CREATURE_TYPE_TOTEM;

/// `Script_UnitIsFriend`'s line (`0x005169d7`): reaction 4 or above is friendly.
const REACTION_FRIENDLY: u8 = 4;

/// The class file tokens by class id, the keys of `RAID_CLASS_COLORS`.
const CLASS_TOKENS: [(u8, &str); 9] = [
    (1, "WARRIOR"),
    (2, "PALADIN"),
    (3, "HUNTER"),
    (4, "ROGUE"),
    (5, "PRIEST"),
    (7, "SHAMAN"),
    (8, "MAGE"),
    (9, "WARLOCK"),
    (11, "DRUID"),
];

/// The plate CVars as one frame reads them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlateRules {
    friendly_npcs: bool,
    friendly_players: bool,
    enemy_pets: bool,
    enemy_guardians: bool,
    enemy_totems: bool,
    friendly_player_pets: bool,
    friendly_player_guardians: bool,
    friendly_player_totems: bool,
    /// The soft friend while `SoftTargetNameplateFriend` is on, the soft interact unit while
    /// `SoftTargetNameplateInteract` is: they keep their plate past the friendly switches.
    soft_friend: Option<u64>,
    soft_interact: Option<u64>,
    /// The soft enemy while `SoftTargetNameplateEnemy` is on: it keeps its plate while the enemy
    /// plates are off.
    soft_enemy: Option<u64>,
    stacking: StackRules,
    /// `nameplateNotSelectedAlpha` as a byte; `None` while it holds its default.
    dim: Option<u8>,
    /// `nameplateSelectedAlpha` as a byte.
    selected: u8,
    /// `nameplateUseClassColorForFriendlyPlayerUnitNames`, with `RAID_CLASS_COLORS` by class id.
    class_names: bool,
    class_colours: [Option<[u8; 4]>; 12],
}

impl Default for PlateRules {
    /// The CVars' defaults: every plate as 1.12 shows it.
    fn default() -> Self {
        Self {
            friendly_npcs: true,
            friendly_players: true,
            enemy_pets: true,
            enemy_guardians: true,
            enemy_totems: true,
            friendly_player_pets: true,
            friendly_player_guardians: true,
            friendly_player_totems: false,
            soft_friend: None,
            soft_interact: None,
            soft_enemy: None,
            stacking: StackRules::default(),
            dim: None,
            selected: 255,
            class_names: false,
            class_colours: [None; 12],
        }
    }
}

/// A 0-to-1 CVar as a byte, truncating (`CVarByte`).
fn byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0) as u8
}

/// The kinds a player's unit has (`KindOf`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Pet,
    Guardian,
    Totem,
}

impl PlateRules {
    /// The rules off the VM's CVars, with the frame's soft units.
    pub(crate) fn read(script: &UiScript, picks: Option<SoftPicks>) -> Self {
        let text = |name: &str| script.cvar(name);
        let num = |name: &str, default: f32| {
            text(name)
                .and_then(|v| v.trim().parse::<f32>().ok())
                .unwrap_or(default)
        };
        // A switch reads as on until its CVar is registered (`GetInt(cvar, 1)`).
        let on = |name: &str| num(name, 1.0) as i32 != 0;
        let class_names = num("nameplateUseClassColorForFriendlyPlayerUnitNames", 0.0) as i32 != 0;
        let mut class_colours = [None; 12];
        if class_names {
            class_colours = raid_class_colours(script);
        }
        // Deviation: the layer keeps the base's dimmed plate (178, see `crate::vplates`) while
        // `nameplateNotSelectedAlpha` holds its default 0.5, where the DLL's 0.5 gives the
        // reference's 0x7F.
        let dim = text("nameplateNotSelectedAlpha")
            .and_then(|v| v.trim().parse::<f32>().ok())
            .filter(|v| (v - 0.5).abs() > f32::EPSILON)
            .map(byte);
        Self {
            friendly_npcs: on("nameplateShowFriendlyNpcs"),
            friendly_players: on("nameplateShowFriendlyPlayers"),
            enemy_pets: on("nameplateShowEnemyPets"),
            enemy_guardians: on("nameplateShowEnemyGuardians"),
            enemy_totems: on("nameplateShowEnemyTotems"),
            friendly_player_pets: on("nameplateShowFriendlyPlayerPets"),
            friendly_player_guardians: on("nameplateShowFriendlyPlayerGuardians"),
            friendly_player_totems: num("nameplateShowFriendlyPlayerTotems", 0.0) as i32 != 0,
            soft_friend: picks
                .and_then(|p| p.friend)
                .filter(|_| num("SoftTargetNameplateFriend", 0.0) as i32 != 0),
            soft_interact: picks
                .and_then(|p| p.interact)
                .filter(|_| num("SoftTargetNameplateInteract", 0.0) as i32 != 0),
            soft_enemy: picks
                .and_then(|p| p.enemy)
                .filter(|_| num("SoftTargetNameplateEnemy", 0.0) as i32 != 0),
            stacking: StackRules::read(script),
            dim,
            selected: byte(num("nameplateSelectedAlpha", 1.0)),
            class_names,
            class_colours,
        }
    }

    /// The alpha the plate's fade writes, `base` being 1.12's: full (the target's, or every
    /// plate's with no target) is `nameplateSelectedAlpha`, the dimmed one
    /// `nameplateNotSelectedAlpha`.
    pub(crate) fn alpha(&self, base: u8) -> u8 {
        if base == 255 {
            self.selected
        } else {
            self.dim.unwrap_or(base)
        }
    }

    /// `SoftEnemyForced`: the gate runs for `guid` as with the enemy plates on, so its other rules
    /// still decide.
    pub(crate) fn forces_enemy(&self, guid: u64) -> bool {
        self.soft_enemy == Some(guid)
    }

    /// Which plates stack.
    pub(crate) fn stacking(&self) -> StackRules {
        self.stacking
    }

    /// Every switch lets everything through (`NothingFiltered`); a friendly player's totem is left
    /// out, as the gate's own totem test handles it.
    fn nothing_filtered(&self) -> bool {
        self.friendly_npcs
            && self.friendly_players
            && self.enemy_pets
            && self.enemy_guardians
            && self.enemy_totems
            && self.friendly_player_pets
            && self.friendly_player_guardians
    }

    /// `TurnedAway`: a friendly unit whose side's switch is off (a player or a player's unit
    /// under `nameplateShowFriendlyPlayers`, else `…FriendlyNpcs`), unless it is the exempt soft
    /// friend or interact unit; and a player's pet, guardian or totem whose kind's switch for its
    /// side is off. Units of non-players are never filtered by kind.
    pub(crate) fn turned_away(
        &self,
        judge: &Judge,
        guid: u64,
        is_player: bool,
        store: &ObjectStore,
        friendly: bool,
    ) -> bool {
        if self.nothing_filtered() {
            return false;
        }
        let player_owned = !is_player && owning_player(&store.0).is_some();
        let side_on = if is_player || player_owned {
            self.friendly_players
        } else {
            self.friendly_npcs
        };
        if friendly
            && !side_on
            && self.soft_friend != Some(guid)
            && self.soft_interact != Some(guid)
        {
            return true;
        }
        if !player_owned {
            return false;
        }
        let on = match (kind_of(judge, store), friendly) {
            (Kind::Totem, true) => self.friendly_player_totems,
            (Kind::Totem, false) => self.enemy_totems,
            (Kind::Guardian, true) => self.friendly_player_guardians,
            (Kind::Guardian, false) => self.enemy_guardians,
            (Kind::Pet, true) => self.friendly_player_pets,
            (Kind::Pet, false) => self.enemy_pets,
        };
        !on
    }

    /// The gate's friendly-totem test as the DLL redirects it: a player's totem reads as no totem
    /// while `nameplateShowFriendlyPlayerTotems` is on.
    pub(crate) fn passes_friendly_totem(&self, store: &ObjectStore) -> bool {
        self.friendly_player_totems && owning_player(&store.0).is_some()
    }

    /// The resting name colour of a plate's unit (`RestingColor`): its class colour when the CVar
    /// is on and the unit is a player the active player regards as friendly; `None` for white.
    pub(crate) fn resting_name(
        &self,
        judge: &Judge,
        guid: u64,
        store: &ObjectStore,
    ) -> Option<[u8; 4]> {
        if !self.class_names || !benilla_protocol::guid::is_player(guid) {
            return None;
        }
        let me = judge.me.as_ref()?;
        let unit = (judge.unit_of)(guid, store);
        if judge.rel.reaction(me, &unit) < REACTION_FRIENDLY {
            return None;
        }
        let class = store.0.unit_class()?;
        self.class_colours
            .get(usize::from(class))
            .copied()
            .flatten()
    }
}

/// The player that owns a unit (`ControllingPlayer`): its charmer, else its creator, when that
/// is a player.
fn owning_player(fields: &Fields) -> Option<u64> {
    let charmer = fields.unit_charmed_by().filter(|&g| g != 0);
    let owner = charmer.or_else(|| fields.unit_created_by().filter(|&g| g != 0))?;
    benilla_protocol::guid::is_player(owner).then_some(owner)
}

/// `KindOf`: a totem by its creature type, else a pet (a charmer or a summoner, or no creator),
/// else a guardian (a creator alone).
fn kind_of(judge: &Judge, store: &ObjectStore) -> Kind {
    if judge.types.of(store) == CREATURE_TYPE_TOTEM {
        return Kind::Totem;
    }
    let set = |g: Option<u64>| g.is_some_and(|g| g != 0);
    let f = &store.0;
    if set(f.unit_charmed_by()) || set(f.unit_summoned_by()) || !set(f.unit_created_by()) {
        Kind::Pet
    } else {
        Kind::Guardian
    }
}

/// `RAID_CLASS_COLORS` by class id, as `Classes::ColorCache` follows it: each entry's `r`, `g`
/// and `b` as bytes.
fn raid_class_colours(script: &UiScript) -> [Option<[u8; 4]>; 12] {
    let mut out = [None; 12];
    let Ok(table) = script
        .lua()
        .globals()
        .get::<mlua::Table>("RAID_CLASS_COLORS")
    else {
        return out;
    };
    for (id, token) in CLASS_TOKENS {
        let Ok(entry) = table.get::<mlua::Table>(token) else {
            continue;
        };
        let channel = |key: &str| entry.get::<f32>(key).ok().map(byte);
        if let (Some(r), Some(g), Some(b)) = (channel("r"), channel("g"), channel("b")) {
            out[usize::from(id)] = Some([r, g, b, 255]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_alphas_map_the_fades_two_writes() {
        let rules = PlateRules::default();
        assert_eq!(rules.alpha(255), 255);
        assert_eq!(
            rules.alpha(178),
            178,
            "the base's dim stands at the default"
        );
        let rules = PlateRules {
            dim: Some(byte(0.3)),
            selected: byte(0.9),
            ..PlateRules::default()
        };
        assert_eq!(rules.alpha(255), 229);
        assert_eq!(rules.alpha(178), 76);
    }

    /// `SoftTargetNameplateEnemy` lets the soft enemy past the enemy switch, and nothing else.
    #[test]
    fn the_soft_enemys_plate_follows_its_switch() {
        let script = UiScript::new().unwrap();
        benilla_pfui::install(&script).unwrap();
        let picks = Some(SoftPicks {
            enemy: Some(5),
            friend: Some(6),
            ..Default::default()
        });
        for (value, forced) in [("0", false), ("1", true)] {
            script
                .run(&format!("SetCVar('SoftTargetNameplateEnemy', '{value}')"))
                .unwrap();
            let rules = PlateRules::read(&script, picks);
            assert_eq!(rules.forces_enemy(5), forced);
            assert!(!rules.forces_enemy(6));
            assert!(!PlateRules::read(&script, None).forces_enemy(5));
        }
    }

    #[test]
    fn the_defaults_filter_nothing() {
        assert!(PlateRules::default().nothing_filtered());
        let off = PlateRules {
            enemy_pets: false,
            ..PlateRules::default()
        };
        assert!(!off.nothing_filtered());
    }
}
