//! tortoise: the tracking functions brues-code's VanillaMinimapTracking adds to `C_Minimap`, and
//! its `MINIMAP_UPDATE_TRACKING` event, so the `MinimapBlips` add-on that DLL carries runs here as
//! in the original client: a button by the minimap whose menu switches icons for the target, the
//! focus, the raid marks, mailboxes and the service NPCs on and off.
//!
//! The VM holds what is tracked and the focus; the app draws the icons and keeps the choice per
//! character (`pfui::minimap_tracking` in the app). Written against the DLL's function table in
//! its README and the calls its add-on makes; the type names, labels and icon paths below are
//! that interface, and the icons themselves are the add-on's own files.
//!
//! Deviation: a vendor's kind (reagents, poisons, ammunition) is told by words in the title under
//! its name, where the DLL matches a list of whole titles, because the words cover the stock
//! titles and need no list kept in step with a realm.

use mlua::{Lua, Table, Value};

/// What an icon type marks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlipKind {
    /// Units whose `UNIT_NPC_FLAGS` carry this bit.
    Npc(u32),
    /// Vendors (bit `0x4`) whose title holds one of these words, lower case.
    VendorOf(&'static [&'static str]),
    /// Game objects of the mailbox type.
    Mailbox,
    /// The player's target.
    Target,
    /// The unit pinned by `SetFocus` and its kin.
    Focus,
    /// Every unit holding a raid mark.
    RaidMark,
}

/// One icon type: the name the functions take (lower case), the menu's label, its icon.
#[derive(Clone, Copy, Debug)]
pub struct BlipType {
    /// The `Enum.MinimapBlip` key.
    pub key: &'static str,
    pub name: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
    pub kind: BlipKind,
    /// A coin-sized icon (the plain vendor's) draws smaller than the tracking art.
    pub small: bool,
}

const fn blip(
    key: &'static str,
    name: &'static str,
    label: &'static str,
    icon: &'static str,
    kind: BlipKind,
) -> BlipType {
    BlipType {
        key,
        name,
        label,
        icon,
        kind,
        small: false,
    }
}

/// `UNIT_NPC_FLAG_VENDOR`.
pub const NPC_FLAG_VENDOR: u32 = 0x4;

/// The types in the order the menu lists them; a later one is drawn over an earlier one, and the
/// add-on's button shows the last one tracked.
pub const TYPES: &[BlipType] = &[
    blip(
        "Auctioneer",
        "auctioneer",
        "Auctioneer",
        "Interface\\AddOns\\MinimapBlips\\icons\\Auctioneer",
        BlipKind::Npc(0x1000),
    ),
    blip(
        "Banker",
        "banker",
        "Banker",
        "Interface\\AddOns\\MinimapBlips\\icons\\Banker",
        BlipKind::Npc(0x100),
    ),
    blip(
        "Battlemaster",
        "battlemaster",
        "Battlemaster",
        "Interface\\AddOns\\MinimapBlips\\icons\\BattleMaster",
        BlipKind::Npc(0x800),
    ),
    blip(
        "FlightMaster",
        "flight master",
        "Flight Master",
        "Interface\\AddOns\\MinimapBlips\\icons\\FlightMaster",
        BlipKind::Npc(0x8),
    ),
    blip(
        "Innkeeper",
        "innkeeper",
        "Innkeeper",
        "Interface\\AddOns\\MinimapBlips\\icons\\Innkeeper",
        BlipKind::Npc(0x80),
    ),
    blip(
        "Repair",
        "repair",
        "Repair",
        "Interface\\AddOns\\MinimapBlips\\icons\\Repair",
        BlipKind::Npc(0x4000),
    ),
    blip(
        "StableMaster",
        "stable master",
        "Stable Master",
        "Interface\\AddOns\\MinimapBlips\\icons\\StableMaster",
        BlipKind::Npc(0x2000),
    ),
    blip(
        "Trainer",
        "trainer",
        "Trainer",
        "Interface\\AddOns\\MinimapBlips\\icons\\Profession",
        BlipKind::Npc(0x10),
    ),
    BlipType {
        key: "Vendor",
        name: "vendor",
        label: "Vendor",
        icon: "Interface\\Icons\\INV_Misc_Coin_02",
        kind: BlipKind::Npc(NPC_FLAG_VENDOR),
        small: true,
    },
    blip(
        "ReagentVendor",
        "reagent vendor",
        "Reagent Vendor",
        "Interface\\AddOns\\MinimapBlips\\icons\\Reagents",
        BlipKind::VendorOf(&["reagent"]),
    ),
    blip(
        "PoisonVendor",
        "poison vendor",
        "Poison Vendor",
        "Interface\\AddOns\\MinimapBlips\\icons\\Poisons",
        BlipKind::VendorOf(&["poison", "shady"]),
    ),
    blip(
        "AmmunitionVendor",
        "ammunition",
        "Ammunition",
        "Interface\\AddOns\\MinimapBlips\\icons\\Ammunition",
        BlipKind::VendorOf(&[
            "ammunition",
            "ammo",
            "bowyer",
            "fletcher",
            "gunsmith",
            "gun",
        ]),
    ),
    blip(
        "Mailbox",
        "mailbox",
        "Mailbox",
        "Interface\\AddOns\\MinimapBlips\\icons\\Mailbox",
        BlipKind::Mailbox,
    ),
    blip(
        "Target",
        "target",
        "Target",
        "Interface\\AddOns\\MinimapBlips\\icons\\Target",
        BlipKind::Target,
    ),
    blip(
        "Focus",
        "focus",
        "Focus",
        "Interface\\AddOns\\MinimapBlips\\icons\\Focus",
        BlipKind::Focus,
    ),
    blip(
        "RaidMark",
        "raid mark",
        "Raid Marks",
        "Interface\\TargetingFrame\\UI-RaidTargetingIcons",
        BlipKind::RaidMark,
    ),
];

/// The index of the type `name` names, whatever its case.
pub fn type_index(name: &str) -> Option<usize> {
    TYPES.iter().position(|t| t.name.eq_ignore_ascii_case(name))
}

/// Whether a vendor's title names this kind of vendor.
pub fn title_holds(title: &str, words: &[&str]) -> bool {
    let title = title.to_ascii_lowercase();
    words.iter().any(|w| title.contains(w))
}

/// What the VM holds.
#[derive(Default)]
struct Tracking {
    tracked: Vec<bool>,
    focus: Option<u64>,
    /// Counts every change of `tracked` or `focus`, so the app copies only a new state.
    generation: u64,
    /// A change the player made, which the app has not written down yet.
    unsaved: bool,
    /// The icons on the minimap at the last frame: a unit or object and its type.
    visible: Vec<(u64, usize)>,
}

/// The tracked types and the focus, as the app draws them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tracked {
    /// One flag per [`TYPES`] row.
    pub types: Vec<bool>,
    pub focus: Option<u64>,
    pub generation: u64,
}

/// The state, if it changed since `seen`.
pub fn changed_since(lua: &Lua, seen: Option<u64>) -> Option<Tracked> {
    let state = lua.app_data_ref::<Tracking>()?;
    (seen != Some(state.generation)).then(|| Tracked {
        types: state.tracked.clone(),
        focus: state.focus,
        generation: state.generation,
    })
}

/// The names of the tracked types, once after each change the player made: what the app keeps
/// for the character.
pub fn take_unsaved(lua: &Lua) -> Option<Vec<&'static str>> {
    let mut state = lua.app_data_mut::<Tracking>()?;
    std::mem::take(&mut state.unsaved).then(|| {
        TYPES
            .iter()
            .zip(&state.tracked)
            .filter_map(|(t, on)| on.then_some(t.name))
            .collect()
    })
}

/// Take a character's kept choice: these types on, the rest off, with one event for all.
pub fn restore<'a>(lua: &Lua, names: impl IntoIterator<Item = &'a str>) {
    {
        let Some(mut state) = lua.app_data_mut::<Tracking>() else {
            return;
        };
        let mut tracked = vec![false; TYPES.len()];
        for name in names {
            if let Some(i) = type_index(name.trim()) {
                tracked[i] = true;
            }
        }
        if state.tracked == tracked {
            return;
        }
        state.tracked = tracked;
        state.generation += 1;
    }
    signal(lua, "");
}

/// The icons the app drew this frame, for `ListVisibleGUIDs`.
pub fn set_visible(lua: &Lua, visible: Vec<(u64, usize)>) {
    if let Some(mut state) = lua.app_data_mut::<Tracking>() {
        state.visible = visible;
    }
}

/// `MINIMAP_UPDATE_TRACKING` with the type that changed, or `""` for all of them.
fn signal(lua: &Lua, changed: &str) {
    super::fire_pfui_event(
        lua,
        "MINIMAP_UPDATE_TRACKING",
        vec![crate::script::ScriptValue::Str(changed.to_string())],
    );
}

/// Set one type's state by the player's hand; false for a name that is no type.
fn track(lua: &Lua, name: &str, on: Option<bool>) -> bool {
    let Some(i) = type_index(name) else {
        return false;
    };
    {
        let Some(mut state) = lua.app_data_mut::<Tracking>() else {
            return false;
        };
        let now = on.unwrap_or(!state.tracked[i]);
        if state.tracked[i] == now {
            return true;
        }
        state.tracked[i] = now;
        state.generation += 1;
        state.unsaved = true;
    }
    signal(lua, TYPES[i].name);
    true
}

fn set_focus(lua: &Lua, guid: Option<u64>) {
    if let Some(mut state) = lua.app_data_mut::<Tracking>() {
        if state.focus != guid {
            state.focus = guid;
            state.generation += 1;
        }
    }
}

/// A GUID as the layer's `UnitGUID` writes it, `0x` and sixteen hex digits; the `0x` may be left
/// out.
pub fn parse_guid(text: &str) -> Option<u64> {
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    (!digits.is_empty() && digits.len() <= 16)
        .then(|| u64::from_str_radix(digits, 16).ok())
        .flatten()
        .filter(|g| *g != 0)
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Nil | Value::Boolean(false) => false,
        Value::Integer(i) => *i != 0,
        Value::Number(n) => *n != 0.0,
        _ => true,
    }
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Tracking {
        tracked: vec![false; TYPES.len()],
        ..Tracking::default()
    });
    let globals = lua.globals();
    let api: Table = match globals.get::<Value>("C_Minimap")? {
        Value::Table(t) => t,
        _ => {
            let t = lua.create_table()?;
            globals.set("C_Minimap", &t)?;
            t
        }
    };
    api.set(
        "Track",
        lua.create_function(|lua, (name, on): (String, Value)| {
            track(lua, &name, Some(truthy(&on)));
            Ok(())
        })?,
    )?;
    api.set(
        "Toggle",
        lua.create_function(|lua, name: String| {
            track(lua, &name, None);
            Ok(())
        })?,
    )?;
    api.set(
        "ClearAllTracking",
        lua.create_function(|lua, ()| {
            let any = {
                let Some(mut state) = lua.app_data_mut::<Tracking>() else {
                    return Ok(());
                };
                let any = state.tracked.iter().any(|on| *on);
                if any {
                    state.tracked.iter_mut().for_each(|on| *on = false);
                    state.generation += 1;
                    state.unsaved = true;
                }
                any
            };
            if any {
                signal(lua, "");
            }
            Ok(())
        })?,
    )?;
    api.set(
        "IsTracked",
        lua.create_function(|lua, name: String| {
            let on = type_index(&name).is_some_and(|i| {
                lua.app_data_ref::<Tracking>()
                    .is_some_and(|state| state.tracked[i])
            });
            Ok(on.then_some(1))
        })?,
    )?;
    api.set(
        "GetTracked",
        lua.create_function(|lua, ()| {
            let set = lua.create_table()?;
            if let Some(state) = lua.app_data_ref::<Tracking>() {
                for (t, on) in TYPES.iter().zip(&state.tracked) {
                    if *on {
                        set.set(t.name, 1)?;
                    }
                }
            }
            Ok(set)
        })?,
    )?;
    api.set(
        "GetIconList",
        lua.create_function(|lua, ()| {
            let list = lua.create_table()?;
            for (i, t) in TYPES.iter().enumerate() {
                let row = lua.create_table()?;
                row.set("type", t.name)?;
                row.set("label", t.label)?;
                row.set("icon", t.icon)?;
                list.set(i + 1, row)?;
            }
            Ok(list)
        })?,
    )?;
    api.set(
        "ListVisibleGUIDs",
        lua.create_function(|lua, name: Option<String>| {
            let only = name.as_deref().and_then(type_index);
            let list = lua.create_table()?;
            if name.is_some() && only.is_none() {
                return Ok(list);
            }
            if let Some(state) = lua.app_data_ref::<Tracking>() {
                let mut n = 0;
                for (guid, kind) in &state.visible {
                    if only.is_none_or(|i| i == *kind) {
                        n += 1;
                        list.set(n, format!("0x{guid:016X}"))?;
                    }
                }
            }
            Ok(list)
        })?,
    )?;
    api.set(
        "SetFocusByGUID",
        lua.create_function(|lua, guid: String| {
            let guid = parse_guid(&guid)
                .ok_or_else(|| mlua::Error::runtime("Usage: C_Minimap.SetFocusByGUID(\"guid\")"))?;
            set_focus(lua, Some(guid));
            Ok(())
        })?,
    )?;
    api.set(
        "ClearFocus",
        lua.create_function(|lua, ()| {
            set_focus(lua, None);
            Ok(())
        })?,
    )?;
    // The two that name a unit go through the layer's `UnitGUID`, which resolves tokens and
    // names alike; a unit that is not there is an error for the token and nothing for the name.
    lua.load(
        r#"
        local api = C_Minimap
        function api.SetFocus(unit)
            local guid = UnitGUID(unit or "target")
            if not guid then error("C_Minimap.SetFocus: no such unit", 2) end
            api.SetFocusByGUID(guid)
        end
        function api.SetFocusByName(name)
            local guid = name and UnitGUID(name)
            if guid then api.SetFocusByGUID(guid) end
        end
        "#,
    )
    .set_name("=minimap_tracking")
    .exec()?;
    let enums: Table = match globals.get::<Value>("Enum")? {
        Value::Table(t) => t,
        _ => lua.create_table()?,
    };
    let blips = lua.create_table()?;
    for t in TYPES {
        blips.set(t.key, t.name)?;
    }
    enums.set("MinimapBlip", blips)?;
    globals.set("Enum", enums)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_guid_reads_with_and_without_its_prefix() {
        assert_eq!(
            parse_guid("0x016000000123ABCD"),
            Some(0x0160_0000_0123_ABCD)
        );
        assert_eq!(parse_guid("F130000A2B00C0DE"), Some(0xF130_000A_2B00_C0DE));
        assert_eq!(parse_guid("0x0000000000000000"), None);
        assert_eq!(parse_guid(""), None);
        assert_eq!(parse_guid("target"), None);
        assert_eq!(parse_guid("0x12345678901234567"), None, "seventeen digits");
    }

    #[test]
    fn a_vendor_s_kind_is_told_by_its_title() {
        let words = |name: &str| match TYPES[type_index(name).unwrap()].kind {
            BlipKind::VendorOf(w) => w,
            other => panic!("{name} is {other:?}"),
        };
        assert!(title_holds("Reagent Vendor", words("reagent vendor")));
        assert!(title_holds("Poisons & Reagents", words("reagent vendor")));
        assert!(title_holds("Poisons & Reagents", words("poison vendor")));
        assert!(title_holds("Shady Dealer", words("poison vendor")));
        assert!(title_holds("Guns and Ammo Merchant", words("ammunition")));
        assert!(title_holds("Bowyer", words("ammunition")));
        assert!(!title_holds("Trade Goods", words("reagent vendor")));
        assert!(!title_holds("", words("ammunition")));
    }

    #[test]
    fn every_type_has_its_own_name() {
        for (i, a) in TYPES.iter().enumerate() {
            assert_eq!(a.name, a.name.to_ascii_lowercase());
            assert_eq!(type_index(&a.name.to_ascii_uppercase()), Some(i));
            assert!(TYPES[i + 1..]
                .iter()
                .all(|b| b.name != a.name && b.key != a.key));
        }
    }
}
