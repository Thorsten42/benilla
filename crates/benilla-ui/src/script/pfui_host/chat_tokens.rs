//! The `%` codes in sent chat, brought to 4.3.4's set: `%f` / `%F` is the focus's name (or
//! `FOCUS_TOKEN_NOT_FOUND`), and a named unit that carries a raid marker gets `{rtN}` in front of
//! its name, the focus's and the target's (`%t`, `%n`) alike. The rewrite runs ahead of the stock
//! token pass, which still puts the target's name: a code pair stays together and any other `%`
//! consumes only itself, as that pass reads them.
//!
//! Follows ClassicAPI's `chat/ChatTokens.cpp`.

use mlua::Lua;

fn is_focus_code(c: Option<&u8>) -> bool {
    matches!(c, Some(b'f' | b'F'))
}

fn is_target_code(c: Option<&u8>) -> bool {
    matches!(c, Some(b't' | b'T' | b'n' | b'N'))
}

/// `text` with the layer's codes written out, or `None` when the layer is off or no code needs
/// it: any `%f`, or a `%t` / `%n` while the target is marked and named. `name_of` is a unit's
/// name as the `%t` case finds the target's: the unit object's, else the name cache's.
pub fn rewrite(
    lua: &Lua,
    text: &str,
    target: u64,
    name_of: impl Fn(u64) -> Option<String>,
) -> Option<String> {
    if !super::xml::active(lua) {
        return None;
    }
    let mark_of = |guid: u64| super::units::focus::state(lua, guid).map_or(0, |s| s.raid_target);
    let named = |guid: u64| (guid != 0).then(|| name_of(guid)).flatten();
    let target_prefix = mark_of(target) != 0 && named(target).is_some();
    let b = text.as_bytes();
    let needed = (0..b.len()).any(|i| {
        b[i] == b'%'
            && (is_focus_code(b.get(i + 1)) || (target_prefix && is_target_code(b.get(i + 1))))
    });
    if !needed {
        return None;
    }
    let marker = |out: &mut Vec<u8>, guid: u64| {
        let mark = mark_of(guid);
        if mark != 0 {
            out.extend_from_slice(format!("{{rt{mark}}}").as_bytes());
        }
    };
    let mut out = Vec::with_capacity(b.len() + 16);
    let mut i = 0;
    while i < b.len() {
        if b[i] != b'%' {
            out.push(b[i]);
            i += 1;
        } else if is_focus_code(b.get(i + 1)) {
            let focus = super::units::focus_guid(lua).unwrap_or(0);
            match named(focus) {
                Some(name) => {
                    marker(&mut out, focus);
                    out.extend_from_slice(name.as_bytes());
                }
                None => {
                    let text: Option<String> =
                        lua.globals().get("FOCUS_TOKEN_NOT_FOUND").ok().flatten();
                    out.extend_from_slice(text.unwrap_or_default().as_bytes());
                }
            }
            i += 2;
        } else if is_target_code(b.get(i + 1)) {
            if target_prefix {
                marker(&mut out, target);
            }
            out.extend_from_slice(&b[i..i + 2]);
            i += 2;
        } else {
            out.push(b'%');
            i += 1;
        }
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}
