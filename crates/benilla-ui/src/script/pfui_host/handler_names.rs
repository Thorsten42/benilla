//! An XML handler's body with its arguments by name (`luasyntax/Transpile.cpp`, "XML handler
//! implicit parameters"). 1.12 compiles a body as a chunk that reads `this`, `event` and
//! `arg1..argN`. One written for a later client reads `self` and its script's own names, as in
//! `<OnUpdate>self.left = self.left - elapsed</OnUpdate>`, and is compiled as a function with
//! those parameters. [`written_for_names`] tells the two apart by what the body reads, so a 1.12
//! body keeps its globals and none of them is shadowed.
//!
//! Follows ClassicAPI's `luasyntax/Transpile.cpp` (`HandlerParamsFor`, `ScanHandlerNames`).

use mlua::benilla_lua::lex::{Lexer, Tok};
use mlua::{Function, Lua};

use crate::framexml::Element;

/// The names after `self`, for the scripts that have any (`kScriptParams`).
const NAMES: [(&str, &[&str]); 32] = [
    ("OnUpdate", &["elapsed"]),
    ("OnEvent", &["event"]),
    ("OnClick", &["button", "down"]),
    ("PreClick", &["button", "down"]),
    ("PostClick", &["button", "down"]),
    ("OnDoubleClick", &["button"]),
    ("OnMouseDown", &["button"]),
    ("OnMouseUp", &["button"]),
    ("OnMouseWheel", &["delta"]),
    ("OnEnter", &["motion"]),
    ("OnLeave", &["motion"]),
    ("OnDragStart", &["button"]),
    ("OnSizeChanged", &["w", "h"]),
    ("OnValueChanged", &["value"]),
    ("OnMinMaxChanged", &["min", "max"]),
    ("OnTextChanged", &["userInput"]),
    ("OnChar", &["text"]),
    ("OnKeyDown", &["key"]),
    ("OnKeyUp", &["key"]),
    ("OnHyperlinkClick", &["link", "text", "button"]),
    ("OnHyperlinkEnter", &["link", "text"]),
    ("OnHyperlinkLeave", &["link", "text"]),
    ("OnVerticalScroll", &["offset"]),
    ("OnHorizontalScroll", &["offset"]),
    ("OnScrollRangeChanged", &["xrange", "yrange"]),
    ("OnCursorChanged", &["x", "y", "w", "h"]),
    ("OnAttributeChanged", &["name", "value"]),
    ("OnColorSelect", &["r", "g", "b"]),
    ("OnInputLanguageChanged", &["language"]),
    ("OnStop", &["requested"]),
    ("OnFinished", &["requested"]),
    ("OnLoop", &["loopState"]),
];

/// The body of `handler`, an element of `owner`'s `<Scripts>`, as the function its script runs.
/// The chunk is named by the element's file and line, as `xml/ScriptChunkName.cpp` does, else by
/// the owner and the script, as the engine does.
pub(crate) fn compile(lua: &Lua, handler: &Element, owner: &str) -> mlua::Result<Function> {
    let name = match (&handler.source.file, handler.source.line) {
        (Some(file), line) if line != 0 => {
            let base = file.rsplit(['\\', '/']).next().unwrap_or(file);
            format!("*{base}:{line}_{}", handler.tag)
        }
        _ => format!("{owner}:{}", handler.tag),
    };
    let load = |body: &str| {
        lua.load(body)
            .set_name(name.as_str())
            .set_mode(mlua::ChunkMode::Text)
            .into_function()
    };
    match written_for_names(&handler.tag, &handler.body) {
        Some(body) => load(&body)?.call(()),
        None => load(&handler.body),
    }
}

/// The chunk that answers `body` as a function with `script`'s names, on the body's own lines;
/// nothing for a body 1.12's globals serve. A body is written for names when it reads `self`, has
/// a `...` expression, or reads one of its script's names and neither `this` nor an `argN`.
/// `event` says nothing: 1.12 sets a global of that name.
fn written_for_names(script: &str, body: &str) -> Option<String> {
    if !script.starts_with("On") && script != "PreClick" && script != "PostClick" {
        return None;
    }
    let names = NAMES
        .iter()
        .find(|(name, _)| *name == script)
        .map_or(&[][..], |(_, names)| names);
    let words = words(body)?;
    let reads = |wanted: &dyn Fn(&str) -> bool| {
        words
            .iter()
            .any(|w| w.tok == Tok::Name && !w.field && wanted(w.text))
    };
    let dots = Dots::of(&words);
    let own = reads(&|name| name == "self");
    let named = reads(&|name| name != "event" && names.contains(&name));
    let stock = reads(&|name| {
        name == "this"
            || name
                .strip_prefix("arg")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    });
    if !own && !dots.any && (!named || stock) {
        return None;
    }
    let mut parameters = vec!["self"];
    parameters.extend(names);
    // Only a body that reads them pays for the table of the values left over.
    if dots.body {
        parameters.push("...");
    }
    Some(format!(
        "return function({}) {body}\nend",
        parameters.join(", ")
    ))
}

/// One token of a body.
struct Word<'a> {
    tok: Tok,
    /// A name's text; empty for any other token.
    text: &'a str,
    /// Right after a `.` or a `:`, so a field's or a method's name.
    field: bool,
}

/// The body's tokens, or nothing for one that does not read as Lua.
fn words(body: &str) -> Option<Vec<Word<'_>>> {
    let mut lexer = Lexer::new(body.as_bytes(), b"", true).ok()?;
    let mut words: Vec<Word> = Vec::new();
    while lexer.cur.tok != Tok::Eof {
        let tok = lexer.cur.tok;
        let field = words
            .last()
            .is_some_and(|w| matches!(w.tok, Tok::Char(b'.' | b':')));
        let text = match tok {
            Tok::Name => std::str::from_utf8(lexer.name()).ok()?,
            _ => "",
        };
        words.push(Word { tok, text, field });
        lexer.advance().ok()?;
    }
    Some(words)
}

/// Whose arguments the body's `...` expressions are (`ScanVarargUse`).
#[derive(Default)]
struct Dots {
    /// There is a `...` outside a parameter list.
    any: bool,
    /// One, or the name `arg`, is the body's own: no function around it declares `...`.
    body: bool,
}

impl Dots {
    fn of(words: &[Word]) -> Dots {
        let mut dots = Dots::default();
        // The open blocks, innermost last: for a function's, whether it declares `...`.
        let mut open: Vec<Option<bool>> = Vec::new();
        let mut paired = true;
        let mut i = 0;
        while i < words.len() {
            let word = &words[i];
            i += 1;
            match word.tok {
                Tok::Dots => {
                    dots.any = true;
                    dots.body |= !open.contains(&Some(true));
                }
                _ if word.field => {}
                Tok::Name if word.text == "arg" => dots.body |= !open.contains(&Some(true)),
                Tok::Function => {
                    // Past the function's name and its parameters, which are nested nowhere.
                    let list = &words[i..];
                    let end = list.iter().position(|w| w.tok == Tok::Char(b')'));
                    let list = &list[..end.unwrap_or(list.len())];
                    open.push(Some(list.iter().any(|w| w.tok == Tok::Dots)));
                    i += list.len();
                }
                Tok::Do | Tok::If | Tok::Repeat => open.push(None),
                Tok::End | Tok::Until => paired &= open.pop().is_some(),
                _ => {}
            }
        }
        dots.body |= !paired || !open.is_empty();
        dots
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The function's parameters, or "1.12" for a body left as the engine compiles it.
    fn parameters(script: &str, body: &str) -> String {
        match written_for_names(script, body) {
            Some(chunk) => {
                let list = chunk.strip_prefix("return function(").unwrap();
                let (list, rest) = list.split_once(") ").unwrap();
                assert_eq!(rest, format!("{body}\nend"));
                list.to_string()
            }
            None => "1.12".to_string(),
        }
    }

    #[test]
    fn a_body_that_reads_names_gets_its_scripts() {
        for (script, body, expected) in [
            // `self`, whatever else the body reads.
            ("OnLoad", "self:Hide()", "self"),
            ("OnLoad", "Foo(this, self)", "self"),
            ("OnShow", "local f = function(self) end", "self"),
            ("OnUpdate", "Tick(self, elapsed)", "self, elapsed"),
            ("OnUpdate", "Tick(self, arg1)", "self, elapsed"),
            ("PreClick", "Do(self)", "self, button, down"),
            ("OnMadeUp", "Do(self)", "self"),
            // One of its script's names, without 1.12's.
            ("OnClick", "Do(button)", "self, button, down"),
            ("OnClick", "Do(this, button)", "1.12"),
            ("OnClick", "Do(arg1, button)", "1.12"),
            ("OnShow", "Do(button)", "1.12"),
            ("OnSizeChanged", "Do(w * h)", "self, w, h"),
            // 1.12's own `event`.
            ("OnEvent", "Foo_OnEvent(event)", "1.12"),
            ("OnEvent", "Foo_OnEvent(event, arg1)", "1.12"),
            ("OnEvent", "Foo_OnEvent(self, event)", "self, event"),
            // Fields, strings and comments are no reads.
            ("OnClick", "x.self = y.button", "1.12"),
            ("OnClick", "x:button()", "1.12"),
            ("OnClick", "x = 'self'; y = [[ self ]] -- self", "1.12"),
            ("OnClick", "x = [=[ ]] self ]=]", "1.12"),
            ("OnClick", "x = y..button", "self, button, down"),
            ("OnClick", "x = argument", "1.12"),
            // Not a script.
            ("Onload", "self:Hide()", "self"),
            ("onload", "self:Hide()", "1.12"),
            ("Script", "self:Hide()", "1.12"),
            ("OnLoad", "self:Hide(", "self"),
            ("OnLoad", "self = 'open", "1.12"),
        ] {
            assert_eq!(parameters(script, body), expected, "{script}: {body}");
        }
    }

    #[test]
    fn the_values_left_over_go_to_a_body_that_reads_them() {
        for (script, body, expected) in [
            ("OnEvent", "Foo(...)", "self, event, ..."),
            ("OnEvent", "Foo(this, ...)", "self, event, ..."),
            ("OnLoad", "Foo(self, arg)", "self, ..."),
            ("OnLoad", "Foo(self, x.arg)", "self"),
            ("OnLoad", "Foo(arg)", "1.12"),
            // Another function's own.
            ("OnLoad", "f = function(...) return ... end", "self"),
            ("OnLoad", "f = function(...) return arg.n end", "1.12"),
            (
                "OnLoad",
                "function x.y:z(a, ...) Foo(...) end Bar(self)",
                "self",
            ),
            ("OnLoad", "f = function(...) end Foo(...)", "self, ..."),
            // A function that declares none reads the one around it.
            ("OnLoad", "f = function() return ... end", "self, ..."),
            (
                "OnLoad",
                "f = function(...) if a then return function() return ... end end end",
                "self",
            ),
            // Blocks: `while` and `for` open at their `do`.
            (
                "OnLoad",
                "for i = 1, 2 do while x do repeat y() until z end end Foo(...)",
                "self, ...",
            ),
            (
                "OnLoad",
                "f = function(...) for i = 1, 2 do if x then end end Foo(...) end",
                "self",
            ),
        ] {
            assert_eq!(parameters(script, body), expected, "{script}: {body}");
        }
    }
}
