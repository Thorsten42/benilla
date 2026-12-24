//! The character's CVars against its file: what a load takes, what a change writes, and who gets
//! what.

use bevy::ecs::system::RunSystemOnce;

use super::*;
use crate::glue_session::roster::{test_character, Roster};
use crate::local_state::test_env::{EnvGuard, ENV_LOCK};

/// A state folder of its own for one test, with the env lock held.
struct Home {
    dir: std::path::PathBuf,
    _guards: (EnvGuard, EnvGuard),
    _lock: std::sync::MutexGuard<'static, ()>,
}

impl Home {
    fn new(name: &str) -> Self {
        let lock = ENV_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir =
            std::env::temp_dir().join(format!("benilla-charcvars-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Self {
            _guards: (
                EnvGuard::set("BENILLA_HOME", dir.to_str().unwrap()),
                EnvGuard::unset("WOW_CAPTURE"),
            ),
            dir,
            _lock: lock,
        }
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn file_of(name: &str) -> std::path::PathBuf {
    crate::local_state::config_cache_character_path("Realm", name).expect("a state folder")
}

fn put(name: &str, text: &str) {
    crate::local_state::write_atomic(&file_of(name), text).unwrap();
}

/// A world entered as `name`, its interface about to load.
fn enter(world: &mut World, name: &str) {
    world.insert_resource(Roster::with_pending_pick(vec![test_character(1, name)], 1));
    register_reader(world);
}

fn settle(world: &mut World) {
    world
        .resource::<AccountData>()
        .settle_section_for_test(CONFIG);
    world.run_system_once(take_arrived).unwrap();
}

fn world() -> World {
    let mut world = World::new();
    world.init_resource::<AccountData>();
    world.insert_resource(Cvars::for_locale(0));
    world
}

fn value(world: &World, name: &str) -> String {
    world.resource::<Cvars>().get(name).unwrap().to_string()
}

/// The section waits for the server at a login: the CVars hold their defaults and a change is
/// dropped, then the file's values stand. From there a change writes the file from the live values,
/// leaving out the defaults, and arms its upload; nothing of it reaches `config.toml`.
#[test]
fn a_character_keeps_its_own_cvars() {
    let _home = Home::new("own");
    put(
        "Keeper",
        "SET damageMeterEnabled \"1\"\r\nset targetautolock 0\r\nSET nameplateSelectedAlpha \"\"\r\n",
    );
    let mut world = world();
    enter(&mut world, "Keeper");
    assert_eq!(value(&world, "damageMeterEnabled"), "0", "pending");
    world.resource_mut::<Cvars>().set("bagSlotFlags1", "3");
    world.run_system_once(save_changed).unwrap();
    assert!(!std::fs::read_to_string(file_of("Keeper"))
        .unwrap()
        .contains("bagSlotFlags1"));

    settle(&mut world);
    assert_eq!(value(&world, "damageMeterEnabled"), "1");
    assert_eq!(
        value(&world, "TargetAutoLock"),
        "0",
        "any spelling, no quotes"
    );
    assert_eq!(value(&world, "bagSlotFlags1"), "0", "the dropped change");
    world.run_system_once(save_changed).unwrap();
    assert!(
        !world.resource::<AccountData>().armed_for_test(CONFIG),
        "taking the file writes nothing"
    );

    world
        .resource_mut::<Cvars>()
        .set_from_vm("bankBagSlotFlags2", "8");
    world.resource_mut::<Cvars>().set("TargetAutoLock", "1");
    world.run_system_once(save_changed).unwrap();
    assert_eq!(
        std::fs::read_to_string(file_of("Keeper")).unwrap(),
        "SET bankBagSlotFlags2 \"8\"\r\nSET damageMeterEnabled \"1\"\r\n"
    );
    assert!(world.resource::<AccountData>().armed_for_test(CONFIG));
    assert!(!world.resource::<Cvars>().dirty(), "not `config.toml`'s");
}

/// The next character starts at the defaults, not at the last one's values, and a `/reload` reads
/// the file again; a server's newer copy is taken when it comes.
#[test]
fn a_character_never_starts_with_the_last_ones_cvars() {
    let _home = Home::new("two");
    put("First", "SET backpackAutosortDisabled \"1\"\r\n");
    let mut world = world();
    enter(&mut world, "First");
    settle(&mut world);
    assert_eq!(value(&world, "backpackAutosortDisabled"), "1");

    world.insert_resource(AccountData::default());
    enter(&mut world, "Second");
    assert_eq!(value(&world, "backpackAutosortDisabled"), "0");
    settle(&mut world);
    assert_eq!(value(&world, "backpackAutosortDisabled"), "0", "no file");

    world.resource_mut::<Cvars>().set("damageMeterEnabled", "1");
    save(&mut world);
    enter(&mut world, "Second");
    assert_eq!(
        value(&world, "damageMeterEnabled"),
        "1",
        "the reload's read"
    );

    put("Second", "SET bagSlotFlags4 \"2\"\r\n");
    world.resource::<AccountData>().owe_reader_for_test(CONFIG);
    world.run_system_once(take_arrived).unwrap();
    assert_eq!(value(&world, "damageMeterEnabled"), "0");
    assert_eq!(value(&world, "bagSlotFlags4"), "2", "the server's copy");
}

/// With no state folder and no character (a capture) the CVars are the session's alone.
#[test]
fn a_run_without_a_character_starts_at_the_defaults() {
    let mut world = world();
    register_reader(&mut world);
    for (name, default) in CHARACTER_CVARS {
        assert_eq!(value(&world, name), default);
    }
    world.resource_mut::<Cvars>().set("TargetAutoFriend", "1");
    save(&mut world);
    assert!(!world.resource::<Cvars>().character_changed);
    assert_eq!(value(&world, "TargetAutoFriend"), "1");
}

#[test]
fn a_set_line_is_read_as_the_console_reads_it() {
    let text = "SET a \"one two\"\r\nnot a line\r\nSET\r\nSET  b,3;4\nSET c\t\"\"\n";
    assert_eq!(saved(text, "A"), Some("one two"));
    assert_eq!(saved(text, "b"), Some("3"));
    assert_eq!(saved(text, "c"), Some(""));
    assert_eq!(saved(text, "d"), None);
}
