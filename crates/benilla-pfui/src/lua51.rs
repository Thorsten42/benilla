//! The Lua 5.1 library functions 1.12's Lua 5.0 lacks, as ClassicAPI adds them: `select`,
//! `unpack`'s range form, `string.match`, `gmatch` (5.0's `gfind`), `string.reverse`, and
//! `math.fmod` (5.0's `math.mod`), `modf`, `huge`, `cosh`, `sinh` and `tanh`.
//!
//! Follows ClassicAPI's `baselib/MathLib.cpp`, `baselib/StringLib.cpp`, `baselib/Select.cpp`,
//! `baselib/Unpack.cpp`.

use mlua::{Function, Lua, MultiValue, Table, Value, Variadic};

/// `string.match` over the engine's `string.find`: no match is nil, a match with captures its
/// captures, one without the matched text. Exactly three arguments reach `find`, so a fourth is
/// never its `plain`.
const LUA51_LIBS: &str = r#"
local find, sub, unpack = string.find, string.sub, unpack
string.match = function(s, pattern, init)
  local r = { find(s, pattern, init) }
  local n = table.getn(r)
  if n <= 1 then return nil end
  if n == 2 then return sub(s, r[1], r[2]) end
  return unpack(r, 3, n)
end
string.gmatch = string.gfind
"#;

/// 5.0's `lua_checkstack` limit, `LUA_MAXCSTACK`: a native returns at most this many values.
const MAX_C_STACK: usize = 2048;

/// `luaL_checknumber`'s read of argument `n` of `function`.
pub(crate) fn check_number(
    lua: &Lua,
    args: &[Value],
    n: usize,
    function: &str,
) -> mlua::Result<f64> {
    let value = args.get(n - 1);
    let number = match value {
        Some(Value::Integer(i)) => Some(*i as f64),
        Some(Value::Number(x)) => Some(*x),
        Some(v @ Value::String(_)) => lua.coerce_number(v.clone())?,
        _ => None,
    };
    number.ok_or_else(|| {
        let got = match value {
            None => "no value".to_string(),
            Some(v) => v.type_name().to_string(),
        };
        mlua::Error::runtime(format!(
            "bad argument #{n} to `{function}' (number expected, got {got})"
        ))
    })
}

/// A number argument as `lua_isnumber` takes it (a numeric string too).
fn number_arg(lua: &Lua, value: Option<&Value>) -> mlua::Result<Option<f64>> {
    Ok(match value {
        Some(Value::Integer(i)) => Some(*i as f64),
        Some(Value::Number(x)) => Some(*x),
        Some(v @ Value::String(_)) => lua.coerce_number(v.clone())?,
        _ => None,
    })
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    // The parser takes 5.1's `...`, `#` and `%` on this state only; every other client keeps the
    // 1.12 grammar.
    lua.set_pfui_lua51(true);
    // 5.1's `_G`, the globals table itself, which 1.12's client opens without (benilla #1792)
    // and pfUI's code indexes throughout.
    if lua.globals().raw_get::<Value>("_G")?.is_nil() {
        lua.globals().raw_set("_G", lua.globals())?;
    }
    // `unpack(list [, i [, j]])`, 5.1's `luaB_unpack`: a table, `i` 1 and `j` its `getn` by
    // default, the values read raw.
    let getn: Function = lua.globals().get::<Table>("table")?.get("getn")?;
    lua.globals().set(
        "unpack",
        lua.create_function(move |lua, args: Variadic<Value>| {
            let Some(Value::Table(list)) = args.first() else {
                return Err(mlua::Error::runtime(
                    "bad argument #1 to 'unpack' (table expected)",
                ));
            };
            let range = |n: usize, fallback: i64| -> mlua::Result<i64> {
                match args.get(n - 1) {
                    None | Some(Value::Nil) => Ok(fallback),
                    v => number_arg(lua, v)?.map(|x| x as i32 as i64).ok_or_else(|| {
                        mlua::Error::runtime(format!(
                            "bad argument #{n} to 'unpack' (number expected)"
                        ))
                    }),
                }
            };
            let first = range(2, 1)?;
            let last = match args.get(2) {
                None | Some(Value::Nil) => getn.call::<f64>(list.clone())? as i64,
                _ => range(3, 0)?,
            };
            if first > last {
                return Ok(MultiValue::new());
            }
            let n = last - first + 1;
            if n <= 0 || n as usize + args.len() > MAX_C_STACK {
                return Err(mlua::Error::runtime("too many results to unpack"));
            }
            let mut out = Vec::with_capacity(n as usize);
            for k in first..=last {
                out.push(list.raw_get::<Value>(k)?);
            }
            Ok(MultiValue::from_vec(out))
        })?,
    )?;
    crate::chunk(lua, LUA51_LIBS)?
        .set_name("=benilla-pfui lua51")
        .exec()?;
    let string: Table = lua.globals().get("string")?;
    // 5.1's `luaopen_string` gives every string the metatable `{ __index = string }`, which makes
    // `s:lower()` a call; 1.12's strings have none. The registry keeps the table alive.
    let meta = lua.create_table()?;
    meta.raw_set("__index", string.clone())?;
    lua.set_named_registry_value("benilla.pfui.string_metatable", meta.clone())?;
    lua.set_pfui_string_metatable(Some(&meta));
    string.raw_set(
        "reverse",
        lua.create_function(|lua, s: Value| {
            let Some(s) = (match s {
                Value::String(_) | Value::Integer(_) | Value::Number(_) => lua.coerce_string(s)?,
                _ => None,
            }) else {
                return Err(mlua::Error::runtime("Usage: string.reverse(s)"));
            };
            let mut bytes = s.as_bytes().to_vec();
            bytes.reverse();
            lua.create_string(&bytes)
        })?,
    )?;
    let math: Table = lua.globals().get("math")?;
    let unary: [Unary; 3] = [
        ("cosh", f64::cosh),
        ("sinh", f64::sinh),
        ("tanh", f64::tanh),
    ];
    for (name, f) in unary {
        math.raw_set(
            name,
            lua.create_function(move |lua, args: Variadic<Value>| {
                Ok(f(check_number(lua, &args, 1, name)?))
            })?,
        )?;
    }
    // 5.0's `math.mod` itself, the function 5.1 renamed.
    math.raw_set("fmod", math.raw_get::<Value>("mod")?)?;
    math.raw_set(
        "modf",
        lua.create_function(|lua, args: Variadic<Value>| {
            let Some(x) = number_arg(lua, args.first())? else {
                return Err(mlua::Error::runtime("Usage: math.modf(x)"));
            };
            // C's `modf`: the fraction carries the argument's sign, zero included.
            let int = x.trunc();
            let frac = if x.is_infinite() { 0.0 } else { x - int };
            Ok((int, frac.copysign(x)))
        })?,
    )?;
    math.raw_set("huge", f64::INFINITY)?;
    lua.globals().set(
        "select",
        lua.create_function(|lua, values: Variadic<Value>| {
            let n = values.len() as i64;
            let Some(index) = values.first() else {
                return Err(mlua::Error::runtime(
                    "bad argument #1 to 'select' (number expected, got no value)",
                ));
            };
            if let Value::String(s) = index {
                if s.as_bytes().first() == Some(&b'#') {
                    return Ok(MultiValue::from_vec(vec![Value::Number((n - 1) as f64)]));
                }
            }
            let Some(i) = number_arg(lua, Some(index))? else {
                return Err(mlua::Error::runtime(
                    "bad argument #1 to 'select' (number expected)",
                ));
            };
            let mut i = i as i32 as i64;
            if i < 0 {
                i += n;
            } else if i > n {
                i = n;
            }
            if i < 1 {
                return Err(mlua::Error::runtime(
                    "bad argument #1 to 'select' (index out of range)",
                ));
            }
            Ok(MultiValue::from_vec(
                values.into_iter().skip(i as usize).collect(),
            ))
        })?,
    )?;
    Ok(())
}

/// A math function by its global name.
type Unary = (&'static str, fn(f64) -> f64);
