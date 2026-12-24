//! The movement file's object lines ([`benilla_pfui::object_lines`]): each frame, while the file
//! is open, a walk over the game objects and the spells' ground areas in view writes
//! `GAMEOBJECT_INFO` for a game object new to view or changed, `DYNAMICOBJECT_INFO` once for a
//! ground area, and `OBJECT_GONE` for one that left. Out of world (no player object, or under a
//! loading screen) the walk waits, as the unit walk does; a new header writes every object again.
//!
//! Follows ClassicAPI's `combatlog/ObjectInfo.cpp`.

use std::collections::HashMap;
use std::time::SystemTime;

use benilla_pfui::object_lines as ol;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use super::movement::{write_movement, MovementLog};
use crate::net::ObjectStore;

/// A game object's GUID type (`0xF110`); transports and the rest are not walked, as in the DLL.
const GAME_OBJECT: u64 = 0xF110;
/// A dynamic object's GUID type (`0xF100`).
const DYNAMIC_OBJECT: u64 = 0xF100;

pub(super) fn register(app: &mut App) {
    app.add_systems(Last, write_objects.after(write_movement));
}

/// What the object lines read beside each object's own descriptor.
#[derive(SystemParam)]
struct ObjectSources<'w, 's> {
    objects: Query<
        'w,
        's,
        (
            &'static crate::net::Guid,
            &'static ObjectStore,
            Option<&'static GlobalTransform>,
        ),
    >,
    templates: Option<Res<'w, crate::go_templates::GameObjectTemplates>>,
    me: Query<'w, 's, (), With<crate::net::SelfPlayer>>,
    loading: Option<Res<'w, crate::loading_screen::LoadingScreen>>,
    map: Option<Res<'w, benilla_world::world_map::CurrentMap>>,
}

fn write_objects(mut mv: ResMut<MovementLog>, mut walk: Local<ol::Objects>, src: ObjectSources) {
    if !mv.is_open() {
        walk.clear();
        return;
    }
    if src.loading.as_deref().is_some_and(|l| l.covering()) || src.me.is_empty() {
        return;
    }
    let mut found = Vec::new();
    let mut entries: HashMap<u64, u32> = HashMap::new();
    for (guid, store, transform) in &src.objects {
        let guid = guid.0;
        let f = &store.0;
        let body = match guid >> 48 {
            GAME_OBJECT => {
                let entry = f.object_entry().unwrap_or(0);
                entries.insert(guid, entry);
                ol::Body::GameObject {
                    look: ol::Look {
                        owner: f.gameobject_created_by().unwrap_or(0),
                        display: f.gameobject_displayid().unwrap_or(0) as u32,
                        kind: f.gameobject_type_id() as u32,
                        state: f.gameobject_state().unwrap_or(0),
                        flags: f.gameobject_flags(),
                        rotation: f.gameobject_rotation().unwrap_or([0.0; 4]),
                        scale: f.object_scale_x().unwrap_or(0.0),
                    },
                    // The record's name, "" until the record arrives; never asked for here.
                    name: src
                        .templates
                        .as_deref()
                        .and_then(|t| t.name(entry))
                        .unwrap_or_default()
                        .to_string(),
                }
            }
            DYNAMIC_OBJECT => ol::Body::Area(ol::Area {
                caster: f.dynamic_object_caster(),
                spell: f.dynamic_object_spell(),
                bytes: f.dynamic_object_bytes(),
                radius: f.dynamic_object_radius(),
            }),
            _ => continue,
        };
        let place = match &body {
            ol::Body::GameObject { .. } => {
                // The descriptor's place; one with no position sent stands where it is drawn.
                let at = f.gameobject_position().filter(|_| f.gameobject_pos_sent());
                match (at, transform) {
                    (Some((p, facing)), _) => ol::Place {
                        position: [p.x, p.y, p.z],
                        facing,
                    },
                    (None, Some(t)) => ol::Place {
                        position: benilla_assets::coords::bevy_to_wow(t.translation()),
                        facing: f.gameobject_position().map_or(0.0, |(_, facing)| facing),
                    },
                    (None, None) => ol::Place::default(),
                }
            }
            ol::Body::Area(_) => {
                let (position, facing) = f.dynamic_object_place();
                ol::Place { position, facing }
            }
        };
        found.push(ol::Object { guid, place, body });
    }
    // In GUID order, so one frame's lines read the same each run.
    found.sort_by_key(|o| o.guid);
    let map = src.map.as_deref().map_or(0, |m| i64::from(m.0));
    let generation = mv.headers();
    let live = |guid: u64| entries.get(&guid).copied();
    let lines = mv.format(map, &live, |cx| walk.walk(generation, &found, cx));
    let now = SystemTime::now();
    for line in lines {
        mv.emit(now, &line);
    }
}
