//! ClassicAPI's `ModelScene` frames, the engine half: the scenes the layer's `model_scene.lua`
//! keeps, published each frame for the renderer to draw ([`SceneView`]), the scene's turn in the
//! update walk after its `OnUpdate`, the model facts its actors read, the creature display and
//! unit an actor shows, an `<Actor>` template's load, and what a `<ModelScene>` node sets.
//!
//! Follows ClassicAPI's `model/Scene.cpp` and `model/SceneActor.cpp`.

use std::sync::Arc;

use mlua::{Function, Lua, Table, Value};

use super::own_methods::Node;
use super::xml::warn;
use crate::script::binding_abi::s_str_to_float;
use crate::script::live::{ask, LiveQuery};
use crate::script::object::{draw_layer_from_str, draw_layer_name, frame_handle_of};
use crate::script::{Model, UiScript};
use crate::widget::{FrameHandle, ModelFileFacts, ModelLight};

/// Registry key of the layer's scene step, `fn(frameId, elapsed)`; a hidden scene's turn passes
/// an elapsed time below 0.
const STEP: &str = "benilla.pfui.scene_step";

/// Registry key of the layer's `fn(frame, set)`, which takes over what one node sets.
const NODE: &str = "benilla.pfui.scene_node";

/// What an actor shows.
#[derive(Clone, Debug, PartialEq)]
pub enum ActorSource {
    /// A model file (`SetModelByPath`).
    Path(String),
    /// A creature display, dressed by its extra record (`SetModelByCreatureDisplayID`).
    Display(u32),
    /// A copy of a unit's model (`SetModelByUnit`), by GUID.
    Unit(u64),
    /// A character body wearing the actor's own outfit: a unit copy the script dressed, or a
    /// `SetModelByCharacterAppearance` body.
    Outfit(ActorOutfit),
}

/// A dressed character body: the race's display, the appearance bytes, and the worn
/// `ItemDisplayInfo` id and InventoryType by equipment slot (inventory slot − 1).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ActorOutfit {
    pub display: u32,
    pub race: u8,
    pub sex: u8,
    pub skin: u8,
    pub face: u8,
    pub hair_style: u8,
    pub hair_color: u8,
    pub facial_hair: u8,
    pub equipment: [(u32, u8); 19],
}

/// A unit's body and what it wears, for an actor that dresses as it.
#[derive(Clone, Debug, PartialEq)]
pub struct UnitLook {
    pub display: u32,
    pub race: u8,
    pub sex: u8,
    pub skin: u8,
    pub face: u8,
    pub hair_style: u8,
    pub hair_color: u8,
    pub facial_hair: u8,
    /// The unit is a player (it has the appearance bytes and visible items).
    pub player: bool,
    /// The unit is the active player.
    pub me: bool,
    /// The item entry and its permanent enchant by equipment slot, `(0, 0)` for none; a hidden
    /// helm or cloak is left out.
    pub worn: [(u32, u32); 19],
}

/// A unit's [`UnitLook`] by GUID; `None` for a unit the client holds no object for.
pub struct UnitLookQuery(pub u64);

impl LiveQuery for UnitLookQuery {
    type Answer = Option<UnitLook>;
}

/// An item's look as `TryOn` reads it from the cached record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemLook {
    /// The record is not cached; its query went out.
    Pending,
    /// No such item.
    Missing,
    Item {
        display: u32,
        inventory_type: u8,
        class: u8,
        subclass: u8,
        sheathe: u8,
    },
}

/// An item's [`ItemLook`] by entry, asking the server for an uncached record.
pub struct ItemLookQuery(pub u32);

impl LiveQuery for ItemLookQuery {
    type Answer = ItemLook;
}

/// The `ChrRaces` body display of a race and sex (0 male, 1 female), and its scale.
pub struct RaceDisplayQuery {
    pub race: u8,
    pub sex: u8,
}

impl LiveQuery for RaceDisplayQuery {
    type Answer = Option<u32>;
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
    /// The actor it hangs on (`AttachToMount`, `AttachToActor`) and the attachment id; its
    /// placement is then relative to that point.
    pub seat: Option<(u32, u32)>,
    /// The model's base translation (`Actor::Place`), its feet, in its parent's space.
    pub base: [f32; 3],
    /// `SetNameText`, with where the name stands (`GetNamePosition`).
    pub name: Option<ActorName>,
    /// `SetSelectionCircle`'s colour bytes, RGBA.
    pub selection: Option<[u8; 4]>,
    /// `SetGroundReticle`'s radius (0 for the world's default) and whether it is in range.
    pub reticle: Option<(f32, bool)>,
    /// `SetShadowShown`.
    pub shadow: bool,
    /// The mover's spine twist (`TurnBody`'s tail): the SpineLow and Head bones by skeleton index
    /// with the yaw each turns, 0 for a cleared bone; `None` for a bone the model lacks or an
    /// actor without the mover.
    pub twist: [Option<(u16, f32)>; 2],
}

/// An actor's name above its model: the text, its colour bytes and its point in scene units.
#[derive(Clone, Debug, PartialEq)]
pub struct ActorName {
    pub text: String,
    pub color: [u8; 3],
    pub at: [f32; 3],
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

/// A creature display's `CreatureModelData` collision width and height, raw model units; `None`
/// for a display with no model row (`SizeMover`'s read).
pub struct DisplayCollisionQuery(pub u32);

impl LiveQuery for DisplayCollisionQuery {
    type Answer = Option<(f32, f32)>;
}

/// A `GameObjectDisplayInfo` row's model file; `None` for a display with no row or no path.
pub struct GameObjectModelQuery(pub u32);

impl LiveQuery for GameObjectModelQuery {
    type Answer = Option<String>;
}

/// An actor's attachment point as the scene last drew it (`CM2Model::GetAttachmentPosition`), in
/// scene units; `None` while the actor or a parent it hangs on is not drawn, or for an id its model
/// lacks.
pub struct ActorPointQuery {
    pub scene: FrameHandle,
    pub actor: u32,
    pub attachment: u32,
}

impl LiveQuery for ActorPointQuery {
    type Answer = Option<[f32; 3]>;
}

/// Whether the scene has built the actor's model with everything it shows (`IsGeoReady`).
pub struct ActorReadyQuery {
    pub scene: FrameHandle,
    pub actor: u32,
}

impl LiveQuery for ActorReadyQuery {
    type Answer = bool;
}

/// The display a unit's model shows, by GUID; `None` for a unit the client holds no object for.
pub struct UnitDisplayQuery(pub u64);

impl LiveQuery for UnitDisplayQuery {
    type Answer = Option<u32>;
}

/// A `SpellVisualKit` row as a scene shows it on an actor (`Model::VisualKit`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KitFacts {
    /// The kit's animation, −1 for none.
    pub animation: i32,
    /// The kit's `SoundEntries` id, 0 for none.
    pub sound: u32,
    /// The effect columns that name a model file, each with its column's attachment id.
    pub effects: Vec<(u32, String)>,
    /// The world effect's model file, planted where the actor stands.
    pub world_effect: Option<String>,
    /// The alpha procedure's value (kind 14).
    pub alpha: Option<f32>,
    /// Whether the kit has a tint procedure (kind 1).
    pub tints: bool,
    /// The animation speed procedure's value (kind 11), a state kit's hold.
    pub anim_speed: Option<f32>,
}

/// A `SpellVisualKit` row by id; `None` for an id with no row.
pub struct VisualKitQuery(pub u32);

impl LiveQuery for VisualKitQuery {
    type Answer = Option<KitFacts>;
}

/// What a scene reads of a spell to show it (`Casts::BuildVisual`): its visual's kits and columns,
/// a ranged spell's filled from the ranged weapon's visual, and the spell's own fields.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpellVisualFacts {
    /// The visual's precast, cast, impact, state and channel kits, 0 for none.
    pub kits: [u32; 5],
    /// Whether an effect of the spell applies a root (aura 26): its world effect follows the unit.
    pub roots: bool,
    /// The has-missile column (`+0x18`), nonzero after a ranged weapon's merge.
    pub missile: bool,
    /// The missile model column (`+0x1C`): below 1 the ammo flies; else its file, the error cube
    /// for an id with no row.
    pub missile_effect: i32,
    /// The missile model column's file, `None` for an id below 1 or with no row.
    pub missile_file: Option<String>,
    /// The attachment the missile homes to (`0x860a18[+0x24]`, 15 past the table).
    pub missile_attachment: u32,
    /// The missile's flight loop sound (`+0x28`), 0 for none.
    pub missile_sound: u32,
    /// The impact model column's file (`+0x30`): planted at a ground point, left at a missile's
    /// arrival, and a spell area's own model.
    pub impact_file: Option<String>,
    /// The area column (`+0x2C`): the impact model is a spell area's.
    pub area: bool,
    /// The impact model row's area size (`SpellVisualEffectName+0x10`), 0 for none.
    pub area_size: f32,
    /// The area kit (`+0x34`), 0 for none.
    pub area_kit: u32,
    /// The spell's missile speed (`Spell.dbc` speed), yards per second.
    pub speed: f32,
    /// `Attributes & 0x2`: a ranged-slot spell.
    pub ranged: bool,
    /// `AttributesEx2 & 0x20`: an auto-repeat spell, which also draws the ranged weapon.
    pub auto_repeat: bool,
    /// `AttributesEx & 0x44`: a channeled spell.
    pub channeled: bool,
    /// `GetSpellHostility` reads harmful.
    pub harmful: bool,
    /// The cast time the engine gives the spell, ms.
    pub cast_ms: i32,
    /// The spell's duration without modifiers, ms; −1 for an endless one.
    pub duration_ms: i32,
}

/// A spell's visual by spell id, with the display of the ranged weapon the caster holds (0 for
/// none); `None` for a spell with no record, or with neither its own visual row nor a weapon's.
pub struct SpellVisualQuery {
    pub spell: u32,
    pub ranged_display: u32,
}

impl LiveQuery for SpellVisualQuery {
    type Answer = Option<SpellVisualFacts>;
}

/// The model file of the hard-coded "unit level up" effect (`s_hardcodedEffectIds[5]`); `None`
/// without the row.
pub struct LevelUpEffectQuery;

impl LiveQuery for LevelUpEffectQuery {
    type Answer = Option<String>;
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
    let motion = facts.motion.as_ref();
    let sequences = lua.create_table()?;
    for (i, s) in facts.sequences.iter().enumerate() {
        let row = lua.create_table()?;
        row.set("id", s.anim_id)?;
        row.set("ms", s.duration_ms)?;
        row.set("loops", s.looping)?;
        // The sequence's move speed and box (`GetSequenceInfo`), for the mover's animations and
        // the camera pivot.
        if let Some((speed, bounds)) = motion.and_then(|m| m.sequences.get(i)) {
            row.set("speed", *speed)?;
            row.set("box", lua.create_sequence_from(bounds.iter().copied())?)?;
        }
        // The sequence's model events (`$CAH`, `$CPP`, `$SND`), in time order.
        if let Some(events) = motion
            .and_then(|m| m.events.get(i))
            .filter(|e| !e.is_empty())
        {
            let rows = lua.create_table()?;
            for (n, (ms, tag, data)) in events.iter().enumerate() {
                let e = lua.create_table()?;
                e.set("ms", *ms)?;
                e.set("tag", lua.create_string(tag)?)?;
                e.set("data", *data)?;
                rows.set(n + 1, e)?;
            }
            row.set("events", rows)?;
        }
        sequences.set(i + 1, row)?;
    }
    t.set("sequences", sequences)?;
    if let Some(m) = motion {
        t.set(
            "collision",
            lua.create_sequence_from(m.collision.iter().copied())?,
        )?;
        t.set("mouth", m.mouth_z)?;
        t.set("spineBone", m.key_bones[0])?;
        t.set("headBone", m.key_bones[1])?;
        let attachments = lua.create_table()?;
        for id in &m.attachments {
            attachments.set(*id, true)?;
        }
        t.set("attachments", attachments)?;
        t.set("sphere", m.sphere)?;
    }
    Ok(Value::Table(t))
}

fn vec3(t: &Table, key: &str) -> mlua::Result<[f32; 3]> {
    let v: Table = t.get(key)?;
    Ok([v.get(1)?, v.get(2)?, v.get(3)?])
}

fn actor_outfit(t: &Table) -> mlua::Result<ActorOutfit> {
    let o: Table = t.get("outfit")?;
    let mut equipment = [(0u32, 0u8); 19];
    for (i, slot) in equipment.iter_mut().enumerate() {
        if let Some(row) = o.get::<Option<Table>>(i + 1)? {
            *slot = (row.get(1)?, row.get(2)?);
        }
    }
    Ok(ActorOutfit {
        display: o.get("display")?,
        race: o.get("race")?,
        sex: o.get("sex")?,
        skin: o.get("skin")?,
        face: o.get("face")?,
        hair_style: o.get("hairStyle")?,
        hair_color: o.get("hairColor")?,
        facial_hair: o.get("facialHair")?,
        equipment,
    })
}

fn actor_view(t: &Table) -> mlua::Result<ActorView> {
    let source = match t.get::<String>("kind")?.as_str() {
        "path" => ActorSource::Path(t.get("path")?),
        "display" => ActorSource::Display(t.get("display")?),
        "outfit" => ActorSource::Outfit(actor_outfit(t)?),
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
        seat: match t.get::<Option<u32>>("seatActor")? {
            Some(parent) => Some((parent, t.get("seatAttachment")?)),
            None => None,
        },
        base: match t.get::<Option<Table>>("base")? {
            Some(_) => vec3(t, "base")?,
            None => [0.0; 3],
        },
        name: match t.get::<Option<Table>>("name")? {
            Some(n) => {
                let c: Table = n.get("color")?;
                Some(ActorName {
                    text: n.get("text")?,
                    color: [c.get(1)?, c.get(2)?, c.get(3)?],
                    at: vec3(&n, "at")?,
                })
            }
            None => None,
        },
        selection: match t.get::<Option<Table>>("selection")? {
            Some(c) => Some([c.get(1)?, c.get(2)?, c.get(3)?, c.get(4)?]),
            None => None,
        },
        reticle: match t.get::<Option<Table>>("reticle")? {
            Some(r) => Some((r.get(1)?, r.get(2)?)),
            None => None,
        },
        shadow: t.get::<Option<bool>>("shadow")?.unwrap_or(false),
        twist: match t.get::<Option<Table>>("twist")? {
            Some(w) => [
                w.get::<Option<u16>>("spineBone")?
                    .map(|b| Ok::<_, mlua::Error>((b, w.get("spine")?)))
                    .transpose()?,
                w.get::<Option<u16>>("headBone")?
                    .map(|b| Ok::<_, mlua::Error>((b, w.get("head")?)))
                    .transpose()?,
            ],
            None => [None, None],
        },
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

/// Behind the frame's own part of one `<ModelScene>` node (`LoadXML`): `drawLayer`, `fogNear`,
/// `fogFar`, the first `<FogColor>`, and each `<ViewInsets>` in turn. An unknown layer changes
/// nothing.
pub(super) fn after_node(node: &Node) -> mlua::Result<()> {
    let lua = node.lua;
    let set = lua.create_table()?;
    if let Some(layer) = node.attr("drawLayer").and_then(draw_layer_from_str) {
        set.set("drawLayer", draw_layer_name(layer))?;
    }
    for key in ["fogNear", "fogFar"] {
        if let Some(distance) = node.attr(key).map(s_str_to_float) {
            set.set(key, distance)?;
        }
    }
    let children = |tag: &'static str| {
        let children = node.el.children.iter();
        children.filter(move |c| c.tag.eq_ignore_ascii_case(tag))
    };
    if let Some(color) = children("FogColor").next().map(crate::loader::color_of) {
        set.set(
            "fogColor",
            lua.create_sequence_from([color.r, color.g, color.b])?,
        )?;
    }
    for insets in children("ViewInsets") {
        set.set(
            "insets",
            lua.create_sequence_from(view_insets(lua, insets))?,
        )?;
    }
    if set.is_empty() {
        return Ok(());
    }
    lua.named_registry_value::<Function>(NODE)?
        .call((node.object, set))
}

/// `<ViewInsets>` as its left, right, top and bottom: its own attributes, a missing one 0, or with
/// none of them an `<AbsInset>`'s or `<RelInset>`'s.
fn view_insets(lua: &Lua, el: &crate::framexml::Element) -> [f64; 4] {
    let read = |el: &crate::framexml::Element| {
        let edges = ["left", "right", "top", "bottom"]
            .map(|edge| el.attr(edge).filter(|v| !v.is_empty()).map(s_str_to_float));
        let any = edges.iter().any(Option::is_some);
        (any, edges.map(Option::unwrap_or_default))
    };
    let (any, insets) = read(el);
    if any {
        return insets;
    }
    for child in &el.children {
        let is = |tag: &str| child.tag.eq_ignore_ascii_case(tag);
        if is("AbsInset") || is("RelInset") {
            return read(child).1;
        }
        let line = format!("Unknown child node in ViewInsets element: {}", child.tag);
        warn(lua, line);
    }
    warn(lua, "ViewInsets element has no insets".to_owned());
    insets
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
    host.set(
        "node",
        lua.create_function(|lua, node: Function| lua.set_named_registry_value(NODE, node))?,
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
    // unitLook(guid) -> the unit's body and worn items, or nil.
    host.set(
        "unitLook",
        lua.create_function(|lua, guid: String| {
            let Some(look) = super::guid_events::parse_guid(&guid)
                .and_then(|guid| ask(lua, &UnitLookQuery(guid)).flatten())
            else {
                return Ok(Value::Nil);
            };
            let t = lua.create_table()?;
            t.set("display", look.display)?;
            t.set("race", look.race)?;
            t.set("sex", look.sex)?;
            t.set("skin", look.skin)?;
            t.set("face", look.face)?;
            t.set("hairStyle", look.hair_style)?;
            t.set("hairColor", look.hair_color)?;
            t.set("facialHair", look.facial_hair)?;
            t.set("player", look.player)?;
            t.set("me", look.me)?;
            let worn = lua.create_table()?;
            for (i, (item, enchant)) in look.worn.iter().enumerate() {
                worn.set(i + 1, lua.create_sequence_from([*item, *enchant])?)?;
            }
            t.set("worn", worn)?;
            Ok(Value::Table(t))
        })?,
    )?;
    // itemLook(entry) -> "pending" | nil | display, inventoryType, class, subclass, sheathe.
    host.set(
        "itemLook",
        lua.create_function(|lua, entry: u32| {
            let none = (Value::Nil, None, None, None, None);
            // No host to ask reads as pending: the look is asked again next frame.
            Ok(
                match ask(lua, &ItemLookQuery(entry)).unwrap_or(ItemLook::Pending) {
                    ItemLook::Pending => (
                        Value::String(lua.create_string("pending")?),
                        None,
                        None,
                        None,
                        None,
                    ),
                    ItemLook::Missing => none,
                    ItemLook::Item {
                        display,
                        inventory_type,
                        class,
                        subclass,
                        sheathe,
                    } => (
                        Value::Integer(i64::from(display)),
                        Some(inventory_type),
                        Some(class),
                        Some(subclass),
                        Some(sheathe),
                    ),
                },
            )
        })?,
    )?;
    // uiError(text): the engine's red error line (`UI_ERROR_MESSAGE`), as a refused try-on shows.
    host.set(
        "uiError",
        lua.create_function(|lua, text: String| {
            super::fire_pfui_event(
                lua,
                "UI_ERROR_MESSAGE",
                vec![crate::script::ScriptValue::Str(text)],
            );
            Ok(())
        })?,
    )?;
    // raceDisplay(race, sex) -> the race's body display, or nil.
    host.set(
        "raceDisplay",
        lua.create_function(|lua, (race, sex): (u8, u8)| {
            Ok(ask(lua, &RaceDisplayQuery { race, sex }).flatten())
        })?,
    )?;
    // attachmentPoint(frame, actor, id) -> x, y, z of the point as last drawn, or nothing.
    host.set(
        "attachmentPoint",
        lua.create_function(|lua, (frame, actor, attachment): (Table, u32, u32)| {
            let scene = frame_handle_of(lua, &frame)?;
            Ok(
                match ask(
                    lua,
                    &ActorPointQuery {
                        scene,
                        actor,
                        attachment,
                    },
                )
                .flatten()
                {
                    Some([x, y, z]) => mlua::MultiValue::from_vec(vec![
                        Value::Number(f64::from(x)),
                        Value::Number(f64::from(y)),
                        Value::Number(f64::from(z)),
                    ]),
                    None => mlua::MultiValue::new(),
                },
            )
        })?,
    )?;
    // geoReady(frame, actor) -> whether the scene has built the actor's model.
    host.set(
        "geoReady",
        lua.create_function(|lua, (frame, actor): (Table, u32)| {
            let scene = frame_handle_of(lua, &frame)?;
            Ok(ask(lua, &ActorReadyQuery { scene, actor }).unwrap_or(false))
        })?,
    )?;
    // kit(id) -> the spell visual kit's row as a table, or nil.
    host.set(
        "kit",
        lua.create_function(|lua, id: u32| {
            let Some(kit) = ask(lua, &VisualKitQuery(id)).flatten() else {
                return Ok(Value::Nil);
            };
            let t = lua.create_table()?;
            t.set("animation", kit.animation)?;
            t.set("sound", kit.sound)?;
            let effects = lua.create_table()?;
            for (i, (attachment, path)) in kit.effects.into_iter().enumerate() {
                let e = lua.create_table()?;
                e.set("attachment", attachment)?;
                e.set("path", path)?;
                effects.set(i + 1, e)?;
            }
            t.set("effects", effects)?;
            t.set("world", kit.world_effect)?;
            t.set("alpha", kit.alpha)?;
            t.set("tints", kit.tints)?;
            t.set("animSpeed", kit.anim_speed)?;
            Ok(Value::Table(t))
        })?,
    )?;
    // spellVisual(spellID [, rangedDisplay]) -> the spell's visual as a table, or nil for a spell
    // without one.
    host.set(
        "spellVisual",
        lua.create_function(|lua, (spell, ranged): (u32, Option<u32>)| {
            let query = SpellVisualQuery {
                spell,
                ranged_display: ranged.unwrap_or(0),
            };
            let Some(v) = ask(lua, &query).flatten() else {
                return Ok(Value::Nil);
            };
            let t = lua.create_table()?;
            for (key, kit) in ["precast", "cast", "impact", "state", "channel"]
                .into_iter()
                .zip(v.kits)
            {
                t.set(key, kit)?;
            }
            t.set("roots", v.roots)?;
            t.set("missile", v.missile)?;
            t.set("missileEffect", v.missile_effect)?;
            t.set("missileFile", v.missile_file)?;
            t.set("missileAttachment", v.missile_attachment)?;
            t.set("missileSound", v.missile_sound)?;
            t.set("impactFile", v.impact_file)?;
            t.set("area", v.area)?;
            t.set("areaSize", v.area_size)?;
            t.set("areaKit", v.area_kit)?;
            t.set("speed", v.speed)?;
            t.set("ranged", v.ranged)?;
            t.set("autoRepeat", v.auto_repeat)?;
            t.set("channeled", v.channeled)?;
            t.set("harmful", v.harmful)?;
            t.set("castMs", v.cast_ms)?;
            t.set("durationMs", v.duration_ms)?;
            Ok(Value::Table(t))
        })?,
    )?;
    // levelUpEffect() -> the level-up effect's model file, or nil.
    host.set(
        "levelUpEffect",
        lua.create_function(|lua, ()| Ok(ask(lua, &LevelUpEffectQuery).flatten()))?,
    )?;
    // creatureFlags(entry) -> the cached creature record's type flags, or nil while not cached.
    host.set(
        "creatureFlags",
        lua.create_function(|lua, entry: u32| {
            Ok(super::data_loads::creature_record(lua, entry).map(|r| r.type_flags))
        })?,
    )?;
    // soundLoops(id) -> whether the sound's definition loops (`Sounds::KitLoops`).
    host.set(
        "soundLoops",
        lua.create_function(|lua, id: u32| {
            Ok(ask(lua, &super::sounds::SoundKitLoopsQuery(id)).unwrap_or(false))
        })?,
    )?;
    // unitDisplay(guid) -> the display the unit shows, or nil.
    host.set(
        "unitDisplay",
        lua.create_function(|lua, guid: String| {
            Ok(super::guid_events::parse_guid(&guid)
                .and_then(|guid| ask(lua, &UnitDisplayQuery(guid)).flatten()))
        })?,
    )?;
    // template(scene, actor, name) -> {problem} or {file, scale, alpha, desaturation}, with the
    // mixins, key values and keys on the actor; then templateScripts(actor, name).
    host.set(
        "template",
        lua.create_function(|lua, (scene, actor, name): (Table, Table, String)| {
            use crate::loader::actor::{load_actor_template, ActorTemplate};
            let out = lua.create_table()?;
            match load_actor_template(lua, &scene, &actor, &name)? {
                ActorTemplate::Missing => out.set("problem", "Couldn't find inherited node")?,
                ActorTemplate::Recursive => out.set("problem", "Recursively inherited node")?,
                ActorTemplate::Loaded(own) => {
                    let attr = |name: &str| own.attr(name).filter(|v| !v.is_empty());
                    out.set("file", attr("file"))?;
                    for name in ["scale", "alpha", "desaturation"] {
                        out.set(
                            name,
                            attr(name).map(crate::script::binding_abi::s_str_to_float),
                        )?;
                    }
                }
            }
            Ok(out)
        })?,
    )?;
    host.set(
        "templateScripts",
        lua.create_function(|lua, (actor, name): (Table, String)| {
            for error in crate::loader::actor::load_actor_scripts(lua, &actor, &name)?.errors {
                super::report_error(lua, error);
            }
            Ok(())
        })?,
    )?;
    // displayCollision(id) -> width, height in raw model units, or nothing.
    host.set(
        "displayCollision",
        lua.create_function(|lua, id: u32| {
            Ok(match ask(lua, &DisplayCollisionQuery(id)).flatten() {
                Some((w, h)) => (Some(w), Some(h)),
                None => (None, None),
            })
        })?,
    )?;
    movers(lua, &host)?;
    super::portrait_subjects::host(lua, &host)?;
    Ok(host)
}

/// The mover's functions (`SetMovementEnabled`'s body, [`super::scene_mover`]): `moverNew` makes a
/// body and gives its id, `moverFree` drops it, `mover(id, verb, ...)` runs one of its functions,
/// and `moverState(id)` reads it back.
fn movers(lua: &Lua, host: &Table) -> mlua::Result<()> {
    use super::scene_mover::{Body, Speed};
    // moverNew(x, y, z, facing, now) -> id.
    host.set(
        "moverNew",
        lua.create_function(|lua, (x, y, z, facing, now): (f32, f32, f32, f32, u32)| {
            let mut m = model(lua);
            m.next_scene_body = m.next_scene_body.wrapping_add(1);
            let id = m.next_scene_body;
            m.scene_bodies.insert(id, Body::new([x, y, z], facing, now));
            Ok(id)
        })?,
    )?;
    host.set(
        "moverFree",
        lua.create_function(|lua, id: u32| {
            model(lua).scene_bodies.remove(&id);
            Ok(())
        })?,
    )?;
    // mover(id, verb, a, b, c, d) -> the verb's answer (a boolean or a number), or nothing.
    host.set(
        "mover",
        lua.create_function(
            |lua,
             (id, verb, a, b, c, d): (
                u32,
                String,
                Option<f64>,
                Option<f64>,
                Option<f64>,
                Option<f64>,
            )| {
                let mut m = model(lua);
                let Some(body) = m.scene_bodies.get_mut(&id) else {
                    return Ok(Value::Nil);
                };
                let f = |v: Option<f64>| v.unwrap_or(0.0) as f32;
                let on = |v: Option<f64>| v.is_some_and(|v| v != 0.0);
                let answer = match verb.as_str() {
                    "tick" => Value::Boolean(body.tick(f(a) as u32)),
                    "hold" => {
                        body.hold(a.unwrap_or(0.0) as u32);
                        Value::Nil
                    }
                    "reset" => {
                        body.reset([f(a), f(b), f(c)], f(d));
                        Value::Nil
                    }
                    "fallGate" => Value::Boolean(body.fall_gate()),
                    "setFacing" => {
                        body.set_facing(f(a));
                        Value::Nil
                    }
                    "startMove" => Value::Boolean(body.start_move(on(a))),
                    "stopMove" => Value::Boolean(body.stop_move()),
                    "startStrafe" => Value::Boolean(body.start_strafe(on(a))),
                    "stopStrafe" => Value::Boolean(body.stop_strafe()),
                    "startTurn" => {
                        body.start_turn(on(a));
                        Value::Nil
                    }
                    "stopTurn" => Value::Boolean(body.stop_turn()),
                    "startPitch" => {
                        body.start_pitch(on(a));
                        Value::Nil
                    }
                    "stopPitch" => Value::Boolean(body.stop_pitch()),
                    "jump" => Value::Boolean(body.jump()),
                    "setRunMode" => {
                        body.set_run_mode(on(a));
                        Value::Nil
                    }
                    "clearSpline" => {
                        body.clear_spline();
                        Value::Nil
                    }
                    "moveTo" => {
                        Value::Boolean(body.move_to([f(a), f(b), f(c)], d.map(|v| v as f32)))
                    }
                    "knockBack" => {
                        body.knock_back(f(a), f(b), f(c), f(d));
                        Value::Nil
                    }
                    "swimState" => Value::Boolean(body.update_swim_state(on(a), f(b))),
                    _ => return Err(mlua::Error::runtime(format!("unknown mover verb {verb}"))),
                };
                Ok(answer)
            },
        )?,
    )?;
    // moverSize(id, width, height, scale, displayScale): `SetCollisionSize`.
    host.set(
        "moverSize",
        lua.create_function(
            |lua, (id, width, height, scale, display_scale): (u32, f32, f32, f32, f32)| {
                if let Some(body) = model(lua).scene_bodies.get_mut(&id) {
                    body.set_collision_size(width, height, scale, display_scale);
                }
                Ok(())
            },
        )?,
    )?;
    // moverSpeed(id, name [, value]) -> the speed, or whether the setter stored; nil for a name
    // that is no speed.
    host.set(
        "moverSpeed",
        lua.create_function(|lua, (id, name, value): (u32, String, Option<f32>)| {
            let Some(which) = Speed::named(&name) else {
                return Ok(Value::Nil);
            };
            let mut m = model(lua);
            let Some(body) = m.scene_bodies.get_mut(&id) else {
                return Ok(Value::Nil);
            };
            Ok(match value {
                Some(v) => Value::Boolean(body.set_speed(which, v)),
                None => Value::Number(f64::from(body.speed_of(which))),
            })
        })?,
    )?;
    // moverState(id) -> a table of what the actor reads back, or nil.
    host.set(
        "moverState",
        lua.create_function(|lua, id: u32| {
            let m = model(lua);
            let Some(b) = m.scene_bodies.get(&id) else {
                return Ok(Value::Nil);
            };
            let t = lua.create_table()?;
            t.set("x", b.position[0])?;
            t.set("y", b.position[1])?;
            t.set("z", b.position[2])?;
            t.set("facing", b.facing)?;
            t.set("flags", b.flags)?;
            t.set("modelPitch", b.model_pitch())?;
            t.set("fallSpeedNow", b.fall_speed_now())?;
            t.set("fallSpeed", b.fall_speed)?;
            t.set("speed", b.current_speed())?;
            t.set("walkSpeed", b.walk_speed)?;
            t.set("turnRate", b.turn_rate)?;
            t.set("height", b.height)?;
            t.set("onSpline", b.on_spline())?;
            Ok(Value::Table(t))
        })?,
    )?;
    Ok(())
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
