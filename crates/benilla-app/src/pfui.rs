//! Optional pfUI integration and feeds from the client's real state.

use benilla_ui::script::UiScript;
use bevy::prelude::*;

pub(crate) mod action_cam;
pub(crate) mod alpha_fade;
pub(crate) mod area_loot;
mod attention;
pub(crate) mod autocomplete;
mod bags;
pub(crate) mod casts;
mod catalogs;
pub(crate) mod character_cvars;
pub(crate) mod character_order;
pub(crate) mod clamp;
pub(crate) mod clicks;
mod combat_file;
pub(crate) use combat_file::movement as movement_file;
mod combat_log;
mod data_loads;
#[cfg(feature = "nampower")]
mod disenchant;
pub(crate) mod focus_reach;
mod frame_cap;
mod icons;
pub(crate) mod input;
pub(crate) mod input_events;
pub(crate) mod interrupts;
mod item_sets;
pub(crate) mod line_of_sight;
mod lockout;
mod loot;
pub(crate) mod member_events;
pub(crate) mod model_scene;
pub(crate) mod modified_clicks;
pub(crate) mod monitors;
#[cfg(feature = "nampower")]
pub(crate) mod nampower;
#[cfg(feature = "nampower")]
pub(crate) mod nampower_input;
#[cfg(feature = "nampower")]
pub(crate) mod nampower_items;
#[cfg(feature = "nampower")]
pub(crate) mod nampower_pet;
#[cfg(feature = "nampower")]
pub(crate) mod nampower_player;
#[cfg(feature = "nampower")]
pub(crate) mod nampower_records;
#[cfg(feature = "nampower")]
pub(crate) mod nampower_tooltip;
pub(crate) mod plate_rules;
pub(crate) mod quests;
pub(crate) mod raid_markers;
mod resurrect;
mod script_memory;
pub(crate) mod session_events;
mod social;
pub(crate) mod soft_target;
#[cfg(feature = "nampower")]
pub(crate) mod spell_queue;
pub(crate) mod spell_state;
pub(crate) mod spell_text;
pub(crate) mod spells;
mod stat_accum;
mod swing;
pub(crate) mod switches;
#[cfg(test)]
pub(crate) mod test_support;
pub(crate) mod toc;
mod totems;
pub(crate) mod unit_position;
pub(crate) mod units;
mod weapon_events;

pub(crate) fn prepare(script: &UiScript) -> Result<(), String> {
    let lua = script.lua();
    if lua
        .named_registry_value::<Option<bool>>("benilla.pfui.enabled")
        .map_err(|e| e.to_string())?
        != Some(true)
    {
        return Ok(());
    }
    if lua
        .named_registry_value::<Option<bool>>("benilla.pfui.data_installed")
        .map_err(|e| e.to_string())?
        == Some(true)
    {
        return Ok(());
    }
    let locale = script
        .eval::<String>("return GetLocale()")
        .map_err(|e| e.to_string())?;
    let catalogs = catalogs::take(&locale);
    let creatures = catalogs.creatures?;
    let spells = catalogs.spells?;
    // Without its tables the profession links answer nil; the rest of the data still installs.
    let trade_links = catalogs.trade_links.unwrap_or_else(|e| {
        warn!("pfUI profession links: {e}");
        benilla_pfui::trade_link::Catalog::default()
    });
    // Without them the map readers answer no names; the rest of the data still installs.
    let map_names = catalogs.map_names.unwrap_or_else(|e| {
        warn!("{e}");
        benilla_pfui::maps::Names::default()
    });
    // Without them the skill-line and talent getters find no rows.
    let spell_lines = catalogs.spell_lines.unwrap_or_else(|e| {
        warn!("{e}");
        benilla_pfui::spell::lines::Catalog::default()
    });
    // Without them the item class getters answer nil.
    let item_types = catalogs.item_types.unwrap_or_else(|e| {
        warn!("{e}");
        benilla_pfui::item_types::Catalog::default()
    });
    // Without them `C_TaxiMap`'s readers of the flight network find no rows.
    let taxi = catalogs.taxi.unwrap_or_else(|e| {
        warn!("{e}");
        benilla_pfui::taxi::Catalog::default()
    });
    benilla_pfui::install(script).map_err(|e| e.to_string())?;
    // The feeds below hold the VM alone; what they raise runs with the host lent
    // ([`raise_held_events`]).
    benilla_ui::script::pfui_host::hold_unhosted_raises(lua);
    creatures.install(lua).map_err(|e| e.to_string())?;
    spells.install(lua).map_err(|e| e.to_string())?;
    spell_lines
        .install(lua, &spells)
        .map_err(|e| e.to_string())?;
    item_types.install(lua).map_err(|e| e.to_string())?;
    trade_links
        .install(lua, &spells)
        .map_err(|e| e.to_string())?;
    catalogs::maps()
        .as_ref()
        .map_err(Clone::clone)?
        .install(lua)
        .map_err(|e| e.to_string())?;
    map_names.install(lua).map_err(|e| e.to_string())?;
    taxi.install(lua).map_err(|e| e.to_string())?;
    #[cfg(feature = "nampower")]
    {
        benilla_pfui::nampower_records::set_files(lua, crate::ui_script::pfui_read, &locale);
        if let Some(home) = crate::local_state::home() {
            benilla_pfui::nampower_files::set_root(lua, home);
        }
    }
    icons::prepare(script)?;
    item_sets::install(lua).map_err(|e| e.to_string())?;
    // ClassicAPI registers the completed-quest functions on a Turtle client alone.
    if cfg!(feature = "pfui-turtle") {
        benilla_ui::script::pfui_host::quests::install_completed(lua).map_err(|e| e.to_string())?;
    }
    benilla_pfui::install_class_names(
        script,
        creatures
            .classes
            .iter()
            .map(|(token, name)| (token.as_str(), name.as_str())),
    )
    .map_err(|e| e.to_string())?;
    // Everything of the layer is in, FrameXML and the addons are not.
    benilla_ui::script::pfui_host::own_globals::freeze(lua).map_err(|e| e.to_string())?;
    lua.set_named_registry_value("benilla.pfui.data_installed", true)
        .map_err(|e| e.to_string())
}

/// The layer's glue part on a glue VM the pfUI build enabled ([`enable_vm`]), before its GlueXML
/// loads: ClassicAPI registers its glue modules as the glue state is built.
pub(crate) fn prepare_glue(script: &UiScript) {
    let lua = script.lua();
    if lua
        .named_registry_value::<Option<bool>>("benilla.pfui.enabled")
        .ok()
        .flatten()
        != Some(true)
    {
        return;
    }
    let installed = benilla_pfui::install_glue(script)
        .and_then(|()| benilla_ui::script::pfui_host::own_globals::freeze(lua));
    if let Err(error) = installed {
        error!("pfUI glue layer: {error}");
    }
}

pub(crate) struct PfuiPlugin;

#[derive(Resource)]
struct Enabled;

#[derive(Resource, Default)]
struct SessionFocus(benilla_ui::script::pfui_host::units::FocusMemory);

/// ClassicAPI's `C_NewItems` set and pending pushes, which live as long as the process.
#[derive(Resource, Default)]
struct SessionNewItems(benilla_ui::script::pfui_host::items::new_items::NewItemsMemory);

/// The layer's other process-lifetime state (the loot history, the bag search, the last form).
#[derive(Resource, Default)]
struct SessionState(benilla_ui::script::pfui_host::session::SessionStore);

pub(crate) fn enable_vm(world: &World, script: &UiScript) {
    if world.contains_resource::<Enabled>() {
        if let Some(focus) = world.get_resource::<SessionFocus>() {
            benilla_ui::script::pfui_host::units::retain_focus(script.lua(), focus.0.clone());
        }
        if let Some(state) = world.get_resource::<SessionState>() {
            benilla_ui::script::pfui_host::session::retain(script.lua(), state.0.clone());
        }
        if let Some(new_items) = world.get_resource::<SessionNewItems>() {
            benilla_ui::script::pfui_host::items::new_items::retain(
                script.lua(),
                new_items.0.clone(),
            );
        }
        if let Err(error) = script
            .lua()
            .set_named_registry_value("benilla.pfui.enabled", true)
        {
            benilla_ui::script::pfui_host::report_error(
                script.lua(),
                (format!("pfUI VM activation: {error}")).to_string(),
            );
        }
        // Before any addon loads: pfUI reads `gxResolution` once, as it loads.
        if let Some(pixels) = world.get_resource::<WindowPixels>() {
            let _ = benilla_pfui::display::set_window_pixels(script.lua(), pixels.0, pixels.1);
        }
    }
}

/// The primary window's size in device pixels, tracked every frame so a VM built at any moment
/// starts with it.
#[derive(Resource, Default, Clone, Copy, PartialEq, Eq)]
struct WindowPixels(u32, u32);

fn track_window_pixels(
    window: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut pixels: ResMut<WindowPixels>,
) {
    if let Ok(window) = window.single() {
        let now = WindowPixels(window.physical_width(), window.physical_height());
        if *pixels != now {
            *pixels = now;
        }
    }
}

/// Extension snapshots are visible before stock unit events dispatch to addons.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct InputSnapshots;

pub(crate) fn resolve_item_misses(
    script: &UiScript,
    pending: &mut std::collections::HashSet<u32>,
    items: &crate::items::Items,
) {
    let failed: Vec<_> = pending
        .iter()
        .copied()
        .filter(|id| items.template_answered_unknown(*id))
        .collect();
    for id in failed {
        pending.remove(&id);
        benilla_ui::script::pfui_host::item_result(script.lua(), id, false);
    }
}

impl Plugin for PfuiPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(Enabled);
        // ClassicAPI's combat log replay reads the files the combat log writes.
        if let Some(dir) = crate::local_state::logs_dir() {
            benilla_pfui::replay::set_logs_dir(dir);
        }
        // A start-up system, not here: the locale's chain open logs, and the log is up by then.
        app.add_systems(Startup, catalogs::warm);
        app.init_resource::<SessionFocus>();
        app.init_resource::<SessionNewItems>();
        app.init_resource::<SessionState>();
        app.init_resource::<crate::ui_items::pfui::DeferredItemUse>();
        app.configure_sets(
            Update,
            InputSnapshots
                .in_set(crate::ui_script::UiFeed)
                .before(crate::ui_unit::UnitFeed),
        );
        // After the lanes' drain: the frame's packets have fired their stock events, and the
        // tick is next.
        app.add_systems(
            Update,
            raise_held_events
                .in_set(crate::lanes::UiLanes)
                .after(crate::lanes::fire_in_order),
        );
        casts::register(app);
        focus_reach::register(app);
        frame_cap::register(app);
        switches::register(app);
        character_cvars::register(app);
        action_cam::register(app);
        input::register(app);
        combat_file::register(app);
        combat_log::register(app);
        resurrect::register(app);
        script_memory::register(app);
        lockout::register(app);
        #[cfg(feature = "nampower")]
        spell_queue::register(app);
        #[cfg(feature = "nampower")]
        nampower::register(app);
        #[cfg(feature = "nampower")]
        disenchant::register(app);
        bags::register(app);
        loot::register(app);
        area_loot::register(app);
        soft_target::register(app);
        line_of_sight::register(app);
        quests::register(app);
        session_events::register(app);
        crate::ui_text::inline_texture::register(app);
        social::register(app);
        data_loads::register(app);
        autocomplete::register(app);
        spells::register(app);
        swing::register(app);
        units::register(app);
        totems::register(app);
        weapon_events::register(app);
        attention::register(app);
        crate::ui_unit::pfui::register(app);
        crate::ui_aura::pfui::register(app);
        crate::target::pfui::register(app);
        app.add_systems(Update, feed_clock.in_set(InputSnapshots));
        app.init_resource::<WindowPixels>();
        app.add_systems(Update, track_window_pixels);
        app.add_systems(
            Update,
            feed_window_pixels
                .in_set(InputSnapshots)
                .after(track_window_pixels),
        );
        app.add_systems(
            Update,
            inventory_events
                .after(crate::ui_unit::UnitFeed)
                .in_set(crate::ui_script::UiFeed)
                .run_if(crate::ui_script::ingame_ui_up),
        );
        app.add_systems(Update, feed_inventory.in_set(InputSnapshots));
        app.add_systems(
            Update,
            crate::ui_social::pfui::feed_friend_guids.in_set(crate::ui_script::UiFeed),
        );
    }
}

/// The raises the extension's feeds made with the VM alone, run with the host lent: a handler
/// reads the player and the units through the host and makes its calls inside it, as the lanes'
/// own handlers do. The VM's copies of the player's state are not kept current, so a handler run
/// without the host read the player as absent (pfUI's castbar never showed).
fn raise_held_events(mut vm: crate::script_calls::HostedVm) {
    vm.run(|script| {
        if let Some(script) = script {
            benilla_ui::script::pfui_host::raise_held(script.lua());
        }
    });
}

fn inventory_events(script: Option<NonSend<UiScript>>) {
    if let Some(script) = script {
        benilla_ui::script::pfui_host::units::announce_restored_focus(script.lua());
        benilla_ui::script::pfui_host::items::dispatch_inventory_events(script.lua());
    }
}

/// A resize reaches the running VM too.
fn feed_window_pixels(script: Option<NonSend<UiScript>>, pixels: Res<WindowPixels>) {
    if !pixels.is_changed() {
        return;
    }
    if let Some(script) = script {
        if let Err(error) =
            benilla_pfui::display::set_window_pixels(script.lua(), pixels.0, pixels.1)
        {
            benilla_ui::script::pfui_host::report_error(
                script.lua(),
                (format!("pfUI window size: {error}")).to_string(),
            );
        }
    }
}

fn feed_clock(
    script: Option<NonSend<UiScript>>,
    clock: Res<crate::net::ServerTime>,
    wall: Option<Res<crate::net::ServerWallClock>>,
    time: Res<Time>,
) {
    let Some(script) = script else {
        return;
    };
    benilla_pfui::clock::set_synced(script.lua(), wall.and_then(|w| w.now_unix()));
    let now = time.elapsed_secs_f64();
    if let Err(error) = benilla_pfui::clock::update(script.lua(), clock.0.pfui_local_epoch(), now) {
        benilla_ui::script::pfui_host::report_error(
            script.lua(),
            (format!("pfUI clock: {error}")).to_string(),
        );
    }
}

fn feed_inventory(
    script: Option<NonSend<UiScript>>,
    self_q: Query<&crate::net::ObjectStore, With<crate::net::SelfPlayer>>,
    objects: crate::net::Objects,
    items: Res<crate::items::Items>,
    props: Option<Res<crate::items::RandomProperties>>,
) {
    let Some(script) = script else {
        return;
    };
    let mut instances = Vec::new();
    benilla_ui::script::pfui_host::items::observe_equipment_guids(
        script.lua(),
        std::array::from_fn(|slot| {
            self_q
                .single()
                .ok()
                .and_then(|player| player.0.player_inv_slot(slot as u8))
                .unwrap_or(0)
        }),
    );
    if let Ok(player) = self_q.single() {
        for bag in [
            benilla_ui::script::EQUIPMENT_BAG,
            -2,
            -1,
            0,
            1,
            2,
            3,
            4,
            5,
            6,
            7,
            8,
            9,
            10,
        ] {
            let slots = match bag {
                benilla_ui::script::EQUIPMENT_BAG => 19,
                -2 | 0 => 16,
                -1 => 24,
                _ => {
                    let bag_guid = if bag <= 4 {
                        player.0.player_inv_slot(19 + bag as u8 - 1)
                    } else {
                        player.0.player_bank_bag_slot(bag as u8 - 5)
                    };
                    bag_guid
                        .and_then(|g| objects.object(g))
                        .and_then(|o| o.container_num_slots())
                        .unwrap_or(0)
                        .min(255)
                }
            };
            for slot0 in 0..slots as u8 {
                let Some(guid) = crate::ui_items::slot_guid(&player.0, bag, slot0, &objects) else {
                    continue;
                };
                let Some(item) = objects.object(guid) else {
                    continue;
                };
                let item_id = item.object_entry().unwrap_or(0);
                let count = item.item_stack_count().unwrap_or(1);
                let charges = item.item_spell_charges(0).unwrap_or(0);
                let name = items
                    .template(item_id, 0, crate::query_cache::Ask::Read)
                    .map(|t| {
                        crate::items::item_display_name(
                            &t.name,
                            item.item_random_properties_id() as i32,
                            props.as_deref(),
                        )
                    });
                instances.push((
                    (bag, u32::from(slot0) + 1),
                    benilla_ui::script::pfui_host::items::Instance {
                        guid,
                        item_id,
                        count,
                        name,
                        bound: item.item_flags().is_some_and(|f| f & 0x1 != 0),
                        uses: count.saturating_mul(if charges < 0 {
                            charges.unsigned_abs()
                        } else {
                            1
                        }),
                    },
                ));
            }
        }
    }
    benilla_ui::script::pfui_host::items::set_instances(script.lua(), instances);
}

/// Queue `calls` for the host under the input events running now: made while it applies another
/// call, they apply right after it, inside the events that one was made under.
pub(crate) fn requeue(
    script: &mut benilla_ui::script::UiScript,
    calls: Vec<benilla_ui::script::ScriptCall>,
) {
    benilla_ui::script::pfui_host::queue_calls(script, calls);
}

/// A class id's English name and its `classFile` token, which the extension's caches key on; the
/// token is locale-independent, as `UnitClass`'s second return is.
pub(crate) fn class_names(class: u8) -> Option<(&'static str, &'static str)> {
    Some(match class {
        1 => ("Warrior", "WARRIOR"),
        2 => ("Paladin", "PALADIN"),
        3 => ("Hunter", "HUNTER"),
        4 => ("Rogue", "ROGUE"),
        5 => ("Priest", "PRIEST"),
        7 => ("Shaman", "SHAMAN"),
        8 => ("Mage", "MAGE"),
        9 => ("Warlock", "WARLOCK"),
        11 => ("Druid", "DRUID"),
        _ => return None,
    })
}
