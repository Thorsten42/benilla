//! ClassicAPI's `ModelScene` frames, the engine half: the scenes the layer's `model_scene.lua`
//! keeps, published each frame for the renderer to draw ([`SceneView`]), the scene's turn in the
//! update walk after its `OnUpdate`, the model facts its actors read, the creature display and
//! unit an actor shows, and an `<Actor>` template's load.
//!
//! Follows ClassicAPI's `model/Scene.cpp` and `model/SceneActor.cpp`.

use std::sync::Arc;

use mlua::{Function, Lua, Table, Value};

use crate::script::live::{ask, LiveQuery};
use crate::script::object::frame_handle_of;
use crate::script::{Model, UiScript};
use crate::widget::{FrameHandle, ModelFileFacts, ModelLight};

/// Registry key of the layer's scene step, `fn(frameId, elapsed)`.
const STEP: &str = "benilla.pfui.scene_step";

/// What an actor shows.
#[derive(Clone, Debug, PartialEq)]
pub enum ActorSource {
    /// A model file (`SetModelByPath`).
    Path(String),
    /// A creature display, dressed by its extra record (`SetModelByCreatureDisplayID`).
    Display(u32),
    /// A copy of a unit's model (`SetModelByUnit`), by GUID.
    Unit(u64),
}

/// One actor as the scene's paint places it (`Actor::Place`), in scene units: `z` up, yards.
#[derive(Clone, Debug, PartialEq)]
pub struct ActorView {
    /// The actor's serial in its VM, stable while it lives.
    pub id: u32,
    pub source: ActorSource,
    pub position: [f32; 3],
    /// Turns about `+z`, then the model's `+y` (pitch), then its `+x` (roll), in radians.
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    /// The actor's scale; `position` is already multiplied by it.
    pub scale: f32,
    /// The model-space point placed at `position`: the centre of the model's box on each axis
    /// `SetUseCenterForOrigin` names, else 0.
    pub origin: [f32; 3],
    /// The actor's alpha times the frame's effective alpha, faded (`Actor::ApplyAlpha`).
    pub alpha: f32,
    pub desaturation: f32,
    /// The file sequence the model plays (its index in the file's sequence list, the variation
    /// resolved), `None` for none, and the play head within it.
    pub sequence: Option<u16>,
    pub play_ms: u32,
    /// `SetHighlight`: a reason is set, so the model adds the scene's ambient (the world's
    /// highlight emissive).
    pub highlight: bool,
}

/// One shown scene's camera, light, fog and actors, as its paint draws them (`Scene::Paint`).
#[derive(Clone, Debug, PartialEq)]
pub struct SceneView {
    pub eye: [f32; 3],
    pub forward: [f32; 3],
    pub up: [f32; 3],
    /// The camera's field of view, which 1.12's camera reads as a diagonal angle over the frame's
    /// aspect (`0x7ac640` → `0x5c3cc0`).
    pub fov: f32,
    /// The clip distances in scene units: what was set over the world scale (`WorldScale`).
    pub near: f32,
    pub far: f32,
    /// The view insets (left, right, top, bottom) and translation (x, y, up), in the frame's
    /// units: times its effective scale in UI units.
    pub insets: [f32; 4],
    pub translation: [f32; 2],
    pub light: ModelLight,
    /// `0xFFRRGGBB`; the fog distances in scene units, as the clips.
    pub fog_color: u32,
    pub fog_near: f32,
    pub fog_far: f32,
    /// `SetAllowOverlappedModels`: the depth under the scene is cleared before it draws.
    pub overlapped: bool,
    /// The layer of the frame's batch whose render callbacks the scene draws among
    /// (`SetDrawLayer`, ARTWORK by default).
    pub layer: crate::order::DrawLayer,
    /// The scene's clock in ms, which drives the files' global sequences.
    pub clock_ms: u64,
    pub actors: Vec<ActorView>,
}

/// A creature display's model file and its `CreatureDisplayInfo` scale; `None` for a display
/// with no model row.
pub struct DisplayModelQuery(pub u32);

impl LiveQuery for DisplayModelQuery {
    type Answer = Option<(String, f32)>;
}

/// A `GameObjectDisplayInfo` row's model file; `None` for a display with no row or no path.
pub struct GameObjectModelQuery(pub u32);

impl LiveQuery for GameObjectModelQuery {
    type Answer = Option<String>;
}

/// The display a unit's model shows, by GUID; `None` for a unit the client holds no object for.
pub struct UnitDisplayQuery(pub u64);

impl LiveQuery for UnitDisplayQuery {
    type Answer = Option<u32>;
}

fn model(lua: &Lua) -> mlua::AppDataRefMut<'_, Model> {
    lua.app_data_mut::<Model>().expect("model app_data")
}

/// The facts of a model file as a table, `nil` until the host has loaded it (its load queued).
fn facts_table(lua: &Lua, facts: Option<Arc<ModelFileFacts>>) -> mlua::Result<Value> {
    let Some(facts) = facts else {
        return Ok(Value::Nil);
    };
    let t = lua.create_table()?;
    let (min, max) = facts.bbox;
    t.set("box", lua.create_sequence_from(min.into_iter().chain(max))?)?;
    let sequences = lua.create_table()?;
    for (i, s) in facts.sequences.iter().enumerate() {
        let row = lua.create_table()?;
        row.set("id", s.anim_id)?;
        row.set("ms", s.duration_ms)?;
        row.set("loops", s.looping)?;
        sequences.set(i + 1, row)?;
    }
    t.set("sequences", sequences)?;
    Ok(Value::Table(t))
}

fn vec3(t: &Table, key: &str) -> mlua::Result<[f32; 3]> {
    let v: Table = t.get(key)?;
    Ok([v.get(1)?, v.get(2)?, v.get(3)?])
}

fn actor_view(t: &Table) -> mlua::Result<ActorView> {
    let source = match t.get::<String>("kind")?.as_str() {
        "path" => ActorSource::Path(t.get("path")?),
        "display" => ActorSource::Display(t.get("display")?),
        _ => ActorSource::Unit(
            super::guid_events::parse_guid(&t.get::<String>("guid")?).unwrap_or(0),
        ),
    };
    Ok(ActorView {
        id: t.get("id")?,
        source,
        position: vec3(t, "position")?,
        yaw: t.get("yaw")?,
        pitch: t.get("pitch")?,
        roll: t.get("roll")?,
        scale: t.get("scale")?,
        origin: vec3(t, "origin")?,
        alpha: t.get("alpha")?,
        desaturation: t.get("desaturation")?,
        sequence: t.get("sequence")?,
        play_ms: t.get("playMs")?,
        highlight: t.get::<Option<bool>>("highlight")?.unwrap_or(false),
    })
}

fn scene_view(t: &Table) -> mlua::Result<SceneView> {
    let actors: Table = t.get("actors")?;
    let actors = actors
        .sequence_values::<Table>()
        .map(|a| actor_view(&a?))
        .collect::<mlua::Result<Vec<_>>>()?;
    Ok(SceneView {
        eye: vec3(t, "eye")?,
        forward: vec3(t, "forward")?,
        up: vec3(t, "up")?,
        fov: t.get("fov")?,
        near: t.get("near")?,
        far: t.get("far")?,
        insets: {
            let v: Table = t.get("insets")?;
            [v.get(1)?, v.get(2)?, v.get(3)?, v.get(4)?]
        },
        translation: {
            let v: Table = t.get("translation")?;
            [v.get(1)?, v.get(2)?]
        },
        light: ModelLight {
            enabled: t.get("lightOn")?,
            omni: t.get("lightOmni")?,
            vector: vec3(t, "lightVector")?,
            ambient: vec3(t, "ambient")?,
            diffuse: vec3(t, "diffuse")?,
        },
        fog_color: t.get("fogColor")?,
        fog_near: t.get("fogNear")?,
        fog_far: t.get("fogFar")?,
        overlapped: t.get("overlapped")?,
        layer: {
            use crate::order::DrawLayer;
            match t.get::<String>("drawLayer")?.as_str() {
                "BACKGROUND" => DrawLayer::Background,
                "BORDER" => DrawLayer::Border,
                "OVERLAY" => DrawLayer::Overlay,
                "HIGHLIGHT" => DrawLayer::Highlight,
                _ => DrawLayer::Artwork,
            }
        },
        clock_ms: t.get("clockMs")?,
        actors,
    })
}

/// The host's functions for `model_scene.lua`.
pub fn host(lua: &Lua) -> mlua::Result<Table> {
    let host = lua.create_table()?;
    // watch(frame, on) -> id: the frame's turn in the update walk runs the step.
    host.set(
        "watch",
        lua.create_function(|lua, (frame, on): (Table, bool)| {
            let h = frame_handle_of(lua, &frame)?;
            let mut model = model(lua);
            if on {
                model.scene_frames.insert(h);
            } else {
                model.scene_frames.remove(&h);
                model.model_scenes.remove(&h);
            }
            Ok(model.frame_id(h))
        })?,
    )?;
    host.set(
        "step",
        lua.create_function(|lua, step: Function| lua.set_named_registry_value(STEP, step))?,
    )?;
    // publish(frame, view): what the scene's paint draws, until the next publish.
    host.set(
        "publish",
        lua.create_function(|lua, (frame, view): (Table, Table)| {
            let h = frame_handle_of(lua, &frame)?;
            let view = scene_view(&view)?;
            model(lua).model_scenes.insert(h, view);
            Ok(())
        })?,
    )?;
    // facts(path): the file's box and sequences, or nil while it loads.
    host.set(
        "facts",
        lua.create_function(|lua, path: String| {
            let facts = model(lua).model_facts_for(&path);
            facts_table(lua, facts)
        })?,
    )?;
    // display(id) -> path, scale: the display's model file, or nil for none.
    host.set(
        "display",
        lua.create_function(|lua, id: u32| {
            Ok(match ask(lua, &DisplayModelQuery(id)).flatten() {
                Some((path, scale)) => (Some(path), Some(scale)),
                None => (None, None),
            })
        })?,
    )?;
    // gameObjectModel(id) -> the game object display's model file, or nil.
    host.set(
        "gameObjectModel",
        lua.create_function(|lua, id: u32| Ok(ask(lua, &GameObjectModelQuery(id)).flatten()))?,
    )?;
    // unitDisplay(guid) -> the display the unit shows, or nil.
    host.set(
        "unitDisplay",
        lua.create_function(|lua, guid: String| {
            Ok(super::guid_events::parse_guid(&guid)
                .and_then(|guid| ask(lua, &UnitDisplayQuery(guid)).flatten()))
        })?,
    )?;
    // template(actor, name) -> "missing" | "recursive" | onload, attributes.
    host.set(
        "template",
        lua.create_function(|lua, (actor, name): (Table, String)| {
            use crate::loader::actor::{load_actor_template, ActorTemplate};
            let out = lua.create_table()?;
            match load_actor_template(lua, &actor, &name)? {
                ActorTemplate::Missing => out.set("problem", "Couldn't find inherited node")?,
                ActorTemplate::Recursive => out.set("problem", "Recursively inherited node")?,
                ActorTemplate::Loaded {
                    onload,
                    attributes,
                    report,
                } => {
                    out.set("onload", onload)?;
                    for (key, value) in attributes {
                        out.set(key, value)?;
                    }
                    for error in report.errors {
                        super::report_error(lua, error);
                    }
                }
            }
            Ok(out)
        })?,
    )?;
    Ok(host)
}

/// A watched scene's turn in the update walk, right after its `OnUpdate` (`Scene::OnFrameUpdate`).
pub(crate) fn step(lua: &Lua, id: u32, elapsed: f32) -> mlua::Result<()> {
    match lua.named_registry_value::<Option<Function>>(STEP)? {
        Some(step) => step.call::<()>((id, f64::from(elapsed))),
        None => Ok(()),
    }
}

impl UiScript {
    /// Every shown scene the layer published, with its frame.
    pub fn model_scenes(&self) -> Vec<(FrameHandle, SceneView)> {
        let model = self.model_ref();
        model
            .model_scenes
            .iter()
            .filter(|(h, _)| model.arena.frame(**h).is_some_and(|f| f.effective_visible))
            .map(|(h, v)| (*h, v.clone()))
            .collect()
    }
}
