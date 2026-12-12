//! `C_LootHistory`, the group-roll store as the 3.80.2 client keeps it, built from the four roll
//! packets the host hands over ([`started`], [`rolled`], [`decided`]) and the item records it
//! sees land ([`item_loaded`]).
//!
//! - Only a roll start adds an item, and only in a group: one row per member at the start, in
//!   group order (the raid roster, else you and your party). An item already listed for the same
//!   loot object and slot goes first; the new one is index 1, then `LOOT_HISTORY_FULL_UPDATE`,
//!   then the trim: while more than `numItemsToSave` items are listed and the oldest is at least
//!   `secondsToSave` old, it goes (one more `FULL_UPDATE` if any went). Defaults 10 and 600.
//! - A roll packet finds its row by GUID and stores the vote or the dice; a GUID with no row
//!   changes nothing. `LOOT_HISTORY_ROLL_CHANGED(item, row)`.
//! - A result (won, all passed) is ignored once a winner is set; it marks the item done, sets the
//!   winner, and sorts the rows: the winner, then need > greed > pass, then the higher roll, then
//!   group order. `LOOT_HISTORY_ROLL_COMPLETE(item)`.
//! - `LOOT_HISTORY_AUTO_SHOW(rollID, nil)` for a bind-on-pickup item after its add, or when the
//!   record of an item not cached at the start lands (with a `FULL_UPDATE` for its link).
//! - Names and classes are looked up at `GetPlayerInfo`, not stored with the rows.
//!
//! The store lives in the layer's session store, so a `ReloadUI` keeps it; it empties at the
//! world's teardown ([`clear`]), as ClassicAPI's.
//!
//! Follows ClassicAPI's `loot/History.cpp`.

use benilla_ui::script::{pfui_host, ScriptValue};
use mlua::{Function, Lua, MultiValue, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};

/// The layer is installed in this VM: the history is read and kept.
struct Installed;

/// The session's history, when the layer is installed.
fn store(lua: &Lua) -> Option<Arc<Mutex<History>>> {
    lua.app_data_ref::<Installed>()?;
    Some(pfui_host::session::handle::<History>(lua))
}

fn lock(store: &Mutex<History>) -> MutexGuard<'_, History> {
    store.lock().unwrap_or_else(|p| p.into_inner())
}

/// A roll's loot object and slot.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Key {
    pub target: u64,
    pub slot: u32,
}

const ROLL_PASS: u8 = 0;
const ROLL_NEED: u8 = 1;
const ROLL_GREED: u8 = 2;

/// 3.80.2's group array cap.
const MAX_PLAYERS: usize = 40;

#[derive(Clone, Copy, Default)]
struct Row {
    guid: u64,
    /// Group order at the start, the last sort key.
    order: usize,
    roll_type: u8,
    /// The dice, 0 for none.
    roll: u8,
    voted: bool,
}

struct Item {
    roll_id: u32,
    key: Key,
    item_id: u32,
    /// The random suffix and seed the link carries.
    suffix: i32,
    seed: u32,
    /// The item's hyperlink, `None` while the record is not cached.
    link: Option<String>,
    added: f64,
    winner: u64,
    /// The winner's row after the sort.
    winner_row: Option<usize>,
    done: bool,
    awaiting: bool,
    rows: Vec<Row>,
}

struct History {
    /// Front = newest = index 1.
    items: VecDeque<Item>,
    keep: i64,
    keep_ms: i64,
}

impl Default for History {
    fn default() -> Self {
        Self {
            items: VecDeque::new(),
            keep: 10,
            keep_ms: 600_000,
        }
    }
}

fn now(lua: &Lua) -> f64 {
    lua.globals()
        .get::<Function>("GetTime")
        .and_then(|f| f.call::<f64>(()))
        .unwrap_or(0.0)
}

fn fire(lua: &Lua, event: &str, args: Vec<ScriptValue>) {
    pfui_host::fire_pfui_event(lua, event, args);
}

fn index_of(history: &History, key: Key) -> Option<usize> {
    history.items.iter().position(|item| item.key == key)
}

/// The trim (`0x141A90D00`): whether any item went.
fn trim(history: &mut History, now: f64) -> bool {
    let mut removed = false;
    while history.items.len() as i64 > history.keep
        && history
            .items
            .back()
            .is_some_and(|oldest| ((now - oldest.added) * 1000.0) as i64 >= history.keep_ms)
    {
        history.items.pop_back();
        removed = true;
    }
    removed
}

/// An item's record as the host holds it: its link for a suffix and seed
/// (`Item::Link::FromIDSuffixUnique`), and whether it binds on pickup.
pub trait Record {
    fn link(&self, suffix: i32, seed: u32) -> String;
    fn bind_on_pickup(&self) -> bool;
}

/// A roll start (`0x141A90AA0`): `group` is the roster at the start in group order (empty out of
/// a group, which adds nothing); `record` is `None` while the item is not cached.
#[allow(clippy::too_many_arguments)] // the start packet's fields
pub fn started(
    lua: &Lua,
    key: Key,
    roll_id: u32,
    item_id: u32,
    suffix: i32,
    seed: u32,
    group: &[u64],
    record: Option<&dyn Record>,
) {
    let rows: Vec<Row> = group
        .iter()
        .filter(|&&guid| guid != 0)
        .take(MAX_PLAYERS)
        .enumerate()
        .map(|(order, &guid)| Row {
            guid,
            order,
            ..Row::default()
        })
        .collect();
    if rows.is_empty() {
        return;
    }
    let now = now(lua);
    {
        let Some(store) = store(lua) else {
            return;
        };
        let mut history = lock(&store);
        if let Some(old) = index_of(&history, key) {
            history.items.remove(old);
        }
        history.items.push_front(Item {
            roll_id,
            key,
            item_id,
            suffix,
            seed,
            link: record.map(|r| r.link(suffix, seed)),
            added: now,
            winner: 0,
            winner_row: None,
            done: false,
            awaiting: record.is_none(),
            rows,
        });
    }
    fire(lua, "LOOT_HISTORY_FULL_UPDATE", vec![]);
    let trimmed = store(lua).is_some_and(|store| trim(&mut lock(&store), now));
    if trimmed {
        fire(lua, "LOOT_HISTORY_FULL_UPDATE", vec![]);
    }
    // The item just added: the trim never drops the newest while `numItemsToSave` is positive.
    if record.is_some_and(Record::bind_on_pickup) {
        auto_show(lua, roll_id);
    }
}

fn auto_show(lua: &Lua, roll_id: u32) {
    fire(
        lua,
        "LOOT_HISTORY_AUTO_SHOW",
        vec![ScriptValue::Int(i64::from(roll_id)), ScriptValue::Nil],
    );
}

/// A roll packet (`0x141A90F30`): `roller`'s vote or dice, read as `WriteRollLine` reads the
/// byte and type: a negative byte is a vote, greed for type 2 else pass; a byte with type 0 is a
/// need vote; anything else is a dice result, greed for type 2 else need.
pub fn rolled(lua: &Lua, key: Key, roller: u64, roll_byte: u8, roll_type: u8) {
    let changed = {
        let Some(store) = store(lua) else {
            return;
        };
        let mut history = lock(&store);
        let Some(index) = index_of(&history, key) else {
            return;
        };
        let item = &mut history.items[index];
        let Some(row) = item.rows.iter().position(|r| r.guid == roller) else {
            return;
        };
        let r = &mut item.rows[row];
        (r.roll_type, r.roll) = if (roll_byte as i8) < 0 {
            (
                if roll_type == 2 {
                    ROLL_GREED
                } else {
                    ROLL_PASS
                },
                0,
            )
        } else if roll_type == 0 {
            (ROLL_NEED, 0)
        } else {
            (
                if roll_type == 2 {
                    ROLL_GREED
                } else {
                    ROLL_NEED
                },
                roll_byte,
            )
        };
        r.voted = true;
        (index + 1, row + 1)
    };
    fire(
        lua,
        "LOOT_HISTORY_ROLL_CHANGED",
        vec![
            ScriptValue::Int(changed.0 as i64),
            ScriptValue::Int(changed.1 as i64),
        ],
    );
}

fn rank(roll_type: u8) -> u8 {
    match roll_type {
        ROLL_NEED => 2,
        ROLL_GREED => 1,
        _ => 0,
    }
}

/// A result (`0x141A915E0`): `winner`, 0 when every player passed.
pub fn decided(lua: &Lua, key: Key, winner: u64) {
    let index = {
        let Some(store) = store(lua) else {
            return;
        };
        let mut history = lock(&store);
        let Some(index) = index_of(&history, key) else {
            return;
        };
        let item = &mut history.items[index];
        if item.winner != 0 {
            return;
        }
        item.done = true;
        item.winner = winner;
        // `0x141A920F0`.
        let won = |r: &Row| winner != 0 && r.guid == winner;
        item.rows.sort_by(|a, b| {
            won(b)
                .cmp(&won(a))
                .then(rank(b.roll_type).cmp(&rank(a.roll_type)))
                .then(b.roll.cmp(&a.roll))
                .then(a.order.cmp(&b.order))
        });
        item.winner_row = item.rows.iter().position(won);
        index + 1
    };
    fire(
        lua,
        "LOOT_HISTORY_ROLL_COMPLETE",
        vec![ScriptValue::Int(index as i64)],
    );
}

/// An item record landed (`0x141A92870`): each roll waiting on it takes its link, then one
/// `FULL_UPDATE` and the auto-shows the start could not decide.
pub fn item_loaded(lua: &Lua, item_id: u32, record: &dyn Record) {
    let rolls: Vec<u32> = {
        let Some(store) = store(lua) else {
            return;
        };
        let mut history = lock(&store);
        history
            .items
            .iter_mut()
            .filter(|item| item.awaiting && item.item_id == item_id)
            .map(|item| {
                item.awaiting = false;
                item.link = Some(record.link(item.suffix, item.seed));
                item.roll_id
            })
            .collect()
    };
    if rolls.is_empty() {
        return;
    }
    fire(lua, "LOOT_HISTORY_FULL_UPDATE", vec![]);
    if record.bind_on_pickup() {
        for roll_id in rolls {
            auto_show(lua, roll_id);
        }
    }
}

/// The items whose roll starts still wait on their records.
pub fn awaiting(lua: &Lua) -> Vec<u32> {
    store(lua)
        .map(|store| {
            lock(&store)
                .items
                .iter()
                .filter(|item| item.awaiting)
                .map(|item| item.item_id)
                .collect()
        })
        .unwrap_or_default()
}

/// The world's teardown: the store empties with no event.
pub fn clear(lua: &Lua) {
    if let Some(store) = store(lua) {
        lock(&store).items.clear();
    }
}

fn number(lua: &Lua, value: Value) -> mlua::Result<Option<f64>> {
    match value {
        Value::Integer(_) | Value::Number(_) | Value::String(_) => lua.coerce_number(value),
        _ => Ok(None),
    }
}

/// The 0-based position of a 1-based Lua index, truncated as the DLL's `int` cast does.
fn slot(index: f64, len: usize) -> Option<usize> {
    let index = index.trunc();
    (index >= 1.0 && index <= len as f64).then(|| index as usize - 1)
}

/// The name and class token the name cache holds for `guid` now, as `GetPlayerInfoByGUID` reads
/// them; both nil on a miss.
fn identity(lua: &Lua, guid: u64) -> mlua::Result<(Value, Value)> {
    let Ok(lookup) = lua.globals().get::<Function>("GetPlayerInfoByGUID") else {
        return Ok((Value::Nil, Value::Nil));
    };
    let info: MultiValue = lookup.call(format!("0x{guid:016X}"))?;
    let info: Vec<Value> = info.into_iter().collect();
    let text = |i: usize| match info.get(i) {
        Some(Value::String(s)) if !s.as_bytes().is_empty() => Value::String(s.clone()),
        _ => Value::Nil,
    };
    match text(5) {
        Value::Nil => Ok((Value::Nil, Value::Nil)),
        name => Ok((name, text(1))),
    }
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_app_data(Installed);
    let api = lua.create_table()?;
    api.set(
        "GetNumItems",
        lua.create_function(|lua, ()| Ok(lock(&store(lua).expect("loot history")).items.len()))?,
    )?;
    // rollID, itemLink, numPlayers, isDone, winnerIdx, isMasterLoot, isCurrency (`0x141A916D0`);
    // nothing for an index out of range.
    api.set(
        "GetItem",
        lua.create_function(|lua, index: Value| {
            let Some(index) = number(lua, index)? else {
                return Err(mlua::Error::runtime("Usage: GetItem(itemIdx)"));
            };
            let store = store(lua).expect("loot history");
            let history = lock(&store);
            let Some(item) = slot(index, history.items.len()).map(|i| &history.items[i]) else {
                return Ok(MultiValue::new());
            };
            let link = match &item.link {
                Some(link) => Value::String(lua.create_string(link)?),
                None => Value::Nil,
            };
            let winner = match item.winner_row {
                Some(row) if item.done => Value::Integer(row as i64 + 1),
                _ => Value::Nil,
            };
            Ok(MultiValue::from_vec(vec![
                Value::Integer(i64::from(item.roll_id)),
                link,
                Value::Integer(item.rows.len() as i64),
                Value::Boolean(item.done),
                winner,
                Value::Boolean(false),
                Value::Boolean(false),
            ]))
        })?,
    )?;
    // name, class, rollType, roll, isWinner, isMe (`0x141A91820`); nothing for an index out of
    // range.
    api.set(
        "GetPlayerInfo",
        lua.create_function(|lua, (item, player): (Value, Value)| {
            let (Some(item), Some(player)) = (number(lua, item)?, number(lua, player)?) else {
                return Err(mlua::Error::runtime(
                    "Usage: GetPlayerInfo(itemIdx, playerIdx)",
                ));
            };
            let (row, done, won) = {
                let store = store(lua).expect("loot history");
                let history = lock(&store);
                let Some(item) = slot(item, history.items.len()).map(|i| &history.items[i]) else {
                    return Ok(MultiValue::new());
                };
                let Some(at) = slot(player, item.rows.len()) else {
                    return Ok(MultiValue::new());
                };
                (item.rows[at], item.done, item.winner_row == Some(at))
            };
            let (name, class) = identity(lua, row.guid)?;
            // No vote: nil while the roll is open, pass once it is decided; the dice only once
            // it is decided.
            let roll_type = if row.voted {
                Value::Integer(i64::from(row.roll_type))
            } else if done {
                Value::Integer(i64::from(ROLL_PASS))
            } else {
                Value::Nil
            };
            let roll = if row.voted && row.roll >= 1 && done {
                Value::Integer(i64::from(row.roll))
            } else {
                Value::Nil
            };
            let me = pfui_host::units::guid(lua, "player")? == Some(row.guid);
            Ok(MultiValue::from_vec(vec![
                name,
                class,
                roll_type,
                roll,
                Value::Boolean(won),
                Value::Boolean(me),
            ]))
        })?,
    )?;
    // `0x141A91B50`: no range check, then an immediate trim.
    api.set(
        "SetExpiration",
        lua.create_function(|lua, (count, seconds): (Value, Value)| {
            let (Some(count), Some(seconds)) = (number(lua, count)?, number(lua, seconds)?) else {
                return Err(mlua::Error::runtime(
                    "Usage: SetExpiration(numItemsToSave, secondsToSave)",
                ));
            };
            let now = now(lua);
            let trimmed = {
                let store = store(lua).expect("loot history");
                let mut history = lock(&store);
                history.keep = count as i32 as i64;
                history.keep_ms = (seconds * 1000.0) as i32 as i64;
                trim(&mut history, now)
            };
            if trimmed {
                fire(lua, "LOOT_HISTORY_FULL_UPDATE", vec![]);
            }
            Ok(())
        })?,
    )?;
    api.set(
        "GetExpiration",
        lua.create_function(|lua, ()| {
            let store = store(lua).expect("loot history");
            let history = lock(&store);
            Ok((history.keep, history.keep_ms as f64 / 1000.0))
        })?,
    )?;
    // A ClassicAPI extension for a "clear history" button.
    api.set(
        "Clear",
        lua.create_function(|lua, ()| {
            lock(&store(lua).expect("loot history")).items.clear();
            fire(lua, "LOOT_HISTORY_FULL_UPDATE", vec![]);
            Ok(())
        })?,
    )?;
    lua.globals().set("C_LootHistory", api)
}
