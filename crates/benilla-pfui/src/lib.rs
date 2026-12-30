//! Opt-in building blocks for the ClassicAPI edition of pfUI.
//!
//! This is an extension, not a claim of ClassicAPI parity. The caller explicitly installs it
//! on each in-game VM, before loading third-party addons. It publishes the ClassicAPI version
//! pfUI's load gate requires, beside a table that marks the surface as emulated and partial.
//! The headless audit is separate from the client and does not install or modify addons.

mod action_reads;
mod attributes;
pub mod bags;
mod baselib;
pub mod bindings;
pub mod character_cvars;
pub mod clock;
mod color_watch;
pub mod combat_file;
pub mod combat_log;
pub mod creature;
mod curve_eval;
pub mod cvar_bits;
pub mod damage_meter;
mod defaults;
pub mod display;
pub mod duration_mods;
mod encoding;
pub mod icons;
pub mod item_types;
pub mod loot;
mod lua51;
mod map_info;
pub mod maps;
pub mod movement_file;
#[cfg(feature = "nampower")]
pub mod nampower;
#[cfg(feature = "nampower")]
pub mod nampower_files;
#[cfg(feature = "nampower")]
pub mod nampower_items;
#[cfg(feature = "nampower")]
pub mod nampower_player;
#[cfg(feature = "nampower")]
pub mod nampower_records;
pub mod object_lines;
pub mod player_cache;
mod player_events;
pub mod replay;
pub mod resurrect;
mod rule_format;
pub mod spell;
mod strlib;
pub mod swing;
pub mod swing_range;
pub mod taxi;
pub mod trade_link;
pub mod unit_lines;
mod waypoint;
mod widgets;

#[cfg(feature = "audit")]
pub mod audit;

pub use baselib::set_loose_texture_probe;
use benilla_ui::script::UiScript;
use mlua::Value;
pub use mlua::{Function as LuaFunction, Lua};

const INSTALLED: &str = "benilla.pfui.installed";
/// The glue state's own guard: the game state's [`INSTALLED`] tells the loaders and the addon
/// scope that the whole layer runs, which a glue state must never claim.
const GLUE_INSTALLED: &str = "benilla.pfui.glue_installed";

/// One of the layer's own Lua files, to run in the layer's own view of the globals
/// (`own_globals`).
pub(crate) fn chunk<'a>(lua: &'a Lua, source: &str) -> mlua::Result<mlua::Chunk<'a>> {
    let globals = benilla_ui::script::pfui_host::own_globals::table(lua)?;
    Ok(lua.load(source).set_environment(globals))
}

/// Install the independently implemented compatibility subset, once per VM. Default clients
/// never call this. No dummy engine API is published; `BenillaClassicAPICompatibility` states
/// that the surface behind `CLASSIC_API_VERSION` is partial.
pub fn install(script: &UiScript) -> mlua::Result<()> {
    let lua = script.lua();
    if lua.named_registry_value::<Option<bool>>(INSTALLED)? == Some(true) {
        return Ok(());
    }
    let first_frame = benilla_ui::script::pfui_host::registered::next_frame_id(lua);
    for name in [
        "C_Timer",
        "C_EncodingUtil",
        "C_ColorUtil",
        "Mixin",
        "SafePack",
        "GameTooltip_Hide",
        "tInvert",
        "CreateFromMixins",
        "CreateAndInitFromMixin",
        "IconDataProviderMixin",
        "IconDataProviderExtraType",
        "IconDataProviderIconType",
        "IconDataProvider_GetAllIconTypes",
        "GetMacroIcons",
        "GetMacroItemIcons",
        "GetLooseMacroIcons",
        "GetLooseMacroItemIcons",
        "GetCursorInfo",
        "CursorHasMacro",
        "INVSLOTS_EQUIPABLE_IN_COMBAT",
        "HEARTHSTONE_ITEM_ID",
        "C_LootHistory",
        "C_ChatBubbles",
        "C_Map",
        "UnitCreatureTypeID",
        "UnitCreatedBySpell",
        "ColorMixin",
        "CreateColor",
        "CallbackRegistryMixin",
        "EventUtil",
        "EventRegistry",
        "RunNextFrame",
        "hooksecurefunc",
        "UnitClassBase",
        "Enum",
        "C_DateAndTime",
        "UnitGUID",
        "UnitTokenFromGUID",
        "C_Item",
        "C_Container",
        "C_PlayerInfo",
        "C_AddOns",
        "C_FriendList",
        "C_UnitAuras",
        "C_PlayerCache",
        "C_Macro",
        "C_Reputation",
        "C_QuestLog",
        "C_EquipmentSet",
        "IsPlayerGuid",
        "C_SpellBook",
        "UnitPower",
        "UnitPowerMax",
        "FocusUnit",
        "ClearFocus",
        "IsInGroup",
        "IsInRaid",
        "GetNumGroupMembers",
        "UnitInAnyGroup",
        "UnitSubName",
        "C_NamePlate",
        "C_NamePlateManager",
        "C_NewItems",
        "C_MerchantFrame",
        "IsSpellKnown",
        "UnitIsFeignDeath",
        "UnitIsMinion",
        "GetUnitField",
        "GetPlayerGuid",
        "GetNampowerVersion",
        "CustomFileExists",
        "ExecuteCustomLuaFile",
        "ExportFile",
        "ImportFile",
        "ReadCustomFile",
        "StartItemExport",
        "WriteCustomFile",
        "GetItemIconTexture",
        "GetItemLevel",
        "FindPlayerItemSlot",
        "GetAmmo",
        "GetBagItem",
        "GetBagItems",
        "GetEquippedItem",
        "GetEquippedItems",
        "GetItemIdCooldown",
        "GetSpellIdCooldown",
        "GetTrinketCooldown",
        "GetTrinkets",
        "UseItemIdOrName",
        "UseTrinket",
        "CancelPlayerAuraSlot",
        "ChannelStopCastingNextTick",
        "CombatLogFlush",
        "GetCurrentCastingInfo",
        "GetQuestDialogQuestId",
        "GetQuestLogQuestIds",
        "GetRaidTargets",
        "IsAuraHidden",
        "IsSpellInRange",
        "IsSpellUsable",
        "LearnTalentRank",
        "PlayerIsMoving",
        "PlayerIsRooted",
        "PlayerIsSwimming",
        "SetLocalRaidTargetIndex",
        "SetMouseoverUnit",
        "GetItemStats",
        "GetItemStatsField",
        "GetSpellDuration",
        "GetSpellIconTexture",
        "GetSpellIdForName",
        "GetSpellModifiers",
        "GetSpellNameAndRankForId",
        "GetSpellPower",
        "GetSpellRangeData",
        "GetSpellRec",
        "GetSpellRecField",
        "GetSpellSlotTypeIdForName",
        "GetUnitData",
        "GetUnitGUID",
        "QueueSpellByName",
        "QueueScript",
        "CastSpellByNameNoQueue",
        "CastSpellNoQueue",
        "GetCastInfo",
        "GetWowTimeMs",
        "GetPlayerAuraDuration",
        "CancelPlayerAuraSpellId",
        "BenillaNampowerCompatibility",
        "GetTotemInfo",
        "GetMirrorTimerInfo",
        "GetMirrorTimerProgress",
        "C_GossipInfo",
        "GetNumGossipOptions",
        "GetNumGossipAvailableQuests",
        "GetNumGossipActiveQuests",
        "UnitDistanceSquared",
        "C_MountJournal",
        "C_InstanceEncounter",
        "C_CurveUtil",
        "CastSpellByID",
        "GetTotemTimeLeft",
        "FlashClientIcon",
        "C_SettingsUtil",
        "IsDressableItem",
        "BenillaModelSceneMixin",
        "GetShapeshiftFormID",
        "GetSpellInfo",
        "GetSpellBonusDamage",
        "UnitSpellHaste",
        "IsMounted",
        "IsSwimming",
        "C_Loot",
        "SetOverrideBinding",
        "ClearOverrideBindings",
        "GetBindingByKey",
        "IsLeftShiftKeyDown",
        "InteractUnit",
        "C_PlayerInteractionManager",
        "GetMouseButtonClicked",
        "GetRunningMacroButton",
        "GetCursorDelta",
        "C_FunctionContainers",
        "RegisterEventCallback",
        "RegisterUnitEventCallback",
        "GetCurrentKeyBoardFocus",
        "GetShapeshiftForm",
        "IsEquippedItemType",
        "GetSheathState",
        "IsStealthed",
        "Dismount",
        "CancelShapeshiftForm",
        "TargetTotem",
        "GetActionInfo",
        "GetInventoryItemID",
        "GetInventoryItemDurability",
        "ClassicAPI_ToggleUnitMenu",
        "Item",
        "ItemLocation",
        "Round",
        "Clamp",
        "CopyTable",
        "CreateObjectPool",
        "CreateTexturePool",
        "IsModifierKeyDown",
        "strtrim",
        "GetLootRollItemID",
        "GetLootSlotItemID",
        "GetMerchantItemID",
        "GetQuestItemID",
        "GetQuestLogItemID",
        "GetTradeSkillItemID",
        "GetTradeSkillReagentItemID",
        "GetCraftReagentItemID",
        "GetAuctionItemID",
        "GetTradePlayerItemID",
        "GetTradeTargetItemID",
        "GetAuctionSellItemID",
        "GetMacroSpell",
        "GetNumTrackingTypes",
        "GetTrackingInfo",
        "SetTracking",
        "FindSpellBookSlotByID",
        "GetFactionInfoByID",
        "UnitNameFromGUID",
        "GetPlayerInfoByGUID",
        "GetInventoryItemsForSlot",
        "EquipmentManager_UnpackLocation",
        "EquipmentManager_GetLocationData",
        "INTERFACE_VERSION",
        "CLASSIC_API_VERSION",
        "BenillaClassicAPICompatibility",
        "GetUnitSpeed",
        "GetInventoryItemRepairCost",
        "GetInboxItemLink",
        "GetInboxItemID",
        "GetSendMailItemLink",
        "CreateSimpleTextureMarkup",
        "GetCoinTextureString",
        "GetCoinText",
        "CLASS_SORT_ORDER",
        "securecall",
        "securecallfunction",
        "secureexecuterange",
        "issecure",
        "IsPublicBuild",
        "strsplit",
        "strsplittable",
        "strjoin",
        "strconcat",
        "strreplace",
        "strlenutf8",
        "strcmputf8i",
        "strmatch",
        "strrev",
        "gmatch",
        "GetTickTime",
        "GetMouseFoci",
        "FillLocalizedClassList",
        "AddSourceLocationExclude",
        "IsLoggedIn",
        "C_EventUtils",
        "C_UIColor",
        "C_CVar",
        "C_Texture",
        "CombatLogGetCurrentEventInfo",
        "IsPlayerSpell",
        "IsChatAFK",
        "C_SwingTimer",
        "C_LossOfControl",
        "CopyToClipboard",
        "UnitHasIncomingResurrection",
        "IsUnitToken",
        "UnitTokenFromName",
        "CastSpellNoToggle",
        "StartAttack",
        "StopAttack",
        "GetClickFrame",
        "CancelSpellByName",
        "GetTradeSkillListLink",
        "GetCraftListLink",
        "IsTradeSkillLinked",
        "IsCraftLinked",
        "ClassicAPI",
        "GetPhysicalScreenSize",
        "IsModifiedClick",
        "GetModifiedClick",
        "SetModifiedClick",
        "LE_ITEM_QUALITY_POOR",
        "BreakUpLargeNumbers",
        "AbbreviateNumbers",
        "AbbreviateLargeNumbers",
        "C_Glue",
        "C_VoiceChat",
        "SetBagPortraitTexture",
        "UnitSelectionColor",
        "UnitInLineOfSight",
        "UnitPosition",
        "UnitCombatReach",
        "ProxyUtil",
        "C_AddOnProfiler",
        "mapvalues",
        "GetMonitorCount",
        "GetMonitorName",
        "GetMonitorAspectRatio",
        "GetPlayerFacing",
        "IsIndoors",
        "IsOutdoors",
        "C_DeathRecap",
        "C_DamageMeter",
    ] {
        if !lua.globals().get::<Value>(name)?.is_nil() {
            return Err(mlua::Error::runtime(format!(
                "pfUI compatibility cannot replace existing {name}"
            )));
        }
    }
    lua51::install(lua)?;
    strlib::install(lua)?;
    encoding::install(lua)?;
    crate::chunk(lua, include_str!("classicapi_enums.lua"))?
        .set_name("@benilla-pfui/classicapi_enums.lua")
        .exec()?;
    crate::chunk(lua, include_str!("utilities.lua"))?
        .set_name("@benilla-pfui/utilities.lua")
        .call::<()>(benilla_ui::script::pfui_host::client_errors::pending(lua)?)?;
    crate::chunk(lua, include_str!("numbers.lua"))?
        .set_name("@benilla-pfui/numbers.lua")
        .exec()?;
    let globals = lua.create_table()?;
    display::install(lua, &globals)?;
    // `sub_class_names(id)`: a cached item's subclass display and long names, nothing uncached.
    globals.set(
        "sub_class_names",
        lua.create_function(|lua, id: u32| {
            Ok(
                benilla_ui::script::pfui_host::items::sub_class_names(lua, id)
                    .unwrap_or((None, None)),
            )
        })?,
    )?;
    // `tracking()`: the tracking spell in effect and its shown icon, nothing without one.
    globals.set(
        "tracking",
        lua.create_function(|lua, ()| {
            Ok(benilla_ui::script::pfui_host::tracking(lua)
                .map_or((None, None), |(id, icon)| (Some(id), icon)))
        })?,
    )?;
    // `row_item_id(getter, a, b)`: the item ID of the row the stock link getter `getter` reads,
    // nil for a row with no item.
    globals.set(
        "row_item_id",
        lua.create_function(|lua, (getter, a, b): (String, Value, Value)| {
            benilla_ui::script::pfui_host::item_ids::row_item_id(lua, &getter, a, b)
        })?,
    )?;
    let flag = benilla_ui::script::pfui_host::frame_extras::flag_reader(lua)?;
    globals.set("flag", flag)?;
    crate::chunk(lua, include_str!("globals.lua"))?
        .set_name("@benilla-pfui/globals.lua")
        .call::<()>(globals.clone())?;
    lua.set_named_registry_value("benilla.pfui.globals_bridge", globals)?;
    crate::chunk(lua, include_str!("strings.lua"))?
        .set_name("@benilla-pfui/strings.lua")
        .exec()?;
    crate::chunk(lua, include_str!("event_registry.lua"))?
        .set_name("@benilla-pfui/event_registry.lua")
        .exec()?;
    crate::chunk(lua, include_str!("helpers.lua"))?
        .set_name("@benilla-pfui/helpers.lua")
        .exec()?;
    // The addon profiler first: what the layer's Lua makes from here on asks it for an owner.
    benilla_ui::script::pfui_host::addon_times::install(lua)?;
    let runner = benilla_ui::script::pfui_host::runner::functions(lua)?;
    // The function containers' view for the timer queue, filled by callbacks.lua below.
    let containers = lua.create_table()?;
    let (timer_pass, timer_queue) = crate::chunk(lua, include_str!("timers.lua"))?
        .set_name("@benilla-pfui/timers.lua")
        .call::<(mlua::Function, mlua::Function)>((runner.clone(), containers.clone()))?;
    lua.set_named_registry_value(benilla_ui::script::pfui_host::TIMER_PASS, timer_pass)?;
    baselib::install_secure(lua)?;
    widgets::install(lua)?;
    baselib::install(lua)?;
    benilla_ui::script::pfui_host::install(lua)?;
    duration_mods::install(lua)?;
    let engine = lua.create_table()?;
    // `cvar(name)`: the CVar's text and whether it is read-only, nothing for no such CVar; the
    // registry's own answer, which a replaced `GetCVar` cannot change.
    engine.set(
        "cvar",
        lua.create_function(|lua, name: String| {
            let read_only = benilla_ui::script::cvar_read_only(lua, &name);
            let text = read_only.and(benilla_ui::script::cvar_text(lua, &name));
            Ok((text, read_only))
        })?,
    )?;
    // Whether a CVar is kept with the character (`CVar::Character::Is`).
    engine.set(
        "character_cvar",
        lua.create_function(|_, name: String| Ok(character_cvars::is_character_cvar(&name)))?,
    )?;
    engine.set(
        "knows_spell",
        lua.create_function(|lua, spell: i64| {
            Ok(u32::try_from(spell)
                .is_ok_and(|spell| benilla_ui::script::pfui_host::units::knows_spell(lua, spell)))
        })?,
    )?;
    engine.set(
        "class_names",
        lua.create_function(|lua, ()| {
            lua.named_registry_value::<Option<mlua::Table>>(CLASS_NAMES)?
                .map_or_else(|| lua.create_table(), Ok)
        })?,
    )?;
    // `C_AuctionHouse.PostItem`'s engine half: whether an auctioneer is open, a bag slot's
    // `(id, count, guid)`, the free general bag slot for a split, and one stack posted.
    engine.set(
        "auction_open",
        lua.create_function(|lua, ()| {
            Ok(benilla_ui::script::pfui_host::auction_house::auctioneer_open(lua))
        })?,
    )?;
    engine.set(
        "auction_slot",
        lua.create_function(|lua, (bag, slot): (i64, i64)| {
            use benilla_ui::script::pfui_host::auction_house::slot_item;
            Ok(match slot_item(lua, bag, slot) {
                Some((id, count, guid)) => (Some(id), Some(count), Some(format!("0x{guid:016X}"))),
                None => (None, None, None),
            })
        })?,
    )?;
    engine.set(
        "auction_free_slot",
        lua.create_function(|lua, ()| {
            use benilla_ui::script::pfui_host::auction_house::free_general_slot;
            Ok(free_general_slot(lua).unzip())
        })?,
    )?;
    engine.set(
        "auction_post",
        lua.create_function(
            |lua, (bag, slot, bid, buyout, run_time): (i64, u32, i64, i64, i64)| {
                benilla_ui::script::pfui_host::auction_house::post_stack(
                    lua,
                    (bag, slot),
                    bid,
                    buyout,
                    run_time,
                )
            },
        )?,
    )?;
    // `fire(event, ...)`: plain values ride the held-raise path; a table payload is dispatched
    // with its Lua values.
    engine.set(
        "fire",
        lua.create_function(|lua, (event, args): (String, mlua::Variadic<Value>)| {
            use benilla_ui::script::{pfui_host, ScriptValue};
            if args.iter().any(|v| matches!(v, Value::Table(_))) {
                pfui_host::fire_pfui_values(lua, &event, args.into_iter().collect());
                return Ok(());
            }
            let args = args
                .into_iter()
                .map(|v| match v {
                    Value::Boolean(b) => ScriptValue::Bool(b),
                    Value::Integer(i) => ScriptValue::Int(i),
                    Value::Number(n) => ScriptValue::Number(n),
                    Value::String(s) => ScriptValue::Str(s.to_string_lossy()),
                    _ => ScriptValue::Nil,
                })
                .collect();
            pfui_host::fire_pfui_event(lua, &event, args);
            Ok(())
        })?,
    )?;
    // `Event::Custom::HasListeners`.
    engine.set(
        "has_listeners",
        lua.create_function(|lua, event: String| {
            Ok(benilla_ui::script::pfui_host::has_listeners(lua, &event))
        })?,
    )?;
    // `Unit::Signal`'s reads and fires for the polled unit events: whether a frame or a GUID
    // registration listens, the GUIDs registered, a fire to the GUID's frames alone, and a fire
    // once per token naming the GUID.
    engine.set(
        "unit_listened",
        lua.create_function(|lua, event: String| {
            Ok(benilla_ui::script::pfui_host::unit_event_listened(
                lua, &event,
            ))
        })?,
    )?;
    // `UNIT_DISTANCE_CHECK_UPDATE`'s answer for a GUID string.
    engine.set(
        "in_distance",
        lua.create_function(|lua, guid: String| {
            Ok(guid_arg(&guid)
                .is_none_or(|guid| benilla_ui::script::pfui_host::units::in_distance(lua, guid)))
        })?,
    )?;
    engine.set(
        "guid_listeners",
        lua.create_function(|lua, event: String| {
            lua.create_sequence_from(benilla_ui::script::pfui_host::guid_listeners(lua, &event))
        })?,
    )?;
    fn guid_arg(text: &str) -> Option<u64> {
        let hex = text
            .strip_prefix("0x")
            .or_else(|| text.strip_prefix("0X"))?;
        u64::from_str_radix(hex, 16).ok().filter(|guid| *guid != 0)
    }
    fn plain(values: mlua::Variadic<Value>) -> Vec<benilla_ui::script::ScriptValue> {
        use benilla_ui::script::ScriptValue;
        values
            .into_iter()
            .map(|v| match v {
                Value::Boolean(b) => ScriptValue::Bool(b),
                Value::Integer(i) => ScriptValue::Int(i),
                Value::Number(n) => ScriptValue::Number(n),
                Value::String(s) => ScriptValue::Str(s.to_string_lossy()),
                _ => ScriptValue::Nil,
            })
            .collect()
    }
    engine.set(
        "fire_guid",
        lua.create_function(
            |lua, (event, guid, rest): (String, String, mlua::Variadic<Value>)| {
                if let Some(guid) = guid_arg(&guid) {
                    benilla_ui::script::pfui_host::fire_guid_event(lua, &event, guid, plain(rest));
                }
                Ok(())
            },
        )?,
    )?;
    engine.set(
        "fire_unit",
        lua.create_function(
            |lua, (event, guid, rest): (String, String, mlua::Variadic<Value>)| {
                if let Some(guid) = guid_arg(&guid) {
                    benilla_ui::script::pfui_host::fire_unit_event(lua, &event, guid, plain(rest));
                }
                Ok(())
            },
        )?,
    )?;
    // The engine's usable reactive spells, as the last usable refresh stored them.
    engine.set(
        "reactive_usable",
        lua.create_function(|lua, ()| {
            lua.named_registry_value::<Option<mlua::Table>>(
                benilla_ui::script::pfui_host::REACTIVE_USABLE,
            )?
            .map_or_else(|| lua.create_table(), Ok)
        })?,
    )?;
    // The unit filters `RegisterUnitEvent` keeps: frame -> event -> its tokens.
    engine.set(
        "unit_filters",
        lua.named_registry_value::<mlua::Table>("benilla.pfui.unit_events")?,
    )?;
    // The pass run after each `ACTIONBAR_UPDATE_USABLE` walk.
    engine.set(
        "after_usable",
        lua.create_function(|lua, pass: mlua::Function| {
            benilla_ui::script::pfui_host::set_after_walk(lua, "ACTIONBAR_UPDATE_USABLE", pass)
        })?,
    )?;
    engine.set(
        "clipboard",
        lua.create_function(|lua, text: String| {
            lua.named_registry_value::<mlua::Table>(CLIPBOARD)?
                .set(1, text)
        })?,
    )?;
    lua.set_named_registry_value(CLIPBOARD, lua.create_table()?)?;
    // `(isObject, name)`: whether a value is a live UI object, and its own name.
    engine.set(
        "object_name",
        lua.create_function(|lua, value: Value| {
            let Value::Table(this) = value else {
                return Ok((false, None));
            };
            Ok(
                match benilla_ui::script::pfui_host::object_own_name(lua, &this) {
                    Some(name) => (true, name),
                    None => (false, None),
                },
            )
        })?,
    )?;
    engine.set(
        "strip_copy",
        lua.create_function(|_, text: mlua::String| {
            Ok(benilla_ui::script::pfui_host::inline_texture::strip_copy(
                &text.to_string_lossy(),
            ))
        })?,
    )?;
    engine.set(
        "player_harmful_slots",
        lua.create_function(|lua, ()| {
            lua.create_sequence_from(benilla_ui::script::pfui_host::auras::player_harmful_slots(
                lua,
            ))
        })?,
    )?;
    engine.set(
        "school_lockout",
        lua.create_function(|lua, ()| {
            lua.named_registry_value::<Option<mlua::Table>>(SCHOOL_LOCKOUT)
        })?,
    )?;
    // The spell catalog's control reader (`spell::SPELL_CONTROL`), nil without the catalog.
    engine.set(
        "spell_control",
        lua.create_function(|lua, id: u32| {
            match lua.named_registry_value::<Option<mlua::Function>>(spell::SPELL_CONTROL)? {
                Some(read) => read.call::<Value>(id),
                None => Ok(Value::Nil),
            }
        })?,
    )?;
    // The spell lockouts' readers (`engine_tail.lua`): a `C_Spell` identifier's spell, a book
    // item's, the legacy getter's arguments, and the caster validator's exemption scan of a
    // control-loss arm for the player.
    engine.set(
        "resolve_spell",
        lua.create_function(|lua, value: Value| spell::resolved(lua, &value))?,
    )?;
    engine.set(
        "book_item_spell",
        lua.create_function(|lua, (slot, book): (Value, Value)| {
            spell::getters::book_item_spell(lua, &slot, &book)
        })?,
    )?;
    engine.set(
        "lockout_spell",
        lua.create_function(|lua, args: mlua::MultiValue| {
            spell::getters::lockout_spell(lua, &args)
        })?,
    )?;
    engine.set(
        "control_exempt",
        lua.create_function(|lua, (id, arm): (u32, String)| {
            use benilla_ui::script::pfui_host::spell_state::{control_exempt, ControlArm};
            let arm = match arm.as_str() {
                "STUN" => ControlArm::Stun,
                "FEAR" => ControlArm::Fear,
                "CONFUSE" => ControlArm::Confuse,
                "CHARM" => ControlArm::Charm,
                "SILENCE" => ControlArm::Silence,
                "PACIFY" => ControlArm::Pacify,
                _ => return Ok(false),
            };
            Ok(control_exempt(lua, id, arm))
        })?,
    )?;
    engine.set(
        "atlas_registered",
        lua.create_function(
            |lua,
             (name, file, width, height, left, right, top, bottom): (
                String,
                String,
                f32,
                f32,
                f32,
                f32,
                f32,
                f32,
            )| {
                benilla_ui::script::pfui_host::inline_texture::register_atlas(
                    lua,
                    &name,
                    benilla_ui::script::pfui_host::inline_texture::AtlasPiece {
                        file,
                        width,
                        height,
                        coords: [left, right, top, bottom],
                    },
                );
                Ok(())
            },
        )?,
    )?;
    engine.set(
        "item_use_spell",
        lua.create_function(|lua, item: mlua::Value| {
            benilla_ui::script::pfui_host::items::use_spell(lua, item)
        })?,
    )?;
    // `item_id(item)`: the ID in a number, an `item:` string or a link (`Item::Arg::ResolveItemID`).
    engine.set(
        "item_id",
        lua.create_function(|lua, item: mlua::Value| {
            benilla_ui::script::pfui_host::items::item_id(lua, item)
        })?,
    )?;
    // `item_info_id(item)`: the ID any `ItemInfo` names (`Item::Location::IDForArg`).
    engine.set(
        "item_info_id",
        lua.create_function(|lua, item: mlua::Value| {
            benilla_ui::script::pfui_host::items::id_for_arg(lua, item, true)
        })?,
    )?;
    let ui_colors = crate::chunk(lua, include_str!("ui_colors.lua"))?
        .set_name("@benilla-pfui/ui_colors.lua")
        .eval::<mlua::Table>()?;
    benilla_ui::script::pfui_host::xml_colors::set(lua, &ui_colors)?;
    engine.set("ui_colors", ui_colors)?;
    engine.set(
        "display",
        lua.named_registry_value::<mlua::Table>("benilla.pfui.globals_bridge")?,
    )?;
    engine.set(
        "textures",
        lua.named_registry_value::<mlua::Table>("__benilla_texture_methods")?,
    )?;
    engine.set(
        "tiles",
        lua.named_registry_value::<mlua::Table>(
            benilla_ui::script::pfui_host::tiling::TILE_ENGINE,
        )?,
    )?;
    engine.set(
        "addon_record",
        lua.named_registry_value::<mlua::Function>(
            benilla_ui::script::pfui_host::addons::ADDON_RECORD,
        )?,
    )?;
    benilla_ui::script::pfui_host::addon_load::install(lua, &engine)?;
    engine.set(
        "save_addons",
        lua.create_function(|lua, ()| benilla_ui::script::pfui_host::addons::save(lua))?,
    )?;
    engine.set(
        "equipment",
        lua.named_registry_value::<mlua::Table>("benilla.pfui.equipment_bridge")?,
    )?;
    engine.set(
        "monitor_count",
        lua.create_function(|lua, ()| {
            Ok(benilla_ui::script::pfui_host::monitors::count(lua) as f64)
        })?,
    )?;
    engine.set(
        "monitor_name",
        lua.create_function(|lua, index: Value| {
            benilla_ui::script::pfui_host::monitors::name(lua, index)
        })?,
    )?;
    engine.set(
        "monitor_aspect_ratio",
        lua.create_function(|lua, index: Value| {
            Ok(benilla_ui::script::pfui_host::monitors::aspect_ratio(
                lua, index,
            ))
        })?,
    )?;
    engine.set(
        "minimap_radius",
        lua.create_function(|lua, ()| Ok(benilla_ui::script::pfui_host::minimap_radius(lua)))?,
    )?;
    engine.set(
        "current_map",
        lua.named_registry_value::<mlua::Function>(
            benilla_ui::script::pfui_host::unit_position::CURRENT_MAP,
        )?,
    )?;
    engine.set(
        "item_search",
        lua.named_registry_value::<mlua::Table>(
            benilla_ui::script::pfui_host::item_search::ITEM_SEARCH,
        )?,
    )?;
    let tables = lua.create_table()?;
    for (key, registry) in [
        ("frame", "__benilla_frame_methods"),
        ("button", "__benilla_button_methods"),
        ("checkbutton", "__benilla_checkbutton_methods"),
        ("tooltip", "__benilla_tooltip_methods"),
        ("editbox", "__benilla_editbox_methods"),
        ("slider", "__benilla_slider_methods"),
        ("statusbar", "__benilla_statusbar_methods"),
        ("texture", "__benilla_texture_methods"),
        ("fontstring", "__benilla_fontstring_methods"),
        ("model", "__benilla_model_methods"),
        ("dressupmodel", "__benilla_dressupmodel_methods"),
        ("title", "__benilla_title_methods"),
        ("region", "__benilla_region_methods"),
        ("font", "__benilla_font_methods"),
        ("simplehtml", "__benilla_simplehtml_methods"),
        ("messageframe", "__benilla_plain_messageframe_methods"),
        (
            "scrollingmessageframe",
            "__benilla_scrollingmessageframe_methods",
        ),
    ] {
        tables.set(key, lua.named_registry_value::<mlua::Table>(registry)?)?;
    }
    // Glue has no PlayerModel.
    tables.set(
        "playermodel",
        lua.named_registry_value::<Option<mlua::Table>>("__benilla_playermodel_methods")?,
    )?;
    let run_script = benilla_ui::script::pfui_host::extra_scripts::runner(lua)?;
    let flag = benilla_ui::script::pfui_host::frame_extras::flag_reader(lua)?;
    tables.set("flag", flag.clone())?;
    let tile_pass = crate::chunk(lua, include_str!("modern_widgets.lua"))?
        .set_name("@benilla-pfui/modern_widgets.lua")
        .call::<mlua::Function>((
            tables.clone(),
            lua.named_registry_value::<mlua::Table>(
                benilla_ui::script::pfui_host::tiling::TILE_ENGINE,
            )?,
            lua.named_registry_value::<mlua::Table>(
                benilla_ui::script::pfui_host::text_metrics::TEXT_ENGINE,
            )?,
            lua.named_registry_value::<mlua::Table>(
                benilla_ui::script::pfui_host::shape::SHAPE_ENGINE,
            )?,
            {
                let host = lua.create_table()?;
                host.set("run_script", run_script.clone())?;
                host.set("flag", flag)?;
                host.set(
                    "slider_obey_step",
                    lua.create_function(|lua, (slider, obey): (mlua::Table, bool)| {
                        benilla_ui::script::pfui_host::set_obey_step_on_drag(lua, &slider, obey)
                    })?,
                )?;
                host.set(
                    "slider_disabled",
                    lua.create_function(|lua, (slider, disabled): (mlua::Table, bool)| {
                        benilla_ui::script::pfui_host::slider_pages::set_disabled(
                            lua, &slider, disabled,
                        )
                    })?,
                )?;
                host.set(
                    "clamp_insets",
                    lua.create_function(
                        |lua, (frame, l, r, t, b): (mlua::Table, f32, f32, f32, f32)| {
                            benilla_ui::script::pfui_host::set_clamp_insets(
                                lua,
                                &frame,
                                [l, r, t, b],
                            )
                        },
                    )?,
                )?;
                host.set(
                    "clips_children",
                    lua.create_function(|lua, (frame, on): (mlua::Table, bool)| {
                        benilla_ui::script::pfui_host::set_clips_children(lua, &frame, on)
                    })?,
                )?;
                host.set(
                    "alpha_fade",
                    lua.create_function(
                        |lua, (frame, l, t, r, b): (mlua::Table, Option<f32>, f32, f32, f32)| {
                            benilla_ui::script::pfui_host::set_alpha_fade(
                                lua,
                                &frame,
                                l.map(|l| [l, t, r, b]),
                            )
                        },
                    )?,
                )?;
                host.set(
                    "propagates_keys",
                    lua.create_function(|lua, (frame, on): (mlua::Table, bool)| {
                        benilla_ui::script::pfui_host::input_flags::set_propagates_keys(
                            lua, &frame, on,
                        )
                    })?,
                )?;
                host.set(
                    "motion_while_disabled",
                    lua.create_function(|lua, (button, on): (mlua::Table, bool)| {
                        benilla_ui::script::pfui_host::input_flags::set_motion_while_disabled(
                            lua, &button, on,
                        )
                    })?,
                )?;
                host.set(
                    "mouse_name_mask",
                    lua.create_function(|_, name: String| {
                        Ok(benilla_ui::script::pfui_host::input_flags::mouse_name_mask(
                            &name,
                        ))
                    })?,
                )?;
                host.set(
                    "register_for_mouse",
                    lua.create_function(
                        |lua, (button, names): (mlua::Table, mlua::Variadic<String>)| {
                            benilla_ui::script::pfui_host::input_flags::register_for_mouse(
                                lua,
                                &button,
                                names.into_iter().collect(),
                            )
                        },
                    )?,
                )?;
                host.set(
                    "bar_fill",
                    lua.create_function(
                        |lua, (bar, reverse, rotates, style): (mlua::Table, bool, bool, u8)| {
                            benilla_ui::script::pfui_host::bar_fill::set_mode(
                                lua,
                                &bar,
                                benilla_ui::widget::FillMode {
                                    reverse,
                                    rotates,
                                    style,
                                },
                            )
                        },
                    )?,
                )?;
                host.set(
                    "dont_save_position",
                    lua.create_function(|lua, (frame, on): (mlua::Table, bool)| {
                        benilla_ui::script::pfui_host::set_dont_save_position(lua, &frame, on)
                    })?,
                )?;
                host.set(
                    "dressup_worn",
                    lua.create_function(|lua, ()| {
                        benilla_ui::script::pfui_host::dressup_slots::worn(lua)
                    })?,
                )?;
                host.set(
                    "dressup_sheathe",
                    lua.create_function(|lua, (sheathed, hide): (bool, bool)| {
                        benilla_ui::script::pfui_host::dressup_slots::sheathe(lua, sheathed, hide)
                    })?,
                )?;
                host.set(
                    "tooltip_texture",
                    lua.create_function(
                        |lua, (tooltip, line, texture): (mlua::Table, mlua::Table, mlua::Table)| {
                            benilla_ui::script::pfui_host::tooltip_layout::pin_texture(
                                lua, &tooltip, &line, &texture,
                            )
                        },
                    )?,
                )?;
                host.set(
                    "pane_model",
                    lua.create_function(|lua, pane: mlua::Table| {
                        let m =
                            benilla_ui::script::pfui_host::dressup_slots::pane_model(lua, &pane)?;
                        Ok((m.has, m.loaded, m.armor))
                    })?,
                )?;
                host
            },
        ))?;
    if let mlua::Value::Function(clear) = tables.get::<mlua::Value>("tooltipTextureClear")? {
        lua.set_named_registry_value(
            benilla_ui::script::pfui_host::tooltip_layout::TEXTURE_CLEAR,
            clear,
        )?;
    }
    if let mlua::Value::Function(grow) = tables.get::<mlua::Value>("tooltipLineGrowth")? {
        lua.set_named_registry_value(
            benilla_ui::script::pfui_host::tooltip_layout::LINE_GROWTH,
            grow,
        )?;
    }
    tables.set("containers", containers)?;
    tables.set("runner", runner.clone())?;
    let hook_wrap: mlua::Function = lua
        .named_registry_value::<mlua::Table>(baselib::SECURE)?
        .get("wrap")?;
    tables.set("hookWrap", hook_wrap.clone())?;
    let callbacks: mlua::Function = crate::chunk(lua, include_str!("callbacks.lua"))?
        .set_name("@benilla-pfui/callbacks.lua")
        .call(tables.clone())?;
    lua.set_named_registry_value(
        benilla_ui::script::pfui_host::event_callbacks::EVENT_CALLBACKS,
        callbacks,
    )?;
    tables.set(
        "anim_watch",
        lua.create_function(|lua, (frame, on): (mlua::Table, bool)| {
            benilla_ui::script::pfui_host::anim_steps::watch(lua, &frame, on)
        })?,
    )?;
    tables.set(
        "anim_step",
        lua.create_function(|lua, step: mlua::Function| {
            benilla_ui::script::pfui_host::anim_steps::set_step(lua, step)
        })?,
    )?;
    tables.set("animationXml", benilla_ui::loader::animations::host(lua)?)?;
    tables.set(
        "pendingError",
        benilla_ui::script::pfui_host::client_errors::pending(lua)?,
    )?;
    crate::chunk(lua, include_str!("animations.lua"))?
        .set_name("@benilla-pfui/animations.lua")
        .call::<()>((
            tables.clone(),
            lua.named_registry_value::<mlua::Table>(
                benilla_ui::script::pfui_host::shape::SHAPE_ENGINE,
            )?,
        ))?;
    let handler_of = crate::chunk(lua, include_str!("region_scripts.lua"))?
        .set_name("@benilla-pfui/region_scripts.lua")
        .call::<mlua::Function>((
            tables.clone(),
            hook_wrap,
            benilla_ui::script::pfui_host::region_input::follow(lua)?,
            benilla_ui::script::pfui_host::region_input::broken(lua)?,
        ))?;
    lua.set_named_registry_value(
        benilla_ui::script::pfui_host::region_input::REGION_SCRIPTS,
        handler_of,
    )?;
    // Duration objects, text bindings and timer bars: the bars' pass runs after C_Timer's, the
    // bindings' at the frame's head.
    let (duration_pass, binding_pass) = crate::chunk(lua, include_str!("durations.lua"))?
        .set_name("@benilla-pfui/durations.lua")
        .call::<(mlua::Function, mlua::Function)>((
            tables.clone(),
            lua.named_registry_value::<mlua::Table>(
                benilla_ui::script::pfui_host::durations::DURATION_ENGINE,
            )?,
            lua.named_registry_value::<mlua::Table>(baselib::SHARED)?,
        ))?;
    lua.set_named_registry_value(benilla_ui::script::pfui_host::FRAME_HEAD_PASS, binding_pass)?;
    let timer_pass: mlua::Function =
        lua.named_registry_value(benilla_ui::script::pfui_host::TIMER_PASS)?;
    let cursor_pass: mlua::Function = lua
        .named_registry_value::<mlua::Table>(baselib::SHARED)?
        .get("cursor_pass")?;
    // ClassicAPI's soft-target icons, on the places the host left for this pass.
    let icon_pass: mlua::Function = crate::chunk(lua, include_str!("soft_target_icons.lua"))?
        .set_name("@benilla-pfui/soft_target_icons.lua")
        .call(lua.create_function(|lua, role: usize| {
            benilla_ui::script::pfui_host::soft_targets::icon_place(lua, role)
        })?)?;
    // ClassicAPI's soft-target tooltip, on the sources the host keeps.
    let tooltip_pass: mlua::Function = crate::chunk(lua, include_str!("soft_target_tooltip.lua"))?
        .set_name("@benilla-pfui/soft_target_tooltip.lua")
        .call((
            benilla_ui::script::pfui_host::soft_targets::tooltip_bridge(lua)?,
            runner,
        ))?;
    lua.set_named_registry_value(
        benilla_ui::script::pfui_host::TIMER_PASS,
        lua.create_function(move |lua, ()| {
            // ClassicAPI's `CVAR_UPDATE` by name for the CVars that moved since the last frame,
            // ahead of everything else the frame runs (`cvar/Update.cpp`).
            benilla_ui::script::drain_cvar_updates(lua);
            // The gamepad settings that moved, beside them (`gamepad/ActionStorage.cpp`).
            benilla_ui::script::pfui_host::gamepad::frame(lua);
            let timers = timer_pass.call::<()>(());
            let durations = duration_pass.call::<()>(());
            // Tiled textures follow the sizes the fills above just set.
            let tiles = tile_pass.call::<()>(());
            // `GetCursorDelta`'s mark for the next frame's OnUpdate walk.
            let cursor = cursor_pass.call::<()>(());
            // ClassicAPI's encounter checks for a kill or a wipe once a frame.
            benilla_ui::script::pfui_host::units::encounter::frame(lua);
            // The damage meter's session boundaries and its events, after the encounter's check.
            damage_meter::frame(lua);
            // The replay's reads that finished: their encounters handed over, the event sent.
            replay::frame(lua);
            // The data loads answered since the last frame, and the spell's item-target poll.
            benilla_ui::script::pfui_host::data_loads::frame(lua);
            benilla_ui::script::pfui_host::target_item::frame(lua);
            // The roster's armed `GROUP_ROSTER_UPDATE`, and the player's input edges.
            benilla_ui::script::pfui_host::group_events::frame(lua);
            benilla_ui::script::pfui_host::input_events::frame(lua);
            // The units whose selectability flipped, `UNIT_TARGETABLE_CHANGED` per token.
            benilla_ui::script::pfui_host::units::targetable_frame(lua);
            // The sounds an addon started that ended, `SOUNDKIT_FINISHED`.
            benilla_ui::script::pfui_host::sounds::frame(lua);
            // A changed average item level, `PLAYER_AVG_ITEM_LEVEL_UPDATE`.
            benilla_ui::script::pfui_host::average_level::frame(lua);
            // The soft-target icons, last, as the DLL's frame tick runs at the render's tail.
            let icons = icon_pass.call::<()>(());
            let tooltip = tooltip_pass.call::<()>(());
            cursor
                .and(tiles)
                .and(durations)
                .and(timers)
                .and(icons)
                .and(tooltip)
        })?,
    )?;
    swing_range::install(lua)?;
    combat_log::install(lua)?;
    // A loading screen ends an encounter as a wipe.
    crate::chunk(
        lua,
        r#"local entering = ...
        local f = CreateFrame("Frame")
        f:RegisterEvent("PLAYER_ENTERING_WORLD")
        f:SetScript("OnEvent", function() entering() end)"#,
    )?
    .set_name("@benilla-pfui/encounter")
    .call::<()>(lua.create_function(|lua, ()| {
        benilla_ui::script::pfui_host::units::encounter::entering_world(lua);
        // A new instance map drops the damage meter's sessions while its reset CVar is on.
        damage_meter::entering_world(lua);
        // The combat log file's header after every loading screen.
        if let Some(mut feed) = lua.app_data_mut::<combat_file::Feed>() {
            feed.entered = true;
        }
        Ok(())
    })?)?;
    resurrect::install(lua)?;
    player_events::install(lua)?;
    benilla_ui::script::pfui_host::cooldown::install(
        lua,
        lua.named_registry_value(baselib::SHARED)?,
    )?;
    character_cvars::install(lua)?;
    crate::chunk(lua, include_str!("classicapi_cvars.lua"))?
        .set_name("@benilla-pfui/classicapi_cvars.lua")
        .call::<()>(
            lua.create_function(|lua, (name, default): (String, String)| {
                benilla_ui::script::register_extension_cvar(lua, &name, &default)
            })?,
        )?;
    {
        use benilla_ui::script::check_extension_cvar;
        use benilla_ui::script::pfui_host::{gamepad, interface_style};
        check_extension_cvar(lua, interface_style::CVAR, interface_style::check);
        check_extension_cvar(lua, "GamePadEnable", gamepad::check_enable);
        check_extension_cvar(lua, "GamePadSingleActiveID", gamepad::check_active_device);
    }
    // `camera/Settings.cpp`'s validators: a value outside the range is refused with
    // "Value out of range (min - max)".
    {
        use benilla_ui::script::{
            check_extension_cvar, check_range_0_to_1, check_range_0_to_50, check_range_tick_to_50,
        };
        for name in [
            "test_cameraDynamicPitchBaseFovPad",
            "test_cameraDynamicPitchBaseFovPadDownScale",
        ] {
            check_extension_cvar(lua, name, check_range_0_to_1);
        }
        for name in [
            "test_cameraDynamicPitchSmartPivotCutoffDist",
            "test_cameraHeadMovementRangeScale",
            "test_cameraHeadMovementDeadZone",
        ] {
            check_extension_cvar(lua, name, check_range_0_to_50);
        }
        for name in [
            "test_cameraHeadMovementStandingDampRate",
            "test_cameraHeadMovementMovingDampRate",
            "test_cameraHeadMovementFirstPersonDampRate",
        ] {
            check_extension_cvar(lua, name, check_range_tick_to_50);
        }
    }
    // `voicechat/Tts.cpp`'s change callbacks; with no voices installed the voice clamps to 0.
    for (name, lo, hi) in [
        ("ttsSpeed", -10, 10),
        ("ttsVolume", 0, 100),
        ("ttsVoice", 0, 0),
    ] {
        benilla_ui::script::clamp_extension_cvar(lua, name, lo, hi);
    }
    // `nameplate/Filter.cpp`'s minions: a change sets the three kinds under it.
    for (name, side) in [
        ("nameplateShowEnemyMinions", "Enemy"),
        ("nameplateShowFriendlyPlayerMinions", "FriendlyPlayer"),
    ] {
        let kinds = ["Pets", "Guardians", "Totems"].map(|k| format!("nameplateShow{side}{k}"));
        let kinds = kinds.each_ref().map(String::as_str);
        benilla_ui::script::cascade_extension_cvar(lua, name, &kinds);
    }
    // `scriptProfile` is read here, once per VM, as the DLL reads it when the state starts.
    {
        let bridge = lua.create_table()?;
        benilla_ui::script::pfui_host::profile::install(lua, &bridge)?;
        crate::chunk(lua, include_str!("profile.lua"))?
            .set_name("@benilla-pfui/profile.lua")
            .call::<()>(bridge)?;
    }
    benilla_ui::script::pfui_host::registered::install(lua)?;
    let scene_data: mlua::Table = crate::chunk(lua, include_str!("model_scene_data.lua"))?
        .set_name("@benilla-pfui/model_scene_data.lua")
        .call(())?;
    crate::chunk(lua, include_str!("model_scene.lua"))?
        .set_name("@benilla-pfui/model_scene.lua")
        .call::<()>((
            tables.clone(),
            benilla_ui::script::pfui_host::model_scene::host(lua)?,
            timer_queue,
            scene_data,
        ))?;
    benilla_ui::script::pfui_host::extra_scripts::define_types(lua, "BenillaModelSceneMixin");
    color_watch::install(lua, &engine)?;
    crate::chunk(lua, include_str!("engine.lua"))?
        .set_name("@benilla-pfui/engine.lua")
        .call::<()>(engine.clone())?;
    benilla_ui::script::pfui_host::install_temp_cvars(lua)?;
    benilla_ui::script::pfui_host::source_location::install(
        lua,
        engine.get::<mlua::Table>("source_excludes")?,
    )?;
    cvar_bits::install(lua)?;
    crate::chunk(lua, include_str!("atlases.lua"))?
        .set_name("@benilla-pfui/atlases.lua")
        .call::<()>(engine.get::<mlua::Function>("define_atlas")?)?;
    icons::install(lua)?;
    loot::install(lua)?;
    maps::install(lua)?;
    taxi::install(lua)?;
    crate::chunk(lua, include_str!("merchant.lua"))?
        .set_name("@benilla-pfui/merchant.lua")
        .call::<()>(lua.named_registry_value::<mlua::Table>("benilla.pfui.merchant_bridge")?)?;
    crate::chunk(lua, include_str!("social.lua"))?
        .set_name("@benilla-pfui/social.lua")
        .call::<()>(lua.named_registry_value::<mlua::Table>("benilla.pfui.social_bridge")?)?;
    crate::chunk(lua, include_str!("autocomplete.lua"))?
        .set_name("@benilla-pfui/autocomplete.lua")
        .call::<()>(lua.create_function(|lua, ()| {
            benilla_ui::script::pfui_host::autocomplete::lists(lua)
        })?)?;
    crate::chunk(lua, include_str!("bagsort.lua"))?
        .set_name("@benilla-pfui/bagsort.lua")
        .call::<()>(lua.named_registry_value::<mlua::Table>(
            benilla_ui::script::pfui_host::items::BAG_ENGINE,
        )?)?;
    attributes::install(lua)?;
    defaults::install(lua)?;
    #[cfg(feature = "nampower")]
    {
        nampower::install(lua)?;
        nampower_records::install(lua)?;
        nampower_items::install(lua)?;
        nampower_files::install(lua)?;
        nampower_player::install(lua)?;
    }
    lua.set_named_registry_value("benilla.pfui.addon_privates", lua.create_table()?)?;
    creature::install_class_base(lua)?;
    crate::chunk(lua, include_str!("enums.lua"))?
        .set_name("@benilla-pfui/enums.lua")
        .exec()?;
    clock::install(lua)?;
    crate::chunk(lua, include_str!("items.lua"))?
        .set_name("@benilla-pfui/items.lua")
        .exec()?;
    crate::chunk(lua, include_str!("equipment.lua"))?
        .set_name("@benilla-pfui/equipment.lua")
        .call::<()>(lua.named_registry_value::<mlua::Table>("benilla.pfui.equipment_bridge")?)?;
    crate::chunk(lua, include_str!("tooltips.lua"))?
        .set_name("@benilla-pfui/tooltips.lua")
        .call::<()>({
            let bridge =
                lua.named_registry_value::<mlua::Table>("benilla.pfui.equipment_bridge")?;
            (bridge.get::<mlua::Table>("tooltips")?, bridge)
        })?;
    crate::chunk(lua, include_str!("equipment_actions.lua"))?
        .set_name("@benilla-pfui/equipment_actions.lua")
        .call::<()>(lua.named_registry_value::<mlua::Table>("benilla.pfui.equipment_bridge")?)?;
    crate::chunk(lua, include_str!("frame_stack.lua"))?
        .set_name("@benilla-pfui/frame_stack.lua")
        .call::<()>((
            lua.named_registry_value::<mlua::Table>("__benilla_tooltip_methods")?,
            benilla_ui::script::pfui_host::frame_stack::fire_function(lua)?,
        ))?;
    crate::chunk(lua, include_str!("engine_tail.lua"))?
        .set_name("@benilla-pfui/engine_tail.lua")
        .call::<()>(engine.clone())?;
    lua.set_named_registry_value(spell::LOCKOUTS, engine.get::<Value>("lockouts")?)?;
    lua.set_named_registry_value(spell::BUFS, engine.get::<Value>("spell_bufs")?)?;
    let slots = benilla_ui::script::pfui_host::macro_display::bridge(lua)?;
    crate::chunk(lua, include_str!("macro_display.lua"))?
        .set_name("@benilla-pfui/macro_display.lua")
        .call::<()>((
            slots.clone(),
            lua.named_registry_value::<mlua::Table>("__benilla_tooltip_methods")?,
        ))?;
    lua.set_named_registry_value(action_reads::SLOTS, &slots)?;
    crate::chunk(lua, include_str!("events.lua"))?
        .set_name("@benilla-pfui/events.lua")
        .call::<()>((
            engine,
            slots,
            lua.named_registry_value::<mlua::Table>("benilla.pfui.equipment_bridge")?,
        ))?;
    // `C_APIDocumentation` over the names this layer answers: the state table's built rows.
    let documented = lua.create_table()?;
    for row in include_str!("../SURFACE.tsv").lines() {
        let fields: Vec<&str> = row.split('\t').collect();
        if let [kind @ ("global" | "table" | "method" | "event" | "enum"), name, file, "built"] =
            fields[..]
        {
            documented.raw_push(lua.create_sequence_from([kind, name, file])?)?;
        }
    }
    crate::chunk(lua, include_str!("api_documentation.lua"))?
        .set_name("@benilla-pfui/api_documentation.lua")
        .call::<()>(documented)?;
    // The names ClassicAPI's modules forbid hooksecurefunc, now that the layer holds them.
    lua.named_registry_value::<mlua::Table>(baselib::SECURE)?
        .get::<mlua::Function>("forbidLayer")?
        .call::<()>(())?;
    mirror(lua)?;
    // The events ClassicAPI and Nampower reserve in the engine's event table, which
    // `C_EventUtils.IsEventValid` looks names up in, read off the layer's state table.
    let reserved = lua.create_table()?;
    for row in include_str!("../SURFACE.tsv").lines() {
        let mut fields = row.split('\t');
        if let (Some("event" | "np-event"), Some(name)) = (fields.next(), fields.next()) {
            reserved.raw_set(name, true)?;
        }
    }
    lua.set_named_registry_value(benilla_ui::script::pfui_host::RESERVED_EVENTS, reserved)?;
    benilla_ui::script::pfui_host::registered::hide_frames_since(lua, first_frame);
    lua.set_named_registry_value(INSTALLED, true)
}

/// The `ClassicAPI` table: each function ClassicAPI registers (`SURFACE.tsv`'s `global` and
/// `table` rows) under its own name, a namespace's as a subtable, read back by value as the DLL's
/// `MirrorRegistration` does at each registration. FrameXML and addons load later, so a global
/// they replace still reads here as the layer's; a stock function the DLL does not register is
/// not here.
fn mirror(lua: &Lua) -> mlua::Result<()> {
    let mirror = lua.create_table()?;
    let globals = lua.globals();
    for line in include_str!("../SURFACE.tsv").lines() {
        let mut fields = line.split('\t');
        let (Some(kind), Some(name)) = (fields.next(), fields.next()) else {
            continue;
        };
        match kind {
            "global" => {
                if let Value::Function(f) = globals.raw_get::<Value>(name)? {
                    mirror.raw_set(name, f)?;
                }
            }
            "table" => {
                let Some((table, field)) = name.split_once('.') else {
                    continue;
                };
                let Value::Table(source) = globals.raw_get::<Value>(table)? else {
                    continue;
                };
                let Value::Function(f) = source.raw_get::<Value>(field)? else {
                    continue;
                };
                let sub = match mirror.raw_get::<Value>(table)? {
                    Value::Table(sub) => sub,
                    _ => {
                        let sub = lua.create_table()?;
                        mirror.raw_set(table, &sub)?;
                        sub
                    }
                };
                sub.raw_set(field, f)?;
            }
            _ => {}
        }
    }
    globals.set("ClassicAPI", mirror)
}

/// Glue-screen boots since the process started: `glue/Session.cpp`'s counter, one per glue
/// state the layer is installed into.
static GLUE_BOOTS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Install the layer's part of a glue screen's state, once per VM: what ClassicAPI's
/// `GlueModuleAutoRegister` modules register there. The 5.1 grammar and library (the DLL
/// transpiles glue code too), the string globals, the engine's CVar globals and `RunScript`, the
/// secure calls and hooks, the base-library additions with the both-states chunks, and
/// `C_Glue`'s session answers. `GetCursorDelta` marks the cursor at the draw pass, as in the game
/// state.
pub fn install_glue(script: &UiScript) -> mlua::Result<()> {
    let lua = script.lua();
    if lua.named_registry_value::<Option<bool>>(INSTALLED)? == Some(true)
        || lua.named_registry_value::<Option<bool>>(GLUE_INSTALLED)? == Some(true)
    {
        return Ok(());
    }
    lua51::install(lua)?;
    strlib::install(lua)?;
    benilla_ui::script::pfui_host::install_glue(lua)?;
    baselib::install_secure(lua)?;
    baselib::install(lua)?;
    let cursor_pass: mlua::Function = lua
        .named_registry_value::<mlua::Table>(baselib::SHARED)?
        .get("cursor_pass")?;
    lua.set_named_registry_value(benilla_ui::script::pfui_host::TIMER_PASS, cursor_pass)?;
    // `IsFirstLoadThisSession`: true while the first glue state since launch shows; the count
    // is read at the call, as the DLL's static is.
    GLUE_BOOTS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    crate::chunk(
        lua,
        "local first = ...
         C_Glue = C_Glue or {}
         function C_Glue.IsFirstLoadThisSession() return first() end
         function C_Glue.IsOnGlueScreen() return true end",
    )?
    .set_name("@benilla-pfui/glue.lua")
    .call::<()>(lua.create_function(|_, ()| {
        Ok(GLUE_BOOTS.load(std::sync::atomic::Ordering::Relaxed) <= 1)
    })?)?;
    lua.named_registry_value::<mlua::Table>(baselib::SECURE)?
        .get::<mlua::Function>("forbidLayer")?
        .call::<()>(())?;
    lua.set_named_registry_value(GLUE_INSTALLED, true)
}

/// Execute an addon file with its modern `(addonName, privateTable)` arguments. The caller owns
/// the private table's lifetime and reuses it for every file in that addon, including XML files.
/// Kept here so the stock loader's 1.12 calling convention needs no change.
pub fn run_addon_chunk(
    lua: &Lua,
    source: &[u8],
    chunk_name: &str,
    addon_name: &str,
    private_table: mlua::Table,
) -> mlua::Result<()> {
    lua.load(benilla_ui::source::chunk(source))
        .set_name(chunk_name)
        .set_mode(mlua::ChunkMode::Text)
        .call((addon_name, private_table))
}

/// Provide the class-name table pfUI's environment requires, using the host's localized DBC
/// names. No hardcoded locale/class names are shipped. Install after the utility subset and
/// before loading pfUI. The host calls this again when constructing a replacement VM.
pub fn install_class_names<'a>(
    script: &UiScript,
    names: impl IntoIterator<Item = (&'a str, &'a str)>,
) -> mlua::Result<()> {
    let lua = script.lua();
    if !lua
        .globals()
        .get::<Value>("LOCALIZED_CLASS_NAMES_MALE")?
        .is_nil()
    {
        return Err(mlua::Error::runtime("class-name table already installed"));
    }
    let table = lua.create_table()?;
    let copy = lua.create_table()?;
    for (token, name) in names {
        table.set(token, name)?;
        copy.set(token, name)?;
    }
    // FillLocalizedClassList's own copy: the ClassicAPI addon rebuilds the global through it.
    lua.set_named_registry_value(CLASS_NAMES, copy)?;
    lua.globals().set("LOCALIZED_CLASS_NAMES_MALE", table)
}

/// The ClassicAPI addon's files this client does not load, as their engine half is missing: none
/// at present. A file a later ClassicAPI adds before its engine half is here goes in this list.
const SKIPPED: &[(&str, &str)] = &[];

/// Whether `file` of `addon`'s manifest stays unloaded ([`SKIPPED`]).
pub fn skipped_file(addon: &str, file: &str) -> bool {
    let file = file.replace('/', "\\");
    SKIPPED
        .iter()
        .any(|(a, f)| a.eq_ignore_ascii_case(addon) && f.eq_ignore_ascii_case(&file))
}

/// The school lockouts `C_LossOfControl` reports, by school index 0..6: `{starts, ends}` on the
/// `GetTime` clock (ClassicAPI's `g_schoolLock`, `lossofcontrol/Info.cpp`).
const SCHOOL_LOCKOUT: &str = "benilla.pfui.school_lockout";

/// The server locked the player out of the school `school` (0..6) for `seconds` (an
/// interrupt); a later lockout of the same school replaces it.
pub fn school_lockout(lua: &Lua, school: u32, seconds: f64) {
    if school > 6 {
        return;
    }
    let now = benilla_ui::script::pfui_host::now(lua);
    let locks = match lua.named_registry_value::<Option<mlua::Table>>(SCHOOL_LOCKOUT) {
        Ok(Some(locks)) => locks,
        _ => match lua.create_table() {
            Ok(locks) => {
                let _ = lua.set_named_registry_value(SCHOOL_LOCKOUT, &locks);
                locks
            }
            Err(_) => return,
        },
    };
    if let Ok(lock) = lua.create_table() {
        let _ = lock.set("starts", now);
        let _ = lock.set("ends", now + seconds);
        let _ = locks.set(school, lock);
    }
}

/// The text `CopyToClipboard` asked for this frame, which the client writes ([`take_clipboard`]).
const CLIPBOARD: &str = "benilla.pfui.clipboard";

/// The text a script asked `CopyToClipboard` to copy since the last call, the last one winning.
pub fn take_clipboard(script: &UiScript) -> Option<String> {
    let lua = script.lua();
    let pending = lua.named_registry_value::<mlua::Table>(CLIPBOARD).ok()?;
    let text: Option<String> = pending.get(1).ok().flatten();
    if text.is_some() {
        let _ = pending.set(1, Value::Nil);
    }
    text
}

/// The class names by token, as `install_class_names` received them.
const CLASS_NAMES: &str = "benilla.pfui.class_names";

#[cfg(test)]
mod tests;

#[cfg(test)]
mod classicapi_tests;

#[cfg(test)]
mod both_states_tests;
#[cfg(test)]
mod curve_tests;
#[cfg(test)]
mod defaults_tests;
#[cfg(test)]
mod durations_tests;

#[cfg(test)]
mod aura_tests;

#[cfg(test)]
mod auto_loot_tests;

#[cfg(test)]
mod font_string_tests;
#[cfg(test)]
mod frame_alpha_tests;
#[cfg(test)]
mod gamepad_tests;
#[cfg(test)]
mod globals_tests;
#[cfg(test)]
mod plate_stacking_tests;

#[cfg(test)]
mod state_events_tests;

#[cfg(test)]
mod group_input_tests;

#[cfg(test)]
mod focus_retention_tests;

#[cfg(test)]
mod action_reads_tests;
#[cfg(test)]
mod actions_bindings_tests;
#[cfg(test)]
mod item_use_tests;
#[cfg(test)]
mod items_trade_tests;
#[cfg(test)]
mod unit_player_tests;

#[cfg(test)]
mod macro_verb_tests;

#[cfg(test)]
mod profile_tests;

#[cfg(test)]
mod map_travel_tests;
#[cfg(test)]
mod records_tests;

#[cfg(test)]
mod animation_tests;
#[cfg(test)]
mod animation_xml_tests;
#[cfg(test)]
mod binding_context_tests;
#[cfg(test)]
mod click_script_tests;
#[cfg(test)]
mod cooldown_tests;
#[cfg(test)]
mod equipment_action_tests;
#[cfg(test)]
mod event_dispatch_tests;
#[cfg(test)]
mod flag_argument_tests;
#[cfg(test)]
mod host_ask_tests;
#[cfg(test)]
mod item_info_tests;
#[cfg(test)]
mod line_mask_tests;
#[cfg(test)]
mod mail_tests;
#[cfg(test)]
mod minimap_tracking_tests;
#[cfg(test)]
mod model_scene_tests;
#[cfg(test)]
mod model_scripts_tests;
#[cfg(test)]
mod modified_click_tests;
#[cfg(test)]
mod own_globals_tests;
#[cfg(test)]
mod pet_slot_tests;
#[cfg(test)]
mod pointer_tests;
#[cfg(test)]
mod region_input_tests;
#[cfg(test)]
mod runner_tests;
#[cfg(test)]
mod script_argument_tests;
#[cfg(test)]
mod scripted_input_tests;
#[cfg(test)]
mod skill_and_talent_tests;
#[cfg(test)]
mod small_getters_tests;
#[cfg(test)]
mod surface_tests;
#[cfg(test)]
mod texture_wrap_tests;
#[cfg(test)]
mod tooltip_change_tests;
#[cfg(test)]
mod tooltip_lines_tests;
#[cfg(test)]
mod tooltip_script_tests;
#[cfg(test)]
mod trade_skill_filter_tests;
#[cfg(test)]
mod widgets_d7_tests;
#[cfg(test)]
mod widgets_d8_tests;
#[cfg(test)]
mod xml_binding_tests;
#[cfg(test)]
mod xml_node_tests;
