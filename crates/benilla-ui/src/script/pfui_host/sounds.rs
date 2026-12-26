//! ClassicAPI's sound functions: `C_Sound.PlaySound`, `PlaySoundWithOptions`, `IsPlaying`,
//! `GetSoundScaledVolume`, `StopSound`, the global `PlaySound` widened to a `SoundEntries` id and
//! `PlaySoundFile` to a channel, both answering `willPlay, soundHandle`; `SOUNDKIT_FINISHED`
//! when a sound started with `runFinishCallback` ends; `MuteSoundFile`, `UnmuteSoundFile` and
//! `C_Sound.GetRecentSoundFiles`, kept for the process and consulted by the app at every open
//! ([`refuse`]); `C_Sound.PlayItemSound` and `C_Sound.PlayVocalErrorSound`.
//!
//! A play is queued for the app's kit player with the handle the call returned ([`Handled`]);
//! the app reports each handle's state at the call ([`SoundHandleQuery`]).
//!
//! Follows ClassicAPI's `sound/Play.cpp`, `sound/Mute.cpp`, `sound/ItemSound.cpp`,
//! `sound/VocalError.cpp`.

use std::collections::HashSet;
use std::sync::Mutex;
use std::time::Instant;

use mlua::{Lua, MultiValue, Table, Value};

use crate::script::live::{ask, LiveQuery};
use crate::script::{Model, SoundRequest};

/// The volume category a script sound plays on, `_PickScriptSoundBus`'s pick.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SoundChannel {
    #[default]
    Sfx,
    Master,
    Music,
    Ambience,
}

/// What a handled play opens.
#[derive(Clone, Debug, PartialEq)]
pub enum HandledSource {
    /// A `SoundEntries` row by id, its file picked as the engine picks.
    Kit(u32),
    /// A file by path, `PlaySoundFile`'s.
    File(String),
}

/// A play an addon started, with the handle it was given.
#[derive(Clone, Debug, PartialEq)]
pub struct Handled {
    pub handle: u32,
    pub source: HandledSource,
    pub channel: SoundChannel,
    /// `forceNoDuplicates`: the row's no-duplicates bit lent for this play.
    pub no_duplicates: bool,
    /// `volumeOverride`: the row's volume scaled by it.
    pub volume: Option<f32>,
}

/// A handle's state as the app's mixer has it now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HandleState {
    /// Not drained to the mixer yet.
    Queued,
    /// Playing, at this volume.
    Playing(f32),
    /// Refused, ended or stopped.
    Over,
}

/// Handle `.0`'s state.
pub struct SoundHandleQuery(pub u32);

impl LiveQuery for SoundHandleQuery {
    type Answer = HandleState;
}

/// Whether `SoundEntries` row `.0` loops (flag 0x200); false for an id with no row.
pub struct SoundKitLoopsQuery(pub u32);

impl LiveQuery for SoundKitLoopsQuery {
    type Answer = bool;
}

/// `SoundForError`: the `VocalUISounds` kit for error `.0` in the player's race and sex.
pub struct VocalErrorKitQuery(pub i32);

impl LiveQuery for VocalErrorKitQuery {
    type Answer = Option<u32>;
}

/// An item sound to play: `ItemGroupSounds` column `kind` of the item's display's group, played
/// when the item's record is cached.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ItemSound {
    pub kind: u8,
    pub item_id: u32,
}

// ---- The mute list and the recent files ----------------------------------------------------------

/// How far back the recent list reaches (`kRecentSlots`).
const RECENT_SLOTS: usize = 64;

struct Recent {
    path: String,
    seq: u32,
    at: Instant,
    muted: bool,
}

#[derive(Default)]
struct Mute {
    muted: HashSet<String>,
    recent: Vec<Recent>,
    seq: u32,
}

static MUTE: Mutex<Option<Mute>> = Mutex::new(None);

fn with_mute<R>(f: impl FnOnce(&mut Mute) -> R) -> R {
    let mut guard = MUTE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(guard.get_or_insert_with(Mute::default))
}

/// `Normalize`: each character folded as the engine's path compare folds it.
fn fold(path: &str) -> String {
    path.chars()
        .map(|c| match c {
            '/' => '\\',
            c => c.to_ascii_lowercase(),
        })
        .collect()
}

/// `Refuse`: note `path` as opened and answer whether it is muted, which the app's opens take as
/// the engine's own "did not play". Every sound open asks, the kit player's and the streams'.
pub fn refuse(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    let key = fold(path);
    with_mute(|m| {
        let muted = m.muted.contains(&key);
        m.seq += 1;
        let seq = m.seq;
        let now = Instant::now();
        if let Some(r) = m.recent.iter_mut().find(|r| fold(&r.path) == key) {
            (r.seq, r.at, r.muted) = (seq, now, muted);
        } else if m.recent.len() < RECENT_SLOTS {
            m.recent.push(Recent {
                path: path.to_owned(),
                seq,
                at: now,
                muted,
            });
        } else if let Some(oldest) = m.recent.iter_mut().min_by_key(|r| r.seq) {
            *oldest = Recent {
                path: path.to_owned(),
                seq,
                at: now,
                muted,
            };
        }
        muted
    })
}

/// `lua_tostring` of argument 1, `None` for nil, a table or an empty string.
fn path_arg(lua: &Lua, value: Value) -> Option<String> {
    lua.coerce_string(value)
        .ok()
        .flatten()
        .map(|s| s.to_string_lossy())
        .filter(|s| !s.is_empty())
}

fn recent_files(lua: &Lua, (): ()) -> mlua::Result<Table> {
    let now_ms = crate::script::clock::now(lua) * 1000.0;
    let mut rows: Vec<(u32, String, f64, bool)> = with_mute(|m| {
        m.recent
            .iter()
            .map(|r| {
                let ago = r.at.elapsed().as_secs_f64() * 1000.0;
                (r.seq, r.path.clone(), (now_ms - ago).floor(), r.muted)
            })
            .collect()
    });
    rows.sort_by_key(|r| std::cmp::Reverse(r.0));
    let out = lua.create_table()?;
    for (i, (_, file, time, muted)) in rows.into_iter().enumerate() {
        let t = lua.create_table()?;
        t.set("file", file)?;
        t.set("time", time)?;
        t.set("muted", muted)?;
        out.raw_set(i + 1, t)?;
    }
    Ok(out)
}

// ---- Handles ----------------------------------------------------------------------------------

/// The process's next handle.
#[derive(Default)]
struct NextHandle(u32);

/// The sounds this VM started that may still play (`g_owned`), with whether their end fires
/// `SOUNDKIT_FINISHED`.
#[derive(Default)]
struct Owned(Vec<(u32, bool)>);

/// `_PickScriptSoundBus`: a string names the channel in any case, anything else is SFX.
fn channel_arg(value: &Value) -> SoundChannel {
    let Value::String(s) = value else {
        return SoundChannel::Sfx;
    };
    let s = s.to_string_lossy();
    if s.eq_ignore_ascii_case("Master") {
        SoundChannel::Master
    } else if s.eq_ignore_ascii_case("Music") {
        SoundChannel::Music
    } else if s.eq_ignore_ascii_case("Ambience") {
        SoundChannel::Ambience
    } else {
        SoundChannel::Sfx
    }
}

/// Queue a play and answer `willPlay, soundHandle`.
///
/// Deviation: the app opens the sound after the call, so `willPlay` is true for every play it
/// queues; a refusal (a muted file, a duplicate, a full bus) shows as the handle being over at
/// the next `C_Sound.IsPlaying`, where the DLL answers false and no handle.
fn start(
    lua: &Lua,
    source: HandledSource,
    channel: SoundChannel,
    no_duplicates: bool,
    notify: bool,
    volume: Option<f32>,
) -> mlua::Result<MultiValue> {
    let quiet = lua
        .app_data_ref::<Model>()
        .is_some_and(|m| m.sound_suppression > 0);
    let kit_ok = !matches!(source, HandledSource::Kit(0));
    // `PlayKit`: no row at or below 0, and nothing while the interface loads.
    if !kit_ok || (quiet && matches!(source, HandledSource::Kit(_))) {
        return Ok(MultiValue::from_vec(vec![
            Value::Boolean(false),
            Value::Nil,
        ]));
    }
    let handle = super::session::with(lua, |next: &mut NextHandle| {
        next.0 = next.0.wrapping_add(1).max(1);
        next.0
    });
    lua.app_data_mut::<Model>()
        .expect("model app_data")
        .sound_queue
        .push(SoundRequest::Handled(Handled {
            handle,
            source,
            channel,
            no_duplicates,
            volume,
        }));
    owned(lua, |owned| owned.0.push((handle, notify)));
    Ok(MultiValue::from_vec(vec![
        Value::Boolean(true),
        Value::Integer(i64::from(handle)),
    ]))
}

fn owned<R>(lua: &Lua, f: impl FnOnce(&mut Owned) -> R) -> R {
    if lua.app_data_ref::<Owned>().is_none() {
        lua.set_app_data(Owned::default());
    }
    f(&mut lua.app_data_mut::<Owned>().expect("owned sounds"))
}

/// A handle argument: a Lua number (`lua_type`), truncated.
fn handle_arg(value: &Value) -> Option<u32> {
    match value {
        Value::Integer(n) => u32::try_from(*n).ok(),
        Value::Number(n) if n.is_finite() && *n >= 0.0 => Some(*n as u32),
        _ => None,
    }
}

/// The handle's state now, `Over` for one this process never gave.
fn state(lua: &Lua, handle: u32) -> HandleState {
    ask(lua, &SoundHandleQuery(handle)).unwrap_or(HandleState::Over)
}

/// The world tick's end watch (`OnWorldTick`): a started sound that is over is forgotten, and
/// one started with `runFinishCallback` fires `SOUNDKIT_FINISHED` with its handle.
pub fn frame(lua: &Lua) {
    let watched = owned(lua, |o| o.0.clone());
    if watched.is_empty() {
        return;
    }
    let over: Vec<(u32, bool)> = watched
        .into_iter()
        .filter(|&(handle, _)| state(lua, handle) == HandleState::Over)
        .collect();
    if over.is_empty() {
        return;
    }
    owned(lua, |o| {
        o.0.retain(|(h, _)| !over.iter().any(|(g, _)| g == h))
    });
    for (handle, notify) in over {
        if notify {
            super::fire_pfui_event(
                lua,
                "SOUNDKIT_FINISHED",
                vec![crate::script::ScriptValue::Number(f64::from(handle))],
            );
        }
    }
}

/// `SetVolume`: a number from 0 up scales the sound's own volume, 1 leaving it as it is.
fn volume_option(value: &Value) -> Option<f32> {
    number_type(value).filter(|v| *v >= 0.0).map(|v| v as f32)
}

fn number_type(value: &Value) -> Option<f64> {
    match value {
        Value::Integer(n) => Some(*n as f64),
        Value::Number(n) => Some(*n),
        _ => None,
    }
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    let g = lua.globals();
    let api = match g.get::<Value>("C_Sound")? {
        Value::Table(t) => t,
        _ => {
            let t = lua.create_table()?;
            g.set("C_Sound", t.clone())?;
            t
        }
    };
    api.set(
        "PlaySound",
        lua.create_function(|lua, args: MultiValue| {
            let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Nil);
            let Some(id) = number_type(&arg(0)) else {
                return Err(mlua::Error::runtime(
                    "Usage: C_Sound.PlaySound(soundKitID [, channel, forceNoDuplicates, \
                     runFinishCallback, overridePriority, volumeOverride])",
                ));
            };
            let truthy = |v: Value| !matches!(v, Value::Nil | Value::Boolean(false));
            // `overridePriority` is taken and ignored: nothing here ranks sounds.
            start(
                lua,
                HandledSource::Kit(u32::try_from(id as i32).unwrap_or(0)),
                channel_arg(&arg(1)),
                truthy(arg(2)),
                truthy(arg(3)),
                volume_option(&arg(5)),
            )
        })?,
    )?;
    api.set(
        "PlaySoundWithOptions",
        lua.create_function(|lua, params: Value| {
            let Value::Table(params) = params else {
                return Err(mlua::Error::runtime(
                    "Usage: C_Sound.PlaySoundWithOptions(params)",
                ));
            };
            let id = number_type(&params.get::<Value>("soundKitID")?).unwrap_or(0.0);
            let truthy = |key: &str| -> mlua::Result<bool> {
                Ok(!matches!(
                    params.get::<Value>(key)?,
                    Value::Nil | Value::Boolean(false)
                ))
            };
            let volume = volume_option(&params.get::<Value>("volumeOverride")?);
            start(
                lua,
                HandledSource::Kit(u32::try_from(id as i32).unwrap_or(0)),
                SoundChannel::Sfx,
                truthy("forceNoDuplicates")?,
                truthy("runFinishCallback")?,
                volume,
            )
        })?,
    )?;
    api.set(
        "IsPlaying",
        lua.create_function(|lua, handle: Value| {
            let handle = lua.coerce_number(handle).ok().flatten();
            Ok(handle
                .and_then(|h| handle_arg(&Value::Number(h)))
                .is_some_and(|h| state(lua, h) != HandleState::Over))
        })?,
    )?;
    api.set(
        "GetSoundScaledVolume",
        lua.create_function(|lua, handle: Value| {
            let handle = lua.coerce_number(handle).ok().flatten();
            Ok(
                match handle
                    .and_then(|h| handle_arg(&Value::Number(h)))
                    .map(|h| state(lua, h))
                {
                    Some(HandleState::Playing(volume)) => Some(f64::from(volume)),
                    _ => None,
                },
            )
        })?,
    )?;
    api.set("GetRecentSoundFiles", lua.create_function(recent_files)?)?;
    api.set(
        "PlayItemSound",
        lua.create_function(|lua, (kind, item): (Value, Value)| {
            let Some(kind) = lua.coerce_number(kind).ok().flatten() else {
                return Err(mlua::Error::runtime(
                    "Usage: C_Sound.PlayItemSound(soundType, item)",
                ));
            };
            let kind = kind as i32;
            if !(0..=3).contains(&kind) {
                return Ok(());
            }
            let Some(item_id) = super::items::instance_item_id(lua, item)? else {
                return Ok(());
            };
            lua.app_data_mut::<Model>()
                .expect("model app_data")
                .sound_queue
                .push(SoundRequest::Item(ItemSound {
                    kind: kind as u8,
                    item_id,
                }));
            Ok(())
        })?,
    )?;
    api.set(
        "PlayVocalErrorSound",
        lua.create_function(|lua, id: Value| {
            let Some(id) = lua.coerce_number(id).ok().flatten() else {
                return Err(mlua::Error::runtime(
                    "Usage: C_Sound.PlayVocalErrorSound(vocalErrorSoundID)",
                ));
            };
            if let Some(kit) = ask(lua, &VocalErrorKitQuery(id as i32)).flatten() {
                start(
                    lua,
                    HandledSource::Kit(kit),
                    SoundChannel::Sfx,
                    false,
                    false,
                    None,
                )?;
            }
            Ok(())
        })?,
    )?;
    g.set(
        "StopSound",
        lua.create_function(|lua, (handle, fade): (Value, Value)| {
            let Some(handle) = handle_arg(&handle) else {
                return Ok(());
            };
            // `fadeoutTime` in milliseconds; only a handle this VM's plays gave is stopped.
            let fade = number_type(&fade).unwrap_or(0.0) * 0.001;
            if owned(lua, |o| o.0.iter().any(|(h, _)| *h == handle)) {
                lua.app_data_mut::<Model>()
                    .expect("model app_data")
                    .sound_queue
                    .push(SoundRequest::Stop {
                        handle,
                        fade_secs: fade as f32,
                    });
            }
            Ok(())
        })?,
    )?;
    g.set(
        "MuteSoundFile",
        lua.create_function(|lua, path: Value| {
            let Some(path) = path_arg(lua, path) else {
                return Ok(false);
            };
            with_mute(|m| m.muted.insert(fold(&path)));
            Ok(true)
        })?,
    )?;
    g.set(
        "UnmuteSoundFile",
        lua.create_function(|lua, path: Value| {
            let Some(path) = path_arg(lua, path) else {
                return Ok(false);
            };
            Ok(with_mute(|m| m.muted.remove(&fold(&path))))
        })?,
    )?;
    // The engine's `PlaySound(name)` stays for a name; a number plays a row by id.
    let stock_play: mlua::Function = g.get("PlaySound")?;
    g.set(
        "PlaySound",
        lua.create_function(move |lua, args: MultiValue| {
            match args.front().and_then(number_type) {
                Some(id) => start(
                    lua,
                    HandledSource::Kit(u32::try_from(id as i32).unwrap_or(0)),
                    SoundChannel::Sfx,
                    false,
                    false,
                    None,
                ),
                None => stock_play.call::<MultiValue>(args),
            }
        })?,
    )?;
    g.set(
        "PlaySoundFile",
        lua.create_function(|lua, args: MultiValue| {
            let arg = |i: usize| args.get(i).cloned().unwrap_or(Value::Nil);
            let path = match arg(0) {
                Value::String(s) => s.to_string_lossy(),
                Value::Integer(n) => n.to_string(),
                Value::Number(n) => lua
                    .coerce_string(Value::Number(n))?
                    .map_or_else(String::new, |s| s.to_string_lossy()),
                _ => {
                    return Err(mlua::Error::runtime(
                        "Usage: PlaySoundFile(\"soundfile\", optional[\"SFX\",\"Music\",\
                         \"Ambience\" or \"Master\"])",
                    ))
                }
            };
            start(
                lua,
                HandledSource::File(path),
                channel_arg(&arg(1)),
                false,
                false,
                None,
            )
        })?,
    )?;
    Ok(())
}
