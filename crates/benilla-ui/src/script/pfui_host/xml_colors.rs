//! A colour element that names a colour of the global table: `<Color color="BLACK_FONT_COLOR"
//! a="0.5"/>`. The engine's reader knows `r`, `g`, `b` and `a` alone, so the name is written out as
//! those before the document loads.
//!
//! Follows ClassicAPI's `xml/Color.cpp`.

use crate::framexml::{Element, ParsedDocument, TopLevel};
use mlua::{Lua, Table};
use std::collections::HashMap;

/// The colours by upper-cased name, as alpha, red, green and blue.
struct NamedColors(HashMap<String, [u8; 4]>);

/// Takes the global colour table, rows of a name and its `AARRGGBB`; a name's first row counts.
pub fn set(lua: &Lua, rows: &Table) -> mlua::Result<()> {
    let mut colors = HashMap::new();
    for row in rows.sequence_values::<Table>() {
        let row = row?;
        let (name, argb): (String, String) = (row.get(1)?, row.get(2)?);
        if let Ok(argb) = u32::from_str_radix(&argb, 16) {
            colors
                .entry(name.to_ascii_uppercase())
                .or_insert(argb.to_be_bytes());
        }
    }
    lua.set_app_data(NamedColors(colors));
    Ok(())
}

/// The document with its named colours written out, `None` when it names none: every colour the
/// loaders read is an element whose tag ends in "Color". A name takes the place of `r`, `g` and
/// `b`, and of `a` where the element sets none; one the table lacks keeps what the element says.
pub(crate) fn resolve(lua: &Lua, doc: &ParsedDocument) -> Option<ParsedDocument> {
    let colors = &lua.app_data_ref::<NamedColors>()?.0;
    let named = |item: &TopLevel| match item {
        TopLevel::Font(el) | TopLevel::Template(el) | TopLevel::Instance(el) => {
            names_any(colors, el)
        }
        TopLevel::Include(_) | TopLevel::Script(_) => false,
    };
    if !doc.items.iter().any(named) {
        return None;
    }
    let mut doc = doc.clone();
    for item in &mut doc.items {
        if let TopLevel::Font(el) | TopLevel::Template(el) | TopLevel::Instance(el) = item {
            write_out(colors, el);
        }
    }
    Some(doc)
}

fn named(colors: &HashMap<String, [u8; 4]>, el: &Element) -> Option<[u8; 4]> {
    let tag = el.tag.as_bytes();
    let color = tag.len() >= 5 && tag[tag.len() - 5..].eq_ignore_ascii_case(b"color");
    let name = el.attr("color").filter(|_| color)?;
    colors.get(&name.to_ascii_uppercase()).copied()
}

fn names_any(colors: &HashMap<String, [u8; 4]>, el: &Element) -> bool {
    named(colors, el).is_some() || el.children.iter().any(|child| names_any(colors, child))
}

fn write_out(colors: &HashMap<String, [u8; 4]>, el: &mut Element) {
    if let Some([a, r, g, b]) = named(colors, el) {
        let fraction = |byte: u8| (f64::from(byte) / 255.0).to_string();
        for (key, byte) in [("r", r), ("g", g), ("b", b)] {
            el.set_attr(key, fraction(byte));
        }
        if el.attr("a").is_none_or(str::is_empty) {
            el.set_attr("a", fraction(a));
        }
    }
    for child in &mut el.children {
        write_out(colors, child);
    }
}
