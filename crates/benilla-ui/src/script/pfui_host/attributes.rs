//! Attribute-script delivery through the same legacy/modern argument bridge as stock scripts.
//!
//! Follows ClassicAPI's `frame/Attributes.cpp`.

use crate::script::{Model, ScriptCall};
use mlua::{Function, Lua, MultiValue, Table};

#[cfg(feature = "nampower")]
mod nampower;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum QueuePolicy {
    #[default]
    Automatic,
    Force,
    Never,
    /// Engine-owned release: bypass queuing while retaining the original retry budget.
    Release {
        retry: Option<(u8, u64)>,
        generation: (u64, u64),
    },
}

/// What becomes of the targeting cursor a cast at a unit leaves up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finish {
    /// A ground spell lands at the unit's feet; any other cursor comes down.
    Place,
    /// A ground spell's reticle stays for the player's click; any other cursor comes down.
    HoldGround,
    /// It stays, as a cast by hand leaves it.
    Keep,
}

/// Extension-owned actions share the engine's queue with target, cast and macro calls.
#[derive(Clone, Debug, PartialEq)]
pub enum ClickAction {
    /// The queue policy belongs to this request, including calls made by the same macro.
    Cast {
        call: Box<ScriptCall>,
        policy: QueuePolicy,
    },
    /// Resolve selection-rooted tokens after preceding macro selection calls have committed.
    TargetSpell {
        spell_id: u32,
        pet: bool,
        hops: usize,
    },
    QueueScript {
        body: String,
        priority: u8,
    },
    RunScript {
        body: String,
    },
    /// Cancel extension queues even when the stock API has no active cast/cursor to stop.
    CancelQueue {
        ground_only: bool,
    },
    PetSpell {
        spell_id: u32,
        target: u64,
    },
    /// Nampower's cast at a unit; a ground spell lands at the unit's feet.
    Spell {
        spell_id: u32,
        target: u64,
    },
    /// A cast that named no unit, as Nampower's queue releases it: the engine's cast function
    /// alone, past the toggles its press went through, at the selection or the caster.
    TryCast {
        spell_id: u32,
        on_self: bool,
    },
    /// The spell cast and its reticle placed at `point`, the ground under the cursor in wire
    /// coordinates; with none there it fails as not possible here. `quick`: Nampower's quickcast,
    /// a click for a reticle that is already up, which no range clamp moves.
    GroundSpell {
        spell_id: u32,
        point: Option<[f32; 3]>,
        quick: bool,
    },
    Item {
        guid: u64,
        target: Option<u64>,
    },
    TargetItem {
        guid: u64,
        hops: usize,
    },
    /// `C_Item.UseAtUnit` and `UseItemByName` at a unit: the item used at `unit`, a ground-target
    /// use committed at its feet when `place_ground`, else its reticle left up.
    ItemAtUnit {
        guid: u64,
        unit: u64,
        place_ground: bool,
    },
    Macro {
        input: String,
        named: bool,
        target: Option<u64>,
        button: Option<String>,
    },
    /// The macro body runs after its preceding selection has committed.
    RunMacro {
        input: String,
        named: bool,
        button: Option<String>,
    },
    /// The spell through the cast dispatcher (`0x4b3300`) with `target` in the selection's place.
    CastAt {
        spell_id: u32,
        target: u64,
        finish: Finish,
    },
    /// `StartAttack`: the attack's start leg alone, at `target`, else the selection; an attack
    /// already running is left alone.
    StartAttack {
        target: Option<u64>,
        may_pick: bool,
    },
    /// `StopAttack`: the attack's stop leg alone.
    StopAttack,
    /// `C_Item.UseAtCursor`: the item used, a ground-target use placed at `point`, as
    /// [`Self::GroundSpell`] places its reticle.
    ItemAtPoint {
        guid: u64,
        point: Option<[f32; 3]>,
    },
    /// A profession link clicked in chat: `opener`'s window shows the linker `guid`'s `spells`
    /// at its `rank` and `max_rank` in place of the player's book.
    OpenTradeLink {
        opener: u32,
        guid: u64,
        spells: Vec<u32>,
        rank: u32,
        max_rank: u32,
    },
}

fn target(lua: &Lua, unit: Option<String>) -> mlua::Result<Option<Option<u64>>> {
    match unit {
        Some(unit) => Ok(super::units::guid(lua, &unit)?.map(Some)),
        None => Ok(Some(None)),
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let actions = lua.create_table()?;
    #[cfg(feature = "nampower")]
    nampower::install(lua, &actions)?;
    actions.set(
        "spell",
        lua.create_function(|lua, (spell, unit): (mlua::Value, Option<String>)| {
            let Some(target) = target(lua, unit)? else {
                return Ok(false);
            };
            let spell = super::placement::book_spell(lua, spell)?;
            super::placement::cast_at(lua, spell, target, Finish::Place)
        })?,
    )?;
    actions.set(
        "item",
        lua.create_function(|lua, (item, unit): (mlua::Value, Option<String>)| {
            super::items::use_by_name(lua, item, unit)
        })?,
    )?;
    actions.set(
        "macro",
        lua.create_function(
            |lua,
             (input, named, unit, button): (
                Option<String>,
                bool,
                Option<String>,
                Option<String>,
            )| {
                let Some(input) = input.filter(|input| !input.is_empty()) else {
                    return Ok(false);
                };
                // `Macro::Execute::Saved`: a saved macro that names nothing is no verb, and the
                // click falls through to the handler the wiring chained.
                if named && saved_body(lua, &input).is_none() {
                    return Ok(false);
                }
                let Some(target) = target(lua, unit)? else {
                    return Ok(false);
                };
                crate::script::calls::submit(
                    lua,
                    ScriptCall::PfuiClick(ClickAction::Macro {
                        input,
                        named,
                        target,
                        button,
                    }),
                )?;
                Ok(true)
            },
        )?,
    )?;
    lua.set_named_registry_value("benilla.pfui.attribute_actions", actions)?;
    // OnAttributeChanged runs as an engine script: its error goes to the error function and the
    // log, and the SetAttribute that fired it returns normally.
    let invoke = lua.create_function(
        |lua, (frame, callback, name, value): (Table, Function, mlua::String, mlua::Value)| {
            if let Err(e) = super::super::event::invoke_with_globals(
                lua,
                frame,
                &callback,
                vec![mlua::Value::String(name), value],
            ) {
                lua.app_data_mut::<Model>()
                    .expect("model")
                    .record_lua_error(&e);
            }
            Ok(())
        },
    )?;
    lua.set_named_registry_value("benilla.pfui.attribute_invoke", invoke)
}

/// `Macro::Execute::Saved`'s lookup: a string of digits alone is the macro's 1-based index, any
/// other its name; the body and the id of the macro it names.
fn saved_macro(lua: &Lua, input: &str) -> Option<(String, Option<u32>)> {
    let model = lua.app_data_ref::<Model>().expect("model");
    let index = if input.bytes().all(|b| b.is_ascii_digit()) {
        // `atoi`: digits past an `int` saturate in the CRT; no table holds that many.
        input.parse::<usize>().unwrap_or(usize::MAX)
    } else {
        model.macros.index_by_name(input)
    };
    model
        .macros
        .get(index)
        .map(|m| (m.body.clone(), Some(m.id)))
}

fn saved_body(lua: &Lua, input: &str) -> Option<String> {
    saved_macro(lua, input).map(|(body, _)| body)
}

/// The `macro` verb's run (`frame/Attributes.cpp`): `macrotext` or the saved macro's body through
/// the macro runner ([`super::macro_run::run_body`]: `#` lines skipped, `/stopmacro` honoured, the
/// clicked button passed), with the clicked unit selected; the selection is read off the
/// committed target, as the frame feed has not run again yet.
pub fn run_macro(
    lua: &Lua,
    input: &str,
    named: bool,
    target: Option<u64>,
    button: Option<String>,
) -> mlua::Result<()> {
    super::units::with_macro_target(lua, target, || {
        let (body, id) = if named {
            let Some(found) = saved_macro(lua, input) else {
                return Ok(());
            };
            found
        } else {
            (input.to_string(), None)
        };
        super::macro_run::run_body(lua, &body, id, button);
        Ok(())
    })
}

/// Queued scripts read the selection committed before their turn in the ordered call stream.
pub fn run_script(lua: &Lua, body: &str, target: Option<u64>) -> mlua::Result<()> {
    super::units::with_macro_target(lua, target, || {
        lua.load(body).set_name("@nampower/queued-script").exec()
    })
}

/// The app resolves this token with its live unit resolver before publishing a world mouseover.
pub fn hovered_unit(lua: &Lua) -> mlua::Result<Option<String>> {
    let reader: Option<Function> = lua.named_registry_value("benilla.pfui.attribute_hover")?;
    match reader {
        Some(reader) => reader.call(MultiValue::new()),
        None => Ok(None),
    }
}
