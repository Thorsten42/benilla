//! The script types ClassicAPI gives 1.12's frames (`frame/ExtraScripts.cpp`): `SetScript`,
//! `GetScript`, `HookScript`, `HasScript` and an XML `<Scripts>` take them like the engine's own,
//! by the class that has them ([`name`]), and [`run`] runs one as the engine runs its own: with
//! `this` and `arg1..argN` set, under the error handler, so a broken handler is reported and what
//! ran it goes on.
//!
//! Follows ClassicAPI's `frame/ExtraScripts.cpp`, `frame/EnableScripts.cpp`.

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::object::frame_handle_of;
use crate::script::Model;
use crate::widget::{FrameHandle, FrameKind};

/// Every frame's (`frame/EnableScripts.cpp`, `frame/Attributes.cpp`, `gamepad/Buttons.cpp`).
const FRAME: [&str; 6] = [
    "OnEnable",
    "OnDisable",
    "OnAttributeChanged",
    "OnGamePadButtonDown",
    "OnGamePadButtonUp",
    "OnGamePadStick",
];

/// Button, CheckButton and the loot button (`frame/ClickEvents.cpp`).
const BUTTON: [&str; 2] = ["PreClick", "PostClick"];

/// The EditBox's (`editbox/ArrowPressed.cpp`, `editbox/Ime.cpp`).
const EDIT_BOX: [&str; 2] = ["OnArrowPressed", "OnCharComposition"];

/// Every model kind's (`model/ModelScripts.cpp`).
const MODEL: [&str; 2] = ["OnModelLoaded", "OnAnimStarted"];

/// Those and the DressUpModel's own (`model/DressUp.cpp`).
const DRESS_UP_MODEL: [&str; 3] = ["OnModelLoaded", "OnAnimStarted", "OnDressModel"];

/// The Slider's and the StatusBar's (`frame/MinMaxChanged.cpp`).
const VALUE: [&str; 1] = ["OnMinMaxChanged"];

/// The GameTooltip's (`tooltip/SetEvents.cpp`, [`super::tooltip_subjects`]).
const TOOLTIP: [&str; 6] = [
    "OnTooltipSetItem",
    "OnTooltipSetSpell",
    "OnTooltipSetUnit",
    "OnTooltipSetGameObject",
    "OnTooltipSetEquipmentSet",
    "OnTooltipSetFrameStack",
];

/// A frame type of ClassicAPI's own, which here is a `Frame` with an intrinsic definition.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LayerType {
    Cooldown,
    ModelScene,
}

impl LayerType {
    fn named(name: &str) -> Option<Self> {
        [LayerType::Cooldown, LayerType::ModelScene]
            .into_iter()
            .find(|of| of.chain()[0].eq_ignore_ascii_case(name))
    }

    fn scripts(self) -> &'static [&'static str] {
        match self {
            LayerType::Cooldown => &["OnCooldownDone"],
            LayerType::ModelScene => &["OnActorEnter", "OnActorLeave"],
        }
    }

    /// The type names it answers to, its own first.
    pub(crate) fn chain(self) -> &'static [&'static str] {
        match self {
            LayerType::Cooldown => &["Cooldown", "Frame", "Region"],
            LayerType::ModelScene => &["ModelScene", "Frame", "Region"],
        }
    }
}

/// Define the DLL's own types, a scene with the methods of the global table `scene_mixin`.
pub fn define_types(lua: &Lua, scene_mixin: &str) {
    let model = lua.app_data_ref::<Model>().expect("model");
    let mut templates = model.framexml_templates.borrow_mut();
    let cooldown = [("name", "Cooldown")];
    let scene = [("name", "ModelScene"), ("mixin", scene_mixin)];
    for attrs in [&cooldown[..], &scene[..]] {
        let definition = crate::framexml::Element::bare("Frame", attrs);
        templates.define_intrinsic(attrs[0].1, definition);
    }
}

/// Whether `name` is a type of the DLL's own. A frame is one by its own tag alone, as with the
/// engine's types: a template's tag never makes it one, where a type an addon defines comes with
/// its templates too.
pub(crate) fn is_own_type(name: &str) -> bool {
    LayerType::named(name).is_some()
}

/// `frame` is being built from the definition of the type `name`.
pub(crate) fn made_as(lua: &Lua, frame: &Table, name: Option<&str>) -> mlua::Result<()> {
    let Some(kind) = name.and_then(LayerType::named) else {
        return Ok(());
    };
    let h = frame_handle_of(lua, frame)?;
    lua.app_data_mut::<Model>()
        .expect("model")
        .layer_types
        .insert(h, kind);
    match kind {
        LayerType::Cooldown => super::cooldown::made(lua, frame, h),
        LayerType::ModelScene => Ok(()),
    }
}

/// Whether `frame` was made as a `ModelScene`.
pub(super) fn is_scene(lua: &Lua, frame: &Table) -> bool {
    let model = lua.app_data_ref::<Model>().expect("model");
    crate::script::object::decode_id(frame)
        .ok()
        .and_then(|id| model.id_to_frame.get(&id))
        .is_some_and(|h| model.layer_types.get(h) == Some(&LayerType::ModelScene))
}

fn added(kind: FrameKind) -> &'static [&'static str] {
    match kind {
        FrameKind::Button | FrameKind::LootButton | FrameKind::CheckButton => &BUTTON,
        FrameKind::EditBox => &EDIT_BOX,
        FrameKind::Model | FrameKind::PlayerModel | FrameKind::TabardModel => &MODEL,
        FrameKind::DressUpModel => &DRESS_UP_MODEL,
        FrameKind::Slider | FrameKind::StatusBar => &VALUE,
        FrameKind::GameTooltip => &TOOLTIP,
        _ => &[],
    }
}

/// `name` as the layer's type of frame `h` spells it, ignoring case, in the layer's VM.
pub(crate) fn name(model: &Model, h: FrameHandle, name: &str) -> Option<&'static str> {
    if !model.classicapi {
        return None;
    }
    let of_layer = model.layer_types.get(&h).map_or(&[][..], |t| t.scripts());
    FRAME
        .iter()
        .chain(added(model.arena.frame(h)?.kind))
        .chain(of_layer)
        .copied()
        .find(|k| k.eq_ignore_ascii_case(name))
}

/// Run `script` of `frame` with `args`, if it has a handler; its error is reported.
pub fn run(lua: &Lua, frame: &Table, script: &str, args: Vec<Value>) -> mlua::Result<()> {
    let h = frame_handle_of(lua, frame)?;
    let id = lua.app_data_mut::<Model>().expect("model").frame_id(h);
    if let Err(e) = crate::script::event::fire_widget_handler(lua, id, script, args) {
        lua.app_data_mut::<Model>()
            .expect("model")
            .record_lua_error(&e);
    }
    Ok(())
}

/// `OnEnable` or `OnDisable` of button `h`, whose state was `was` before the engine's
/// `SetEnabled` (`0x779160`) that has now returned: one that changed nothing runs neither
/// (`ButtonEnable_h`).
pub(crate) fn button_enabled(lua: &Lua, h: FrameHandle, was: bool) {
    let mut model = lua.app_data_mut::<Model>().expect("model");
    let on = crate::script::button::is_enabled(&model, h);
    if !model.classicapi || on == was {
        return;
    }
    let id = model.frame_id(h);
    drop(model);
    let script = if on { "OnEnable" } else { "OnDisable" };
    if let Err(e) = crate::script::event::fire_widget_handler(lua, id, script, vec![]) {
        lua.app_data_mut::<Model>()
            .expect("model")
            .record_lua_error(&e);
    }
}

/// [`run`] for the layer's Lua files: `run(frame, script, ...)`.
pub fn runner(lua: &Lua) -> mlua::Result<mlua::Function> {
    lua.create_function(
        |lua, (frame, script, args): (Table, mlua::String, MultiValue)| {
            run(
                lua,
                &frame,
                &script.to_string_lossy(),
                args.into_iter().collect(),
            )
        },
    )
}
