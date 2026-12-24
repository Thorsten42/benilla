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

/// Every frame's (`frame/EnableScripts.cpp`, `frame/Attributes.cpp`).
const FRAME: [&str; 3] = ["OnEnable", "OnDisable", "OnAttributeChanged"];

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

/// A frame type of ClassicAPI's own, which here is a `Frame` with an intrinsic template.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum LayerType {
    Cooldown,
    ModelScene,
}

impl LayerType {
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

/// `object` is made from the intrinsic template `name`.
pub(super) fn made_as(lua: &Lua, object: &Table, name: &str) -> mlua::Result<()> {
    let kind = match name {
        "Cooldown" => LayerType::Cooldown,
        "ModelScene" => LayerType::ModelScene,
        _ => return Ok(()),
    };
    let Ok(h) = frame_handle_of(lua, object) else {
        return Ok(());
    };
    lua.app_data_mut::<Model>()
        .expect("model")
        .layer_types
        .insert(h, kind);
    match kind {
        LayerType::Cooldown => super::cooldown::made(lua, object, h),
        LayerType::ModelScene => Ok(()),
    }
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
