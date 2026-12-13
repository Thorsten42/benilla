//! The layer's state table (`SURFACE.tsv`): every name ClassicAPI v1.25.5 and Nampower v4.6.1
//! register, each either built, waiting for the plan session that builds it, or left out on
//! purpose with a reason Thorsten accepted (2026-12-10). The test asks a freshly installed VM for
//! every name, so a name built without its row turning `built`, or a row that claims more than
//! the VM answers, fails here. Regenerate the table with the plan's `tools/inventory/surface.py`.

use std::collections::BTreeSet;

use benilla_ui::script::UiScript;

const SURFACE: &str = include_str!("../SURFACE.tsv");

/// The names left out, by the key their rows carry (`out:<key>`), with the reason.
const OUT_ON_PURPOSE: &[(&str, &str)] = &[
    (
        "debug",
        "the DLL's own debug helpers (`_classicapi_*`, `debug/`) inspect the DLL's memory",
    ),
    (
        "console",
        "the DLL's console shell (`console/`) drives the DLL's own console window",
    ),
    (
        "tts",
        "text to speech (`C_VoiceChat` speech): this client has no speech engine",
    ),
    (
        "bnet",
        "Battle.net and Club: no such service behind a 1.12 server",
    ),
    (
        "password",
        "saved accounts and Nampower's password functions store or handle a password",
    ),
];

/// The plan's sessions (`FINAL.md`) a name may wait for.
const SESSIONS: &[&str] = &[
    "B1", "B5", "C1", "C2", "C3", "D1", "D2", "D3", "D4", "D5", "D6", "D7", "D8", "D9", "D10",
    "D11", "E1", "E2", "E3", "E4", "E5", "E6", "E7", "E8", "F1", "F2", "F3", "F4",
];

struct Row<'a> {
    kind: &'a str,
    name: &'a str,
    state: &'a str,
}

impl Row<'_> {
    fn built(&self) -> bool {
        self.state == "built"
    }
}

fn rows() -> Vec<Row<'static>> {
    SURFACE
        .lines()
        .filter(|l| !l.starts_with('#'))
        .skip(1)
        .map(|l| {
            let mut f = l.split('\t');
            let (kind, name, _file, state) = (
                f.next().unwrap(),
                f.next().unwrap(),
                f.next().unwrap(),
                f.next().unwrap_or_else(|| panic!("no state: {l}")),
            );
            Row { kind, name, state }
        })
        .collect()
}

/// Asks the VM for globals (`G`), dotted table paths (`T`), methods by the DLL's registry
/// (`M`, `REGISTRY[/REGISTRY]:Method`, `-` for objects of no named registry) and CVars (`C`);
/// returns the names it answers, each prefixed with its letter.
const PROBE: &str = r#"
return function(G, T, M, C)
local out = {}
local function try(fn) local ok, v = pcall(fn); if ok then return v end end
local f = CreateFrame("Frame")
local function mk(kind) return try(function() return CreateFrame(kind) end) end
local byReg = {
  FRAME = { f }, BUTTON = { mk("Button") }, CHECKBUTTON = { mk("CheckButton") },
  DRESSUPMODEL = { mk("DressUpModel") }, EDITBOX = { mk("EditBox") },
  FONT = { try(function() return CreateFont("BenillaSurfaceFont") end) },
  FONTSTRING = { f:CreateFontString() }, GAMETOOLTIP = { mk("GameTooltip") },
  MESSAGEFRAME = { mk("MessageFrame") }, MODEL = { mk("Model") },
  PLAYERMODEL = { mk("PlayerModel") }, REGION = { f:CreateTexture(), f:CreateFontString(), f },
  SCROLLINGMESSAGEFRAME = { mk("ScrollingMessageFrame") }, SIMPLEHTML = { mk("SimpleHTML") },
  SLIDER = { mk("Slider") }, STATUSBAR = { mk("StatusBar") }, TEXTURE = { f:CreateTexture() },
  CURVE = { try(function() return C_CurveUtil.CreateCurve() end) },
  COLORCURVE = { try(function() return C_CurveUtil.CreateColorCurve() end) },
  DURATION = { try(function() return C_DurationUtil.CreateDuration() end) },
  DURATIONTEXTBINDING = { try(function() return C_DurationUtil.CreateDurationTextBinding() end) },
  ABBREVIATEDNUMBERFORMATTER = { try(function() return C_StringUtil.CreateAbbreviatedNumberFormatter() end) },
  NUMERICRULEFORMATTER = { try(function() return C_StringUtil.CreateNumericRuleFormatter() end) },
  SECONDSFORMATTER = { try(function() return C_StringUtil.CreateSecondsFormatter() end) },
  FUNCTIONCONTAINER = { try(function() return C_FunctionContainers.CreateCallback(function() end) end) },
}
local other = {}
local function add(o) if type(o) == "table" or type(o) == "userdata" then table.insert(other, o) end end
for _, kind in ipairs({"Cooldown","ColorSelect","ScrollFrame","Minimap","ModelScene","TabardModel","LootButton","Browser","MovieFrame"}) do add(mk(kind)) end
add(try(function() return f:CreateLine() end))
add(try(function() return f:CreateMaskTexture() end))
local group = try(function() return f:CreateAnimationGroup() end); add(group)
if group then
  for _, a in ipairs({"Animation","Alpha","Translation","Scale","Rotation","Path","LineTranslation","LineScale","TextureCoordTranslation","FlipBook","VertexColor"}) do
    local an = try(function() return group:CreateAnimation(a) end); add(an)
    if an and an.CreateControlPoint then add(try(function() return an:CreateControlPoint() end)) end
  end
end
for _, o in ipairs({unpack(other)}) do
  if type(o) == "table" and o.CreateActor then add(try(function() return o:CreateActor() end)) end
end
add(try(function() return C_DurationUtil.CreateDuration() end))
add(try(function() return C_CurveUtil.CreateCurve() end))
add(try(function() return C_CurveUtil.CreateColorCurve() end))
add(try(function() return CreateColor(1, 1, 1, 1) end))
add(try(function() return C_Timer.NewTicker(60, function() end, 1) end))
add(try(function() return C_FunctionContainers.CreateCallback(function() end) end))
add(try(function() return CreateAbbreviateConfig({}) end))
add(try(function() return CreateSecondsFormatter() end))
local function has(o, m) return o ~= nil and type(try(function() return o[m] end)) == "function" end
for _, name in ipairs(G) do if getglobal(name) ~= nil then table.insert(out, "G" .. name) end end
for _, name in ipairs(T) do
  local v = getfenv(0)
  for part in string.gfind(name, "[^.]+") do if type(v) ~= "table" then v = nil; break end; v = v[part] end
  if v ~= nil then table.insert(out, "T" .. name) end
end
for _, row in ipairs(M) do
  local _, _, regs, m = string.find(row, "^([^:]+):(.+)$")
  local found = false
  if regs == "-" then
    for _, o in ipairs(other) do if has(o, m) then found = true; break end end
  else
    for reg in string.gfind(regs, "[^/]+") do
      for _, o in ipairs(byReg[reg] or {}) do if has(o, m) then found = true end end
    end
  end
  if found then table.insert(out, "M" .. row) end
end
for _, name in ipairs(C) do
  if try(function() return GetCVar(name) end) ~= nil then table.insert(out, "C" .. name) end
end
return out
end
"#;

/// The layer as the app installs it at login (`benilla-app`'s `pfui::prepare`), with empty
/// catalogs: the data only fills what the functions answer.
fn vm() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    crate::install(&script).unwrap();
    let lua = script.lua();
    let spells = crate::spell::Catalog(Default::default());
    crate::creature::Catalog::default().install(lua).unwrap();
    spells.install(lua).unwrap();
    crate::spell::lines::Catalog::default()
        .install(lua, &spells)
        .unwrap();
    crate::item_types::Catalog::default().install(lua).unwrap();
    crate::trade_link::Catalog::default()
        .install(lua, &spells)
        .unwrap();
    crate::maps::Catalog::default().install(lua).unwrap();
    script
}

/// CVars the app registers in its own table (ClassicAPI's, its Turtle build only), each named in
/// that file.
const APP_CVARS: &[(&str, &str)] = &[(
    "lastCharacterGuid",
    "benilla-app/src/pfui/character_order.rs",
)];

/// Names the app installs from its own modules, which this crate cannot load, or installs only in
/// its Turtle build (the DLL's `Turtle::Detected()` registrations): each is defined in that file.
const APP_INSTALLED: &[(&str, &str)] = &[
    ("C_Item.GetItemSetID", "benilla-app/src/pfui/item_sets.rs"),
    (
        "C_Item.GetItemSetIDByID",
        "benilla-app/src/pfui/item_sets.rs",
    ),
    ("C_Item.GetItemSetInfo", "benilla-app/src/pfui/item_sets.rs"),
    (
        "QueryQuestsCompleted",
        "benilla-ui/src/script/pfui_host/quests.rs",
    ),
    (
        "GetQuestsCompleted",
        "benilla-ui/src/script/pfui_host/quests.rs",
    ),
    (
        "C_QuestLog.IsQuestFlaggedCompleted",
        "benilla-ui/src/script/pfui_host/quests.rs",
    ),
    (
        "C_QuestLog.GetAllCompletedQuestIDs",
        "benilla-ui/src/script/pfui_host/quests.rs",
    ),
];

/// What `script` answers of `rows`, as `kind\tname`.
fn present(script: &UiScript, rows: &[&Row]) -> BTreeSet<String> {
    let lua = script.lua();
    let pick = |kinds: &[&str]| -> Vec<String> {
        rows.iter()
            .filter(|r| kinds.contains(&r.kind))
            .map(|r| r.name.to_string())
            .collect()
    };
    let answered: Vec<String> = lua
        .load(PROBE)
        .eval::<mlua::Function>()
        .unwrap()
        .call((
            pick(&["global", "glue", "np-function"]),
            pick(&["table", "enum"]),
            pick(&["method"]),
            pick(&["cvar", "np-setting"]),
        ))
        .unwrap();
    let answered: BTreeSet<String> = answered.into_iter().collect();
    rows.iter()
        .filter(|r| {
            let letter = match r.kind {
                "global" | "glue" | "np-function" => 'G',
                "table" | "enum" => 'T',
                "method" => 'M',
                _ => 'C',
            };
            answered.contains(&format!("{letter}{}", r.name))
        })
        .map(|r| format!("{}\t{}", r.kind, r.name))
        .collect()
}

/// The layer's sources, outside its tests: an event is fired when one names it in quotes. The
/// unit-event list (`guid_events.rs`) only lets addons register a name and does not count.
fn layer_sources() -> Vec<String> {
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut stack = vec![
        crates.join("benilla-pfui/src"),
        crates.join("benilla-ui/src/script/pfui_host"),
        crates.join("benilla-app/src/pfui"),
    ];
    let mut files = vec![
        crates.join("benilla-ui/src/script/pfui_host.rs"),
        crates.join("benilla-app/src/pfui.rs"),
    ];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("rs" | "lua")
            ) {
                files.push(path);
            }
        }
    }
    files
        .into_iter()
        .filter(|p| {
            let name = p.file_name().unwrap().to_string_lossy();
            !name.contains("test") && name != "guid_events.rs"
        })
        .map(|p| std::fs::read_to_string(p).unwrap())
        .collect()
}

fn named_in(sources: &[String], event: &str) -> bool {
    let (dq, sq) = (format!("\"{event}\""), format!("'{event}'"));
    sources.iter().any(|t| t.contains(&dq) || t.contains(&sq))
}

/// Table functions the DLL registers in the glue state alone (`GlueModuleAutoRegister` without
/// a game twin), which the name list files as tables: checked in the glue VM.
const GLUE_ONLY_TABLES: &[&str] = &["C_Glue.IsFirstLoadThisSession"];

/// Every name ClassicAPI and Nampower register has a state, and the state is true: a built name
/// answers in a freshly installed VM (glue functions in a glue VM; events are named by a layer
/// source), a waiting or left-out one does not. Set `BENILLA_SURFACE_DUMP=<file>` to write what
/// the VMs answer instead of asserting.
#[test]
fn every_registered_name_has_a_state() {
    let rows = rows();
    assert!(rows.len() > 1_800, "SURFACE.tsv looks truncated");
    let mut problems = Vec::new();
    let mut seen = BTreeSet::new();
    for r in &rows {
        if !seen.insert((r.kind, r.name)) {
            problems.push(format!("{} {}: two rows", r.kind, r.name));
        }
        let state = r.state.split(':').next().unwrap();
        let ok = match state {
            "built" => true,
            "out" => {
                let key = r.state.split(':').nth(1).unwrap_or("");
                OUT_ON_PURPOSE.iter().any(|(k, _)| *k == key)
            }
            s => SESSIONS.contains(&s),
        };
        if !ok {
            problems.push(format!(
                "{} {}: state {:?} is none of built, out:<key>, a session",
                r.kind, r.name, r.state
            ));
        }
    }

    let nampower = cfg!(feature = "nampower");
    let glue_only = |r: &Row| r.kind == "glue" || GLUE_ONLY_TABLES.contains(&r.name);
    let in_game: Vec<&Row> = rows
        .iter()
        .filter(|r| !glue_only(r) && !matches!(r.kind, "event" | "np-event"))
        .filter(|r| nampower || !r.kind.starts_with("np-"))
        .collect();
    let glue: Vec<&Row> = rows.iter().filter(|r| glue_only(r)).collect();
    let mut answered = present(&vm(), &in_game);
    let glue_vm = UiScript::new_glue().unwrap();
    crate::install_glue(&glue_vm).unwrap();
    answered.extend(present(&glue_vm, &glue));
    let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
    for (name, file) in APP_INSTALLED {
        let text = std::fs::read_to_string(crates.join(file)).unwrap();
        let short = name.rsplit('.').next().unwrap();
        if text.contains(&format!("function {name}(")) || text.contains(&format!("\"{short}\"")) {
            let kind = if name.contains('.') {
                "table"
            } else {
                "global"
            };
            answered.insert(format!("{kind}\t{name}"));
        }
    }
    for (name, file) in APP_CVARS {
        let text = std::fs::read_to_string(crates.join(file)).unwrap();
        if text.contains(&format!("\"{name}\"")) {
            answered.insert(format!("cvar\t{name}"));
        }
    }
    let sources = layer_sources();
    for r in rows
        .iter()
        .filter(|r| matches!(r.kind, "event" | "np-event"))
    {
        if (nampower || r.kind == "event") && named_in(&sources, r.name) {
            answered.insert(format!("{}\t{}", r.kind, r.name));
        }
    }

    if let Ok(path) = std::env::var("BENILLA_SURFACE_DUMP") {
        let text: String = answered.iter().map(|l| format!("{l}\n")).collect();
        std::fs::write(path, text).unwrap();
        return;
    }

    for r in rows
        .iter()
        .filter(|r| nampower || !r.kind.starts_with("np-"))
    {
        let has = answered.contains(&format!("{}\t{}", r.kind, r.name));
        // A stored Nampower setting answers its CVar but waits for its behaviour.
        let stored = r.state.ends_with(":stored");
        if r.built() && !has {
            problems.push(format!(
                "{} {}: marked built, the VM does not answer it",
                r.kind, r.name
            ));
        } else if !r.built() && has && !stored {
            problems.push(format!(
                "{} {}: the VM answers it, the table says {}",
                r.kind, r.name, r.state
            ));
        } else if stored && !has {
            problems.push(format!(
                "{} {}: marked stored, the VM does not answer it",
                r.kind, r.name
            ));
        }
    }
    assert!(
        problems.is_empty(),
        "SURFACE.tsv and the layer disagree on {} name(s) (rerun the plan's \
         tools/inventory/surface.py after building):\n    {}",
        problems.len(),
        problems.join("\n    ")
    );
}
