//! The unit rig release: a unit parked out of sight ([`AnimParked`]) gives back its palette slots
//! under table pressure, its body's and its worn and held models', and takes them again the frame it
//! wakes. The reference neither draws nor animates a pass-2 unit (`0x683dd0`, `0x607da0`), so a
//! parked rig's rows are never read; kept, they only leave a unit in view without a rig. The doodad
//! lane ([`crate::doodad_anim`]) does the same for placed props.
//!
//! A released part draws its static mesh under slot 0, its tag's other fields kept.

use bevy::app::AnimationSystems;
use bevy::ecs::entity::{EntityHashMap, EntityHashSet};
use bevy::mesh::skinning::SkinnedMeshInverseBindposes;
use bevy::mesh::MeshTag;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;

use crate::doodad_anim::{REAP_LOW_BONES, REAP_LOW_WATER};
use crate::interior::InteriorLit;
use crate::mesh_tag::{rig_of, with_rig};
use crate::model_render::park::ParkedMesh;
use crate::rig_anim::{AnimParked, RigPose};
use crate::rig_palette::{RigPalettes, RigPart, RigSkin};
use crate::rig_rider::RigRider;

/// Units released a frame under pressure, and while a woken unit waits for a slot.
const RELEASE_PER_FRAME: usize = 64;
const RELEASE_PER_FRAME_DENIED: usize = 1024;

/// Seconds a unit must be parked before it is released, so a camera swing and back does not churn;
/// not waited for while a woken unit wants a slot.
const RELEASE_MIN_PARKED_SECS: f32 = 2.0;

/// On a unit whose rig, and its [`RigRider`]s', may be released while it is parked.
#[derive(Component)]
pub struct ReleasableRig;

/// On a skinned part of a [`ReleasableRig`] or of its riders: the two meshes the release swaps.
#[derive(Component)]
pub struct RigTwin {
    pub skinned: Handle<Mesh>,
    pub stat: Handle<Mesh>,
}

/// On a model whose rig was released: what taking it again needs.
#[derive(Component)]
pub struct RigReleased {
    bones: u32,
    ibp: Handle<SkinnedMeshInverseBindposes>,
    /// Every entity whose tag named the slot, the cards that hang off no unit included.
    tagged: Vec<Entity>,
}

/// Whether a woken model found the table full last frame.
#[derive(Resource, Default)]
struct RigWanted(bool);

/// The re-claim, before [`AnimationSystems`]: a parking gate runs before it, so a wake takes its
/// rig in the same frame.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct RigReclaim;

/// What both edges rewrite of a part; a part hidden for half a second has its mesh in
/// [`ParkedMesh`].
type Parts<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static mut MeshTag,
        Option<&'static mut Mesh3d>,
        Option<&'static mut ParkedMesh>,
        Option<&'static RigTwin>,
        Has<RigPart>,
        Option<&'static InteriorLit>,
    ),
>;

/// Put a part on `slot` and its skinned mesh, or for slot 0 on its static one.
fn dress(parts: &mut Parts, part: Entity, slot: u16) {
    let Ok((_, mut tag, mesh, parked, twin, _, lit)) = parts.get_mut(part) else {
        return; // despawned while released
    };
    tag.value = with_rig(tag.value, slot, lit.and_then(InteriorLit::probe));
    let Some(twin) = twin else {
        return; // a static part carries the slot for its tint alone
    };
    let want = if slot == 0 { &twin.stat } else { &twin.skinned };
    if let Some(mut mesh) = mesh {
        mesh.0 = want.clone();
    }
    if let Some(mut parked) = parked {
        parked.0 = want.clone();
    }
}

/// Under pressure, release the units parked longest, each with its riders. A model with a skinned
/// part that has no [`RigTwin`] is kept: it has no static mesh to fall back on.
fn release_parked_rigs(
    time: Res<Time>,
    palettes: Res<RigPalettes>,
    mut wanted: ResMut<RigWanted>,
    hosts: Query<Entity, (With<ReleasableRig>, With<AnimParked>)>,
    rigs: Query<&RigSkin>,
    mut riders: Query<(Entity, &mut RigRider), With<RigSkin>>,
    mut parts: Parts,
    mut parked_since: Local<EntityHashMap<f32>>,
    mut commands: Commands,
) {
    let now = time.elapsed_secs();
    parked_since.retain(|e, _| hosts.contains(*e));
    for host in &hosts {
        parked_since.entry(host).or_insert(now);
    }
    let denied = std::mem::take(&mut wanted.0);
    if !denied
        && palettes.slot_headroom() >= REAP_LOW_WATER
        && palettes.bone_headroom() >= REAP_LOW_BONES
    {
        return;
    }
    let (min_age, cap) = if denied {
        (0.0, RELEASE_PER_FRAME_DENIED)
    } else {
        (RELEASE_MIN_PARKED_SECS, RELEASE_PER_FRAME)
    };
    // The models each parked unit still holds a rig for: its body and its riders.
    let mut held: EntityHashMap<Vec<Entity>> = EntityHashMap::default();
    for host in &hosts {
        if rigs.contains(host) {
            held.entry(host).or_default().push(host);
        }
    }
    for (model, rider) in &riders {
        if parked_since.contains_key(&rider.host) {
            held.entry(rider.host).or_default().push(model);
        }
    }
    let mut aged: Vec<(f32, Entity)> = held
        .keys()
        .map(|&host| (parked_since[&host], host))
        .filter(|&(since, _)| now - since >= min_age)
        .collect();
    aged.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    // Slot → its model and every part tagged with it, over all parts: a card hangs off no unit.
    let mut batch: HashMap<u16, (Entity, Vec<Entity>)> = aged
        .iter()
        .take(cap)
        .flat_map(|(_, host)| &held[host])
        .filter_map(|&model| Some((rigs.get(model).ok()?.slot, (model, Vec::new()))))
        .collect();
    if batch.is_empty() {
        return;
    }
    let mut kept: EntityHashSet = EntityHashSet::default();
    for (part, tag, _, _, twin, skinned, _) in &parts {
        if let Some((model, tagged)) = batch.get_mut(&rig_of(tag.value)) {
            tagged.push(part);
            if skinned && twin.is_none() {
                kept.insert(*model);
            }
        }
    }
    for (_, (model, tagged)) in batch {
        let Ok(rig) = rigs.get(model) else {
            continue;
        };
        if kept.contains(&model) {
            continue;
        }
        for &part in &tagged {
            dress(&mut parts, part, 0);
        }
        // The slot's next owner must not take this rider's rows.
        if let Ok((_, mut rider)) = riders.get_mut(model) {
            rider.slot = 0;
        }
        // Removing the `RigSkin` frees the slot and its bones through its hook.
        commands
            .entity(model)
            .try_remove::<RigSkin>()
            .try_insert(RigReleased {
                bones: rig.bones(),
                ibp: rig.ibp().clone(),
                tagged,
            });
    }
}

/// Take back the rig of every released model whose unit woke, bodies first. A full table leaves it
/// static, has the next frame release whoever is parked, and is asked again. A model rebuilt while
/// released only drops the record.
#[allow(clippy::type_complexity)] // one Bevy system's full input set
fn reclaim_woken_rigs(
    mut palettes: ResMut<RigPalettes>,
    mut wanted: ResMut<RigWanted>,
    mut released: Query<(
        Entity,
        &RigReleased,
        Has<RigSkin>,
        Option<&mut RigRider>,
        Option<&mut RigPose>,
    )>,
    parked: Query<(), With<AnimParked>>,
    children: Query<&Children>,
    mut parts: Parts,
    mut commands: Commands,
) {
    let mut woken: Vec<(bool, Entity)> = Vec::new();
    for (model, _, rebuilt, rider, _) in &released {
        if rebuilt {
            commands.entity(model).try_remove::<RigReleased>();
        } else if !parked.contains(rider.map_or(model, |r| r.host)) {
            woken.push((rider.is_some(), model));
        }
    }
    woken.sort();
    for (_, model) in woken {
        let Ok((_, was, _, rider, pose)) = released.get_mut(model) else {
            continue;
        };
        let Some(rig) = RigSkin::allocate_bones(&mut palettes, was.bones, was.ibp.clone()) else {
            wanted.0 = true;
            continue;
        };
        let slot = rig.slot;
        // The parts released, and any a redress spawned under the model since, which name no slot
        // or, from the release's own frame, the old one.
        for &part in &was.tagged {
            dress(&mut parts, part, slot);
        }
        for part in children.get(model).into_iter().flatten().copied() {
            let fresh = parts.get(part).is_ok_and(|(_, tag, _, _, twin, _, _)| {
                twin.is_some() && rig_of(tag.value) != slot
            });
            if fresh {
                dress(&mut parts, part, slot);
                commands.entity(part).try_insert(RigPart(model));
            }
        }
        if let Some(mut rider) = rider {
            rider.slot = slot;
        }
        // The new rows are zeroed: the frame's pose pass must write them, changed or not.
        if let Some(mut pose) = pose {
            pose.pose_dirty = true;
        }
        // Only the `RigSkin`'s hook frees a slot, so one whose model is gone is freed here.
        commands.queue(move |world: &mut World| match world.get_entity_mut(model) {
            Ok(mut e) => {
                e.insert(rig).remove::<RigReleased>();
            }
            Err(_) => {
                let slot = rig.slot;
                world.resource_mut::<RigPalettes>().free(slot);
            }
        });
    }
}

pub fn plugin(app: &mut App) {
    app.init_resource::<RigWanted>()
        // After the mesh park, whose commands carry the mesh a part had.
        .add_systems(
            Update,
            release_parked_rigs.after(crate::model_render::park::park_hidden_parts),
        )
        // Before the twins that copy a part's tag and mesh.
        .add_systems(
            PostUpdate,
            reclaim_woken_rigs
                .in_set(RigReclaim)
                .before(AnimationSystems)
                .before(crate::zfill::sync_zfill_twins)
                .before(crate::straddle::sync_straddle_twins),
        );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mesh_tag::{alpha_bits, rig_bits, RIG_SLOT_CAPACITY};

    fn app() -> App {
        let mut app = App::new();
        // `Time` is manual: the real-clock driver would clobber the tests' own advances.
        app.add_plugins(
            bevy::MinimalPlugins
                .build()
                .disable::<bevy::time::TimePlugin>(),
        )
        .init_resource::<Time>()
        .init_resource::<RigPalettes>()
        .init_resource::<RigWanted>()
        .add_systems(Update, release_parked_rigs)
        .add_systems(
            PostUpdate,
            (reclaim_woken_rigs, crate::rig_palette::seat_rig_probes).chain(),
        );
        app
    }

    fn frame(app: &mut App, secs: f32) {
        app.world_mut()
            .resource_mut::<Time>()
            .advance_by(std::time::Duration::from_secs_f32(secs));
        app.update();
    }

    fn mesh(id: u128) -> Handle<Mesh> {
        Handle::Uuid(bevy::asset::uuid::Uuid::from_u128(id), Default::default())
    }

    const STATIC: u128 = 1;
    const SKINNED: u128 = 2;

    /// A model with its own slot and one skinned part.
    fn model(app: &mut App, bones: u32) -> (Entity, u16, Entity) {
        let rig = RigSkin::allocate_bones(
            &mut app.world_mut().resource_mut::<RigPalettes>(),
            bones,
            Handle::default(),
        )
        .expect("room in the table");
        let slot = rig.slot;
        let root = app.world_mut().spawn(rig).id();
        let part = app
            .world_mut()
            .spawn((
                Mesh3d(mesh(SKINNED)),
                MeshTag::new(rig_bits(slot) | alpha_bits(1.0)),
                RigTwin {
                    skinned: mesh(SKINNED),
                    stat: mesh(STATIC),
                },
                RigPart(root),
                ChildOf(root),
            ))
            .id();
        (root, slot, part)
    }

    /// A unit and the gear it wears.
    fn armed(app: &mut App, gear: usize) -> (Entity, Vec<Entity>) {
        let (unit, ..) = model(app, 4);
        app.world_mut().entity_mut(unit).insert(ReleasableRig);
        let gear = (0..gear)
            .map(|_| {
                let (item, slot, _) = model(app, 1);
                app.world_mut().entity_mut(item).insert(RigRider {
                    host: unit,
                    bone: 0,
                    local: Vec3::ZERO,
                    slot,
                });
                item
            })
            .collect();
        (unit, gear)
    }

    fn part_of(app: &App, model: Entity) -> Entity {
        app.world().get::<Children>(model).unwrap()[0]
    }

    fn slot_of(app: &App, model: Entity) -> Option<u16> {
        app.world().get::<RigSkin>(model).map(|r| r.slot)
    }

    /// Whether the model holds a slot, its part draws skinned under it and a rider writes to it.
    fn is_rigged(app: &App, model: Entity) -> bool {
        let part = app.world().entity(part_of(app, model));
        let (mesh_now, tagged) = (
            part.get::<Mesh3d>().unwrap().0.clone(),
            rig_of(part.get::<MeshTag>().unwrap().value),
        );
        let slot = slot_of(app, model);
        assert_eq!(tagged, slot.unwrap_or(0), "the tag names the slot held");
        let want = if slot.is_some() { SKINNED } else { STATIC };
        assert_eq!(mesh_now, mesh(want), "the mesh goes with the slot");
        if let Some(rider) = app.world().get::<RigRider>(model) {
            assert_eq!(rider.slot, tagged, "a rider writes only its own slot");
        }
        slot.is_some()
    }

    /// Slots taken until `free` are left.
    fn hoard(app: &mut App, free: usize) -> Vec<RigSkin> {
        let mut palettes = app.world_mut().resource_mut::<RigPalettes>();
        let n = palettes.slot_headroom() - free;
        (0..n)
            .map(|_| RigSkin::allocate_bones(&mut palettes, 1, Handle::default()).unwrap())
            .collect()
    }

    #[test]
    fn a_parked_unit_keeps_its_rig_until_the_table_runs_low() {
        let mut app = app();
        let (unit, gear) = armed(&mut app, 2);
        app.world_mut().entity_mut(unit).insert(AnimParked);
        frame(&mut app, 0.1);
        frame(&mut app, 60.0);
        assert!(is_rigged(&app, unit) && gear.iter().all(|&g| is_rigged(&app, g)));

        let _hoard = hoard(&mut app, REAP_LOW_WATER - 1);
        frame(&mut app, 0.1);
        assert!(!is_rigged(&app, unit), "the body's slot went back");
        assert!(gear.iter().all(|&g| !is_rigged(&app, g)), "and the gear's");
        assert_eq!(
            app.world().resource::<RigPalettes>().slot_headroom(),
            REAP_LOW_WATER + 2
        );
    }

    #[test]
    fn a_unit_in_view_or_just_out_of_it_keeps_its_rig() {
        let mut app = app();
        let (seen, _) = armed(&mut app, 1);
        let (glanced, _) = armed(&mut app, 1);
        let _hoard = hoard(&mut app, 0);
        app.world_mut().entity_mut(glanced).insert(AnimParked);
        frame(&mut app, 0.1);
        frame(&mut app, RELEASE_MIN_PARKED_SECS - 0.5);
        assert!(is_rigged(&app, seen) && is_rigged(&app, glanced));
        frame(&mut app, 1.0);
        assert!(is_rigged(&app, seen) && !is_rigged(&app, glanced));
    }

    /// The wake takes a new slot in its own frame, and everything that named the old one follows: a
    /// glow card, which hangs off no unit, and an indoor part's probe, in its tag while it has no slot.
    #[test]
    fn a_woken_unit_is_rigged_the_same_frame_with_its_card_and_its_light() {
        let mut app = app();
        let (unit, gear) = armed(&mut app, 1);
        let old = slot_of(&app, unit).unwrap();
        let lit = crate::mesh_tag::probe_bits(8191);
        let card = app
            .world_mut()
            .spawn((
                Mesh3d(mesh(STATIC)),
                MeshTag::new(with_rig(lit, old, Some(8191))),
                InteriorLit::on_bake(8191),
            ))
            .id();
        app.world_mut().entity_mut(unit).insert(AnimParked);
        let _hoard = hoard(&mut app, 8);
        frame(&mut app, 0.1);
        frame(&mut app, 3.0);
        assert!(!is_rigged(&app, unit));
        let tag = |app: &App| app.world().get::<MeshTag>(card).unwrap().0;
        assert_eq!(
            tag(&app),
            lit,
            "the card let the slot go and names its probe"
        );

        // The old slot goes to someone else meanwhile.
        let _taken = hoard(&mut app, 4);
        app.world_mut().entity_mut(unit).remove::<AnimParked>();
        frame(&mut app, 0.01);
        assert!(is_rigged(&app, unit) && is_rigged(&app, gear[0]));
        let new = slot_of(&app, unit).unwrap();
        assert_eq!(
            tag(&app),
            with_rig(lit, new, Some(8191)),
            "and took the new one"
        );
        assert_eq!(app.world().resource::<RigPalettes>().probe(new), 8191);
        assert!(!app.world().entity(unit).contains::<RigReleased>());
    }

    /// A part a redress hung on a released unit takes the new slot at the wake, whether it names
    /// none or, spawned as the slot went, the old one.
    #[test]
    fn a_part_redressed_while_released_takes_the_new_slot() {
        let mut app = app();
        let (unit, _) = armed(&mut app, 0);
        let old = slot_of(&app, unit).unwrap();
        app.world_mut().entity_mut(unit).insert(AnimParked);
        let _hoard = hoard(&mut app, 8);
        frame(&mut app, 0.1);
        frame(&mut app, 3.0);
        let late = [0, old].map(|slot| {
            app.world_mut()
                .spawn((
                    Mesh3d(mesh(STATIC)),
                    MeshTag::new(rig_bits(slot)),
                    RigTwin {
                        skinned: mesh(SKINNED),
                        stat: mesh(STATIC),
                    },
                    ChildOf(unit),
                ))
                .id()
        });
        let _taken = hoard(&mut app, 4);
        app.world_mut().entity_mut(unit).remove::<AnimParked>();
        frame(&mut app, 0.01);
        let new = slot_of(&app, unit).unwrap();
        assert_ne!(new, old);
        for part in late {
            let part = app.world().entity(part);
            assert_eq!(rig_of(part.get::<MeshTag>().unwrap().value), new);
            assert_eq!(part.get::<Mesh3d>().unwrap().0, mesh(SKINNED));
        }
    }

    /// Two crowds, each a table's worth: whichever is in view is rigged whole, the other's slots
    /// taken without the wait once a woken unit finds none.
    #[test]
    fn a_crowd_past_the_table_is_rigged_wherever_the_camera_looks() {
        const GEAR: usize = 4;
        let n = RIG_SLOT_CAPACITY * 3 / 4 / (GEAR + 1);
        let mut app = app();
        let front: Vec<_> = (0..n).map(|_| armed(&mut app, GEAR)).collect();
        for (unit, _) in &front {
            app.world_mut().entity_mut(*unit).insert(AnimParked);
        }
        // Under pressure the first crowd gives way, and the second is built in its room.
        let mut filler = Vec::new();
        for _ in 0..n.div_ceil(RELEASE_PER_FRAME) + 2 {
            filler.extend(hoard(&mut app, 0));
            frame(&mut app, 3.0);
        }
        for rig in filler {
            app.world_mut().resource_mut::<RigPalettes>().free(rig.slot);
        }
        let back: Vec<_> = (0..n).map(|_| armed(&mut app, GEAR)).collect();
        let whole = |app: &App, crowd: &[(Entity, Vec<Entity>)]| {
            crowd
                .iter()
                .all(|(u, g)| is_rigged(app, *u) && g.iter().all(|&g| is_rigged(app, g)))
        };
        assert!(whole(&app, &back) && !whole(&app, &front));

        for (unit, _) in &back {
            app.world_mut().entity_mut(*unit).insert(AnimParked);
        }
        for (unit, _) in &front {
            app.world_mut().entity_mut(*unit).remove::<AnimParked>();
        }
        let mut frames = 0;
        while !whole(&app, &front) {
            frame(&mut app, 0.016);
            frames += 1;
            assert!(frames <= 4, "the crowd in view still waits");
        }
    }

    #[test]
    fn a_skinned_part_with_no_static_mesh_keeps_its_rig() {
        let mut app = app();
        let (unit, _) = armed(&mut app, 0);
        let part = part_of(&app, unit);
        app.world_mut().entity_mut(part).remove::<RigTwin>();
        app.world_mut().entity_mut(unit).insert(AnimParked);
        let _hoard = hoard(&mut app, 0);
        frame(&mut app, 0.1);
        frame(&mut app, 3.0);
        assert!(slot_of(&app, unit).is_some());
    }
}
