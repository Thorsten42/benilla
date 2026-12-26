//! The ClassicAPI layer's action slots 121 to 360 beside the bar's 120: the bar's verbs keep them in
//! the character's file with no packet, its getters answer them, and an arrival, a recount, the
//! spell packets' legs and a deleted macro reach them after the bar's own pass.

use std::path::PathBuf;
use std::sync::{MutexGuard, PoisonError};

use benilla_protocol::messages::{ACTION_KIND_ITEM, ACTION_KIND_MACRO};

use super::*;
use crate::glue_session::roster::{test_character, Roster};
use crate::local_state::test_env::{EnvGuard, ENV_LOCK};
use crate::ui_macro::{bind_for_test, Bound, BoundSpell};

/// An empty file's one line.
const HEADER: &str = "# ClassicAPI action slots 121-360: <slot> <action word>\n";
/// The potion's word.
const POTION_WORD: u32 = ((ACTION_KIND_ITEM as u32) << 24) | POTION;

/// [`client`] logged in as a character with a file of these slots, in a home of its own.
struct Login {
    c: Client,
    file: PathBuf,
    _env: [EnvGuard; 2],
    _lock: MutexGuard<'static, ()>,
}

/// The login of a character whose file holds `saved` past its first line.
fn login(saved: &str) -> Login {
    let lock = ENV_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let home = std::env::temp_dir().join(format!("benilla-extra-slots-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let file = home.join("action-slots").join("Realm-Extra.txt");
    crate::local_state::write_atomic(&file, &format!("{HEADER}{saved}")).expect("the file");
    let env = [
        EnvGuard::unset("WOW_CAPTURE"),
        EnvGuard::set("BENILLA_HOME", home.to_str().expect("utf-8 temp path")),
    ];
    let mut c = client_with(|world| {
        world.insert_resource(Roster::with_pending_pick(
            vec![test_character(ME, "Extra")],
            ME,
        ));
        let entry = SessionEvent::Connected {
            self_guid: ME,
            name: "Extra".into(),
            billing: Default::default(),
            tutorial_flags: None,
            addon_info: None,
        };
        crate::net::handlers::dispatch(world, vec![entry]);
        // The entry's interface load would put a VM of its own in the place of the client's.
        world
            .resource_mut::<Messages<crate::net::EnteredWorldMessage>>()
            .clear();
    });
    c._sent.try_iter().for_each(drop);
    c.seen(&[]);
    Login {
        c,
        file,
        _env: env,
        _lock: lock,
    }
}

impl Login {
    /// `chunk`'s answer inside the lent host, as an addon's call runs.
    fn eval<T: benilla_ui::mlua::FromLuaMulti>(&mut self, chunk: &str) -> T {
        self.c.eval(true, chunk)
    }

    /// The file's lines past its first.
    fn saved(&self) -> String {
        let text = std::fs::read_to_string(&self.file).expect("the character's file");
        text.strip_prefix(HEADER).expect("its first line").into()
    }

    /// The `CMSG_SET_ACTION_BUTTON`s since the last call, as `(wire slot, word)`.
    fn sent(&self) -> Vec<(u8, u32)> {
        let button = |c| match c {
            ClientCommand::SetActionButton { button, packed } => Some((button, packed)),
            _ => None,
        };
        self.c._sent.try_iter().filter_map(button).collect()
    }

    /// Each `ACTIONBAR_SLOT_CHANGED` since the last call: its slot, and the count read there.
    fn changed(&mut self) -> Vec<String> {
        let seen = self.c.seen(&["ACTIONBAR_SLOT_CHANGED"]);
        let line = |l: &String| {
            let f: Vec<&str> = l.split(':').collect();
            format!("{}:{}", f[1], f[3])
        };
        seen.iter().map(line).collect()
    }

    /// One packet's frame, and what [`Self::changed`] heard of it.
    fn packet(&mut self, event: SessionEvent) -> Vec<String> {
        self.c.frame(vec![vec![event]]);
        self.changed()
    }
}

/// The words come off the character's file at the game entry, and the arrival's pass gives them
/// their counts beside the server's slots; a slot the file does not name is empty.
#[test]
fn a_login_shows_the_characters_saved_slots() {
    let mut l = login(&format!("121 0x{FROSTBOLT:08X}\n360 0x{POTION_WORD:08X}\n"));
    let read: (Option<i64>, String, i64, i64, Option<i64>) = l.eval(
        "return HasAction(121), GetActionTexture(121), GetActionCount(360), GetActionCount(7), \
         HasAction(122)",
    );
    let icon = format!("Interface\\Icons\\Spell_{FROSTBOLT}");
    assert_eq!(read, (Some(1), icon, 2, 2, None));
}

/// A drag from the bar and back: the bar's own slot is sent, the layer's is written to the file
/// before its signal.
#[test]
fn a_placed_slot_is_saved_and_never_sent() {
    let mut l = login("");
    l.eval::<()>("PickupAction(1) PlaceAction(121)");
    assert_eq!(l.changed(), ["1:0", "121:0"]);
    assert_eq!(l.sent(), [(0, 0)]);
    assert_eq!(l.saved(), format!("121 0x{FROSTBOLT:08X}\n"));

    l.eval::<()>("PickupAction(121) PlaceAction(1)");
    assert_eq!(l.changed(), ["121:0", "1:0"]);
    assert_eq!(l.sent(), [(0, FROSTBOLT)]);
    assert_eq!(l.saved(), "");
    assert_eq!(l.eval::<Option<i64>>("return HasAction(121)"), None);
}

/// A stack's update recounts the bar's slots of its item, then the layer's.
#[test]
fn a_recount_reaches_them_after_the_bars() {
    let mut l = login(&format!("200 0x{POTION_WORD:08X}\n"));
    let seen = l.packet(values(POTION_GUID, &[(STACK_COUNT, 5)]));
    assert_eq!(seen, ["7:5", "200:5"]);
}

/// A supersede sets the slot's word once and saves it, where the bar's is cleared and set; an
/// unlearn clears the bar's slot and announces the layer's with its word kept, as a learn does.
#[test]
fn a_spell_packet_changes_them_after_the_bars() {
    let mut l = login(&format!("121 0x{FROSTBOLT:08X}\n"));
    let seen = l.packet(SessionEvent::SpellSuperceded {
        old_spell_id: FROSTBOLT,
        new_spell_id: FROSTBOLT_2,
    });
    assert_eq!(seen, ["1:0", "1:0", "121:0"]);
    assert_eq!(l.sent(), [(0, 0), (0, FROSTBOLT_2)]);
    let word = format!("121 0x{FROSTBOLT_2:08X}\n");
    assert_eq!(l.saved(), word);
    let icon: String = l.eval("return GetActionTexture(121)");
    assert_eq!(icon, format!("Interface\\Icons\\Spell_{FROSTBOLT_2}"));

    let spell_id = FROSTBOLT_2;
    assert_eq!(
        l.packet(SessionEvent::SpellRemoved { spell_id }),
        ["1:0", "121:0"]
    );
    assert_eq!(l.sent(), [(0, 0)]);
    assert_eq!(l.saved(), word);
    assert_eq!(l.packet(SessionEvent::SpellLearned { spell_id }), ["121:0"]);
    assert!(l.sent().is_empty());
}

/// A macro's slot: a supersede moves the macro's cached spell with no signal, and the macro's end
/// clears the slot.
#[test]
fn a_macros_slot_follows_its_macro() {
    let mut l = login("");
    bind_for_test(
        &mut l.c.app.world_mut().non_send_mut::<UiScript>(),
        &[(1, Bound::from(BoundSpell::Spell(FROSTBOLT)))],
    );
    l.eval::<()>("PickupAction(1) ClearCursor() PickupMacro(1) PlaceAction(150)");
    let word = (u32::from(ACTION_KIND_MACRO) << 24) | 1;
    assert_eq!(l.saved(), format!("150 0x{word:08X}\n"));
    assert_eq!(l.changed(), ["1:0", "150:0"]);

    let seen = l.packet(SessionEvent::SpellSuperceded {
        old_spell_id: FROSTBOLT,
        new_spell_id: FROSTBOLT_2,
    });
    assert!(seen.is_empty(), "{seen:?}");
    let bound = l.c.app.world().non_send::<UiScript>().macro_binding(1);
    assert_eq!(bound.map(|b| b.spell), Some(FROSTBOLT_2 as i32));

    l.eval::<()>("DeleteMacro(1)");
    assert_eq!(l.changed(), ["150:0"]);
    assert_eq!(l.saved(), "");
}

/// A `/reload` keeps them as it keeps the bar.
#[test]
fn a_new_interface_finds_them() {
    let mut l = login(&format!("121 0x{FROSTBOLT:08X}\n"));
    let world = l.c.app.world_mut();
    let mut script = UiScript::new().expect("a VM");
    crate::ui_action::seed_reloaded_vm(world, &mut script);
    let read: (Option<i64>, Option<i64>) =
        script.eval("return HasAction(121), HasAction(1)").unwrap();
    assert_eq!(read, (Some(1), Some(1)));
}
