//! A macro's bound spell from the layer's own cast calls. The reference derives a macro's spell
//! from a `/cast` line or a `CastSpellByName(` call alone, so a macro that casts through
//! `CastSpellNoToggle`, `C_Spell.CastAtCursor`, `C_Spell.CastAtUnit` or `CastSpellByID` showed no
//! cooldown, range or auto-repeat state on the action bar. When the stock derivation binds
//! nothing, the body is walked once more: the first of those calls whose argument resolves, a
//! quoted name through the books or a positive number as the id, is the macro's spell.
//!
//! Deviation: a body with a line over 240 bytes keeps its stock binding, where ClassicAPI skips
//! the stock derivation for it and so loses a `/cast` there, because that skip only guards the
//! reference's 256-byte line buffer, which this client does not have.
//!
//! Follows ClassicAPI's `spell/MacroPrimarySpell.cpp`.

use crate::script::{resolve_spell_in_books, MacroBinding, PetBookState, SpellBookState};

/// The registered call prefixes (`spell/CastNoToggle.cpp`, `AtCursor.cpp`, `AtUnit.cpp`,
/// `CastByID.cpp`), searched case-sensitively anywhere in a line.
const CALLS: [&str; 4] = [
    "CastSpellNoToggle(",
    "C_Spell.CastAtCursor(",
    "C_Spell.CastAtUnit(",
    "CastSpellByID(",
];

/// `binding` as the stock derivation left it, or bound to the layer call's spell when it bound
/// nothing and `on` (the layer is installed). The book selector stays as it was.
pub(crate) fn extend(
    on: bool,
    body: &str,
    player: &SpellBookState,
    pet: &PetBookState,
    binding: MacroBinding,
) -> MacroBinding {
    if !on || binding.spell != 0 {
        return binding;
    }
    match scan(body, player, pet) {
        Some(spell) => MacroBinding { spell, ..binding },
        None => binding,
    }
}

/// The first call argument in `body` that names a spell (`ScanBody`): each line is tried at every
/// position against every prefix, and a call whose argument resolves to nothing is passed over.
fn scan(body: &str, player: &SpellBookState, pet: &PetBookState) -> Option<i32> {
    for line in body.split('\n') {
        let bytes = line.as_bytes();
        for at in 0..bytes.len() {
            let Some(call) = CALLS
                .iter()
                .find(|call| bytes[at..].starts_with(call.as_bytes()))
            else {
                continue;
            };
            let id = spell_argument(&bytes[at + call.len()..], player, pet);
            if id > 0 {
                return Some(id);
            }
        }
    }
    None
}

/// `ExtractSpellArg`: past blanks, a quoted name of 1 to 127 bytes with its closing quote on the
/// line, resolved as `CastSpellByName` resolves one; else a run of digits, the id itself.
fn spell_argument(rest: &[u8], player: &SpellBookState, pet: &PetBookState) -> i32 {
    let start = rest
        .iter()
        .position(|c| *c != b' ' && *c != b'\t')
        .unwrap_or(rest.len());
    let rest = &rest[start..];
    let Some(&first) = rest.first() else {
        return 0;
    };
    if first == b'"' || first == b'\'' {
        let inner = &rest[1..];
        let Some(end) = inner.iter().position(|c| *c == first) else {
            return 0;
        };
        if end == 0 || end >= 128 {
            return 0;
        }
        let Ok(name) = std::str::from_utf8(&inner[..end]) else {
            return 0;
        };
        return resolve_spell_in_books(player, pet, name).map_or(0, |s| s.spell_id as i32);
    }
    let mut value: i32 = 0;
    let mut digits = 0;
    for c in rest.iter().take_while(|c| c.is_ascii_digit()) {
        // The sanity cap ahead of the overflow.
        if value > 100_000_000 {
            return 0;
        }
        value = value * 10 + i32::from(c - b'0');
        digits += 1;
    }
    if digits > 0 && value > 0 {
        value
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bound(body: &str) -> i32 {
        let (player, pet) = (SpellBookState::default(), PetBookState::default());
        extend(true, body, &player, &pet, MacroBinding::default()).spell
    }

    #[test]
    fn a_layer_cast_call_binds_the_macros_spell_by_id() {
        assert_eq!(bound("/run CastSpellByID(133)"), 133);
        assert_eq!(
            bound("#showtooltip\n/run C_Spell.CastAtCursor( 2120 )"),
            2120
        );
        assert_eq!(bound("/run C_Spell.CastAtUnit(\t774, \"mouseover\")"), 774);
        assert_eq!(bound("/run CastSpellNoToggle(5215)"), 5215);
        // A call whose argument names nothing is passed over for the next one.
        assert_eq!(bound("/run CastSpellByID(id) CastSpellByID(116)"), 116);
        assert_eq!(bound("/run CastSpellByID(0)\n/run CastSpellByID(\"\")"), 0);
        assert_eq!(bound("/run CastSpellByID(\"No Such Spell\")"), 0);
        assert_eq!(bound("/run castspellbyid(133)"), 0);
    }

    #[test]
    fn a_stock_binding_and_a_plain_state_are_left_alone() {
        let (player, pet) = (SpellBookState::default(), PetBookState::default());
        let stock = MacroBinding {
            spell: -1,
            pet_book: false,
        };
        let body = "/cast Missing\n/run CastSpellByID(133)";
        assert_eq!(extend(true, body, &player, &pet, stock), stock);
        let none = MacroBinding::default();
        assert_eq!(extend(false, body, &player, &pet, none), none);
    }
}
