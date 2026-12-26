//! ClassicAPI's modified clicks, 4.3.4's `MODIFIEDCLICK`: a named action that is active while its
//! modifier keys are held, with a mouse button or without one ("ALT", "SHIFT-BUTTON1", "NONE").
//! `IsModifiedClick`, `GetModifiedClick`, `SetModifiedClick`, `GetNumModifiedClickActions` and
//! `GetModifiedClickAction` read and write the live set.
//!
//! An action is declared by a `<ModifiedClick action="NAME" default="BINDING"/>` node of a
//! `Bindings.xml`, ClassicAPI's own ([`ACTIONS`]) ahead of every addon's. Its binding lives in the
//! key binding sets beside the keys ([`crate::script::keybind`]): `LoadBindings` and
//! `SaveBindings` copy it with them, and a set's file holds a `modifiedclick BINDING ACTION` line
//! for each action not left at its default ([`file_lines`]).
//!
//! Deviation: an action declared after the sets were read, an addon's loaded on demand, has its
//! stored binding or its default in every set, and a stored binding nothing has declared is kept
//! in the file, because the DLL leaves such an action without a binding in the live set and drops
//! its line at the next save.
//!
//! Follows ClassicAPI's `bindings/ModifiedClick.cpp`.

use mlua::{Lua, MultiValue, Value};

use super::{click_events, modifier_keys};
use crate::script::binding_abi::{flag, is_number, optional_string};
use crate::script::{Model, UiScript};
use crate::status::Status;

/// ClassicAPI's own actions with their defaults, in its `Bindings.xml`'s order.
const ACTIONS: [(&str, &str); 19] = [
    ("SELFCAST", "ALT"),
    ("FOCUSCAST", "NONE"),
    ("MOUSEOVERCAST", "NONE"),
    ("AUTOLOOTTOGGLE", "SHIFT"),
    ("MAILAUTOLOOTTOGGLE", "SHIFT"),
    ("STICKYCAMERA", "CTRL"),
    ("CHATLINK", "SHIFT-BUTTON1"),
    ("DRESSUP", "CTRL-BUTTON1"),
    ("SOCKETITEM", "SHIFT-BUTTON2"),
    ("SPLITSTACK", "SHIFT"),
    ("PICKUPACTION", "SHIFT"),
    ("PICKUPITEM", "SHIFT"),
    ("COMPAREITEMS", "SHIFT"),
    ("OPENALLBAGS", "SHIFT"),
    ("QUESTWATCHTOGGLE", "SHIFT"),
    ("TOKENWATCHTOGGLE", "SHIFT"),
    ("SHOWITEMFLYOUT", "ALT"),
    ("SHOWMULTICASTFLYOUT", "ALT"),
    ("TRADESEARCHADD", "SHIFT"),
];

/// The mouse buttons `BUTTON1` to `BUTTON9` name.
const BUTTONS: [&str; 9] = [
    "LeftButton",
    "RightButton",
    "MiddleButton",
    "Button4",
    "Button5",
    "Button6",
    "Button7",
    "Button8",
    "Button9",
];

/// What a set holds for one action: the modifier sides ([`modifier_keys::held`]'s bits) and the
/// mouse button, 1 to 9, or 0 for none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Binding {
    sides: u8,
    button: u8,
}

impl Binding {
    /// `SetBinding`'s reading: no text, "" and "NONE" bind nothing; "BUTTON" takes the number after
    /// it and one character; a text with anything left is refused.
    fn parse(text: Option<&str>) -> Option<Binding> {
        let Some(text) = text.filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("NONE")) else {
            return Some(Binding::default());
        };
        let (sides, mut rest) = modifier_keys::parse(text);
        let mut button = 0;
        if rest
            .get(..6)
            .is_some_and(|head| head.eq_ignore_ascii_case("BUTTON"))
        {
            let mut number = rest[6..].chars();
            button = leading_number(number.as_str())
                .filter(|n| (1..=BUTTONS.len()).contains(n))
                .map_or(0, |n| n as u8);
            number.next();
            rest = number.as_str();
        }
        rest.is_empty().then_some(Binding { sides, button })
    }

    /// `GetBinding`'s text: ALT, CTRL and SHIFT, each bare or by its side, then the button.
    fn text(self) -> String {
        let mut parts: Vec<String> = Vec::new();
        for (at, name) in [(4, "ALT"), (2, "CTRL"), (0, "SHIFT")] {
            match (self.sides >> at) & 3 {
                0 => {}
                1 => parts.push(format!("L{name}")),
                2 => parts.push(format!("R{name}")),
                _ => parts.push(name.to_string()),
            }
        }
        if self.button != 0 {
            parts.push(format!("BUTTON{}", self.button));
        }
        if parts.is_empty() {
            return "NONE".to_string();
        }
        parts.join("-")
    }

    /// `IsActive`: one of its modifier keys held, if it has any, and its button the one clicking,
    /// if it has one and a click runs.
    fn active(self, lua: &Lua) -> bool {
        if self == Binding::default() {
            return false;
        }
        if self.sides != 0 && modifier_keys::held(lua) & self.sides == 0 {
            return false;
        }
        self.button == 0
            || click_events::current_button(lua)
                .is_none_or(|button| button == BUTTONS[usize::from(self.button) - 1])
    }
}

/// `atoi`: the number at the start of `text`, after blanks and a sign.
fn leading_number(text: &str) -> Option<usize> {
    let text = text.trim_start();
    let text = text.strip_prefix('+').unwrap_or(text);
    let end = text
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(text.len());
    text[..end].parse().ok()
}

/// One declared action: its default, and what each set holds when it is not the default.
#[derive(Clone)]
struct Click {
    action: String,
    default: Binding,
    held: [Option<Binding>; 3],
}

/// The sets of [`Click::held`]: 1 and 2 as `SaveBindings` numbers them, and the live one.
const LIVE: usize = 2;

/// The declared actions in order, and the bindings the sets hold for actions nothing declared yet.
#[derive(Clone, Default)]
pub(crate) struct ModifiedClicks {
    clicks: Vec<Click>,
    waiting: [Vec<(String, Binding)>; 3],
}

impl ModifiedClicks {
    fn find(&self, action: &str) -> Option<&Click> {
        self.clicks
            .iter()
            .find(|c| c.action.eq_ignore_ascii_case(action))
    }

    fn live(&self, click: &Click) -> Binding {
        click.held[LIVE].unwrap_or(click.default)
    }

    /// Add `action`, unless there is one of the name.
    fn declare(&mut self, action: &str, default: Option<&str>) -> bool {
        if self.find(action).is_some() {
            return false;
        }
        let held = std::array::from_fn(|set| {
            let waiting = &mut self.waiting[set];
            let at = waiting
                .iter()
                .position(|(name, _)| name.eq_ignore_ascii_case(action))?;
            Some(waiting.remove(at).1)
        });
        self.clicks.push(Click {
            action: action.to_string(),
            default: Binding::parse(default).unwrap_or_default(),
            held,
        });
        true
    }

    /// `LoadBindings`: the live set as set `source` is, 0 for the defaults.
    pub(crate) fn load(&mut self, source: u32) {
        let stored = (source as usize).checked_sub(1).filter(|&set| set < LIVE);
        for click in &mut self.clicks {
            click.held[LIVE] = stored.and_then(|set| click.held[set]);
        }
        self.waiting[LIVE] = stored.map_or_else(Vec::new, |set| self.waiting[set].clone());
    }

    /// `SaveBindings`: set `which` (1 or 2) as the live one is.
    pub(crate) fn save(&mut self, which: u32) {
        let set = which as usize - 1;
        for click in &mut self.clicks {
            click.held[set] = click.held[LIVE];
        }
        self.waiting[set] = self.waiting[LIVE].clone();
    }

    /// A stored set's file read into set `which`: the defaults, then the file's lines in order.
    fn seed(&mut self, which: u32, lines: &[(String, String)]) {
        let set = which as usize - 1;
        self.waiting[set].clear();
        for click in &mut self.clicks {
            click.held[set] = None;
        }
        for (binding, action) in lines {
            let Some(binding) = Binding::parse(Some(binding)) else {
                continue;
            };
            match self
                .clicks
                .iter_mut()
                .find(|c| c.action.eq_ignore_ascii_case(action))
            {
                Some(click) => click.held[set] = Some(binding),
                None => {
                    self.waiting[set].retain(|(name, _)| !name.eq_ignore_ascii_case(action));
                    self.waiting[set].push((action.clone(), binding));
                }
            }
        }
    }

    /// Set `which`'s lines for its file ([`file_lines`]).
    fn lines(&self, which: u32) -> Vec<(String, String)> {
        let set = which as usize - 1;
        self.clicks
            .iter()
            .filter_map(|c| Some((&c.action, c.held[set]?)))
            .chain(self.waiting[set].iter().map(|(name, b)| (name, *b)))
            .map(|(action, binding)| (binding.text(), action.clone()))
            .collect()
    }
}

/// The `modifiedclick BINDING ACTION` lines of a binding file, as `(binding, action)`: after
/// blanks, the word in any case, the binding up to the next space and the rest of the line the
/// action.
pub fn file_lines(text: &str) -> Vec<(String, String)> {
    const WORD: &str = "modifiedclick ";
    text.split(['\r', '\n'])
        .filter_map(|line| {
            let line = line.trim_start_matches([' ', '\t']);
            let rest = line
                .get(..WORD.len())
                .filter(|head| head.eq_ignore_ascii_case(WORD))
                .map(|_| &line[WORD.len()..])?;
            let (binding, action) = rest.trim_start_matches(' ').split_once(' ')?;
            Some((binding.to_string(), action.to_string()))
        })
        .collect()
}

/// Whether `action` is active under the live set; a text that starts with modifier names asks for
/// those keys, a bare name for either side; none at all for any modifier key or active action.
pub(crate) fn is_modified(lua: &Lua, action: Option<&str>) -> bool {
    let held = modifier_keys::held(lua);
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let clicks = &model.keybinds.clicks;
    let Some(action) = action else {
        return held != 0 || clicks.clicks.iter().any(|c| clicks.live(c).active(lua));
    };
    let (sides, _) = modifier_keys::parse(action);
    if sides == 0 {
        return clicks
            .find(action)
            .is_some_and(|c| clicks.live(c).active(lua));
    }
    [3u8, 12, 48].iter().all(|pair| {
        let asked = sides & pair;
        asked == 0 || held & asked != 0
    })
}

impl UiScript {
    /// Declare the actions of the `Bindings.xml` at `path` ([`declare`]) during the UI load.
    pub fn declare_modified_clicks(&self, xml: &str, path: &str) {
        self.report_load_status(declare(self.lua(), xml, path));
    }

    /// Stored set `which` (1 account, 2 character) takes the lines of its file ([`file_lines`]).
    pub fn seed_modified_clicks(&mut self, which: u32, lines: &[(String, String)]) {
        if matches!(which, 1 | 2) {
            self.model_mut().keybinds.clicks.seed(which, lines);
        }
    }

    /// The lines of stored set `which` (1 account, 2 character) for its file, as [`file_lines`]
    /// reads them.
    pub fn modified_click_lines(&self, which: u32) -> Vec<(String, String)> {
        if !matches!(which, 1 | 2) {
            return Vec::new();
        }
        self.model_ref().keybinds.clicks.lines(which)
    }
}

/// Declare the `<ModifiedClick>` nodes of the `Bindings.xml` at `path`, ahead of its bindings: the
/// root's own children, one with no action or with a name there already warned of in the load's
/// record. Its `<Binding>` nodes declare their contexts here too ([`super::binding_contexts`]). A
/// file that does not parse is the bindings loader's to report.
pub(crate) fn declare(lua: &Lua, xml: &str, path: &str) -> Status {
    let mut status = Status::default();
    if !super::layer_installed(lua) {
        return status;
    }
    let repaired;
    let document = match roxmltree::Document::parse(xml) {
        Ok(document) => document,
        Err(roxmltree::Error::UnknownNamespace(..)) => {
            repaired = crate::framexml::bind_undeclared_prefixes(xml);
            let Ok(document) = roxmltree::Document::parse(&repaired) else {
                return status;
            };
            document
        }
        Err(_) => return status,
    };
    let path = crate::status::install_path(path);
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    for node in document.root_element().children() {
        let tag = node.tag_name().name();
        let attribute = |name: &str| {
            node.attributes()
                .find(|a| a.name().eq_ignore_ascii_case(name))
                .map(|a| a.value())
                .filter(|value| !value.is_empty())
        };
        if tag.eq_ignore_ascii_case("Binding") {
            if let (Some(name), Some(context)) = (attribute("name"), attribute("bindingContext")) {
                model.keybinds.contexts.declare(name, context);
            }
            continue;
        }
        if !tag.eq_ignore_ascii_case("ModifiedClick") {
            continue;
        }
        let Some(action) = attribute("action") else {
            status.report(1, format!("Found modified click with no action in {path}"));
            continue;
        };
        if !model.keybinds.clicks.declare(action, attribute("default")) {
            status.report(
                1,
                format!("Modified click {action} is defined more than once in {path}"),
            );
        }
    }
    status
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    {
        let mut model = lua.app_data_mut::<Model>().expect("model app_data");
        for (action, default) in ACTIONS {
            model.keybinds.clicks.declare(action, Some(default));
        }
    }
    let globals = lua.globals();
    globals.set(
        "IsModifiedClick",
        lua.create_function(|lua, action: Value| {
            let action = optional_string(lua, &action);
            Ok(flag(is_modified(lua, action.as_deref())))
        })?,
    )?;
    globals.set(
        "GetModifiedClick",
        lua.create_function(|lua, action: Value| {
            let Some(action) = optional_string(lua, &action) else {
                return Err(mlua::Error::runtime("Usage: GetModifiedClick(\"action\")"));
            };
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let clicks = &model.keybinds.clicks;
            Ok(clicks.find(&action).map(|c| clicks.live(c).text()))
        })?,
    )?;
    globals.set(
        "SetModifiedClick",
        lua.create_function(|lua, (action, binding): (Value, Value)| {
            let Some(action) = optional_string(lua, &action) else {
                return Err(mlua::Error::runtime(
                    "Usage: SetModifiedClick(\"action\", \"binding\")",
                ));
            };
            let binding = optional_string(lua, &binding);
            let mut model = lua.app_data_mut::<Model>().expect("model app_data");
            let click = model
                .keybinds
                .clicks
                .clicks
                .iter_mut()
                .find(|c| c.action.eq_ignore_ascii_case(&action));
            match (click, Binding::parse(binding.as_deref())) {
                (Some(click), Some(binding)) => {
                    click.held[LIVE] = Some(binding);
                    Ok(MultiValue::new())
                }
                _ => Err(mlua::Error::runtime(format!(
                    "SetModifiedClick(): Unknown action ({action}) or binding ({})",
                    binding.as_deref().unwrap_or("(null)")
                ))),
            }
        })?,
    )?;
    globals.set(
        "GetNumModifiedClickActions",
        lua.create_function(|lua, ()| {
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            Ok(model.keybinds.clicks.clicks.len())
        })?,
    )?;
    globals.set(
        "GetModifiedClickAction",
        lua.create_function(|lua, index: Value| {
            let index = is_number(lua, index)
                .ok_or_else(|| mlua::Error::runtime("Usage: GetModifiedClickAction(index)"))?;
            let model = lua.app_data_ref::<Model>().expect("model app_data");
            let clicks = &model.keybinds.clicks.clicks;
            Ok((index >= 1.0)
                .then(|| clicks.get(index as usize - 1))
                .flatten()
                .map(|c| c.action.clone()))
        })?,
    )?;
    Ok(())
}
