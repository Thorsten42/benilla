//! ClassicAPI's key-binding contexts, as 3.80.2 has them. A command whose `<Binding>` in a
//! `Bindings.xml` names a `bindingContext` ([`NAMES`], in any case) belongs to that context, and a
//! key holds one command for each context beside the binding every other command shares. A press
//! runs the command of the first active context ([`PRIORITY`]) that has one for the key, else the
//! key's own binding; a command found there that nothing declares leaves the key with none.
//!
//! `C_KeyBindings.ActivateBindingContext(newContext)` and `DeactivateBindingContext(context)` turn
//! a context on and off and `IsBindingContextActive(context)` tells which is on; no event follows,
//! and every interface load starts with None alone. `GetBindingContextForAction(action)` names a
//! command's. `SetBinding(key[, command[, context]])` binds a command in its own context, refuses
//! one of another context than the given, and with no command clears the given one's.
//! `GetBindingAction(key[, checkOverride[, context]])` reads one context, active or not.
//!
//! The keys live beside the binding sets ([`crate::script::keybind`]) and are loaded, saved and
//! written with them, a plain `bind` line each, so the command alone tells a file's reader where a
//! line belongs: one whose command no file has declared yet is an ordinary binding, as in the DLL.
//!
//! Follows ClassicAPI's `bindings/Context.cpp`.

use std::collections::HashMap;

use mlua::{Function, Lua, Value};

use super::client_errors::{bad_argument, enum_arg};
use super::{binding_commands, data_loads};
use crate::script::binding_abi::{is_number, optional_string};
use crate::script::keybind::{normalize_binding_key, KeyBinding, KeybindState};
use crate::script::{Model, UiScript};

const COUNT: usize = 10;

/// `Enum.BindingContext` by value.
const NAMES: [&str; COUNT] = [
    "None",
    "HousingEditor",
    "HousingEditorBasicDecorMode",
    "HousingEditorExpertDecorMode",
    "HousingEditorCustomizeMode",
    "HousingEditorCleanupMode",
    "HousingEditorLayoutMode",
    "HousingEditorBasicAndExpertDecorMode",
    "HousingEditorExteriorCustomizationMode",
    "GamepadModeInGameCore",
];

const NONE: usize = 0;

/// The order a press asks the contexts in; None, the key's own binding, comes after them all.
const PRIORITY: [usize; COUNT - 1] = [8, 6, 5, 4, 3, 2, 7, 1, 9];

/// The set of [`Contexts::sets`] the dispatch reads; 0 and 1 are the stored sets 1 and 2.
const LIVE: usize = 2;

/// One key of a set and its command in each context, None's always empty.
#[derive(Clone)]
struct Key {
    key: String,
    commands: [Option<String>; COUNT],
}

/// The contexts of one VM: the commands that belong to one, which are active, and the keys.
#[derive(Clone)]
pub(crate) struct Contexts {
    /// A command's context, by its name in capitals.
    of: HashMap<String, usize>,
    active: [bool; COUNT],
    sets: [Vec<Key>; 3],
}

impl Default for Contexts {
    fn default() -> Self {
        Self {
            of: HashMap::new(),
            active: std::array::from_fn(|context| context == NONE),
            sets: Default::default(),
        }
    }
}

/// No command: none given, an empty one, or "NONE".
fn no_command(command: Option<&str>) -> bool {
    command.is_none_or(|c| c.is_empty() || c.eq_ignore_ascii_case("NONE"))
}

impl Contexts {
    fn context_of(&self, command: Option<&str>) -> usize {
        command
            .and_then(|c| self.of.get(&c.to_ascii_uppercase()).copied())
            .unwrap_or(NONE)
    }

    /// The `bindingContext` a `<Binding>` names: a name nothing has, and None's, change nothing.
    pub(super) fn declare(&mut self, command: &str, context: &str) {
        let context = NAMES
            .iter()
            .position(|name| name.eq_ignore_ascii_case(context))
            .unwrap_or(NONE);
        if context != NONE {
            self.of.insert(command.to_ascii_uppercase(), context);
        }
    }

    /// `command` on `key` in one context of a set, or nothing there with no command. A key keeps
    /// its place in the set, which is the order a command's keys are listed in.
    fn bind(&mut self, set: usize, key: &str, command: Option<&str>, context: usize) {
        let keys = &mut self.sets[set];
        let at = keys.iter().position(|k| k.key == key);
        if no_command(command) {
            if let Some(at) = at {
                keys[at].commands[context] = None;
                if keys[at].commands.iter().all(Option::is_none) {
                    keys.remove(at);
                }
            }
            return;
        }
        let at = at.unwrap_or_else(|| {
            keys.push(Key {
                key: key.to_owned(),
                commands: Default::default(),
            });
            keys.len() - 1
        });
        keys[at].commands[context] = command.map(str::to_owned);
    }

    /// The live keys of a command that belongs to a context, `None` for one that does not.
    pub(crate) fn keys_of(&self, command: &str) -> Option<Vec<&String>> {
        let context = self.context_of(Some(command));
        let holds = |key: &&Key| {
            key.commands[context]
                .as_ref()
                .is_some_and(|c| c.eq_ignore_ascii_case(command))
        };
        (context != NONE).then(|| {
            self.sets[LIVE]
                .iter()
                .filter(holds)
                .map(|k| &k.key)
                .collect()
        })
    }

    /// What a press of `key` runs by the active contexts, if one of them has a command for it.
    pub(super) fn runs(&self, key: &str) -> Option<&str> {
        self.sets[LIVE]
            .iter()
            .find(|k| k.key == key)
            .and_then(|k| self.resolve(k))
    }

    fn resolve<'a>(&self, key: &'a Key) -> Option<&'a str> {
        PRIORITY
            .iter()
            .filter(|&&context| self.active[context])
            .find_map(|&context| key.commands[context].as_deref())
    }

    /// `LoadBindings`: the live set as stored set `source` is, none for the defaults.
    pub(crate) fn load(&mut self, source: u32) {
        self.sets[LIVE] = (source as usize)
            .checked_sub(1)
            .filter(|&set| set < LIVE)
            .map_or_else(Vec::new, |set| self.sets[set].clone());
    }

    /// `SaveBindings`: set `which` (1 or 2) as the live one is.
    pub(crate) fn save(&mut self, which: u32) {
        self.sets[which as usize - 1] = self.sets[LIVE].clone();
    }

    /// Every key of a set with each command it has in a context, set 3 the live one.
    pub(crate) fn pairs(&self, which: u32) -> impl Iterator<Item = KeyBinding> + '_ {
        self.sets[which as usize - 1].iter().flat_map(|k| {
            let commands = k.commands.iter().flatten();
            commands.map(|command| (k.key.clone(), command.clone()))
        })
    }
}

impl KeybindState {
    /// `SetBinding` for a command of a context: whether it was one, and is bound there.
    pub(crate) fn bind_context_command(&mut self, key: &str, command: Option<&str>) -> bool {
        let context = self.contexts.context_of(command);
        if context == NONE {
            return false;
        }
        self.contexts.bind(LIVE, key, command, context);
        true
    }
}

impl UiScript {
    /// Take the lines of commands that belong to a context out of a set's file, `(command, keys)`
    /// each, as `(key, command)`.
    pub fn take_context_bindings(&self, lines: &mut Vec<(String, Vec<String>)>) -> Vec<KeyBinding> {
        let model = self.model_ref();
        let mut taken = Vec::new();
        lines.retain(|(command, keys)| {
            let ordinary = model.keybinds.contexts.context_of(Some(command)) == NONE;
            if !ordinary {
                taken.extend(keys.iter().map(|key| (key.clone(), command.clone())));
            }
            ordinary
        });
        taken
    }

    /// Stored set `which` (1 account, 2 character) takes the keys of its file's context commands
    /// ([`Self::take_context_bindings`]) in place of those it held.
    pub fn seed_context_bindings(&mut self, which: u32, keys: &[KeyBinding]) {
        if !matches!(which, 1 | 2) {
            return;
        }
        let set = which as usize - 1;
        let mut model = self.model_mut();
        let contexts = &mut model.keybinds.contexts;
        contexts.sets[set].clear();
        for (key, command) in keys {
            if let Some(key) = normalize_binding_key(key) {
                let context = contexts.context_of(Some(command));
                contexts.bind(set, &key, Some(command), context);
            }
        }
    }
}

/// `live` with each key's command by the active contexts in place of its own binding.
pub(super) fn overlay(keybinds: &KeybindState, live: &mut Vec<KeyBinding>) {
    for key in &keybinds.contexts.sets[LIVE] {
        let Some(command) = keybinds.contexts.resolve(key) else {
            continue;
        };
        live.retain(|(k, _)| *k != key.key);
        if binding_commands::is_direct(command) || keybinds.knows(command) {
            live.push((key.key.clone(), command.to_owned()));
        }
    }
}

/// The context an optional argument names: a number from 0 up to the last one, anything else none.
fn given(lua: &Lua, value: Value) -> Option<usize> {
    is_number(lua, value)
        .filter(|n| (0.0..COUNT as f64).contains(n))
        .map(|n| n as usize)
}

/// `GetBindingAction`'s third argument: the command `key` has in that context, "" for none;
/// `None` when it names no context but the key's own binding.
pub(super) fn action_in(lua: &Lua, key: &str, context: Value) -> Option<String> {
    let context = given(lua, context).filter(|&context| context != NONE)?;
    let key = normalize_binding_key(key)?;
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let command = model.keybinds.contexts.sets[LIVE]
        .iter()
        .find(|k| k.key == key)
        .and_then(|k| k.commands[context].clone());
    Some(command.unwrap_or_default())
}

fn context_arg(lua: &Lua, value: Value, usage: &str) -> mlua::Result<usize> {
    enum_arg(lua, value, 1, COUNT as u32 - 1, usage)?
        .map(|context| context as usize)
        .ok_or_else(|| bad_argument(1, None, None, usage))
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    // `SetBinding(key[, command[, context]])`: the stock verb binds a command in its own context
    // (`KeybindState::set_binding`), so a given one is asked for only where it says more.
    let stock: Function = globals.get("SetBinding")?;
    globals.set(
        "SetBinding",
        lua.create_function(move |lua, (key, command, context): (Value, Value, Value)| {
            let given = given(lua, context);
            let name = optional_string(lua, &command);
            let (Some(given), Some(typed)) = (given, optional_string(lua, &key)) else {
                return stock.call::<Value>((key, command));
            };
            let none = no_command(name.as_deref());
            let own = {
                let model = lua.app_data_ref::<Model>().expect("model app_data");
                model.keybinds.contexts.context_of(name.as_deref())
            };
            if !none && own != given {
                return Ok(Value::Nil);
            }
            if !none || given == NONE {
                return stock.call::<Value>((key, command));
            }
            let Some(key) = normalize_binding_key(&typed) else {
                return Ok(Value::Nil);
            };
            crate::script::tick::verb(lua, |model| {
                model.keybinds.contexts.bind(LIVE, &key, None, given);
                model.keybinds.bump();
                model.raise("UPDATE_BINDINGS", Vec::new());
            });
            Ok(Value::Integer(1))
        })?,
    )?;

    let table = data_loads::namespace(lua, "C_KeyBindings")?;
    for (name, on, usage) in [
        (
            "ActivateBindingContext",
            true,
            "C_KeyBindings.ActivateBindingContext(newContext)",
        ),
        (
            "DeactivateBindingContext",
            false,
            "C_KeyBindings.DeactivateBindingContext(context)",
        ),
    ] {
        table.set(
            name,
            lua.create_function(move |lua, value: Value| {
                let context = context_arg(lua, value, usage)?;
                let mut model = lua.app_data_mut::<Model>().expect("model app_data");
                let keybinds = &mut model.keybinds;
                if std::mem::replace(&mut keybinds.contexts.active[context], on) != on {
                    keybinds.bump();
                }
                Ok(())
            })?,
        )?;
    }
    table.set(
        "IsBindingContextActive",
        lua.create_function(|lua, value: Value| {
            let usage = "local isActive = C_KeyBindings.IsBindingContextActive(context)";
            let context = context_arg(lua, value, usage)?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.keybinds.contexts.active[context])
        })?,
    )?;
    table.set(
        "GetBindingContextForAction",
        lua.create_function(|lua, action: Value| {
            let Some(action) = optional_string(lua, &action) else {
                let usage = "local context = C_KeyBindings.GetBindingContextForAction(action)";
                return Err(bad_argument(1, None, None, usage));
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.keybinds.contexts.context_of(Some(&action)))
        })?,
    )
}
