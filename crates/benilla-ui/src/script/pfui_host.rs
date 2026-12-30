//! Gated connections from the optional pfUI extension to the stock VM's state.
//! A feature-enabled build still uses the stock ABI until the extension installs its VM flag.
//!
//! The layer's root: install order, the timer pass and the event raise. Each module names the
//! ClassicAPI source it follows in its own header.

use mlua::{Function, IntoLuaMulti, Lua, MultiValue, Table, Value};

pub mod addon_load;
pub mod addon_times;
pub mod addons;
pub mod anim_steps;
pub mod area_loot;
pub mod attention;
pub mod attributes;

/// Registry key of the set of event names ClassicAPI and Nampower reserve in the engine's table.
pub const RESERVED_EVENTS: &str = "benilla.pfui.reserved_events";

/// 1.12 Lua's `luaL_argerror` text (`bad argument #%d to `%s' (%s)`), as a C function raises it:
/// `luaL_where` adds no position for a C frame.
pub(crate) fn arg_error(slot: u32, function: &str, message: &str) -> String {
    format!("bad argument #{slot} to `{function}' ({message})")
}
pub mod auras;
pub mod autocomplete;
pub mod average_level;
pub use super::nameplate::pfui::stacking::{PlateBox, PlateDepth};
pub use super::nameplate::pfui::PlateSideQuery;
pub use super::reputation::pfui::{FactionRecord, FactionRecordQuery};
pub use guid_events::parse_guid;
mod action_find;
pub mod auction_house;
pub mod auto_loot;
pub mod bar_fill;
pub mod binding_commands;
pub(crate) mod binding_contexts;
mod bubbles;
pub mod camera_center;
pub mod casts;
mod centered_cursor;
mod character_order;
pub mod chat_event;
mod chat_info;
pub mod chat_name_colors;
pub mod chat_tokens;
pub(crate) mod click_events;
pub mod client_errors;
pub mod cooldown;
mod cooldown_sweep;
mod cursor;
pub mod data_loads;
pub mod defaults;
mod descriptors;
pub mod dressup_slots;
pub mod durations;
pub mod editbox_arrows;
mod editbox_caret;
pub mod editbox_extras;
pub(crate) mod editbox_user_input;
mod engine;
pub(crate) mod enter_leave_motion;
pub(crate) mod equipment_actions;
pub mod event_callbacks;
pub mod event_dispatch;
pub mod extra_scripts;
pub(crate) mod font_info;
pub(crate) mod frame_attributes;
pub mod frame_extras;
pub mod frame_mouseover;
pub mod frame_stack;
pub mod gamepad;
pub mod gossip_info;
pub mod group_events;
mod group_verbs;
pub(crate) mod guid_events;
pub(crate) mod handler_names;
pub mod held_mouse;
mod highlight_lock;
mod ignore_parent_alpha;
pub(crate) mod import;
pub mod inline_texture;
pub mod input_events;
pub mod input_flags;
pub mod interact;
pub mod interaction;
pub mod interface_style;
pub mod interrupts;
pub mod item_ids;
pub mod item_search;
pub mod items;
pub mod key_state;
pub(crate) mod line;
pub mod line_of_sight;
pub mod macro_display;
pub(crate) mod macro_primary_spell;
pub mod macro_run;
pub mod macro_verbs;
pub(crate) mod mail;
pub mod maps;
pub(crate) mod mask;
mod merchant;
pub(crate) mod message_history;
pub(crate) mod min_max;
pub mod minimap_tracking;
pub mod mirror_timers;
mod model_animation;
mod model_camera;
mod model_clip;
mod model_display;
mod model_keep;
mod model_kits;
pub mod model_scene;
pub(crate) mod model_scripts;
pub mod modified_clicks;
pub mod modifier_keys;
pub mod monitors;
pub(crate) mod motion_focus;
pub(crate) mod mouse_input;
pub(crate) mod mouse_press;
mod nearest;
pub(crate) mod override_bindings;
pub mod own_globals;
pub(crate) mod own_methods;
mod pet_bar;
pub mod pet_slots;
pub mod placement;
pub mod player_info;
pub mod player_stats;
pub mod player_status;
pub(crate) mod pointer_order;
pub mod portrait_subjects;
pub mod professions;
pub mod profile;
mod pvp_flag;
pub mod quests;
mod radial;
mod recipes;
pub(crate) mod region_attributes;
pub mod region_input;
pub(crate) mod region_types;
pub mod registered;
pub mod runner;
pub mod scene_mover;
pub mod script_args;
pub mod script_bindings;
mod scripted_input;
pub mod self_resurrect;
pub mod session;
pub mod shape;
pub(crate) mod sizes;
pub mod slider_pages;
pub mod social;
pub mod soft_targets;
pub mod sounds;
pub mod source_location;
pub mod spell_description;
pub mod spell_effective;
pub mod spell_icons;
pub mod spell_state;
pub mod swim_commands;
pub mod tab;
mod talent_preview;
pub mod target_item;
pub mod text_metrics;
pub mod tiling;
pub mod tooltip_hyperlink;
pub mod tooltip_layout;
pub(crate) mod tooltip_subjects;
pub mod totems;
pub mod trade_skill_filter;
mod unit_names;
pub mod unit_position;
pub mod unit_readers;
pub mod units;
pub(crate) mod xml;
pub mod xml_colors;

/// The `GetTime` clock, in seconds.
pub fn now(lua: &Lua) -> f64 {
    lua.app_data_ref::<super::Model>()
        .map_or(0.0, |model| model.now)
}

/// The key a frame registers under for an event the 1.12 table lacks: the name as given, once the
/// extension is installed in an in-game VM. ClassicAPI's events (`PLAYER_SWING`, the modern aura
/// and cast events) are the extension's to fire, and the stock table would drop their listeners.
pub(crate) fn extension_event(model: &super::Model, name: &str) -> Option<String> {
    (model.pfui_cursor.is_some() && model.vm == super::glue::VmKind::InGame)
        .then(|| name.to_string())
}

/// When each event was last registered and each CVar last written, on one count.
#[derive(Clone, Default)]
pub(crate) struct RegisterOrder {
    count: u64,
    events: std::collections::HashMap<String, u64>,
    cvars: std::collections::HashMap<String, u64>,
}

impl RegisterOrder {
    pub(crate) fn registered(&mut self, event: &str) {
        self.count += 1;
        self.events.insert(event.to_string(), self.count);
    }

    pub(crate) fn written(&mut self, cvar: &str) {
        self.count += 1;
        self.cvars.insert(cvar.to_ascii_lowercase(), self.count);
    }
}

/// Whether a frame registered one of `events` after the last write of `cvar`: Nampower's
/// `RegisterEvent` hook switches an event's setting on, until a `SetCVar` sets it again.
pub fn registered_since_write(lua: &Lua, events: &[&str], cvar: &str) -> bool {
    lua.app_data_ref::<super::Model>().is_some_and(|model| {
        let order = &model.pfui_order;
        let written = order.cvars.get(&cvar.to_ascii_lowercase()).copied();
        events
            .iter()
            .filter_map(|event| order.events.get(*event))
            .any(|at| Some(*at) > written)
    })
}

/// `GetNetStats`' latency in ms, 0 with none measured.
pub fn latency_ms(lua: &Lua) -> u32 {
    lua.app_data_ref::<super::Model>()
        .map_or(0, |model| model.net_latency_ms)
}

/// Timer callbacks are protected individually, but errors still belong in the VM error stream.
pub fn report_error(lua: &Lua, message: String) {
    lua.app_data_mut::<super::Model>()
        .expect("model")
        .record_error(message.clone());
}

/// The seconds the current tick advanced, the same value its `OnUpdate` scripts receive
/// (ClassicAPI's `time/TickTime.cpp` reads the engine's frame-pass delta).
pub fn tick_elapsed(lua: &Lua) -> f32 {
    lua.app_data_ref::<super::Model>()
        .map_or(0.0, |model| model.tick_elapsed)
}

/// The tracking spell in effect and the icon ClassicAPI's `GetTrackingInfo` shows for it: its
/// `ActiveIconID` icon, else its own (`spell/Tracking.cpp`).
pub fn tracking(lua: &Lua) -> Option<(u32, Option<String>)> {
    let model = lua.app_data_ref::<super::Model>()?;
    let tracking = model.tracking.as_ref()?;
    let icon = tracking
        .active_icon
        .clone()
        .or_else(|| tracking.icon.clone());
    Some((tracking.spell_id, icon))
}

/// The engine's own functions ClassicAPI registers in the glue state too: `RegisterCVar`,
/// `GetCVar`, `GetCVarDefault` and `SetCVar` (`cvar/Glue.cpp`), `RunScript` (`script/Run.cpp`) and
/// `import` (`script/Import.cpp`).
pub fn install_glue(lua: &Lua) -> mlua::Result<()> {
    super::cvars::install_globals(lua)?;
    super::client::install_run_script(lua)?;
    event_dispatch::install(lua);
    import::install(lua)?;
    character_order::install(lua)?;
    player_status::install_glue(lua)?;
    centered_cursor::install(lua)?;
    interface_style::install(lua)?;
    install_temp_cvars(lua)
}

/// ClassicAPI's `C_CVar.SetTempCVar` and `C_CVar.RemoveTempCVar` (`cvar/Temp.cpp`), on the state's
/// `C_CVar` table.
pub fn install_temp_cvars(lua: &Lua) -> mlua::Result<()> {
    super::cvars::install_temp(lua)
}

/// The registry key of the `C_Timer` queue's pass, which the extension's timers set.
pub const TIMER_PASS: &str = "benilla.pfui.timer_pass";

/// ClassicAPI's `C_Timer` queue. Its timers ride the world tick `0x66fd50`, which the world frame's
/// render calls (`CGWorldFrame::OnRender` `0x482ea0`, at `0x483297`) in the draw pass: a frame's
/// timers fire after every `OnUpdate` of its walk, so a deferred scan sees what those updates made,
/// and none fire under the loading screen, where no draw pass runs.
pub(super) fn run_timers(lua: &Lua) {
    let Ok(Some(pass)) = lua.named_registry_value::<Option<Function>>(TIMER_PASS) else {
        return;
    };
    if let Err(e) = pass.call::<()>(()) {
        report_error(lua, e.to_string());
    }
}

/// The registry key of the pass at the head of each UI frame, before its pump's `OnUpdate` walk,
/// with the frame's elapsed seconds: ClassicAPI's `Tick::FrameTick::AutoSubscribeBefore`, at the
/// head of the render callback `0x764330` (duration text bindings).
pub const FRAME_HEAD_PASS: &str = "benilla.pfui.frame_head_pass";

pub(super) fn run_frame_head(lua: &Lua, elapsed: f32) {
    model_scripts::run(lua);
    let Ok(Some(pass)) = lua.named_registry_value::<Option<Function>>(FRAME_HEAD_PASS) else {
        return;
    };
    if let Err(e) = pass.call::<()>(f64::from(elapsed)) {
        report_error(lua, e.to_string());
    }
}

/// Registry key of the layer's passes that follow an event's walk, by event name: ClassicAPI
/// raises `ACTION_USABLE_CHANGED` right after the engine's bulk refresh signals
/// (`action/UsableChanged.cpp`'s `FireUsable_h`), and counts a /who answer once the engine's
/// handler ran (`friendlist/Who.cpp`'s `WhoResponse_h`).
pub const AFTER_WALKS: &str = "benilla.pfui.after_walks";

/// Set the pass that runs after `event`'s walk: the DLL's work that follows the engine's own
/// handler (`ACTION_USABLE_CHANGED` after the usable walk, the end of a pending /who query).
pub fn set_after_walk(lua: &Lua, event: &str, pass: Function) -> mlua::Result<()> {
    let passes = match lua.named_registry_value::<Option<Table>>(AFTER_WALKS)? {
        Some(passes) => passes,
        None => {
            let passes = lua.create_table()?;
            lua.set_named_registry_value(AFTER_WALKS, passes.clone())?;
            passes
        }
    };
    passes.raw_set(event, pass)
}

fn after_pass(lua: &Lua, event: &str) -> Option<Function> {
    lua.named_registry_value::<Option<Table>>(AFTER_WALKS)
        .ok()
        .flatten()?
        .raw_get::<Option<Function>>(event)
        .ok()
        .flatten()
}

/// Whether `event` has a pass that runs after its walk.
pub(crate) fn has_after_walk(lua: &Lua, event: &str) -> bool {
    after_pass(lua, event).is_some()
}

/// Run `event`'s after-walk pass, its error recorded.
pub(crate) fn after_walk(lua: &Lua, event: &str) {
    let Some(pass) = after_pass(lua, event) else {
        return;
    };
    if let Err(e) = pass.call::<()>(()) {
        lua.app_data_mut::<super::Model>()
            .expect("model")
            .record_lua_error(&e);
    }
}

pub const BEFORE_WALKS: &str = "benilla.pfui.before_walks";

/// Set the pass that runs before `event`'s walk: the DLL's work inside the engine's raise, ahead
/// of the handlers (the talent plan dropped in the points watcher before
/// `CHARACTER_POINTS_CHANGED`).
pub fn set_before_walk(lua: &Lua, event: &str, pass: Function) -> mlua::Result<()> {
    let passes = match lua.named_registry_value::<Option<Table>>(BEFORE_WALKS)? {
        Some(passes) => passes,
        None => {
            let passes = lua.create_table()?;
            lua.set_named_registry_value(BEFORE_WALKS, passes.clone())?;
            passes
        }
    };
    passes.raw_set(event, pass)
}

fn before_pass(lua: &Lua, event: &str) -> Option<Function> {
    lua.named_registry_value::<Option<Table>>(BEFORE_WALKS)
        .ok()
        .flatten()?
        .raw_get::<Option<Function>>(event)
        .ok()
        .flatten()
}

pub(crate) fn has_before_walk(lua: &Lua, event: &str) -> bool {
    before_pass(lua, event).is_some()
}

/// Run `event`'s before-walk pass, its error recorded.
pub(crate) fn before_walk(lua: &Lua, event: &str) {
    let Some(pass) = before_pass(lua, event) else {
        return;
    };
    if let Err(e) = pass.call::<()>(()) {
        lua.app_data_mut::<super::Model>()
            .expect("model")
            .record_lua_error(&e);
    }
}

/// ClassicAPI's `UI::Scale` (`ui/Scale.cpp`): every apply of the interface scale to `UIParent`
/// (the sink `SetUiParentScale`) is followed by `DISPLAY_SIZE_CHANGED` and then
/// `UI_SCALE_CHANGED`, whether or not the scale changed; `false` on a VM without the layer.
pub(crate) fn ui_scale_applied(lua: &Lua) -> bool {
    if !installed(lua).unwrap_or(false) {
        return false;
    }
    super::tick::fire_event_into(lua, "DISPLAY_SIZE_CHANGED", Vec::new());
    super::tick::fire_event_into(lua, "UI_SCALE_CHANGED", Vec::new());
    true
}

/// The engine's reactive spells whose stored answer is usable (`VAR_REACTIVE_SPELL_ENTRIES`),
/// as the usable refresh left them, read by the layer's glows at `SPELL_UPDATE_USABLE`.
pub const REACTIVE_USABLE: &str = "benilla.pfui.reactive_usable";

pub fn set_reactive_usable(lua: &Lua, ids: Vec<u32>) {
    if let Ok(list) = lua.create_sequence_from(ids) {
        let _ = lua.set_named_registry_value(REACTIVE_USABLE, list);
    }
}

/// `Unit::Signal::HasListeners`: a frame registered for `event`, or a GUID registered for it.
pub fn unit_event_listened(lua: &Lua, event: &str) -> bool {
    has_listeners(lua, event) || guid_events::listened(lua, event)
}

/// ClassicAPI's spelling of `event` when it takes it as a unit event, matched without case.
pub fn unit_event_name(event: &str) -> Option<&'static str> {
    guid_events::unit_event_name(event)
}

/// Whether a font string has a font, the test its `SetText` makes before anything else.
pub fn font_string_has_font(lua: &Lua, this: &Table) -> mlua::Result<bool> {
    let rh = super::region::region_handle_of(lua, this)?;
    let model = lua.app_data_ref::<super::Model>().expect("model");
    Ok(super::font_block::has_font(&model, rh))
}

/// The GUIDs frames registered for `event` with `RegisterGUIDEvent`, as `UnitGUID` writes them.
pub fn guid_listeners(lua: &Lua, event: &str) -> Vec<String> {
    guid_events::guids_for(lua, event)
        .into_iter()
        .map(guid_events::guid_string)
        .collect()
}

/// `Unit::Signal::FireGuidValues`: `event` to the frames that registered `guid`, the GUID as the
/// unit.
pub fn fire_guid_event(lua: &Lua, event: &str, guid: u64, rest: Vec<super::ScriptValue>) {
    guid_events::signal(lua, event, guid, &rest);
}

/// `Unit::Signal::Fire`: `event` once for every token naming `guid` (4.3.4's
/// `Script_SendUnitSignal`), then to the frames that registered the GUID, which a unit no token
/// names reaches alone. The tokens are read as the event goes out: one raised with no host lent
/// waits whole for [`raise_held`].
pub fn fire_unit_event(lua: &Lua, event: &str, guid: u64, rest: Vec<super::ScriptValue>) {
    let event = event.to_owned();
    run_hosted(lua, move |lua| {
        let tokens = units::event_tokens(lua, guid);
        fire_token_walks(lua, &event, guid, tokens, rest);
    });
}

/// The walks of the tokens the engine's own fan-out leaves out, the layer's, for an event whose
/// stock tokens the engine raised itself: the GUID listeners took it at the end of the engine's
/// fan-out when a stock token names the unit, else they take it here, once, after the layer's
/// tokens. The tokens are read as [`fire_unit_event`] reads them.
pub(crate) fn fire_custom_token_walks(
    lua: &Lua,
    event: &str,
    guid: u64,
    rest: Vec<super::ScriptValue>,
) {
    let event = event.to_owned();
    run_hosted(lua, move |lua| {
        let custom = units::custom_tokens(lua, guid);
        if !units::stock_tokens(lua, guid).is_empty() {
            for token in custom {
                let mut args = vec![super::ScriptValue::Str(token)];
                args.extend(rest.iter().cloned());
                fire_pfui_walk(lua, &event, args, false);
            }
        } else {
            fire_token_walks(lua, &event, guid, custom, rest);
        }
    });
}

/// One unit event's fan-out: a walk per token in order, `rest` after the token, none handing its
/// unit over, then the GUID listeners' one turn, as ClassicAPI's `Unit::Signal` signals the GUID
/// once after its tokens.
pub(crate) fn fire_token_walks(
    lua: &Lua,
    event: &str,
    guid: u64,
    tokens: impl IntoIterator<Item = String>,
    rest: Vec<super::ScriptValue>,
) {
    for token in tokens {
        let mut args = vec![super::ScriptValue::Str(token)];
        args.extend(rest.iter().cloned());
        fire_pfui_walk(lua, event, args, false);
    }
    super::tick::guid_turn(lua, event, guid, rest);
}

/// Whether any frame is registered for `event` (`Event::Custom::HasListeners`).
pub fn has_listeners(lua: &Lua, event: &str) -> bool {
    lua.app_data_ref::<super::Model>()
        .and_then(|model| model.event_to_frames.get(event).map(|l| !l.is_empty()))
        .unwrap_or(false)
}

/// Extension-owned event payloads use the stock protected dispatcher and legacy argN globals.
/// Every pfUI raise comes this way. ClassicAPI and Nampower raise these events from their own
/// per-frame hooks, part of the client's frame, so a raise here is the tick's
/// ([`super::origin::Origin::Tick`]). A raise made with no host lent and nothing held, a feed's
/// that holds the VM alone, waits for [`raise_held`] once the app asked for it
/// ([`hold_unhosted_raises`]): its handlers read the world through the host, as every stock
/// handler's do, where the VM's own copies of the player's state are not kept current.
pub fn fire_pfui_event(lua: &Lua, event: &str, args: Vec<super::ScriptValue>) {
    fire_pfui_walk(lua, event, args, true);
}

/// [`fire_pfui_event`], with `guid_handover` false for a token's walk inside a unit event's
/// fan-out ([`fire_token_walks`]).
fn fire_pfui_walk(lua: &Lua, event: &str, args: Vec<super::ScriptValue>, guid_handover: bool) {
    if held_for_the_host(lua) {
        if let Some(mut held) = lua.app_data_mut::<HeldRaises>() {
            held.raises
                .push(Held::Event(event.to_string(), args, guid_handover));
            return;
        }
    }
    super::origin::within(super::origin::Origin::Tick, || {
        super::tick::fire_event_walk(lua, event, args, guid_handover);
    });
}

/// A raise whose payload a [`super::ScriptValue`] cannot carry (`ACTION_USABLE_CHANGED`'s list of
/// tables), dispatched as [`super::tick::fire_event_into`] dispatches: each registered frame in
/// order, the successor read before its handler runs, `event` set around the walk. The layer
/// raises these from its own per-frame passes, inside the tick, with the host lent.
pub fn fire_pfui_values(lua: &Lua, event: &str, values: Vec<Value>) {
    super::origin::within(super::origin::Origin::Tick, || {
        let model_mut = || lua.app_data_mut::<super::Model>().expect("model");
        let mut at = model_mut()
            .event_to_frames
            .get(event)
            .and_then(|l| l.first().copied());
        if at.is_none() {
            return;
        }
        let globals = lua.globals();
        let saved = globals.get::<Value>("event").ok();
        if let Ok(name) = lua.create_string(event) {
            let _ = globals.set("event", name);
        }
        event_dispatch::begin(lua, event);
        while let Some(h) = at {
            let mut model = model_mut();
            let next = model.event_to_frames.get(event).and_then(|l| {
                let pos = l.iter().position(|&x| x == h)?;
                l.get(pos + 1).copied()
            });
            let id = model.frame_id(h);
            drop(model);
            if event_dispatch::skips(lua, h) {
                at = next;
                continue;
            }
            if let Err(e) = super::event::fire_widget_handler(lua, id, "OnEvent", values.clone()) {
                model_mut().record_lua_error(&e);
            }
            at = next;
        }
        event_dispatch::end(lua);
        if let Some(saved) = saved {
            let _ = globals.set("event", saved);
        }
    });
}

/// Run `dispatch` now with a host lent, else hold it for [`raise_held`] as
/// [`fire_pfui_event`] holds a raise: a dispatch whose handlers read a state it sets around its
/// raises (the combat log's current event) keeps it around them.
pub fn run_hosted(lua: &Lua, dispatch: impl FnOnce(&Lua) + Send + 'static) {
    if held_for_the_host(lua) {
        if let Some(mut held) = lua.app_data_mut::<HeldRaises>() {
            held.raises.push(Held::Dispatch(Box::new(dispatch)));
            return;
        }
    }
    dispatch(lua);
}

/// Whether a raise made now waits for [`raise_held`]: the app asked for it, no host is lent and
/// nothing is held, so its handlers would run with no host to read the world through.
fn held_for_the_host(lua: &Lua) -> bool {
    lua.app_data_ref::<HeldRaises>()
        .is_some_and(|held| held.enabled)
        && super::host::read_host(lua, |_| ()).is_none()
        && super::host::read_reader(lua, |_| ()).is_none()
        && !super::host::holding(lua)
}

/// One held raise: an event, or a dispatch that raises its own ([`run_hosted`]).
enum Held {
    /// A walk, and whether it hands its unit to the GUID listeners.
    Event(String, Vec<super::ScriptValue>, bool),
    Dispatch(Box<dyn FnOnce(&Lua) + Send>),
}

/// The extension's raises made with no host lent, in the order made ([`fire_pfui_event`]).
#[derive(Default)]
struct HeldRaises {
    enabled: bool,
    raises: Vec<Held>,
}

/// Hold the raises made with no host lent for [`raise_held`]: the app's extension feeds hold the
/// VM without the host.
pub fn hold_unhosted_raises(lua: &Lua) {
    lua.set_app_data(HeldRaises {
        enabled: true,
        raises: Vec::new(),
    });
}

/// Raise what [`fire_pfui_event`] held, in the order made; the app calls it with the host lent.
pub fn raise_held(lua: &Lua) {
    let raises = lua
        .app_data_mut::<HeldRaises>()
        .map(|mut held| std::mem::take(&mut held.raises))
        .unwrap_or_default();
    for raise in raises {
        match raise {
            Held::Event(event, args, guid_handover) => {
                super::origin::within(super::origin::Origin::Tick, || {
                    super::tick::fire_event_walk(lua, &event, args, guid_handover);
                });
            }
            Held::Dispatch(dispatch) => dispatch(lua),
        }
    }
}

/// The player's spellbook now: the lent host's, else the VM's copy. Upstream's getters read the
/// book through the host, and the copy is not kept current.
pub(crate) fn player_book(lua: &Lua) -> super::SpellBookState {
    super::live::ask(lua, &super::BookNow).unwrap_or_else(|| {
        lua.app_data_ref::<super::Model>()
            .expect("model")
            .spellbook
            .clone()
    })
}

/// Slot `index` (0-based) of the player's spellbook (`pet` false) or the pet's, as the book reads
/// now.
pub fn book_slot(lua: &Lua, pet: bool, index: usize) -> Option<super::SpellSlotView> {
    if pet {
        pet_book(lua).slots.get(index).cloned()
    } else {
        player_book(lua).slots.get(index).cloned()
    }
}

/// ClassicAPI's `FindSpellbookSlot` book for a spell ID: true when the player's book lacks it and
/// the pet's holds it, the books as they stand at the call.
pub fn pet_book_spell(lua: &Lua, spell: u32) -> bool {
    pet_book_holds(lua, spell) && !player_book(lua).slots.iter().any(|s| s.spell_id == spell)
}

/// Whether the pet's book holds `spell`.
pub fn pet_book_holds(lua: &Lua, spell: u32) -> bool {
    pet_book(lua).slots.iter().any(|s| s.spell_id == spell)
}

/// `Spell::Usable::ComputePet` (`spell/Usable.cpp`), the pet branch of the bar's usable compute
/// (`0x4e5050`): `(usable, noMana)` for a pet spell, the pet able to act and its power against
/// the spell's cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PetSpellUsableQuery(pub u32);

impl super::live::LiveQuery for PetSpellUsableQuery {
    type Answer = (bool, bool);
}

/// `Spell::Usable::Compute` (`spell/Usable.cpp`), the player's branch of the bar's usable compute
/// (`0x4e5050`): `(usable, noMana)` for a spell as of the call; `(false, false)` for one the player
/// does not know.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SpellUsableQuery(pub u32);

impl super::live::LiveQuery for SpellUsableQuery {
    type Answer = (bool, bool);
}

/// ClassicAPI's `IsUsableItem` (`item/Usable.cpp`): the action bar's item arm of the usable
/// compute (`0x4e5050`) for item entry `.0` held `.1` times, `(usable, noMana)`; `(false, false)`
/// with no player.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemUsableQuery(pub u32, pub u32);

impl super::live::LiveQuery for ItemUsableQuery {
    type Answer = (bool, bool);
}

/// The pet's spellbook now, as [`player_book`] reads the player's.
pub(crate) fn pet_book(lua: &Lua) -> super::PetBookState {
    super::live::ask(lua, &super::PetBookNow).unwrap_or_else(|| {
        lua.app_data_ref::<super::Model>()
            .expect("model")
            .pet_book
            .clone()
    })
}

/// The spell `text` names, `Name(Rank N)`, in the player's book and then the pet's, as
/// `CastSpellByName` resolves it, against the books as they stand at the call.
pub fn spell_named(lua: &Lua, text: &str) -> Option<super::NamedSpell> {
    let book = super::live::ask(lua, &super::BookNow);
    let pet = super::live::ask(lua, &super::PetBookNow);
    let model = lua.app_data_ref::<super::Model>().expect("model");
    super::resolve_spell_in_books(
        book.as_ref().unwrap_or(&model.spellbook),
        pet.as_ref().unwrap_or(&model.pet_book),
        text,
    )
}

/// The item `token`'s unit shows at live-API id `slot`, as the `GetInventoryItem*` getters read
/// it: the token resolved at the call, then the player's own table or another player's visible
/// items.
pub(crate) fn inv_slot(
    lua: &Lua,
    model: &super::Model,
    token: &str,
    slot: usize,
) -> Option<super::InvSlotView> {
    let reader = super::char_stats::inventory_reader(lua, model, token)?;
    model.inv_slot_as(lua, reader, slot)
}

/// Queue `calls` for the host, in order, under the input events running now: made while the host
/// applies a call, they apply right after it, as a click action's steps (the target selected, the
/// cast, the selection put back) each apply as their own call.
pub fn queue_calls(script: &mut super::UiScript, calls: Vec<super::ScriptCall>) {
    let mut model = script.model_mut();
    for call in calls {
        model.queue_call(call);
    }
}

/// Whether `benilla-pfui::install` ran on this VM.
/// A UI object's own name, read off the model as its `GetName` vtable slot answers it, never
/// through a Lua `GetName` an addon can override: `None` for a value that is no live object
/// (`ResolveObject` NULL), `Some(None)` for an object without a name.
pub fn object_own_name(lua: &Lua, this: &mlua::Table) -> Option<Option<String>> {
    let model = lua.app_data_ref::<super::Model>()?;
    super::binding_abi::handle_name(&model, this)
}

/// The minimap's view radius in yards at its live zoom and view (`0x6da9b0`), what ClassicAPI's
/// `C_Minimap.GetViewRadius` reads (`minimap/View.cpp`).
pub fn minimap_radius(lua: &Lua) -> f32 {
    lua.app_data_ref::<super::Model>()
        .map_or(0.0, |model| model.minimap.radius_yd())
}

/// ClassicAPI's `slider:SetObeyStepOnDrag(obey)` (`slider/Value.cpp`): whether the slider's drag
/// rounds onto its step.
pub fn set_obey_step_on_drag(lua: &Lua, slider: &Table, obey: bool) -> mlua::Result<()> {
    super::slider::with_slider(lua, slider, |s| s.obey_step_on_drag = obey)
}

/// ClassicAPI's `frame:SetClampRectInsets(left, right, top, bottom)` (`frame/ClampRectInsets.cpp`):
/// the insets the screen clamp grows the frame's rect by, in the frame's units; all zero clears
/// them. The frame's layout is invalidated, as a clamp change does (`0x768cc0`).
pub fn set_clamp_insets(
    lua: &Lua,
    frame: &Table,
    [left, right, top, bottom]: [f32; 4],
) -> mlua::Result<()> {
    let h = super::object::frame_handle_of(lua, frame)?;
    let mut model = lua.app_data_mut::<super::Model>().expect("model");
    let insets = [bottom, left, top, right].map(crate::screencoord::Len::Script);
    model.layout_inputs.entry(h).or_default().clamp_insets = insets;
    model.invalidate_frame(h, true);
    Ok(())
}

/// ClassicAPI's `frame:SetDontSavePosition([dontSave])` (`frame/DontSavePosition.cpp`): the
/// layout-cache writer skips a frame that has it; the reader still applies a row already saved.
pub fn set_dont_save_position(lua: &Lua, frame: &Table, on: bool) -> mlua::Result<()> {
    let h = super::object::frame_handle_of(lua, frame)?;
    let mut model = lua.app_data_mut::<super::Model>().expect("model");
    if on {
        model.dont_save_position.insert(h);
    } else {
        model.dont_save_position.remove(&h);
    }
    Ok(())
}

/// `SetClipsChildren(clips)` (`frame/ClipChildren.cpp`): the flag the draw and the hit test read
/// ([`super::clip::children_clip`]); the pointer looks for its focus again.
pub fn set_clips_children(lua: &Lua, frame: &Table, on: bool) -> mlua::Result<()> {
    let h = super::object::frame_handle_of(lua, frame)?;
    let mut model = lua.app_data_mut::<super::Model>().expect("model");
    let Some(f) = model.arena.frame_mut(h) else {
        return Ok(());
    };
    if f.clips_children == on {
        return Ok(());
    }
    f.clips_children = on;
    if on {
        model.clipping_frames += 1;
    }
    model.hover_repick = true;
    Ok(())
}

/// A ClassicAPI client's `SetAlphaGradient` / `ClearAlphaGradient` (`frame/AlphaGradient.cpp`):
/// the frame's fade lengths in its own units (left, top, right, bottom), `None` to clear.
pub fn set_alpha_fade(lua: &Lua, frame: &Table, lengths: Option<[f32; 4]>) -> mlua::Result<()> {
    let h = super::object::frame_handle_of(lua, frame)?;
    let mut model = lua.app_data_mut::<super::Model>().expect("model");
    let Some(f) = model.arena.frame_mut(h) else {
        return Ok(());
    };
    if f.alpha_fade == lengths {
        return Ok(());
    }
    f.alpha_fade = lengths;
    if lengths.is_some() {
        model.faded_frames += 1;
    }
    Ok(())
}

pub(crate) fn installed(lua: &Lua) -> mlua::Result<bool> {
    Ok(lua.named_registry_value::<Option<bool>>("benilla.pfui.installed")? == Some(true))
}

/// Whether this VM has the layer, for the app's hooks on paths a stock VM also runs.
pub fn layer_installed(lua: &Lua) -> bool {
    installed(lua).unwrap_or(false)
}

/// A handler call on pfUI's VM, by the stock convention (`this` and `arg1..` set around the call,
/// under the error function) with the modern arguments as well: `self`, then `event` for an
/// `OnEvent` (the walk's global), then `arg1..`, then the run's `trailing` value
/// ([`script_args`]). A unit event a frame filtered to other units ([`RegisterUnitEvent`]) is
/// dropped. `of` says whose time the run is ([`addon_times`]).
pub(crate) fn invoke_handler(
    lua: &Lua,
    of: addon_times::Of,
    wrapper: Table,
    handler: &Function,
    is_event: bool,
    extra: Vec<Value>,
    trailing: Option<bool>,
) -> mlua::Result<()> {
    region_input::report(lua);
    let g = lua.globals();
    let event = match is_event {
        true => match g.get::<Value>("event")? {
            Value::String(s) => Some(s),
            _ => None,
        },
        false => None,
    };
    if let (Some(event), Some(Value::String(unit))) = (&event, extra.first()) {
        let filters: Table = lua.named_registry_value("benilla.pfui.unit_events")?;
        if let Value::Table(events) = filters.raw_get::<Value>(wrapper.clone())? {
            if let Value::Table(units) = events.raw_get::<Value>(event.clone())? {
                let unit = unit.to_string_lossy();
                let matches = units
                    .sequence_values::<String>()
                    .collect::<mlua::Result<Vec<_>>>()?
                    .iter()
                    .any(|allowed| allowed.eq_ignore_ascii_case(&unit));
                if !matches {
                    return Ok(());
                }
            }
        }
    }
    let extra = script_args::with_trailing(lua, handler, extra, trailing);
    let mut names = vec!["this".to_string()];
    names.extend((1..=extra.len()).map(|i| format!("arg{i}")));
    let saved: Vec<Value> = names
        .iter()
        .map(|name| g.get::<Value>(name.as_str()))
        .collect::<mlua::Result<_>>()?;
    // `SetModernScriptArgs(false)` leaves the globals alone (`frame/ScriptArgs.cpp`).
    let args = if frame_extras::modern_args(lua) {
        let mut args = vec![Value::Table(wrapper.clone())];
        args.extend(event.clone().map(Value::String));
        args.extend(extra.iter().cloned());
        args
    } else {
        Vec::new()
    };
    // Each OnEvent handler keeps its own `event` global, saved before and put back after it, as
    // 3.3.5 does per handler: one that assigns it changes it for no listener after it.
    let saved_event = match event {
        Some(_) => Some(g.get::<Value>("event")?),
        None => None,
    };
    g.set("this", wrapper)?;
    for (name, v) in names.iter().skip(1).zip(extra) {
        g.set(name.as_str(), v)?;
    }
    let error_function = super::stdlib::error_function(lua);
    // `GetScriptCPUUsage` and `GetEventCPUUsage` time the run while `scriptProfile` is on.
    let run = profile::Run::begin(lua, is_event);
    let timed = addon_times::run(lua, of);
    let outcome = super::origin::within(super::origin::Origin::Script, || {
        super::stdlib::with_capture(|| {
            let args = MultiValue::from_vec(args);
            match &error_function {
                Some(h) => handler.call_under::<()>(h, args),
                None => handler.call::<()>(args),
            }
        })
    });
    drop(timed);
    drop(run);
    for (name, v) in names.iter().zip(saved) {
        g.set(name.as_str(), v)?;
    }
    if let Some(event) = saved_event {
        g.set("event", event)?;
    }
    outcome
}

/// [`invoke_handler`] for the walk's every-frame `OnUpdate`: `this` and `arg1` set around the call,
/// `self, elapsed` as its arguments, timed by the profiler; with no list built per call.
pub(crate) fn invoke_update(
    lua: &Lua,
    id: u32,
    wrapper: Table,
    handler: &Function,
    arg1: Value,
) -> mlua::Result<()> {
    let g = lua.globals();
    let saved = (g.get::<Value>("this")?, g.get::<Value>("arg1")?);
    let modern = frame_extras::modern_args(lua);
    g.set("this", wrapper.clone())?;
    g.set("arg1", arg1.clone())?;
    let error_function = super::stdlib::error_function(lua);
    let run = profile::Run::begin(lua, false);
    let timed = addon_times::run(lua, addon_times::Of::Frame(id));
    let outcome = super::origin::within(super::origin::Origin::Script, || {
        super::stdlib::with_capture(|| {
            // `SetModernScriptArgs(false)` leaves the globals alone (`frame/ScriptArgs.cpp`).
            let args = match modern {
                true => MultiValue::from_vec(vec![Value::Table(wrapper), arg1]),
                false => MultiValue::new(),
            };
            match &error_function {
                Some(h) => handler.call_under::<()>(h, args),
                None => handler.call::<()>(args),
            }
        })
    });
    drop(timed);
    drop(run);
    g.set("this", saved.0)?;
    g.set("arg1", saved.1)?;
    outcome
}

/// Publish the GUID resolved by the stock unit resolver. Its case folding and target hops are
/// reused, while the extension separately owns additional unit-token kinds.
pub fn install(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    if !globals.get::<Value>("UnitGUID")?.is_nil() {
        return Err(mlua::Error::runtime("UnitGUID already installed"));
    }
    globals.set(
        "UnitGUID",
        lua.create_function(|lua, token: Value| {
            let token = units::token_arg(&token, "Usage: UnitGUID(\"unit\")")?;
            Ok(units::guid(lua, &token)?
                .filter(|guid| *guid != 0)
                .map(|guid| format!("0x{guid:016X}")))
        })?,
    )?;
    let methods: Table = lua.named_registry_value(super::REG_FRAME_METHODS)?;
    methods.set(
        "IsEventRegistered",
        // Registered, then the units in their order or nil (`frame/UnitEvent.cpp`); the name is
        // matched without case, as the engine matches it.
        lua.create_function(|lua, (frame, event): (Table, Value)| {
            let event = match event {
                Value::String(s) => s.to_string_lossy(),
                Value::Integer(i) => i.to_string(),
                Value::Number(n) => lua.coerce_string(Value::Number(n))?.map_or_else(String::new, |s| s.to_string_lossy()),
                _ => {
                    return Err(mlua::Error::runtime(
                        "bad argument #1 to `IsEventRegistered' (Usage: local isRegistered, (units)* = self:IsEventRegistered(eventName))",
                    ))
                }
            };
            let handle = super::object::frame_handle_of(lua, &frame)?;
            let registered = lua
                .app_data_ref::<super::Model>()
                .expect("model")
                .frame_events
                .get(&handle)
                .is_some_and(|events| events.iter().any(|e| e.eq_ignore_ascii_case(&event)));
            let mut result = vec![Value::Boolean(registered)];
            if registered {
                let filters: Table = lua.named_registry_value("benilla.pfui.unit_events")?;
                if let Value::Table(events) = filters.raw_get::<Value>(frame)? {
                    let key = guid_events::unit_event_name(&event).map_or(event, str::to_string);
                    if let Value::Table(units) = events.raw_get::<Value>(key)? {
                        result.extend(
                            units
                                .sequence_values::<Value>()
                                .collect::<mlua::Result<Vec<_>>>()?,
                        );
                    }
                }
            }
            if result.len() == 1 {
                result.push(Value::Nil);
            }
            Ok(MultiValue::from_vec(result))
        })?,
    )?;
    event_dispatch::install(lua);
    globals.set("INTERFACE_VERSION", super::addon_gate::CLIENT_INTERFACE)?;
    items::install(lua)?;
    cursor::install(lua)?;
    merchant::install(lua)?;
    auction_house::install(lua)?;
    recipes::install(lua)?;
    macro_run::install(lua)?;
    action_find::install(lua)?;
    pet_bar::install(lua)?;
    addons::install(lua)?;
    bubbles::install(lua)?;
    descriptors::install(lua)?;
    engine::install(lua)?;
    durations::install(lua)?;
    sizes::install(lua)?;
    tiling::install(lua)?;
    shape::install(lua)?;
    region_types::install(lua)?;
    line::install(lua)?;
    mask::install(lua)?;
    text_metrics::install(lua)?;
    font_info::install(lua)?;
    item_search::install(lua)?;
    // ClassicAPI's status bars: a bar texture lays out as its fill.
    if let Some(mut model) = lua.app_data_mut::<crate::script::Model>() {
        model.classicapi_fill_rects = true;
        // ClassicAPI's engine rules the base's own code asks about: the grammar pass's `|4`
        // plural rule, a macro's spell from the layer's cast calls.
        model.classicapi = true;
        // And the frames' own: a slider's values.
        model.arena.layer = true;
    }
    script_bindings::install(lua)?;
    xml::install(lua)?;
    import::install(lua)?;
    message_history::install(lua)?;
    editbox_caret::install(lua)?;
    click_events::install(lua)?;
    chat_name_colors::install(lua)?;
    interact::install(lua)?;
    held_mouse::install(lua)?;
    modifier_keys::install(lua)?;
    modified_clicks::install(lua)?;
    key_state::install(lua)?;
    gamepad::install(lua)?;
    swim_commands::install(lua)?;
    camera_center::install(lua)?;
    centered_cursor::install(lua)?;
    interface_style::install(lua)?;
    override_bindings::install(lua)?;
    binding_contexts::install(lua)?;
    binding_commands::install(lua)?;
    area_loot::install(lua)?;
    soft_targets::install(lua)?;
    line_of_sight::install(lua)?;
    dressup_slots::install(lua)?;
    model_display::install(lua)?;
    model_kits::install(lua)?;
    model_keep::install(lua)?;
    model_animation::install(lua)?;
    portrait_subjects::install(lua)?;
    model_camera::install(lua)?;
    model_clip::install(lua)?;
    talent_preview::install(lua)?;
    unit_position::install(lua)?;
    chat_event::install(lua)?;
    chat_info::install(lua)?;
    social::install(lua)?;
    unit_names::install(lua);
    units::install(lua)?;
    unit_readers::install(lua)?;
    interaction::install(lua)?;
    pvp_flag::install(lua)?;
    nearest::install(lua)?;
    // Over the stock `TargetNearest*` and the three `nearest` adds.
    tab::install(lua)?;
    sounds::install(lua)?;
    average_level::install(lua)?;
    player_status::install(lua)?;
    self_resurrect::install(lua)?;
    player_stats::install(lua)?;
    totems::install(lua)?;
    mirror_timers::install(lua)?;
    gossip_info::install(lua)?;
    mouse_input::install(lua)?;
    region_input::install(lua)?;
    motion_focus::install(lua)?;
    mouse_press::install(lua);
    frame_extras::install(lua)?;
    ignore_parent_alpha::install(lua)?;
    highlight_lock::install(lua)?;
    scripted_input::install(lua)?;
    editbox_extras::install(lua)?;
    slider_pages::install(lua)?;
    tooltip_layout::install(lua)?;
    attention::install(lua)?;
    minimap_tracking::install(lua)?;
    guid_events::install(lua)?;
    super::nameplate::pfui::install(lua)?;
    attributes::install(lua)?;
    auras::install(lua)?;
    super::tooltip_spell::pfui::install(lua)?;
    tooltip_subjects::install(lua)?;
    tooltip_hyperlink::install(lua)?;
    super::tooltip_item::pfui::install(lua)?;
    quests::install(lua)?;
    super::macros::pfui::install(lua)?;
    super::reputation::pfui::install(lua)?;
    macro_verbs::install(lua)?;
    player_info::install(lua)?;
    group_events::install(lua)?;
    group_verbs::install(lua)?;
    // After every namespace it adds to (C_Item, C_QuestLog, C_PlayerInfo) is built.
    data_loads::install(lua)?;
    auto_loot::install(lua)?;
    trade_skill_filter::install(lua)?;
    // Over `tooltip_subjects`: the attachment a tooltip shows is brought into focus first.
    mail::install(lua)?;
    Ok(())
}

pub(super) fn item_received(lua: &Lua, item_id: u32) {
    item_result(lua, item_id, true);
}

/// The host calls this for a server's negative item-query answer as well as successful loads.
pub fn item_result(lua: &Lua, item_id: u32, success: bool) {
    if lua
        .named_registry_value::<Option<bool>>("benilla.pfui.installed")
        .ok()
        .flatten()
        == Some(true)
    {
        fire_pfui_event(
            lua,
            "GET_ITEM_INFO_RECEIVED",
            vec![
                super::ScriptValue::Number(f64::from(item_id)),
                super::ScriptValue::Bool(success),
            ],
        );
    }
    data_loads::item_landed(lua, item_id, success);
    average_level::landed(lua, item_id, success);
}

/// A load scope shared by TOC files, XML inclusions and synchronous LoadAddOn calls. Restoring
/// the enclosing scope keeps a dependent addon's private table from leaking into its caller.
pub struct AddonScope<'a> {
    lua: &'a Lua,
    previous: Value,
    active: bool,
    name: String,
}

impl Drop for AddonScope<'_> {
    fn drop(&mut self) {
        if self.active {
            let _ = self
                .lua
                .set_named_registry_value("benilla.pfui.addon_context", self.previous.clone());
            // The extension's after-load hook (its memory measure).
            if let Ok(Some(bridge)) = self
                .lua
                .named_registry_value::<Option<Table>>("benilla.pfui.globals_bridge")
            {
                if let Ok(Some(after)) = bridge.get::<Option<Function>>("afterAddon") {
                    let _ = after.call::<()>(self.name.as_str());
                }
            }
        }
    }
}

pub fn addon_scope<'a>(lua: &'a Lua, name: &str) -> mlua::Result<AddonScope<'a>> {
    let active = lua.named_registry_value::<Option<bool>>("benilla.pfui.installed")? == Some(true);
    let previous: Value = lua.named_registry_value("benilla.pfui.addon_context")?;
    if active {
        let privates: Table = lua.named_registry_value("benilla.pfui.addon_privates")?;
        let private = match privates.raw_get::<Value>(name)? {
            Value::Table(table) => table,
            _ => {
                let table = lua.create_table()?;
                privates.raw_set(name, table.clone())?;
                table
            }
        };
        let context = lua.create_table()?;
        context.set(1, name)?;
        context.set(2, private)?;
        lua.set_named_registry_value("benilla.pfui.addon_context", context)?;
        // Stock globals a preceding load assigned are adapted before this addon reads them.
        if let Some(bridge) =
            lua.named_registry_value::<Option<Table>>("benilla.pfui.globals_bridge")?
        {
            if let Some(adapt) = bridge.get::<Option<Function>>("beforeAddon")? {
                adapt.call::<()>(name)?;
            }
        }
    }
    Ok(AddonScope {
        lua,
        previous,
        active,
        name: name.to_string(),
    })
}

/// The varargs an addon file's chunk runs with: `(addonName, privateTable)` inside an addon's
/// scope ([`addon_scope`]), none elsewhere.
pub(crate) fn chunk_args(lua: &Lua) -> Result<MultiValue, (mlua::Error, Vec<u8>)> {
    let args = || -> mlua::Result<MultiValue> {
        match lua.named_registry_value("benilla.pfui.addon_context")? {
            Value::Table(context) => {
                (context.get::<String>(1)?, context.get::<Table>(2)?).into_lua_multi(lua)
            }
            _ => Ok(MultiValue::new()),
        }
    };
    args().map_err(|e| (e, Vec::new()))
}

/// Whether Nampower's `NP_EnableEnhancedTooltips` is on (`atoi`, as it reads its settings).
pub(crate) fn enhanced_tooltips(lua: &mlua::Lua) -> bool {
    lua.app_data_ref::<super::model::Model>().is_some_and(|m| {
        m.cvars
            .get("np_enableenhancedtooltips")
            .and_then(|slot| slot.value.trim().parse::<f64>().ok())
            .is_some_and(|v| v.trunc() != 0.0)
    })
}
