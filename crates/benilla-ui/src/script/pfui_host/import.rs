//! Lua file modules, as the later client's addons use them: what an addon's file returns is its
//! module, under the addon's name and the file's path without `.lua`, joined with dots and without
//! case. `import(name)` answers a module by that name, or by one that starts with a dot from the
//! folder of the file that calls it. Every state starts with none.
//!
//! Follows ClassicAPI's `script/Import.cpp`.

use mlua::{Lua, Table, Value};

/// Registry key of the state's modules by name; none in a state without the layer.
const MODULES: &str = "benilla.pfui.modules";
/// How an addon file's chunk name starts.
const ADDONS: &[u8] = b"@Interface\\AddOns\\";
const LUA: &[u8] = b".lua";

/// The module of the file a chunk name stands for; `None` for a chunk that is no addon's file.
fn module_name(chunk: &[u8]) -> Option<Vec<u8>> {
    let (start, path) = chunk.split_at_checked(ADDONS.len())?;
    let (path, end) = path.split_at_checked(path.len().checked_sub(LUA.len())?)?;
    if !start.eq_ignore_ascii_case(ADDONS) || !end.eq_ignore_ascii_case(LUA) {
        return None;
    }
    let dotted = |c: &u8| match c {
        b'\\' | b'/' => b'.',
        c => c.to_ascii_lowercase(),
    };
    let name: Vec<u8> = path.iter().map(dotted).collect();
    // A file beside the addons belongs to none.
    name.contains(&b'.').then_some(name)
}

/// Keep what the file `chunk` stands for returned; a nil is no module.
pub(crate) fn keep(lua: &Lua, chunk: &[u8], module: Value) -> mlua::Result<()> {
    if module.is_nil() {
        return Ok(());
    }
    let (Some(name), Some(modules)) = (
        module_name(chunk),
        lua.named_registry_value::<Option<Table>>(MODULES)?,
    ) else {
        return Ok(());
    };
    modules.raw_set(lua.create_string(name)?, module)
}

/// The folder of the file that called the running function, as a module's name has it.
fn callers_folder(lua: &Lua) -> Option<Vec<u8>> {
    let source = lua
        .inspect_stack(1, |level| level.source().source.map(|s| s.into_owned()))
        .flatten()?;
    let mut module = module_name(source.as_bytes())?;
    module.truncate(module.iter().rposition(|&c| c == b'.')?);
    Some(module)
}

pub(super) fn install(lua: &Lua) -> mlua::Result<()> {
    lua.set_named_registry_value(MODULES, lua.create_table()?)?;
    let import = lua.create_function(|lua, name: Value| {
        let got = name.type_name();
        let Some(name) = lua.coerce_string(name)? else {
            let message = format!("string expected, got {got}");
            return Err(mlua::Error::runtime(super::arg_error(
                1, "import", &message,
            )));
        };
        let name = name.as_bytes().to_vec();
        let shown = || String::from_utf8_lossy(&name).into_owned();
        let mut full = Vec::new();
        if name.first() == Some(&b'.') {
            full = callers_folder(lua).ok_or_else(|| {
                mlua::Error::runtime(format!(
                    "import: '{}' is relative, but the caller is not an addon file",
                    shown()
                ))
            })?;
        }
        full.extend(name.iter().map(u8::to_ascii_lowercase));
        let modules: Table = lua.named_registry_value(MODULES)?;
        match modules.raw_get(lua.create_string(full)?)? {
            Value::Nil => Err(mlua::Error::runtime(format!(
                "import: no module '{}'",
                shown()
            ))),
            module => Ok(module),
        }
    })?;
    lua.globals().set("import", import)
}
