//! Nampower's own files: `CustomData`, which an addon writes and reads, and `Imports`, the texts
//! it hands to the player and takes back, both beside the client's settings.
//!
//! `EncryptPassword` and `EncryptedServerLogin` are out on purpose (`SURFACE.tsv`).
//!
//! Follows Nampower's `file_scripts.cpp`.

use super::nampower_records::usage;
use benilla_ui::script::pfui_host;
use mlua::{Lua, Value};
use std::{
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

const CUSTOM: &str = "CustomData";
const IMPORTS: &str = "Imports";

/// The folder both stand in.
struct Root(PathBuf);

/// Name the folder the files are kept in; without one every call fails as an unreadable disk.
pub fn set_root(lua: &Lua, root: PathBuf) {
    lua.set_app_data(Root(root));
}

/// A string argument's bytes to its first NUL, as `lua_tostring` hands a C string; a number reads
/// as its text.
fn bytes(lua: &Lua, value: &Value, wrong: &str) -> mlua::Result<Vec<u8>> {
    if !matches!(
        value,
        Value::String(_) | Value::Integer(_) | Value::Number(_)
    ) {
        return usage(wrong);
    }
    let text = lua.coerce_string(value.clone())?;
    let bytes = text.map(|s| s.as_bytes().to_vec()).unwrap_or_default();
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    Ok(bytes[..end].to_vec())
}

fn file_name(lua: &Lua, value: &Value, wrong: &str) -> mlua::Result<String> {
    let name = bytes(lua, value, wrong)?;
    if name.is_empty() || name.iter().any(|b| b"<>:\"/\\|?*".contains(b)) {
        return usage("Invalid or empty filename (must not contain: < > : \" / \\ | ?*)");
    }
    Ok(String::from_utf8_lossy(&name).into_owned())
}

/// The file `name` names in `folder`: an existing one whatever its case, as Windows finds it.
fn path(lua: &Lua, folder: &str, name: &str) -> mlua::Result<PathBuf> {
    // `.` and `..`, all a name without a separator can leave the folder by.
    if name.trim_end_matches([' ', '.']).is_empty() {
        return usage(&format!(
            "Invalid filename/path (must remain inside {folder})."
        ));
    }
    let Some(dir) = lua.app_data_ref::<Root>().map(|root| root.0.join(folder)) else {
        return usage("Failed to open file for reading.");
    };
    let exact = dir.join(name);
    if exact.exists() {
        return Ok(exact);
    }
    let twin = std::fs::read_dir(&dir).ok().and_then(|entries| {
        entries
            .flatten()
            .find(|e| e.file_name().to_string_lossy().eq_ignore_ascii_case(name))
            .map(|e| e.path())
    });
    Ok(twin.unwrap_or(exact))
}

/// The file's text as Windows' text mode reads it, to its first NUL; `None` for no such file.
fn read(path: &Path) -> mlua::Result<Option<Vec<u8>>> {
    const FAILED: &str = "Failed to open file for reading.";
    match std::fs::read(path) {
        Ok(data) => {
            let end = data
                .iter()
                .position(|b| matches!(b, 0 | 0x1a))
                .unwrap_or(data.len());
            let mut text = Vec::with_capacity(end);
            for (i, b) in data[..end].iter().enumerate() {
                if *b != b'\r' || data.get(i + 1) != Some(&b'\n') {
                    text.push(*b);
                }
            }
            Ok(Some(text))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(_) => usage(FAILED),
    }
}

/// Text mode ends each line with `\r\n`.
fn windows_lines(content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len());
    for b in content {
        if *b == b'\n' {
            out.push(b'\r');
        }
        out.push(*b);
    }
    out
}

fn write(lua: &Lua, folder: &str, name: &str, mode: u8, content: &[u8]) -> mlua::Result<()> {
    if let Some(root) = lua.app_data_ref::<Root>() {
        if std::fs::create_dir_all(root.0.join(folder)).is_err() {
            return usage("Failed to create output directory.");
        }
    }
    let path = path(lua, folder, name)?;
    let content = match mode {
        b'b' => content.to_vec(),
        b'w' | b'a' => windows_lines(content),
        _ => return usage("WriteCustomFile: mode must be 'w', 'b', or 'a'"),
    };
    if mode == b'a' {
        let file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&path);
        let Ok(mut file) = file else {
            return usage("Failed to open file for writing.");
        };
        return file
            .write_all(&content)
            .or_else(|_| usage("Failed to write file."));
    }
    // A file beside it takes its place whole, so a crash leaves the old one.
    let mut temp = path.clone().into_os_string();
    temp.push(".tmp");
    if std::fs::write(&temp, &content).is_err() {
        let _ = std::fs::remove_file(&temp);
        return usage("Failed to write temp file.");
    }
    if std::fs::rename(&temp, &path).is_err() {
        let _ = std::fs::remove_file(&temp);
        return usage("Failed to rename temp file to destination.");
    }
    Ok(())
}

pub(crate) fn install(lua: &Lua) -> mlua::Result<()> {
    let globals = lua.globals();
    globals.set(
        "WriteCustomFile",
        lua.create_function(|lua, args: mlua::Variadic<Value>| {
            const USAGE: &str = "Usage: WriteCustomFile(filename, content, [mode])";
            let (Some(name), Some(content), true) = (args.first(), args.get(1), args.len() <= 3)
            else {
                return usage(USAGE);
            };
            bytes(lua, content, USAGE)?;
            let name = file_name(lua, name, USAGE)?;
            let content = bytes(lua, content, USAGE)?;
            let mode = match args.get(2) {
                None => b'w',
                Some(mode) => match bytes(lua, mode, USAGE)?.as_slice() {
                    [mode] => *mode,
                    _ => return usage("WriteCustomFile: mode must be 'w', 'b', or 'a'"),
                },
            };
            write(lua, CUSTOM, &name, mode, &content)
        })?,
    )?;
    globals.set(
        "ReadCustomFile",
        lua.create_function(|lua, name: Value| {
            let name = file_name(lua, &name, "Usage: ReadCustomFile(filename)")?;
            let text = read(&path(lua, CUSTOM, &name)?)?;
            text.map(|text| lua.create_string(text)).transpose()
        })?,
    )?;
    globals.set(
        "CustomFileExists",
        lua.create_function(|lua, name: Value| {
            let name = file_name(lua, &name, "Usage: CustomFileExists(filename)")?;
            Ok(path(lua, CUSTOM, &name)?.is_file())
        })?,
    )?;
    globals.set(
        "ImportFile",
        lua.create_function(|lua, name: Value| {
            let name = file_name(lua, &name, "Usage: ImportFile(filename)")?;
            let text = read(&path(lua, IMPORTS, &format!("{name}.txt"))?)?;
            text.map(|text| lua.create_string(text)).transpose()
        })?,
    )?;
    globals.set(
        "ExportFile",
        lua.create_function(|lua, args: mlua::Variadic<Value>| {
            const USAGE: &str = "Usage: ExportFile(filename, text)";
            let [name, content] = args.as_slice() else {
                return usage(USAGE);
            };
            let content = bytes(lua, content, USAGE)?;
            let name = file_name(lua, name, USAGE)?;
            write(lua, IMPORTS, &format!("{name}.txt"), b'w', &content)
        })?,
    )?;
    globals.set(
        "ExecuteCustomLuaFile",
        lua.create_function(|lua, name: Value| {
            let name = file_name(lua, &name, "Usage: ExecuteCustomLuaFile(filename)")?;
            let is_lua = name
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("lua"));
            if !is_lua {
                return usage("ExecuteCustomLuaFile: filename must end with .lua");
            }
            // The engine's `FrameScript_ExecuteFile`: a missing file runs nothing, and an error
            // goes to the error handler rather than the caller.
            let Ok(chunk) = std::fs::read(path(lua, CUSTOM, &name)?) else {
                return Ok(());
            };
            let ran = lua
                .load(chunk)
                .set_name(format!("@{CUSTOM}\\{name}"))
                .into_function()
                .and_then(|f| f.call::<()>(()));
            if let Err(e) = ran {
                pfui_host::report_error(lua, e.to_string());
            }
            Ok(())
        })?,
    )?;
    // Nampower starts a walk of the item cache here and then does nothing with it
    // (`item_scripts.cpp`).
    globals.set("StartItemExport", lua.create_function(|_, ()| Ok(()))?)
}

#[cfg(test)]
#[path = "nampower_files_tests.rs"]
mod tests;
