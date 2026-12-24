//! The CVars ClassicAPI keeps with the character instead of `Config.wtf`: the client stores them in
//! account-data section 1, the character's `config-cache.wtf`, which no 1.12 code reads. The list
//! stands here for the script side, which creates them and answers `C_CVar.GetCVarInfo`'s
//! `isStoredServerCharacter`, and for the client's store of the section's file.
//!
//! Follows ClassicAPI's `cvar/Character.cpp` and its registrations across `action`, `container`,
//! `combat`, `damagemeter`, `frame` and `target`.

use mlua::Lua;

/// Each one's name and default.
pub const CHARACTER_CVARS: [(&str, &str); 20] = [
    // combat/TargetChange.cpp
    ("stopAutoAttackOnTargetChange", "0"),
    // container/SlotFlags.cpp
    ("bagSlotFlags1", "0"),
    ("bagSlotFlags2", "0"),
    ("bagSlotFlags3", "0"),
    ("bagSlotFlags4", "0"),
    ("bankBagSlotFlags1", "0"),
    ("bankBagSlotFlags2", "0"),
    ("bankBagSlotFlags3", "0"),
    ("bankBagSlotFlags4", "0"),
    ("bankBagSlotFlags5", "0"),
    ("bankBagSlotFlags6", "0"),
    // container/SortBags.cpp
    ("backpackAutosortDisabled", "0"),
    ("bankAutosortDisabled", "0"),
    // damagemeter/Live.cpp
    ("damageMeterEnabled", "0"),
    ("damageMeterResetOnNewInstance", "0"),
    // frame/Alpha.cpp
    ("nameplateSelectedAlpha", "1"),
    // target/AutoTarget.cpp, Reason.cpp, SoftCast.cpp
    ("TargetEnemyAttacker", "1"),
    ("TargetAutoLock", "1"),
    ("TargetAutoEnemy", "1"),
    ("TargetAutoFriend", "0"),
];

/// Whether `name` is one of them, in any case.
pub fn is_character_cvar(name: &str) -> bool {
    CHARACTER_CVARS
        .iter()
        .any(|(kept, _)| kept.eq_ignore_ascii_case(name))
}

/// Create each one in the VM's registry, where the client's store has not seeded it already.
pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    CHARACTER_CVARS.iter().try_for_each(|(name, default)| {
        benilla_ui::script::register_extension_cvar(lua, name, default)
    })
}

#[cfg(test)]
mod tests {
    use super::CHARACTER_CVARS;

    /// The VM creates each one at its default, and `GetCVarInfo`'s fourth answer names it as kept
    /// with the character, in any case; another CVar's does not.
    #[test]
    fn the_info_getter_names_the_characters_cvars() {
        let script = benilla_ui::script::UiScript::new().unwrap();
        crate::install(&script).unwrap();
        let info = |name: &str| {
            script
                .eval::<String>(&format!(
                    "local value, default, account, character = C_CVar.GetCVarInfo('{name}') \
                     return value .. ' ' .. default .. ' ' .. tostring(account) .. ' ' .. \
                     tostring(character)"
                ))
                .unwrap()
        };
        for (name, default) in CHARACTER_CVARS {
            assert_eq!(
                info(&name.to_lowercase()),
                format!("{default} {default} false true"),
                "{name}"
            );
        }
        assert_eq!(info("SoftTargetEnemy"), "0 0 false false");
    }
}
