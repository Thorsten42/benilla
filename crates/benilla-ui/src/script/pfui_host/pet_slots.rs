//! Pet action slots 11 to 18, the newer clients' gamepad possess bar. No packet carries them: they
//! are kept by the pet's creature entry in a file of the character's, and 1.12's own pet bar
//! functions run them. The server's ten and these eight are two bars, so a drag looks for its
//! action's other slot, and for a token's new place, on its own bar alone.
//!
//! Follows ClassicAPI's `pet/ExtendedBar.cpp`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use mlua::Lua;

use super::session::{self, SessionStore};
use crate::script::cursor::pet as drag;
use crate::script::live::{ask, LiveQuery};
use crate::script::pet::{self, flags_now, PetActionView, ACTION_MASK};
use crate::script::protected::{self, Tag};
use crate::script::{CursorPetAction, Model, ScriptCall, SoundRequest};

/// The slots, 1-based as Lua names them.
const FIRST_SLOT: u32 = 11;
pub(crate) const LAST_SLOT: u32 = 18;
const SLOTS: usize = (LAST_SLOT - FIRST_SLOT + 1) as usize;

/// A slot word as the bar paints one of its own as of the call; `None` with no pet.
#[derive(Clone, Copy, Debug)]
pub struct PetWordQuery(pub u32);

impl LiveQuery for PetWordQuery {
    type Answer = Option<PetActionView>;
}

/// The creature entry of the pet the bar's guid resolves as of the call; `None` with none in view.
#[derive(Clone, Copy, Debug)]
pub struct PetEntryQuery;

impl LiveQuery for PetEntryQuery {
    type Answer = Option<u32>;
}

/// How the character's file is written: its path and its whole text.
pub type Write = fn(&Path, &str);

/// The character's slots.
#[derive(Default)]
struct PetSlots {
    /// The words by the pet's creature entry, 0 an empty slot. They are without their autocast
    /// bits, which belong to the pet's spell ([`live`]).
    bars: BTreeMap<u32, [u32; SLOTS]>,
    file: Option<(PathBuf, Write)>,
}

/// The character's slots as its file holds them, from the game entry on. With no file they last
/// until the logout.
pub fn open(store: &SessionStore, file: Option<(PathBuf, Write)>, text: Option<&str>) {
    let bars = text.map(from_text).unwrap_or_default();
    store.with(|slots: &mut PetSlots| *slots = PetSlots { bars, file });
}

/// The logout: the next character's are its own.
pub fn close(store: &SessionStore) {
    store.with(|slots: &mut PetSlots| *slots = PetSlots::default());
}

fn kind(word: u32) -> u32 {
    (word >> 24) & 0x3f
}

fn is_spell(word: u32) -> bool {
    matches!(kind(word), 1..=5)
}

/// `StorableWord`: what the client itself puts on the cursor, a spell, a reaction or a command.
fn storable(word: u32) -> bool {
    let action = word & 0xffff;
    match kind(word) {
        1..=5 => action != 0,
        6 => action <= 2,
        7 => action <= 3,
        _ => false,
    }
}

/// A file's text: a line `<creature entry> <slot> <word>` for each filled slot; a line that starts
/// with `#`, or that names no slot of ours or no word the bar can hold, is left out.
fn from_text(text: &str) -> BTreeMap<u32, [u32; SLOTS]> {
    let mut bars = BTreeMap::new();
    for line in text.lines().filter(|line| !line.starts_with('#')) {
        let mut parts = line.split_whitespace();
        let mut number = || {
            let part = parts.next()?;
            match part.strip_prefix("0x").or(part.strip_prefix("0X")) {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => part.parse().ok(),
            }
        };
        let (Some(entry), Some(slot), Some(word)) = (number(), number(), number()) else {
            continue;
        };
        let word = word & ACTION_MASK;
        if entry != 0 && (FIRST_SLOT..=LAST_SLOT).contains(&slot) && storable(word) {
            bars.entry(entry).or_insert([0; SLOTS])[(slot - FIRST_SLOT) as usize] = word;
        }
    }
    bars
}

/// ClassicAPI's `ClassicAPI_PetActionSlots.txt`, line for line.
fn to_text(bars: &BTreeMap<u32, [u32; SLOTS]>) -> String {
    let mut out = String::from(
        "# ClassicAPI pet action slots 11-18: <pet creature entry> <slot> <action word>\n",
    );
    for (entry, words) in bars {
        for (slot, word) in (FIRST_SLOT..).zip(words).filter(|(_, word)| **word != 0) {
            out.push_str(&format!("{entry} {slot} 0x{word:08X}\n"));
        }
    }
    out
}

/// Whether the 1-based `slot` is one of these on this VM.
pub(crate) fn owns(lua: &Lua, slot: u32) -> bool {
    (FIRST_SLOT..=LAST_SLOT).contains(&slot) && super::layer_installed(lua)
}

/// The current pet's creature entry, whose slots these are.
fn entry(lua: &Lua) -> Option<u32> {
    match ask(lua, &PetEntryQuery) {
        Some(entry) => entry,
        None => super::units::pet_entry(lua),
    }
    .filter(|&entry| entry != 0)
}

/// The slot's stored word, 0 for an empty one and with no pet in view.
fn stored(lua: &Lua, slot: u32) -> u32 {
    let Some(entry) = entry(lua) else {
        return 0;
    };
    session::with(lua, |slots: &mut PetSlots| {
        let words = slots.bars.get(&entry);
        words.map_or(0, |words| words[(slot - FIRST_SLOT) as usize])
    })
}

/// `Live`: a stored word with the autocast bits its spell has on the pet's list now.
fn live(lua: &Lua, word: u32) -> u32 {
    if !is_spell(word) {
        return word;
    }
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let book = pet::book_now(lua, &model);
    let listed = book
        .slots
        .iter()
        .rev()
        .find(|slot| slot.packed & 0xffff == word & 0xffff);
    word | listed.map_or(0, |slot| slot.packed & !ACTION_MASK)
}

/// `word` as the pet bar paints it.
fn paint(lua: &Lua, word: u32) -> Option<PetActionView> {
    if let Some(view) = ask(lua, &PetWordQuery(word)) {
        return view;
    }
    // With no host to ask: the paint of the same action on the copy's bar or in its book.
    let model = lua.app_data_ref::<Model>().expect("model app_data");
    let same = |packed: u32| packed & ACTION_MASK == word & ACTION_MASK;
    let bar = model.pet_bar.slots.iter().map(|slot| &slot.view);
    let view = bar
        .filter(|view| same(view.packed))
        .map(PetActionView::clone)
        .next()
        .or_else(|| {
            let mut book = model.pet_book.slots.iter();
            book.find(|slot| same(slot.packed)).map(pet::book_word_view)
        })
        .unwrap_or_default();
    Some(PetActionView {
        packed: word,
        autocast_allowed: is_spell(word) && word & 0x8000_0000 != 0,
        autocast_enabled: is_spell(word) && word & pet::AUTOCAST_ON != 0,
        ..view
    })
}

/// `Word`, painted: the slot as `GetPetActionInfo` reads it, `None` for an empty one.
pub(crate) fn view(lua: &Lua, slot: u32) -> Option<PetActionView> {
    match stored(lua, slot) {
        0 => None,
        word => paint(lua, live(lua, word)),
    }
}

/// `Changed`: the file written whole, then `PET_BAR_UPDATE`.
fn changed(lua: &Lua) {
    let file = session::with(lua, |slots: &mut PetSlots| {
        let (path, write) = slots.file.clone()?;
        Some((path, write, to_text(&slots.bars)))
    });
    if let Some((path, write, text)) = file {
        write(&path, &text);
    }
    crate::script::tick::verb(lua, |model| model.raise("PET_BAR_UPDATE", Vec::new()));
}

/// The word on the cursor as `slot`'s.
fn to_cursor(lua: &Lua, slot: u32, word: u32) {
    if let Some(view) = paint(lua, live(lua, word)) {
        drag::set_pet_action(
            lua,
            CursorPetAction {
                src_slot: slot,
                packed: view.packed,
                passive: view.passive,
                texture: view.texture.clone(),
                view,
            },
        );
    }
}

/// `Drop`: the held action on `slot`, by the bar's own rule over these eight ([`drag::assign`]);
/// an action it displaced that found no other slot goes to the cursor.
fn drop_on(lua: &Lua, slot: u32, held: &CursorPetAction) {
    if !flags_now(lua).actions_usable {
        return;
    }
    let Some(entry) = entry(lua) else {
        return;
    };
    let assigned = session::with(lua, |slots: &mut PetSlots| {
        let mut words = slots.bars.get(&entry).copied().unwrap_or_default();
        let (target, word) = ((slot - FIRST_SLOT) as usize, held.packed & ACTION_MASK);
        let assigned = drag::assign(&mut words, target, word, held.passive)?;
        slots.bars.insert(entry, words);
        Some(assigned)
    });
    let Some(assigned) = assigned else {
        return;
    };
    changed(lua);
    if let Some(displaced) = assigned.displaced {
        to_cursor(lua, slot, displaced);
    }
}

/// `PickupPetAction(slot)`: a held pet action dropped on the slot, else the slot's put on the
/// cursor, which empties a spell's. With no pet in view, or a possessed one, nothing.
pub(crate) fn pickup(lua: &Lua, slot: u32) {
    if !flags_now(lua).pickup_allowed {
        return;
    }
    if let Some(held) = drag::take_held(lua) {
        return drop_on(lua, slot, &held);
    }
    let word = stored(lua, slot);
    if word == 0 {
        return;
    }
    to_cursor(lua, slot, word);
    if kind(word) == 1 && flags_now(lua).actions_usable {
        if let Some(entry) = entry(lua) {
            session::with(lua, |slots: &mut PetSlots| {
                if let Some(words) = slots.bars.get_mut(&entry) {
                    words[(slot - FIRST_SLOT) as usize] = 0;
                }
            });
            changed(lua);
        }
    }
}

/// `CastPetAction(slot)`: a held pet action dropped on the slot, else the slot pressed as one of
/// the bar's own. An empty one does nothing, where the client sends a zero word for one of its ten.
pub(crate) fn cast(lua: &Lua, slot: u32) -> mlua::Result<()> {
    if flags_now(lua).pickup_allowed {
        if let Some(held) = drag::take_held(lua) {
            drop_on(lua, slot, &held);
            return Ok(());
        }
    }
    let word = live(lua, stored(lua, slot));
    if word == 0 {
        return Ok(());
    }
    if protected::gate(lua, Tag::CAST) {
        pet::press_locally(lua, |_| Some(word));
        crate::script::calls::submit(lua, ScriptCall::PetOrder(word))?;
    }
    let mut model = lua.app_data_mut::<Model>().expect("model app_data");
    if model.sound_suppression == 0 {
        let sound = SoundRequest::KitName("GAMEABILITYACTIVATE".into());
        model.sound_queue.push(sound);
    }
    Ok(())
}

/// `TogglePetAutocast(slot)`: a held pet action dropped on the slot, else the slot's spell toggled
/// in the pet's book. The bar's own toggle sends its slot's number, and the server knows only ten.
pub(crate) fn toggle_autocast(lua: &Lua, slot: u32) -> mlua::Result<()> {
    if let Some(held) = drag::take_held(lua) {
        drop_on(lua, slot, &held);
        return Ok(());
    }
    let word = stored(lua, slot);
    if is_spell(word) {
        crate::script::spellbook::send_spell_autocast(lua, word & 0xffff)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_keeps_each_pets_slots_and_leaves_out_what_the_bar_cannot_hold() {
        let bars = from_text(
            "# a comment\n\
             417 11 0x81002694\n\
             417 18 0x06000002\n\
             1860 12 0x07000002\n\
             0 11 0x07000002\n\
             417 10 0x07000002\n\
             417 19 0x07000002\n\
             417 13 0x07000004\n\
             417 14 0x01000000\n\
             417 15 0x80000001\n\
             417 16\n\
             short\n",
        );
        // The word is kept without its autocast bits.
        let mut felhunter = [0; SLOTS];
        felhunter[0] = 0x0100_2694;
        felhunter[7] = 0x0600_0002;
        let mut voidwalker = [0; SLOTS];
        voidwalker[1] = 0x0700_0002;
        assert_eq!(bars, BTreeMap::from([(417, felhunter), (1860, voidwalker)]));
        let text = to_text(&bars);
        assert_eq!(
            text,
            "# ClassicAPI pet action slots 11-18: <pet creature entry> <slot> <action word>\n\
             417 11 0x01002694\n\
             417 18 0x06000002\n\
             1860 12 0x07000002\n"
        );
        assert_eq!(from_text(&text), bars);
    }
}
