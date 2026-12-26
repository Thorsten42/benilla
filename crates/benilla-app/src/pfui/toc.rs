//! The TOC conventions a ClassicAPI client reads for every addon: the flavor TOC and bindings files
//! (`<Name>_Turtle.toc` on a Turtle client, then `<Name>_ClassicAPI.toc`, over the plain one), the
//! TOC rewrite ([`rebuild`]: per-line load conditions and path variables, an `## Interface:` list
//! read as one value, `## AlwaysUpToDate`), what it records ([`TocInfo`]: the load gate,
//! `## LoadManagers`, `## OnlyBetaAndPTR`), and `## LoadSavedVariablesFirst`; and which loose
//! `Blizzard*` folders stay ([`keep_loose_blizzard`]).
//!
//! Follows ClassicAPI's `addons/{FlavorToc,TocRewrite,LoadGate,LoadManagers,SavedVarsFirst,
//! LooseBlizzard}.cpp`.

use benilla_ui::toc::Toc;
use std::path::Path;

/// The flavor suffixes in the order they win.
fn flavors() -> &'static [&'static str] {
    if cfg!(feature = "pfui-turtle") {
        &["_Turtle", "_ClassicAPI"]
    } else {
        &["_ClassicAPI"]
    }
}

fn find_file(dir: &Path, want: &str) -> Option<std::path::PathBuf> {
    std::fs::read_dir(dir).ok()?.flatten().find_map(|entry| {
        let name = entry.file_name();
        name.to_str()
            .is_some_and(|f| f.eq_ignore_ascii_case(want))
            .then(|| entry.path())
    })
}

/// The flavor TOC of addon `name` in `dir`, which wins over a plain `<Name>.toc` and makes the
/// folder an addon without one.
pub(crate) fn manifest(dir: &Path, name: &str) -> Option<String> {
    flavors().iter().find_map(|flavor| {
        let path = find_file(dir, &format!("{name}{flavor}.toc"))?;
        let bytes = std::fs::read(path).ok()?;
        Some(benilla_ui::source::decode(&bytes).into_owned())
    })
}

/// The bindings file an addon loads: a flavor one, else `Bindings.xml`, as `exists` finds them.
pub(crate) fn bindings(prefix: &str, exists: impl Fn(&str) -> bool) -> Option<String> {
    flavors()
        .iter()
        .map(|flavor| benilla_ui::loader::join_ref(prefix, &format!("Bindings{flavor}.xml")))
        .find(|path| exists(path))
}

/// The version the gate compares: the TOC's one value after [`rebuild`] (`PickInterface`: the
/// client's when a list holds it, else the largest below it, else 0).
pub(crate) fn interface(toc: &Toc) -> u32 {
    let client = benilla_ui::script::addon_gate::CLIENT_INTERFACE;
    let versions = toc.interface_versions();
    if versions.contains(&client) {
        return client;
    }
    versions
        .into_iter()
        .filter(|v| *v < client)
        .max()
        .unwrap_or(0)
}

/// Whether the addon's saved variables load before its files: any true
/// `## LoadSavedVariablesFirst:` line (`Toc::AnyTrue`).
pub(crate) fn saved_variables_first(toc: &Toc) -> bool {
    any_true(toc, "LoadSavedVariablesFirst")
}

/// Whether other addons may read this one's private table: any true
/// `## AllowAddOnTableAccess:` line (`addons/LocalTable.cpp`, `Toc::AnyTrue`).
pub(crate) fn table_access(toc: &Toc) -> bool {
    any_true(toc, "AllowAddOnTableAccess")
}

/// `Toc::AnyTrue`: any `## <key>:` line whose value is true.
fn any_true(toc: &Toc, key: &str) -> bool {
    toc.directives.iter().any(|d| {
        d.raw()
            .split_once(':')
            .is_some_and(|(k, value)| k.trim().eq_ignore_ascii_case(key) && truthy(value.trim()))
    })
}

/// The client's text locale code (`GetLocale()`), which `[TextLocale]` and
/// `[AllowLoadTextLocale]` read.
pub(crate) fn locale(script: &benilla_ui::script::UiScript) -> String {
    benilla_ui::script::pfui_host::own_globals::call(script.lua(), "GetLocale", ())
        .unwrap_or_else(|_| "enUS".to_string())
}

/// A file line of `addon`'s TOC as it loads here ([`process_line`] in an addon load): `None` when
/// a condition drops it (or the ClassicAPI addon's skip list does), else the path with its
/// variables expanded.
pub(crate) fn file_line(addon: &str, line: &str, locale: &str) -> Option<String> {
    let path = process_line(line, true, locale)?;
    (!path.is_empty() && !benilla_pfui::skipped_file(addon, &path)).then_some(path)
}

/// What [`rebuild`] recorded, read back from a parsed TOC's metadata lines.
pub(crate) fn toc_info(toc: &Toc) -> TocInfo {
    let client = benilla_ui::script::addon_gate::CLIENT_INTERFACE;
    let mut info = TocInfo {
        allow_load: ALLOW_LOAD_GAME,
        ..TocInfo::default()
    };
    for directive in &toc.directives {
        // The parser keeps a line without its `##`.
        let mut line = format!("## {}", directive.raw());
        process_metadata(&mut line, &mut info, client);
    }
    info
}

/// `LoadGate::ReasonFor`: the reason a real load of an addon with this TOC is refused.
pub(crate) fn load_gate(toc: &Toc) -> Option<&'static str> {
    let info = toc_info(toc);
    if info.allow_load & ALLOW_LOAD_GAME == 0 {
        Some(benilla_ui::script::WRONG_ACTIVE_INTERFACE)
    } else if info.game_types != 0 && info.game_types & client_game_types() == 0 {
        Some(benilla_ui::script::WRONG_GAME_TYPE)
    } else {
        None
    }
}

/// ClassicAPI's game-type names (3.80.2's `FUN_141728630`) and its own `turtle`.
const GAME_TYPES: &[(&str, u32)] = &[
    ("mainline", 0x1),
    ("standard", 0x2),
    ("plunderstorm", 0x4),
    ("classic", GAME_TYPE_CLASSIC),
    ("vanilla", GAME_TYPE_VANILLA),
    ("tbc", 0x20),
    ("wrath", 0x40),
    ("cata", 0x80),
    ("mists", 0x100),
    ("wowhack", 0x200),
    ("turtle", GAME_TYPE_TURTLE),
];
const GAME_TYPE_CLASSIC: u32 = 0x8;
const GAME_TYPE_VANILLA: u32 = 0x10;
const GAME_TYPE_TURTLE: u32 = 0x10000;

const ALLOW_LOAD_GLUE: u32 = 1;
const ALLOW_LOAD_GAME: u32 = 2;

/// The items of a space- or comma-separated list.
fn items(list: &str) -> impl Iterator<Item = &str> {
    list.split([' ', ',']).filter(|item| !item.is_empty())
}

/// `GameTypeMask`: the bits of the names a list holds, case aside; an unknown name adds none.
pub(crate) fn game_type_mask(list: &str) -> u32 {
    items(list)
        .flat_map(|item| {
            GAME_TYPES
                .iter()
                .filter(move |(name, _)| name.eq_ignore_ascii_case(item))
                .map(|(_, bit)| *bit)
        })
        .fold(0, |mask, bit| mask | bit)
}

/// `ClientGameTypes`: classic and vanilla, and turtle on a Turtle client.
pub(crate) fn client_game_types() -> u32 {
    GAME_TYPE_CLASSIC
        | GAME_TYPE_VANILLA
        | if cfg!(feature = "pfui-turtle") {
            GAME_TYPE_TURTLE
        } else {
            0
        }
}

/// `AllowLoadValue`: one word, case aside.
fn allow_load_value(word: &str) -> u32 {
    if word.eq_ignore_ascii_case("glue") {
        ALLOW_LOAD_GLUE
    } else if word.eq_ignore_ascii_case("game") {
        ALLOW_LOAD_GAME
    } else if word.eq_ignore_ascii_case("both") {
        ALLOW_LOAD_GLUE | ALLOW_LOAD_GAME
    } else {
        0
    }
}

/// `Toc::Truthy`.
fn truthy(value: &str) -> bool {
    match value.bytes().next() {
        None | Some(b'0' | b'F' | b'f' | b'N' | b'n') => false,
        Some(b'1'..=b'9' | b'T' | b't' | b'Y' | b'y') => true,
        _ => value.eq_ignore_ascii_case("on") || value.eq_ignore_ascii_case("enabled"),
    }
}

fn is_space(c: char) -> bool {
    c == ' ' || ('\t'..='\r').contains(&c)
}

/// `ProcessLine`: a line's `[...]` tokens. A variable with no arguments is replaced; a known
/// condition is dropped from the text when it passes and drops the whole line (`None`) when it
/// fails; anything else, and an unclosed `[`, stays as text. Token names match case and all.
pub(crate) fn process_line(line: &str, in_addon_load: bool, locale: &str) -> Option<String> {
    let line = line.trim_matches(is_space);
    let mut out = String::new();
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find(']') else {
            out.push_str(&rest[open..]);
            rest = "";
            break;
        };
        let inner = &after[..close];
        let head = inner.find([' ', '\t']).unwrap_or(inner.len());
        let (name, args) = (&inner[..head], inner[head..].trim_matches(is_space));
        let variable = match name {
            "Family" => Some("Classic"),
            "Game" => Some("Vanilla"),
            "TextLocale" => Some(locale),
            _ => None,
        };
        let pass = match name {
            "AllowLoadGameType" => {
                let mask = game_type_mask(args);
                Some(mask == 0 || mask & client_game_types() != 0)
            }
            "ExcludeLoadGameType" => {
                let mask = game_type_mask(args);
                Some(mask == 0 || mask & client_game_types() == 0)
            }
            "AllowLoadTextLocale" => Some(items(args).any(|i| i.eq_ignore_ascii_case(locale))),
            "AllowLoad" => Some(allow_load_value(args) & ALLOW_LOAD_GAME != 0),
            "AllowLoadEnvironment" => {
                Some(in_addon_load && items(args).any(|i| i.eq_ignore_ascii_case("Global")))
            }
            "LoadIntoEnvironment" => Some(true),
            _ => None,
        };
        match (variable, pass) {
            (Some(value), _) if args.is_empty() => out.push_str(value),
            (None, Some(false)) => return None,
            (None, Some(true)) => {}
            _ => out.push_str(&rest[open..open + 1 + close + 1]),
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    Some(out.trim_matches(is_space).to_string())
}

/// What a TOC says about its own loading, beyond the lines 1.12's parser stores.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TocInfo {
    /// `## AllowLoadGameType:` lines, OR'ed.
    pub(crate) game_types: u32,
    /// The last `## AllowLoad:` line; game when none.
    pub(crate) allow_load: u32,
    /// `## LoadManagers:` lines, appended.
    pub(crate) managers: Vec<String>,
    /// The last `## OnlyBetaAndPTR:` line.
    pub(crate) only_beta_and_ptr: bool,
}

/// `## <key>:` at the start of a processed metadata line: its trimmed value and the length up to
/// the colon's end.
fn metadata_value<'a>(line: &'a str, key: &str) -> Option<(&'a str, usize)> {
    let p = 2 + line[2..].len() - line[2..].trim_start_matches([' ', '\t']).len();
    let tail = line.get(p..)?;
    let (head, value) = (tail.get(..key.len())?, tail.get(key.len()..)?);
    if !head.eq_ignore_ascii_case(key) || !value.starts_with(':') {
        return None;
    }
    Some((value[1..].trim_matches(is_space), p + key.len() + 1))
}

/// `PickInterface`: the client version when an entry equals it, else the largest entry below it,
/// else 0.
pub(crate) fn pick_interface(value: &str, client: u32) -> u32 {
    let mut best = None::<u32>;
    for item in items(value) {
        let item = item.trim_start_matches(is_space);
        let (negative, digits) = match item.as_bytes().first() {
            Some(b'-') => (true, &item[1..]),
            Some(b'+') => (false, &item[1..]),
            _ => (false, item),
        };
        let magnitude = digits
            .bytes()
            .take_while(u8::is_ascii_digit)
            .fold(0u64, |n, d| (n * 10 + u64::from(d - b'0')).min(0xFFFF_FFFF))
            as u32;
        let entry = if negative {
            0u32.wrapping_sub(magnitude)
        } else {
            magnitude
        };
        if entry == client {
            return client;
        }
        if entry < client && best.is_none_or(|b| entry > b) {
            best = Some(entry);
        }
    }
    best.unwrap_or(0)
}

/// `ProcessMetadata`.
fn process_metadata(line: &mut String, info: &mut TocInfo, client: u32) {
    if let Some((value, _)) = metadata_value(line, "AlwaysUpToDate") {
        if truthy(value) {
            *line = format!("## Interface: {client}");
        }
    } else if let Some((value, _)) = metadata_value(line, "OnlyBetaAndPTR") {
        info.only_beta_and_ptr = truthy(value);
    } else if let Some((value, _)) = metadata_value(line, "LoadManagers") {
        info.managers.extend(items(value).map(str::to_owned));
    } else if let Some((value, prefix)) = metadata_value(line, "Interface") {
        let picked = pick_interface(value, client).to_string();
        if value != picked {
            line.truncate(prefix);
            line.push(' ');
            line.push_str(&picked);
        }
    } else if let Some((value, _)) = metadata_value(line, "AllowLoadGameType") {
        info.game_types |= game_type_mask(value);
    } else if let Some((value, _)) = metadata_value(line, "AllowLoad") {
        info.allow_load = allow_load_value(value);
    }
}

/// `RebuildToc`: every line through [`process_line`] (a `##` line outside an addon load), a
/// dropped line kept as a comment, the metadata through [`process_metadata`].
pub(crate) fn rebuild(text: &str, locale: &str) -> (String, TocInfo) {
    let client = benilla_ui::script::addon_gate::CLIENT_INTERFACE;
    let mut info = TocInfo {
        allow_load: ALLOW_LOAD_GAME,
        ..TocInfo::default()
    };
    let mut out = String::with_capacity(text.len() + 32);
    // The UTF-8 BOM is kept ahead of the first line, which is read without it.
    let text = match text.strip_prefix('\u{feff}') {
        Some(rest) => {
            out.push('\u{feff}');
            rest
        }
        None => text,
    };
    for line in text.split_inclusive('\n') {
        let body = line.trim_end_matches(['\r', '\n']);
        let ending = &line[body.len()..];
        let start = body.trim_start_matches(is_space);
        let metadata = body.starts_with("##");
        if !metadata && (start.is_empty() || start.starts_with('#')) {
            out.push_str(body);
        } else {
            match process_line(body, !metadata, locale) {
                None => {
                    out.push_str("# ");
                    out.push_str(body);
                }
                Some(mut processed) => {
                    if metadata {
                        process_metadata(&mut processed, &mut info, client);
                    }
                    out.push_str(&processed);
                }
            }
        }
        out.push_str(ending);
    }
    (out, info)
}

/// [`rebuild`] for the TOC of the addon `name`. A client addon, a `Blizzard*` one, that does not
/// name this client's version gets it as its last line, which wins: only a user's addon is held to
/// the version, and a newer client's own addons name none.
pub(crate) fn rebuild_addon(name: &str, text: &str, locale: &str) -> (String, TocInfo) {
    let (mut out, info) = rebuild(text, locale);
    let client = benilla_ui::script::addon_gate::CLIENT_INTERFACE;
    let own = name
        .get(..8)
        .is_some_and(|p| p.eq_ignore_ascii_case("blizzard"));
    if own && Toc::parse(&out).interface_version() != client {
        out.push_str(&format!("\r\n## Interface: {client}\r\n"));
    }
    (out, info)
}

/// `LooseBlizzard`: of the `Blizzard*` folders under the AddOns folder `root` that hold their own
/// TOC, the ones the archives do not hold (`archived`, asked for the TOC's path) stay in place and
/// register like any addon.
pub(crate) fn keep_loose_blizzard(root: &Path, archived: impl Fn(&str) -> bool) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    benilla_assets::keep_loose_addons(entries.flatten().filter_map(|entry| {
        let name = entry.file_name().to_str()?.to_string();
        (benilla_assets::is_blizzard_folder(&entry.path(), &name)
            && !archived(&format!("Interface/AddOns/{name}/{name}.toc")))
        .then_some(name)
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_client_addon_gets_the_clients_version_last() {
        let (out, _) = rebuild_addon("Blizzard_New", "## Title: New\nnew.lua", "enUS");
        assert_eq!(out, "## Title: New\nnew.lua\r\n## Interface: 11200\r\n");
        assert_eq!(interface(&Toc::parse(&out)), 11200);
        let own = "## Interface: 11200\nold.lua\n";
        assert_eq!(rebuild_addon("blizzard_old", own, "enUS").0, own);
        assert_eq!(rebuild_addon("Mine", "mine.lua\n", "enUS").0, "mine.lua\n");
    }

    #[test]
    fn file_lines_keep_what_passes_and_expand_the_variables() {
        let line = |l| file_line("A", l, "deDE");
        assert_eq!(line("Plain.lua").as_deref(), Some("Plain.lua"));
        assert_eq!(
            line("Vanilla.lua   [AllowLoadGameType vanilla]").as_deref(),
            Some("Vanilla.lua")
        );
        assert_eq!(line("Mainline.lua [AllowLoadGameType mainline]"), None);
        assert_eq!(
            line("Loc\\deDE.lua [AllowLoadTextLocale deDE, frFR]").as_deref(),
            Some("Loc\\deDE.lua")
        );
        assert_eq!(line("Loc\\enUS.lua [AllowLoadTextLocale enUS]"), None);
        assert_eq!(line("Glue.lua [AllowLoad glue]"), None);
        assert_eq!(line("All.lua [ExcludeLoadGameType vanilla]"), None);
        assert_eq!(
            line("Retail.lua [ExcludeLoadGameType mainline]").as_deref(),
            Some("Retail.lua")
        );
        let turtle = cfg!(feature = "pfui-turtle");
        assert_eq!(
            line("Search.xml [ExcludeLoadGameType turtle]").is_none(),
            turtle
        );
        assert_eq!(
            line("Turtle.lua [AllowLoadGameType turtle]").is_some(),
            turtle
        );
        assert_eq!(
            line("Odd.lua [SomethingElse]").as_deref(),
            Some("Odd.lua [SomethingElse]"),
            "an unknown token stays as text"
        );
        assert_eq!(
            line("Low.lua [family]").as_deref(),
            Some("Low.lua [family]")
        );
        assert_eq!(line("A[Game x].lua").as_deref(), Some("A[Game x].lua"));
        assert_eq!(line("Open[Game.lua").as_deref(), Some("Open[Game.lua"));
        assert_eq!(
            line("Any.lua [AllowLoadGameType]").as_deref(),
            Some("Any.lua"),
            "an empty list passes"
        );
        assert_eq!(
            line("Classic.lua [AllowLoadGameType classic]").as_deref(),
            Some("Classic.lua")
        );
        assert_eq!(
            line("Both.lua [AllowLoad both]").as_deref(),
            Some("Both.lua")
        );
        assert_eq!(
            line("G.lua [AllowLoadEnvironment Global] [LoadIntoEnvironment Glue]").as_deref(),
            Some("G.lua")
        );
        assert_eq!(line("H.lua [AllowLoadEnvironment Glue]"), None);
        assert_eq!(
            line("[Family]\\[Game]\\Init.lua").as_deref(),
            Some("Classic\\Vanilla\\Init.lua")
        );
        assert_eq!(
            line("Localization\\[TextLocale].lua").as_deref(),
            Some("Localization\\deDE.lua")
        );
        assert_eq!(
            file_line("!!!ClassicAPI", "Util\\TradeSkillLink.lua", "enUS").as_deref(),
            Some("Util\\TradeSkillLink.lua")
        );
    }

    /// `RebuildToc`: a failing line becomes a comment, a `##` line takes its conditions with no
    /// addon load, the `## Interface:` list one value, a true `## AlwaysUpToDate` the client's,
    /// and the gate's lines are recorded.
    #[test]
    fn the_rewrite_keeps_the_dlls_toc_rules() {
        let text = "\u{feff}## Interface: 120000, 11300, 11100, 10900\r\n\
                    ## Title: A [AllowLoadEnvironment Global]\r\n\
                    ## AllowLoadGameType: mainline, wrath\r\n\
                    ## LoadManagers: Manager, Other\r\n\
                    Core.lua\r\n\
                    Retail.lua [AllowLoadGameType mainline]\r\n\
                    \r\n\
                    # comment [AllowLoad glue]\r\n";
        let (out, info) = rebuild(text, "enUS");
        assert_eq!(
            out,
            "\u{feff}## Interface: 11100\r\n\
             # ## Title: A [AllowLoadEnvironment Global]\r\n\
             ## AllowLoadGameType: mainline, wrath\r\n\
             ## LoadManagers: Manager, Other\r\n\
             Core.lua\r\n\
             # Retail.lua [AllowLoadGameType mainline]\r\n\
             \r\n\
             # comment [AllowLoad glue]\r\n"
        );
        assert_eq!(info.game_types, 0x1 | 0x40);
        assert_eq!(info.managers, ["Manager", "Other"]);
        let toc = Toc::parse(&out);
        assert_eq!(toc_info(&toc), info);
        assert_eq!(load_gate(&toc), Some(benilla_ui::script::WRONG_GAME_TYPE));
        assert_eq!(interface(&toc), 11100);
        let (up, info) = rebuild(
            "## AlwaysUpToDate: yes\n## AllowLoad: glue\n## OnlyBetaAndPTR: 1\n",
            "enUS",
        );
        assert_eq!(
            up,
            "## Interface: 11200\n## AllowLoad: glue\n## OnlyBetaAndPTR: 1\n"
        );
        assert!(info.only_beta_and_ptr);
        assert_eq!(
            load_gate(&Toc::parse(&up)),
            Some(benilla_ui::script::WRONG_ACTIVE_INTERFACE)
        );
        assert_eq!(pick_interface("-5, 0", 11200), 0);
        assert_eq!(pick_interface("11200x", 11200), 11200);
    }

    #[test]
    fn saved_variables_first_reads_its_directive() {
        assert!(saved_variables_first(&Toc::parse(
            "## SavedVariables: DB\n## LoadSavedVariablesFirst: 1\n"
        )));
        assert!(saved_variables_first(&Toc::parse(
            "## LoadSavedVariablesFirst: true\n"
        )));
        assert!(!saved_variables_first(&Toc::parse(
            "## SavedVariables: DB\n"
        )));
    }

    #[test]
    fn an_interface_list_passes_with_this_clients_version_anywhere() {
        let toc = Toc::parse("## Interface: 120100, 50504, 11200\n");
        assert_eq!(interface(&toc), 11200);
        // `PickInterface`: the largest entry below the client's, never one above it.
        let old = Toc::parse("## Interface: 20504, 11100\n");
        assert_eq!(interface(&old), 11100);
    }
}
