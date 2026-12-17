//! The host's half of ClassicAPI's model scene actors
//! ([`benilla_ui::script::pfui_host::model_scene`]): the model file a creature or game object
//! display shows, and
//! the display a held unit shows, read at the call; and the feed of the scenes the VM published,
//! which `crate::portrait`'s scene booths draw.
//!
//! Follows ClassicAPI's `model/SceneActor.cpp`.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use benilla_protocol::messages::ObjectType;
use benilla_ui::script::live::LiveAsk;
use benilla_ui::script::pfui_host::model_scene::{
    ActorPointQuery, ActorReadyQuery, DisplayCollisionQuery, DisplayModelQuery,
    GameObjectModelQuery, ItemLook, ItemLookQuery, KitFacts, LevelUpEffectQuery, RaceDisplayQuery,
    SceneView, SpellVisualFacts, SpellVisualQuery, UnitDisplayQuery, UnitLook, UnitLookQuery,
    VisualKitQuery,
};
use benilla_ui::script::pfui_host::sounds::SoundKitLoopsQuery;
use benilla_ui::widget::FrameHandle;

use crate::script_calls::live::LiveFamily;

/// What the actors' setters read. Every member is optional, so a harness without them cannot
/// take the whole live-reads family down.
#[derive(SystemParam)]
pub(crate) struct SceneLive<'w, 's> {
    creatures: Option<Res<'w, crate::entities::Creatures>>,
    game_objects: Option<Res<'w, crate::entities::GameObjects>>,
    index: Option<Res<'w, crate::net::GuidIndex>>,
    nets: Query<'w, 's, &'static crate::net::NetEntity>,
    stores: Query<
        'w,
        's,
        (
            &'static crate::net::ObjectStore,
            Option<&'static crate::entities::WornPins>,
            Has<crate::net::SelfPlayer>,
        ),
    >,
    items: Option<Res<'w, crate::items::Items>>,
    net: Option<Res<'w, crate::net::NetCommands>>,
    char_create: Option<Res<'w, crate::entities::CharCreate>>,
    booths: Option<Res<'w, crate::portrait::SceneBooths>>,
    poses: Query<
        'w,
        's,
        (
            &'static benilla_world::rig_anim::RigPose,
            &'static GlobalTransform,
        ),
    >,
    globals: Query<'w, 's, &'static GlobalTransform>,
    visuals: Option<Res<'w, crate::creature_anim::SpellVisuals>>,
    spells: Option<Res<'w, crate::ui_action::Spells>>,
    displays: Option<Res<'w, crate::entities::equipment::ItemDisplays>>,
    mods: Option<Res<'w, crate::spell::SpellModifiers>>,
    looping_kits: Option<Res<'w, crate::sound::LoopingSoundKits>>,
}

/// `SPELL_AURA_MOD_ROOT`.
const AURA_MOD_ROOT: u32 = 26;
/// The missile's attachment for a visual index past the table (`0x61ceb0`).
const MISSILE_ATTACH_FALLBACK: u32 = 15;
/// The hard-coded effect `CGUnit_C::OnLevelChanged` plays (`s_hardcodedEffectIds[5]`).
const LEVEL_UP_EFFECT: &str = "HARDCODED Unit Level Up";

impl SceneLive<'_, '_> {
    /// A kit's row as a scene shows it: the effect columns that name a file, each with its
    /// column's attachment, the world effect's file and the procedures a scene applies.
    fn kit(&self, id: u32) -> Option<KitFacts> {
        use benilla_formats::{char_proc_type, KIT_SLOT_TAGS};
        let catalog = &self.visuals.as_deref()?.0;
        let kit = catalog.kit(id)?;
        let path = |effect: u32| catalog.effect_path(effect).map(str::to_owned);
        Some(KitFacts {
            animation: kit.anim_id.map_or(-1, i32::from),
            sound: kit.sound.unwrap_or(0),
            effects: kit
                .effect_slots
                .iter()
                .enumerate()
                .filter_map(|(i, e)| Some((u32::from(KIT_SLOT_TAGS[i]), path((*e)?)?)))
                .collect(),
            world_effect: kit.world_effect.and_then(path),
            alpha: kit.char_proc_param(char_proc_type::ALPHA),
            tints: kit.char_proc_param(char_proc_type::TINT).is_some(),
            anim_speed: kit.char_proc_param(char_proc_type::ANIM_RATE),
        })
    }

    /// A spell's visual as `Casts::BuildVisual` makes it: the spell's own row, a ranged spell's
    /// filled from the held ranged weapon's `ItemDisplayInfo` visual (`0x60d450`), and the spell
    /// fields a scene's cast reads.
    fn spell_visual(&self, spell: u32, ranged_display: u32) -> Option<SpellVisualFacts> {
        use benilla_formats::{VisualStages, MISSILE_ATTACH_TABLE};
        let spells = self.spells.as_deref()?;
        let def = spells.catalog.get(spell)?;
        let catalog = &self.visuals.as_deref()?.0;
        let own = catalog.stages(def.visual).copied();
        let weapon = (def.ranged_slot() && ranged_display != 0)
            .then(|| self.displays.as_deref()?.catalog.get(ranged_display))
            .flatten()
            .and_then(|d| catalog.stages(d.spell_visual))
            .copied();
        let v = match (own, weapon) {
            (Some(own), Some(weapon)) => own.merged_over_weapon(&weapon),
            (Some(own), None) => own,
            (None, Some(weapon)) => VisualStages::default().merged_over_weapon(&weapon),
            (None, None) => return None,
        };
        let path = |effect: u32| catalog.effect_path(effect).map(str::to_owned);
        let me = self
            .stores
            .iter()
            .find_map(|(store, _, me)| me.then_some(&store.0));
        // Deviation: a cast time row that scales by level reads the player's level, not the
        // skill in the spell's line.
        let level = crate::spell::SpellLevel::Known(me.and_then(|s| s.unit_level()).unwrap_or(0));
        let cast_ms = self.mods.as_deref().map_or(0, |mods| {
            spells.cast_time_unclamped_ms(def, me, level, mods)
        });
        let duration_ms = super::casts::duration(spells, def, me, None);
        Some(SpellVisualFacts {
            kits: [v.precast, v.cast, v.impact, v.state, v.channel],
            roots: def.effect_apply_aura.contains(&AURA_MOD_ROOT),
            missile: v.missile_gate != 0,
            missile_effect: v.missile_model as i32,
            missile_file: path(v.missile_model),
            missile_attachment: MISSILE_ATTACH_TABLE
                .get(v.missile_attach as usize)
                .map_or(MISSILE_ATTACH_FALLBACK, |a| u32::from(*a)),
            missile_sound: v.missile_sound.unwrap_or(0),
            impact_file: path(v.area_effect),
            area: v.area_gate != 0,
            area_size: catalog.effect_area_size(v.area_effect).unwrap_or(0.0),
            area_kit: v.area_kit,
            speed: def.speed,
            ranged: def.ranged_slot(),
            auto_repeat: def.auto_repeat(),
            channeled: def.tooltip_channeled(),
            harmful: def.is_harmful(),
            cast_ms,
            duration_ms,
        })
    }

    /// A unit's body and visible items (`Outfit::DressFromUnit`): the appearance bytes and the
    /// `PLAYER_VISIBLE_ITEM_*` entries with their permanent enchant, a hidden helm or cloak left out
    /// as the world's model shows it.
    fn unit_look(&self, guid: u64) -> Option<UnitLook> {
        let unit = *self.index.as_deref()?.0.get(&guid)?;
        let display = self.nets.get(unit).ok()?.display_id?;
        let (store, pins, me) = self.stores.get(unit).ok()?;
        let s = &store.0;
        let player = s.object_type() == Some(ObjectType::Player);
        let mut worn = [(0u32, 0u32); 19];
        if player {
            let (hide_helm, hide_cloak) = crate::entities::WornPins::hidden(pins, s);
            for (i, slot) in worn.iter_mut().enumerate() {
                if (i == 0 && hide_helm) || (i == 14 && hide_cloak) {
                    continue;
                }
                let i = i as u8;
                if let Some(entry) = s.player_visible_item_entry(i) {
                    *slot = (entry, s.player_visible_item_enchant(i, 0).unwrap_or(0));
                }
            }
        }
        Some(UnitLook {
            display,
            race: s.unit_race().unwrap_or(0),
            sex: s.unit_gender().unwrap_or(0),
            skin: s.player_skin().unwrap_or(0),
            face: s.player_face().unwrap_or(0),
            hair_style: s.player_hair_style().unwrap_or(0),
            hair_color: s.player_hair_color().unwrap_or(0),
            facial_hair: s.player_facial_hair().unwrap_or(0),
            player,
            me,
            worn,
        })
    }

    /// An item's look off its cached record, asking the server for one it does not hold.
    fn item_look(&self, entry: u32) -> ItemLook {
        let Some(items) = self.items.as_deref() else {
            return ItemLook::Missing;
        };
        let ask = match self.net.as_deref() {
            Some(net) => crate::query_cache::Ask::New(net),
            None => crate::query_cache::Ask::Read,
        };
        match items.template(entry, 0, ask) {
            Some(t) => ItemLook::Item {
                display: t.display_info_id,
                inventory_type: t.inventory_type as u8,
                class: t.class as u8,
                subclass: t.subclass as u8,
                sheathe: t.sheath as u8,
            },
            None => ItemLook::Pending,
        }
    }
}

impl LiveFamily for SceneLive<'_, '_> {
    fn answer(&mut self, ask: &mut LiveAsk<'_>) -> bool {
        ask.answer(|q: &DisplayModelQuery| {
            Some(
                self.creatures
                    .as_deref()
                    .and_then(|c| c.display_model_file(q.0)),
            )
        }) || ask.answer(|q: &DisplayCollisionQuery| {
            Some(
                self.creatures
                    .as_deref()
                    .and_then(|c| Some((c.collision_width(q.0)?, c.collision_height(q.0)?))),
            )
        }) || ask.answer(|q: &GameObjectModelQuery| {
            Some(self.game_objects.as_deref().and_then(|g| g.model_path(q.0)))
        }) || ask.answer(|q: &UnitLookQuery| Some(self.unit_look(q.0)))
            || ask.answer(|q: &ItemLookQuery| Some(self.item_look(q.0)))
            || ask.answer(|q: &RaceDisplayQuery| {
                Some(
                    self.char_create
                        .as_deref()
                        .and_then(|c| c.0.body_display(q.race, q.sex)),
                )
            })
            || ask.answer(|q: &ActorPointQuery| {
                Some(self.booths.as_deref().and_then(|b| {
                    b.actor_point(q.scene, q.actor, q.attachment, &self.poses, &self.globals)
                }))
            })
            || ask.answer(|q: &ActorReadyQuery| {
                Some(
                    self.booths
                        .as_deref()
                        .is_some_and(|b| b.actor_ready(q.scene, q.actor)),
                )
            })
            || ask.answer(|q: &VisualKitQuery| Some(self.kit(q.0)))
            || ask.answer(|q: &SoundKitLoopsQuery| {
                Some(
                    self.looping_kits
                        .as_deref()
                        .is_some_and(|k| k.0.contains(&q.0)),
                )
            })
            || ask.answer(|q: &SpellVisualQuery| Some(self.spell_visual(q.spell, q.ranged_display)))
            || ask.answer(|_: &LevelUpEffectQuery| {
                Some(self.visuals.as_deref().and_then(|v| {
                    v.0.hardcoded_effect(LEVEL_UP_EFFECT)
                        .map(|(_, path)| path.to_owned())
                }))
            })
            || ask.answer(|q: &UnitDisplayQuery| {
                let unit = self.index.as_deref().and_then(|i| i.0.get(&q.0).copied());
                Some(unit.and_then(|e| self.nets.get(e).ok()?.display_id))
            })
    }
}

/// Every shown scene the VM published this frame, and the VM.
#[derive(Resource, Default)]
pub(crate) struct SceneFeed {
    pub(crate) session: u64,
    pub(crate) rows: Vec<(FrameHandle, SceneView)>,
}

/// Lists the VM's shown scenes, after its paint pass.
pub(crate) fn feed_scenes(
    mut hosted_vm: crate::script_calls::HostedVm,
    mut feed: ResMut<SceneFeed>,
) {
    hosted_vm.run(|script| match script {
        Some(script) => {
            feed.session = script.session();
            feed.rows = script.model_scenes();
        }
        None => {
            feed.session = 0;
            feed.rows.clear();
        }
    })
}
