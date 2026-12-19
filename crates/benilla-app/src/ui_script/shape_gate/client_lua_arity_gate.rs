//! The client-Lua arity gate: the Lua this client actually loads, read off the patch chain
//! at runtime, against what this crate answers.
//!
//! [`shape_gate`](super) holds the bindings to the 1.12.1 reference, but the 1.18.1
//! client's interface files were written against its own exe, whose bindings push more values
//! than 1.12.1 does (`GetAuctionSellItemInfo` pushes eight, 1.12.1 six). Previously nothing
//! compared the loaded *Lua* with the shapes, so the auction window threw on opening with the
//! reference's six.
//!
//! Two checks, both reading `FrameXML.toc`, `GlueXML.toc` and every `Interface\AddOns\*\*.toc`
//! off the chain (`wow_data_or_skip!`: they skip cleanly with no install, and fail under
//! `BENILLA_REQUIRE_DATA=1`):
//!
//! * **arity**: each `local a, b, c = Global(...)` site takes some number of values from a
//!   binding. A site that takes more than the binding's arity in the 1.12 reference must match a
//!   [`CLIENT_EXTENSIONS`] row (this client's exe pushes more, proven by address, and a seeded
//!   hit-leg probe holds the binding to it) or a shrink-only [`LUA_READS_MORE`] row (the Lua
//!   reads more than anyone pushes and tolerates the `nil`; the variable-length ones are held to
//!   their count on the hit path by [`READS_MORE_HIT_LEGS`]). A row's count must equal the
//!   largest site it explains.
//! * **bound**: every global the loaded Lua calls is bound in the VM that loads the calling file
//!   (glue files against the glue VM, FrameXML and addons against the in-game one), defined by a
//!   Lua file of that VM, a local of the calling file, or on the shrink-only [`KNOWN_UNBOUND`]
//!   list with its exe address and whether a player reaches it.
//!
//! The walk has positive controls: a listed file the chain will not read fails the gate, and the
//! scan must contain the auction addon's `GetAuctionSellItemInfo` read of eight values.

use super::GLUE_TABLE;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

/// Bindings this client answers with more values than 1.12.1 pushes, because the 1.18.1 client's
/// interface files read them: a name, the arity it answers and the addresses that say so. Unlike
/// [`NOT_YET_ASSERTED`](super::NOT_YET_ASSERTED) these are not debts: they are deliberate
/// extensions, and the gate holds each to its stated arity (a binding that drifts off it, or back
/// to the reference's, fails). The shape gate's arity test skips exactly these rows.
pub(super) const CLIENT_EXTENSIONS: &[(&str, usize, &str)] = &[(
    "GetAuctionSellItemInfo",
    8,
    "the 1.18.1 client pushes eight where 1.12.1 pushes six (0x4ce590): with an item      0x4ce715 -> 0xd067b1 appends the template's Stackable and the item's link string, with an      empty slot 0x4ce75d -> 0xd067db appends 0 and nil; both return through `mov eax,8` at 0x4ce762",
)];

/// Each client extension answers exactly its stated arity and still differs from the reference's:
/// one that drifts off it, or falls back into agreement, must be edited here.
#[test]
fn every_client_extension_answers_its_stated_arity_and_differs_from_the_reference() {
    let all = super::rows();
    let s = benilla_ui::script::UiScript::new().expect("VM");
    for (name, arity, why) in CLIENT_EXTENSIONS {
        let row = all
            .iter()
            .find(|r| r.name == *name)
            .unwrap_or_else(|| panic!("{name} has no exact row in the vendored table"));
        assert!(
            !row.arities.contains(arity),
            "{name}: the reference already states {arity}; the extension entry is stale ({why})"
        );
        let got = s
            .arity(&format!("{name}()"))
            .unwrap_or_else(|e| panic!("{name}() raised: {e}"));
        assert_eq!(got, *arity, "{name} drifted off its extension arity: {why}");
    }
}

/// Which FrameScript state loads a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Vm {
    Glue,
    InGame,
}

/// Sites that take more values than the binding's reference arity, and are *not* client
/// extensions: a name, the most values any site takes, and why the shortfall is harmless. The
/// count must equal the largest `taken` of any site of that name, so a row that outgrows its
/// sites shrinks with them. Every reason is a read of the loaded Lua itself. The list may only
/// shrink: a row no site needs any more fails the gate. Rows apply to the in-game VM's sites.
const LUA_READS_MORE: &[(&str, usize, &str)] = &[
    (
        "UnitExists",
        2,
        "TargetFrame.lua:110,111 only compare the `guid` second value (`guid1 == guid`) and :288 \
         guards it (`if guid then`); a later client's extra, so nil is tolerated",
    ),
    (
        "UnitMana",
        2,
        "UnitFrame.lua:232 reads the druid bar's `casterValue`; its one use is \
         `if casterValue and casterMaxValue` (:237), and nil means no second bar",
    ),
    (
        "UnitManaMax",
        2,
        "UnitFrame.lua:225 reads the druid bar's `casterMaxValue`; its one use is the same guard \
         (:237), and nil means no second bar",
    ),
    (
        "GetLootMethod",
        3,
        "UnitPopup.lua:319,495 read `raidIndex`; every use sits under `elseif ( raidIndex )` \
         (:324, :504), so nil is tolerated",
    ),
    // The rows below are variable-length returns: the 1.12 table's arity is `unknown`, so the
    // miss rungs measure 0 or 1 and a fixed `local a, b, c =` can never match them. Each is held
    // to its stated count on the hit path by READS_MORE_HIT_LEGS.
    (
        "GetBinding",
        3,
        "variable: `1 + matches` values, the row's name then every key bound to it (0x4b7f60, \
         keybind.rs). Blizzard_BindingUI.lua:93 takes command, key1, key2 inside a loop bounded by \
         GetNumBindings(), so the name is always pushed (it goes straight into `strsub` at :96); \
         both keys are guarded (:109, :116)",
    ),
    (
        "GetBindingKey",
        2,
        "variable: one value per key bound, at most two here (0x4b80a0). \
         Blizzard_BindingUI.lua:195,203 and .xml:517, WorldMapFrame.xml:728 name key1, key2 and \
         guard both before use (`not key2`, `if key2`)",
    ),
    (
        "GetBattlefieldInfo",
        8,
        "arity `unknown` in the table. BattlefieldFrame.lua:202 names eight values: mapName is \
         NOT nil-guarded (`SetText(mapName)` at :205, and the concat `mapName..\" \"..instanceID` \
         at :226/:228 once an instance row exists) and mapDescription feeds `SetText` (:261); \
         minLevel..mapFull are unused locals. So the row holds only on the hit path, which pushes \
         nine (battlefield_queue.rs:147-170, with a player and a map row); the miss path pushes \
         nothing, and READS_MORE_HIT_LEGS proves the hit path",
    ),
    (
        "GetTalentPrereqs",
        3,
        "variable: one (tier, column, learnable) triple per prerequisite. The one loaded site, \
         InspectTalentsFrame.lua:65 (Blizzard_InspectUI), guards each value (`if not ptier`, \
         :66-74); the Turtle_InspectTalentsUI copy (:107) is not loaded by any toc",
    ),
    (
        "GetAuctionItemClasses",
        10,
        "variable: one value per item class. Turtle_TransmogUI.lua:1917 assigns the ten to file \
         locals whose only uses are `==` comparisons (:1926), which cannot raise on nil",
    ),
    (
        "GetAuctionItemSubClasses",
        17,
        "variable: one value per subclass. Turtle_TransmogUI.lua:1915 assigns the seventeen to \
         file locals whose only uses are `==` comparisons (:1927-1956), which cannot raise on nil",
    ),
];

/// A [`LUA_READS_MORE`] row with a variable-length reference return cannot be measured on the
/// miss rungs (they answer 0 or 1), so a seeded hit leg holds the binding to the row's count:
/// the call must answer at least the row's `most`.
struct ReadsMoreHit {
    name: &'static str,
    seed: fn(&mut benilla_ui::script::UiScript),
    /// The call, with the arguments that reach the hit path.
    call: &'static str,
}

const READS_MORE_HIT_LEGS: &[ReadsMoreHit] = &[
    ReadsMoreHit {
        name: "GetBinding",
        seed: seed_bindings,
        call: "GetBinding(1)",
    },
    ReadsMoreHit {
        name: "GetBindingKey",
        seed: seed_bindings,
        call: "GetBindingKey('JUMP')",
    },
    ReadsMoreHit {
        name: "GetBattlefieldInfo",
        seed: seed_battlefield,
        call: "GetBattlefieldInfo()",
    },
    ReadsMoreHit {
        name: "GetTalentPrereqs",
        seed: seed_talent_prereqs,
        call: "GetTalentPrereqs(1, 1)",
    },
    ReadsMoreHit {
        name: "GetAuctionItemClasses",
        seed: seed_auction_classes,
        call: "GetAuctionItemClasses()",
    },
    ReadsMoreHit {
        name: "GetAuctionItemSubClasses",
        seed: seed_auction_classes,
        call: "GetAuctionItemSubClasses(1)",
    },
];

/// The variable-length rows no seed reaches, each with the reason. Shrink-only: a row here must be
/// a [`LUA_READS_MORE`] row with no hit leg, and a name with a hit leg may not stay. Empty: all
/// six unknown-arity rows are seedable.
const NOT_MEASURED_ON_HIT: &[(&str, &str)] = &[];

/// One command, `JUMP`, bound to two keys: `GetBinding(1)` answers the name and both keys.
fn seed_bindings(s: &mut benilla_ui::script::UiScript) {
    s.set_default_bindings(Vec::new());
    s.load_binding_set(1);
    s.register_bindings(&[benilla_ui::bindings_xml::Binding {
        name: "JUMP".into(),
        header: None,
        run_on_up: false,
        hidden: false,
        platform: None,
        body: String::new(),
    }]);
    s.run("SetBinding('SPACE', 'JUMP') SetBinding('F', 'JUMP')")
        .expect("two keys bind to JUMP");
}

/// A local player and a listed battleground with a map row, as `BATTLEFIELDS_SHOW` leaves them.
fn seed_battlefield(s: &mut benilla_ui::script::UiScript) {
    s.set_unit(
        "player",
        Some(benilla_ui::script::UnitState {
            exists: true,
            name: Some("Probe".into()),
            ..Default::default()
        }),
    );
    s.set_battlefield_list(benilla_ui::script::BattlefieldListView {
        instances: vec![1, 2],
        bracket_min: 20,
        bracket_max: 29,
        info: Some(benilla_ui::script::BattlefieldMapInfo {
            name: "Arathi Basin".into(),
            description: Some("The Arathi Basin is a contested resource area.".into()),
            min_level: 20,
            max_level: 60,
            field_16: -1,
            field_17: 0.0,
            field_18: 0.0,
        }),
        group_queue: true,
    });
}

/// One talent with one prerequisite: `GetTalentPrereqs(1, 1)` answers its (tier, column,
/// learnable) triple.
fn seed_talent_prereqs(s: &mut benilla_ui::script::UiScript) {
    s.set_talents(benilla_ui::script::TalentUiState {
        talents: vec![vec![benilla_ui::script::TalentView {
            name: "Probe Talent".into(),
            tier: 2,
            column: 1,
            max_rank: 1,
            prereqs: vec![benilla_ui::script::TalentPrereqView {
                tier: 1,
                column: 1,
                learnable: true,
                rank: 1,
            }],
            ..Default::default()
        }]],
        ..Default::default()
    });
}

/// Ten item classes, the first with seventeen subclasses and a subclass filter.
fn seed_auction_classes(s: &mut benilla_ui::script::UiScript) {
    let classes = (0..10)
        .map(|i| benilla_ui::script::AuctionCategory {
            class_id: i,
            name: format!("Class {i}"),
            has_subclass_filter: i == 0,
            subclasses: if i == 0 {
                (0..17)
                    .map(|k| benilla_ui::script::AuctionSubCategory {
                        sub_id: k,
                        name: format!("Subclass {k}"),
                        has_inv_types: false,
                    })
                    .collect()
            } else {
                Vec::new()
            },
        })
        .collect();
    s.set_auction_item_classes(classes);
}

/// Calls whose value count depends on the pattern's captures, not on the binding: the sweep left
/// them out too.
const CAPTURE_DEPENDENT: &[&str] = &["strfind", "gfind", "find", "match"];

/// The address column for a name the 1.12.1 reference table has no row for.
const NOT_IN_TABLE: &str = "unknown: not in the 1.12.1 table (a client-exe addition, or a handler no Lua file defines; the 1.18.1 exe's registrars are not harvested)";

/// Globals the loaded Lua calls that nothing in the calling file's own VM binds or defines: the VM
/// that loads the calling file (a glue file is not satisfied by an in-game binding, nor the
/// reverse), the name, the exe address of the 1.12.1 handler (`unknown: <reason>` where the
/// reference table has no row) and whether a player reaches a call. The list may only shrink: a
/// name that becomes bound, is defined by a Lua file of that VM, or is no longer called there
/// fails the gate. A local, parameter or loop variable of the calling file hides the name from
/// this list, and only there.
const KNOWN_UNBOUND: &[(Vm, &str, &str, &str)] = &[
    (
        Vm::InGame,
        "AcceptSkillUps",
        "0x4d3d40",
        "reachable: click, SkillFrame.xml:332 OnClick of a Skills-window button",
    ),
    (
        Vm::InGame,
        "AddSkillUp",
        "0x4d3c30",
        "reachable: click, SkillFrame.xml:697 OnClick of a skill-tier button",
    ),
    (
        Vm::InGame,
        "RemoveSkillUp",
        "0x4d3c70",
        "reachable: click, SkillFrame.xml:676 OnClick of a skill-tier button",
    ),
    (
        Vm::InGame,
        "BuySkillTier",
        "0x4d3e50",
        "reachable: click, SkillFrame.xml:652 OnClick of a skill-tier learn button",
    ),
    (
        Vm::InGame,
        "SkillSortButton_OnShow",
        NOT_IN_TABLE,
        "reachable: SkillFrame.xml:234 OnShow of the Skills window's `Show Known Skills Only` \
         checkbox (unknown whether that frame starts hidden)",
    ),
    (
        Vm::InGame,
        "SkillSortButton_OnClick",
        NOT_IN_TABLE,
        "reachable: click, SkillFrame.xml:237 OnClick of the same checkbox",
    ),
    (
        Vm::InGame,
        "SoundOptionsSlider_OnValueChanged",
        NOT_IN_TABLE,
        "reachable: dragging any slider built from SoundOptionsSliderTemplate \
         (OptionsFrameTemplates.xml:464)",
    ),
    (
        Vm::InGame,
        "WhoFrameDropDown_OnEvent",
        NOT_IN_TABLE,
        "reachable: any event the Who dropdown registers for (FriendsFrame.xml:1376 OnEvent)",
    ),
    (
        Vm::InGame,
        "GroupFrame_InitiateReadyCheck",
        NOT_IN_TABLE,
        "reachable: click, Blizzard_RaidUI.xml:538 OnClick of the ready-check button",
    ),
    (
        Vm::InGame,
        "QuestIsWatched",
        NOT_IN_TABLE,
        "reachable: AutoQuestWatch_Update (QuestLogFrame.lua:733) on quest progress; 1.12 has \
         `IsQuestWatched`, this name is a later client's",
    ),
    (
        Vm::InGame,
        "ReplaceTradeEnchant",
        "0x48d330",
        "reachable: accepting the TRADE_REPLACE_ENCHANT popup (StaticPopup.lua:1249)",
    ),
    (
        Vm::InGame,
        "PickupSendMailMoney",
        NOT_IN_TABLE,
        "reachable: click on the send-mail money frame (MoneyFrame.lua:77 PickupFunc)",
    ),
    (
        Vm::InGame,
        "AddSendMailMoney",
        NOT_IN_TABLE,
        "reachable: click on the send-mail money frame (MoneyFrame.lua:81 AddFunc)",
    ),
    (
        Vm::InGame,
        "PickupSendMailCOD",
        NOT_IN_TABLE,
        "reachable: click on the send-mail COD money frame (MoneyFrame.lua:94 PickupFunc)",
    ),
    (
        Vm::InGame,
        "AddSendMailCOD",
        NOT_IN_TABLE,
        "reachable: click on the send-mail COD money frame (MoneyFrame.lua:98 AddFunc)",
    ),
    (
        Vm::InGame,
        "GMSurveyQuestion",
        "0x48cc00",
        "reachable only when the server shows a GM survey (Blizzard_GMSurveyUI.lua:13 \
         GMSurveyFrame_Update)",
    ),
    (
        Vm::InGame,
        "GMSurveyAnswerSubmit",
        "0x48cd30",
        "reachable only when the server shows a GM survey (Blizzard_GMSurveyUI.lua:75)",
    ),
    (
        Vm::InGame,
        "GMSurveyCommentSubmit",
        "0x48cef0",
        "reachable only when the server shows a GM survey (Blizzard_GMSurveyUI.lua:77)",
    ),
    (
        Vm::InGame,
        "GMSurveySubmit",
        "0x48cf80",
        "reachable only when the server shows a GM survey (Blizzard_GMSurveyUI.lua:78)",
    ),
    (
        Vm::Glue,
        "GetBillingPlan",
        "0x46dc40",
        "reachable only when SHOW_GAMEROOM_BILLING_FRAME is set, a Korea/China build flag \
         (CharacterSelect.lua:77)",
    ),
    (
        Vm::Glue,
        "GetBillingTimeRemaining",
        "0x46dbf0",
        "reachable only when SHOW_GAMEROOM_BILLING_FRAME is set, a Korea/China build flag \
         (CharacterSelect.lua:82)",
    ),
    (
        Vm::Glue,
        "PINEntered",
        "0x46d1c0",
        "reachable only when the server asks for an authenticator PIN (AccountLogin.lua:221)",
    ),
    (
        Vm::Glue,
        "PatchDownloadApply",
        "0x46d410",
        "reachable only on the glue patch-download screen (PatchDownload.lua:75)",
    ),
    (
        Vm::Glue,
        "PatchDownloadCancel",
        "0x46d400",
        "reachable only on the glue patch-download screen (PatchDownload.lua:70)",
    ),
    (
        Vm::Glue,
        "PatchDownloadProgress",
        "0x46d3e0",
        "reachable only on the glue patch-download screen (PatchDownload.lua:19)",
    ),
    (
        Vm::Glue,
        "PlayCreditsMusic",
        "0x46cef0",
        "reachable: the glue `credits` screen (GlueParent.lua:49), opened from the login \
         screen's Credits button",
    ),
    (
        Vm::Glue,
        "SurveyNotificationDone",
        "0x46ddd0",
        "reachable only when the server shows the survey notification (AccountLogin.lua:171)",
    ),
    (
        Vm::Glue,
        "SetSelectedChallengeModes",
        NOT_IN_TABLE,
        "reachable: character-create challenge list (ChallengeList.lua:127)",
    ),
    (
        Vm::Glue,
        "GetSelectedChallengeModes",
        NOT_IN_TABLE,
        "reachable: character-create challenge list (ChallengeList.lua:131)",
    ),
    (
        Vm::Glue,
        "CloseMenus",
        "unknown: not in the 1.12.1 table (a Lua function of the in-game FrameXML, which the glue VM does not load)",
        "unreachable: only GlueDropDownMenuButton_OpenColorPicker (GlueDropDownMenu.lua:710) \
         calls it, from a colour-swatch button, and no loaded glue Lua sets `hasColorSwatch` \
         on a dropdown entry",
    ),
    (
        Vm::Glue,
        "ShowUIPanel",
        "unknown: not in the 1.12.1 table (a Lua function of the in-game FrameXML, which the glue VM does not load)",
        "unreachable: GlueDropDownMenuButton_OpenColorPicker (GlueDropDownMenu.lua:723), the \
         same colour-swatch path as CloseMenus",
    ),
    (
        Vm::Glue,
        "Screenshot",
        "0x46d3d0",
        "reachable: the PRINTSCREEN key while a glue dialog is up (GlueDialog.lua:239 \
         GlueDialog_OnKeyDown); bound in the in-game VM only",
    ),
    (
        Vm::Glue,
        "StaticPopup_EditBoxOnEnterPressed",
        "unknown: not in the 1.12.1 table (a Lua function of the in-game FrameXML, which the glue VM does not load)",
        "unreachable: GlueDialog.xml:126 edit-box handler; no GlueDialogTypes entry in the \
         loaded Lua sets `hasEditBox`, so the box is never shown",
    ),
    (
        Vm::Glue,
        "StaticPopup_EditBoxOnEscapePressed",
        "unknown: not in the 1.12.1 table (a Lua function of the in-game FrameXML, which the glue VM does not load)",
        "unreachable: GlueDialog.xml:129 edit-box handler; no GlueDialogTypes entry in the \
         loaded Lua sets `hasEditBox`, so the box is never shown",
    ),
];

/// A client extension's seeded hit leg: the miss rungs alone cannot catch a regression when a
/// binding pushes its extra values only with an item present and answers the reference's count on
/// every empty rung.
struct HitLeg {
    name: &'static str,
    /// Puts the VM in the state where the binding takes its hit path.
    seed: fn(&mut benilla_ui::script::UiScript),
    /// A Lua expression that is true only on the hit path and reads the extension's values.
    proof: &'static str,
}

/// One per [`CLIENT_EXTENSIONS`] row.
const HIT_LEGS: &[HitLeg] = &[HitLeg {
    name: "GetAuctionSellItemInfo",
    seed: seed_auction_sell_item,
    // maxStack (7th) is the template's Stackable and link (8th) the item link: both set on a hit,
    // `0` and `nil` on the empty path.
    proof: "(function(...) return arg[7] == 20 and type(arg[8]) == 'string' end)(GetAuctionSellItemInfo())",
}];

/// A cached Linen Cloth stack in the backpack, picked up and dropped into the sell slot the way
/// a player does (`PickupContainerItem` then `ClickAuctionSellItemButton`).
fn seed_auction_sell_item(s: &mut benilla_ui::script::UiScript) {
    s.set_container(
        0,
        Some(benilla_ui::script::ContainerState {
            name: Some("Backpack".into()),
            num_slots: 16,
            slots: HashMap::from([(
                1,
                benilla_ui::script::ContainerSlot {
                    guid: 0x4001,
                    texture: Some("Interface\\Icons\\INV_Fabric_Linen_01".into()),
                    count: 5,
                    quality: Some(1),
                    item_id: 2589,
                    link: Some("|cffffffff|Hitem:2589:0:0:0|h[Linen Cloth]|h|r".into()),
                    ..Default::default()
                },
            )]),
        }),
    );
    s.set_item_template(
        2589,
        benilla_ui::script::ItemTemplateView {
            name: "Linen Cloth".into(),
            quality: 1,
            stackable: 20,
            sell_price: 13,
            ..Default::default()
        },
    );
    s.run("PickupContainerItem(0, 1) ClickAuctionSellItemButton()")
        .expect("the sell slot takes the cursor item");
}

// ───────────────────────────── the Lua scan ─────────────────────────────

/// One `a, b, c = Global(...)` assignment: the callee, how many values it takes and where.
#[derive(Clone, Debug, PartialEq)]
struct Site {
    callee: String,
    taken: usize,
    line: usize,
}

/// `src` with comments and string bodies blanked to spaces, newlines kept, so a scan sees code
/// only and line numbers hold. Known limit: a Lua 5.0 nested long string (`[[ ... [[ ]] ... ]]`)
/// closes at its first `]]`, and the rest of that string would be scanned as code.
fn strip(src: &str) -> String {
    let b: Vec<char> = src.chars().collect();
    let n = b.len();
    let mut out = String::with_capacity(n);
    let blank = |s: &[char]| -> String {
        s.iter()
            .map(|&c| if c == '\n' { '\n' } else { ' ' })
            .collect()
    };
    let starts = |i: usize, pat: &str| -> bool {
        pat.chars()
            .enumerate()
            .all(|(k, c)| b.get(i + k) == Some(&c))
    };
    let find = |from: usize, pat: &str| -> Option<usize> { (from..n).find(|&j| starts(j, pat)) };
    let mut i = 0;
    while i < n {
        let c = b[i];
        if starts(i, "--[[") {
            let j = find(i + 4, "]]").map_or(n, |j| j + 2);
            out.push_str(&blank(&b[i..j]));
            i = j;
        } else if starts(i, "--") {
            let j = find(i, "\n").unwrap_or(n);
            out.push_str(&blank(&b[i..j]));
            i = j;
        } else if starts(i, "[[") {
            let j = find(i + 2, "]]").map_or(n, |j| j + 2);
            out.push('"');
            out.push_str(&blank(&b[i + 1..j.saturating_sub(1).max(i + 1)]));
            out.push('"');
            i = j;
        } else if c == '"' || c == '\'' {
            let mut j = i + 1;
            while j < n && b[j] != c && b[j] != '\n' {
                j += if b[j] == '\\' { 2 } else { 1 };
            }
            let j = (j + 1).min(n);
            out.push(c);
            out.push_str(&" ".repeat(j.saturating_sub(i + 2)));
            out.push(c);
            i = j;
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

/// The script bodies of an XML file (`<OnLoad>`-style handlers and `<Script>`), everything else
/// blanked, with the XML entities in them decoded to same-width Lua.
fn xml_to_lua(xml: &str) -> String {
    // An opening tag only: a self-closing `<Script file="X.lua"/>` or `<OnLoad function="F"/>`
    // has no body, and matching it as an opener would run the body to the next `</OnX>`.
    let re = regex::Regex::new(
        r"(?s)<(On[A-Za-z]+|Script)(?:\s[^>]*[^/>])?\s*>(.*?)</(?:On[A-Za-z]+|Script)>",
    )
    .expect("regex");
    let mut out: Vec<u8> = xml
        .bytes()
        .map(|c| if c == b'\n' { b'\n' } else { b' ' })
        .collect();
    for m in re.captures_iter(xml) {
        let body = m.get(2).expect("body");
        let text = body
            .as_str()
            .replace("&lt;", "<   ")
            .replace("&gt;", ">   ")
            .replace("&amp;", "&    ")
            .replace("&quot;", "\"     ");
        for (k, c) in text.bytes().enumerate().take(body.len()) {
            out[body.start() + k] = c;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn match_paren(s: &str, open: usize) -> Option<usize> {
    let mut depth = 0i32;
    for (j, c) in s.char_indices().skip_while(|(j, _)| *j < open) {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(j);
                }
            }
            _ => {}
        }
    }
    None
}

/// `s` split at top-level commas.
fn split_top(s: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let (mut depth, mut start) = (0i32, 0usize);
    for (j, c) in s.char_indices() {
        match c {
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(&s[start..j]);
                start = j + 1;
            }
            _ => {}
        }
    }
    parts.push(&s[start..]);
    parts
}

/// Where the right-hand side starting at `from` ends: the first newline at depth 0 that does not
/// continue the expression, a `;`, or an unmatched close.
fn rhs_end(s: &str, from: usize) -> usize {
    let mut depth = 0i32;
    for (off, c) in s[from..].char_indices() {
        let j = from + off;
        match c {
            '(' | '{' | '[' => depth += 1,
            ')' | '}' | ']' => {
                depth -= 1;
                if depth < 0 {
                    return j;
                }
            }
            '\n' if depth == 0 => {
                let rest = s[from..j].trim_end();
                let continues = [",", "..", "+", "-", "*", "/", "and", "or", "=", "("]
                    .iter()
                    .any(|t| rest.ends_with(t));
                if !continues {
                    return j;
                }
            }
            ';' if depth == 0 => return j,
            _ => {}
        }
    }
    s.len()
}

const IDENT: &str = r"[A-Za-z_][A-Za-z0-9_]*";

/// Every `names = Global(...)` assignment of two or more names whose last expression is one bare
/// global call, from already-stripped Lua. `taken` is how many of the names the call feeds.
fn scan_sites(stripped: &str) -> Vec<Site> {
    let lhs = regex::Regex::new(&format!(
        r"\b{IDENT}(?:\s*\.\s*{IDENT}|\s*\[[^\]\n]*\])*(?:\s*,\s*{IDENT}(?:\s*\.\s*{IDENT}|\s*\[[^\]\n]*\])*)+\s*="
    ))
    .expect("regex");
    let call = regex::Regex::new(&format!(r"^\s*({IDENT})\s*\(")).expect("regex");
    let starters = ["local", "then", "do", "else", "end", "repeat", ")", ";"];
    let mut sites = Vec::new();
    for m in lhs.find_iter(stripped) {
        // A statement starts here: after a newline, or after a keyword that opens one.
        let before = &stripped[..m.start()];
        let trimmed = before.trim_end();
        let crossed_newline = before[trimmed.len()..].contains('\n');
        if !(trimmed.is_empty() || crossed_newline || starters.iter().any(|t| trimmed.ends_with(t)))
        {
            continue;
        }
        // `==` is a comparison, not an assignment.
        if stripped[m.end()..].starts_with('=') {
            continue;
        }
        let eq = m.end();
        let names = split_top(&stripped[m.start()..eq - 1]).len();
        let end = rhs_end(stripped, eq);
        let exprs = split_top(&stripped[eq..end]);
        let last = exprs[exprs.len() - 1];
        let Some(c) = call.captures(last) else {
            continue;
        };
        let open = c.get(0).expect("whole").end() - 1;
        match match_paren(last, open) {
            Some(close) if last[close + 1..].trim().is_empty() => {}
            _ => continue,
        }
        let callee = c[1].to_string();
        if callee == "function" {
            continue;
        }
        let Some(taken) = (names + 1).checked_sub(exprs.len()) else {
            continue;
        };
        if taken < 2 {
            continue;
        }
        sites.push(Site {
            callee,
            taken,
            line: stripped[..m.start()].matches('\n').count() + 1,
        });
    }
    sites
}

/// The globals a Lua file defines at statement start: `function X(` (any indent: it always
/// defines the global) and `X = ...` at column 0 (a top-level assignment). Not locals, parameters,
/// `Foo.X` fields or indented assignments, which would hide an unbound global of the same name
/// everywhere; nothing crosses a newline.
fn lua_defined(stripped: &str, into: &mut HashSet<String>) {
    let f =
        regex::Regex::new(&format!(r"(?m)^[ \t]*function[ \t]+({IDENT})[ \t]*\(")).expect("regex");
    let a = regex::Regex::new(&format!(r"(?m)^({IDENT})[ \t]*=[^=]")).expect("regex");
    for c in f.captures_iter(stripped).chain(a.captures_iter(stripped)) {
        into.insert(c[1].to_string());
    }
}

/// The names one file introduces locally: `local function X`, `local a, b`, `for k, v in` /
/// `for i =` variables and function parameters. They hide a call to the same name in that file
/// only, never in another file or as a global. A `local` or `for` list stays on its line; a
/// parameter list is bounded by its `)`.
fn lua_locals(stripped: &str) -> HashSet<String> {
    let names = format!(r"{IDENT}(?:[ \t]*,[ \t]*{IDENT})*");
    let l =
        regex::Regex::new(&format!(r"\blocal[ \t]+(?:function[ \t]+)?({names})")).expect("regex");
    let fo = regex::Regex::new(&format!(r"\bfor[ \t]+({names})[ \t]*(?:\bin\b|=)")).expect("regex");
    let p = regex::Regex::new(r"function[ \t]*[\w.:]*[ \t]*\(([^)]*)\)").expect("regex");
    let mut out = HashSet::new();
    for c in l
        .captures_iter(stripped)
        .chain(fo.captures_iter(stripped))
        .chain(p.captures_iter(stripped))
    {
        out.extend(
            c[1].split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty() && x.chars().all(|ch| ch.is_alphanumeric() || ch == '_'))
                .map(str::to_string),
        );
    }
    out
}

const KEYWORDS: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in", "local",
    "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
];

/// Every bare global call `Name(` (not `.Name(`, `:Name(`, or a definition) with its first line.
fn scan_calls(stripped: &str, into: &mut BTreeMap<String, usize>) {
    let re = regex::Regex::new(&format!(r"(^|[^.:\w])({IDENT})\s*\(")).expect("regex");
    for c in re.captures_iter(stripped) {
        let name = c.get(2).expect("name");
        if KEYWORDS.contains(&name.as_str()) {
            continue;
        }
        if stripped[..name.start()].trim_end().ends_with("function") {
            continue;
        }
        into.entry(name.as_str().to_string())
            .or_insert_with(|| stripped[..name.start()].matches('\n').count() + 1);
    }
}

// ─────────────────────────── the loaded Lua ───────────────────────────

/// One loaded file, its stripped Lua and the VM that loads it.
struct LoadedFile {
    path: String,
    vm: Vm,
    lua: String,
}

fn dir_of(path: &str) -> &str {
    path.rsplit_once('\\').map_or("", |(d, _)| d)
}

/// What a toc walk found: the files, and every path the walk was told to load but could not read.
struct Loaded {
    files: Vec<LoadedFile>,
    /// Listed or referenced files the chain would not give: a silent skip here would drop a whole
    /// addon from the scan while the floors still passed, so the gate fails on any.
    unreadable: Vec<String>,
    /// How many addon tocs the chain's listing yielded.
    addon_tocs: usize,
}

/// The Lua a client with this chain loads: `FrameXML.toc`, `GlueXML.toc`, every addon `.toc`,
/// then every `<Script>` and `<Include>` file each `.xml` pulls in, depth first. Case and slash
/// direction do not matter to the chain.
fn loaded_lua(chain: &benilla_formats::Chain) -> Loaded {
    let inc =
        regex::Regex::new(r#"(?i)<(?:Script|Include)\s+file\s*=\s*"([^"]+)""#).expect("regex");
    let mut seen: HashSet<String> = HashSet::new();
    let mut out = Vec::new();
    let mut unreadable: Vec<String> = Vec::new();

    let mut walk =
        |path: String, vm: Vm, out: &mut Vec<LoadedFile>, unreadable: &mut Vec<String>| {
            let mut stack = vec![path];
            while let Some(path) = stack.pop() {
                let key = path.to_ascii_lowercase();
                if !seen.insert(key.clone()) {
                    continue;
                }
                let bytes = match chain.read(&path) {
                    Ok(bytes) => bytes,
                    Err(e) => {
                        unreadable.push(format!("{path}: {e}"));
                        continue;
                    }
                };
                let text: String = bytes.iter().map(|&b| b as char).collect();
                if key.ends_with(".xml") {
                    let inner: Vec<String> = inc
                        .captures_iter(&text)
                        .map(|c| format!("{}\\{}", dir_of(&path), c[1].replace('/', "\\")))
                        .collect();
                    stack.extend(inner.into_iter().rev());
                    out.push(LoadedFile {
                        lua: strip(&xml_to_lua(&text)),
                        path,
                        vm,
                    });
                } else if key.ends_with(".lua") {
                    out.push(LoadedFile {
                        lua: strip(&text),
                        path,
                        vm,
                    });
                }
            }
        };

    let mut tocs: Vec<(String, Vm)> = vec![
        (r"Interface\FrameXML\FrameXML.toc".into(), Vm::InGame),
        (r"Interface\GlueXML\GlueXML.toc".into(), Vm::Glue),
    ];
    let mut addons: BTreeSet<String> = BTreeSet::new();
    match chain.list() {
        Ok(entries) => {
            for e in entries {
                let n = e.name.replace('/', "\\");
                let lower = n.to_ascii_lowercase();
                if let Some(rest) = lower.strip_prefix(r"interface\addons\") {
                    if let Some((dir, file)) = rest.split_once('\\') {
                        if file == format!("{dir}.toc") {
                            addons.insert(n);
                        }
                    }
                }
            }
        }
        Err(e) => unreadable.push(format!("the chain's file listing: {e}")),
    }
    let addon_tocs = addons.len();
    tocs.extend(addons.into_iter().map(|t| (t, Vm::InGame)));
    for (toc, vm) in tocs {
        let bytes = match chain.read(&toc) {
            Ok(bytes) => bytes,
            Err(e) => {
                unreadable.push(format!("{toc}: {e}"));
                continue;
            }
        };
        let text: String = bytes.iter().map(|&b| b as char).collect();
        for f in benilla_ui::toc::Toc::parse(&text).files {
            walk(
                format!("{}\\{}", dir_of(&toc), f.replace('/', "\\")),
                vm,
                &mut out,
                &mut unreadable,
            );
        }
    }
    Loaded {
        files: out,
        unreadable,
        addon_tocs,
    }
}

// ─────────────────────────── the shapes ───────────────────────────

/// What the 1.12 table says per registered global: the largest return arity of an `exact` or `set`
/// row, or `None` when the row's arity is `unknown` (a variable-length return).
struct Reference {
    arity: HashMap<(Vm, String), Option<usize>>,
    /// The handler's exe address, per name.
    handler: HashMap<(Vm, String), String>,
    /// Every base-library and string-library name, whose arity is the callee's business.
    library: HashSet<String>,
}

fn reference() -> Reference {
    let tsv = concat!(env!("CARGO_MANIFEST_DIR"), "/../../reference/bindings.tsv");
    let text = std::fs::read_to_string(tsv).expect("reference/bindings.tsv");
    let mut r = Reference {
        arity: HashMap::new(),
        handler: HashMap::new(),
        library: HashSet::new(),
    };
    for l in text
        .lines()
        .filter(|l| !l.starts_with('#') && !l.starts_with("name\t"))
    {
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() < 9 {
            continue;
        }
        match f[4] {
            "baselib" | "stdlib" => {
                r.library.insert(f[0].to_string());
            }
            "global" => {
                let vm = if f[3] == GLUE_TABLE {
                    Vm::Glue
                } else {
                    Vm::InGame
                };
                let arities: Vec<usize> = f[7].split('|').filter_map(|n| n.parse().ok()).collect();
                let max = (f[8] == "exact" || f[8] == "set")
                    .then(|| arities.into_iter().max())
                    .flatten();
                r.arity.insert((vm, f[0].to_string()), max);
                r.handler.insert((vm, f[0].to_string()), f[1].to_string());
            }
            _ => {}
        }
    }
    r
}

impl Reference {
    /// The row for `name` in `vm`'s own table: a glue name is not answered by an in-game row, nor
    /// the reverse. `None` when that VM's table has no row.
    fn arity(&self, vm: Vm, name: &str) -> Option<Option<usize>> {
        self.arity.get(&(vm, name.to_string())).copied()
    }

    /// The handler address for `name`, in `vm` when it has a row there, else the other VM's (the
    /// address is only a hint on a failure line).
    fn handler(&self, vm: Vm, name: &str) -> Option<&String> {
        let other = if vm == Vm::Glue { Vm::InGame } else { Vm::Glue };
        self.handler
            .get(&(vm, name.to_string()))
            .or_else(|| self.handler.get(&(other, name.to_string())))
    }
}

/// How many values the bound global `name` answers: the largest count over the argument ladder's
/// rungs that return. `None` when every rung raises.
fn measured(s: &benilla_ui::script::UiScript, name: &str) -> Option<usize> {
    let mut best: Option<usize> = None;
    for args in super::ARG_LADDER {
        let probe = format!(
            "if type({name}) ~= 'function' then return -1 end \
             local ok, n = pcall(function() return (function(...) return arg.n end)({name}({args})) end) \
             if not ok then return -1 end return n"
        );
        if let Ok(n) = s.eval::<i64>(&probe) {
            if n >= 0 {
                best = Some(best.map_or(n as usize, |b| b.max(n as usize)));
            }
        }
    }
    best
}

// ───────────────────────────── the gate ─────────────────────────────

/// What the arity check found.
#[derive(Debug, Default, PartialEq)]
struct ArityFindings {
    /// A site takes more values than the binding can give and nothing explains it.
    unexplained: Vec<String>,
    /// A [`LUA_READS_MORE`] row no site needs any more.
    stale_reads_more: Vec<String>,
    /// A row's count is not the largest `taken` of the sites it explains: a
    /// [`LUA_READS_MORE`] `most`, or a [`CLIENT_EXTENSIONS`] arity.
    wrong_count: Vec<String>,
}

/// The arity check, over the scanned sites and a source of "how many values does the binding
/// give": `allowed(vm, callee)` is `None` for a callee that is not a binding in that VM (the bound
/// check covers it). The [`CLIENT_EXTENSIONS`] and [`LUA_READS_MORE`] rows describe the in-game
/// exe's bindings, so they explain in-game sites only: a glue site over the reference's count
/// stays unexplained. Pure, so a synthetic Lua and a synthetic shape table test it.
fn check_arity(
    sites: &[(Vm, String, Site)],
    allowed: &dyn Fn(Vm, &str) -> Option<usize>,
    extensions: &[(&str, usize, &str)],
    reads_more: &[(&str, usize, &str)],
) -> ArityFindings {
    let mut f = ArityFindings::default();
    // The largest `taken` each row actually explains.
    let mut largest_more: HashMap<&str, usize> = HashMap::new();
    let mut largest_ext: HashMap<&str, usize> = HashMap::new();
    for (vm, file, site) in sites {
        let Some(base) = allowed(*vm, &site.callee) else {
            continue;
        };
        if site.taken <= base {
            continue;
        }
        let ingame = *vm == Vm::InGame;
        let ext = extensions
            .iter()
            .find(|(n, ..)| ingame && *n == site.callee);
        if let Some((n, arity, _)) = ext {
            if site.taken <= *arity {
                let e = largest_ext.entry(n).or_insert(0);
                *e = (*e).max(site.taken);
                continue;
            }
        }
        let more = reads_more
            .iter()
            .find(|(n, ..)| ingame && *n == site.callee);
        if let Some((n, most, _)) = more {
            if site.taken <= *most {
                let e = largest_more.entry(n).or_insert(0);
                *e = (*e).max(site.taken);
                continue;
            }
        }
        let have = ext.map_or(base, |(_, a, _)| base.max(*a));
        f.unexplained.push(format!(
            "{file}:{}: `{}` is read for {} values, the binding answers {have}{}",
            site.line,
            site.callee,
            site.taken,
            if ext.is_some() {
                " (its CLIENT_EXTENSIONS row states fewer)"
            } else if more.is_some() {
                " (its LUA_READS_MORE row states fewer)"
            } else if ingame {
                ": add a CLIENT_EXTENSIONS row with the exe address, or LUA_READS_MORE with the nil-tolerance reason"
            } else {
                ": the glue VM has no extension or nil-tolerance rows"
            }
        ));
    }
    for (n, most, _) in reads_more {
        match largest_more.get(n) {
            None => f.stale_reads_more.push((*n).to_string()),
            Some(l) if l != most => f.wrong_count.push(format!(
                "LUA_READS_MORE {n}: the row says {most}, the largest site it explains takes {l}"
            )),
            Some(_) => {}
        }
    }
    for (n, arity, _) in extensions {
        if let Some(l) = largest_ext.get(n).filter(|l| *l != arity) {
            f.wrong_count.push(format!(
                "CLIENT_EXTENSIONS {n}: the row says {arity}, the largest site it explains takes {l}"
            ));
        }
    }
    f
}

fn is_bound(s: &benilla_ui::script::UiScript, name: &str) -> bool {
    s.eval::<bool>(&format!("return type({name}) == 'function'"))
        .unwrap_or(false)
}

/// The loaded Lua, or skip: the gate reads what the client loads, which only an install has.
/// Positive controls first: a scan that silently lost a file or an addon would otherwise pass its
/// floors, so no listed file may be unreadable and two known files must be in the walk.
macro_rules! loaded_or_skip {
    () => {{
        let data = benilla_formats::wow_data_or_skip!();
        let chain = benilla_formats::open_chain(&data).expect("the patch chain opens");
        let loaded = loaded_lua(&chain);
        assert!(
            loaded.unreadable.is_empty(),
            "{} listed files could not be read, so the scan is blind to them:\n  {}",
            loaded.unreadable.len(),
            loaded.unreadable.join("\n  ")
        );
        assert!(
            loaded.files.len() > 200,
            "the scan found only {} Lua/XML files: the toc walk has stopped working",
            loaded.files.len()
        );
        assert!(
            loaded.addon_tocs > 5,
            "the chain listing yielded only {} addon tocs: the listing has stopped working",
            loaded.addon_tocs
        );
        for (vm, tail) in [
            (Vm::InGame, r"\blizzard_auctionui.lua"),
            (Vm::Glue, r"\accountlogin.lua"),
        ] {
            assert!(
                loaded
                    .files
                    .iter()
                    .any(|f| f.vm == vm && f.path.to_ascii_lowercase().ends_with(tail)),
                "{tail} is not in the {vm:?} walk"
            );
        }
        loaded.files
    }};
}

fn all_sites(files: &[LoadedFile]) -> Vec<(Vm, String, Site)> {
    files
        .iter()
        .flat_map(|f| {
            scan_sites(&f.lua)
                .into_iter()
                .map(move |s| (f.vm, f.path.clone(), s))
        })
        .collect()
}

/// Every site in the loaded Lua that takes more values than the 1.12 reference gives must be a
/// client extension, proven, or a listed nil-tolerant read.
#[test]
fn the_loaded_lua_reads_no_more_values_than_the_bindings_give() {
    let files = loaded_or_skip!();
    let sites = all_sites(&files);
    assert!(
        sites.len() > 400,
        "the scan found only {} multi-value call sites",
        sites.len()
    );
    // Positive control: the auction addon's eight-value read is in the scan.
    assert!(
        sites.iter().any(|(vm, file, s)| *vm == Vm::InGame
            && file
                .to_ascii_lowercase()
                .ends_with(r"\blizzard_auctionui.lua")
            && s.callee == "GetAuctionSellItemInfo"
            && s.taken == 8),
        "the scan does not contain Blizzard_AuctionUI.lua's `GetAuctionSellItemInfo` site taking 8"
    );
    let reference = reference();
    let (ingame, glue) = (
        benilla_ui::script::UiScript::new().expect("VM"),
        benilla_ui::script::UiScript::new_glue().expect("VM"),
    );
    let cache: std::cell::RefCell<HashMap<(Vm, String), Option<usize>>> = Default::default();
    let allowed = |vm: Vm, name: &str| -> Option<usize> {
        if reference.library.contains(name) || CAPTURE_DEPENDENT.contains(&name) {
            return None; // base and string library: a callee-defined count
        }
        let s = if vm == Vm::Glue { &glue } else { &ingame };
        if !is_bound(s, name) {
            return None;
        }
        if let Some(r) = cache.borrow().get(&(vm, name.to_string())) {
            return *r;
        }
        let got = match reference.arity(vm, name) {
            // The reference states a count.
            Some(Some(n)) => Some(n),
            // The reference's count is variable (or this VM's table has no row): what the
            // binding answers on the miss rungs is the limit, and a LUA_READS_MORE hit leg holds
            // the rest.
            Some(None) | None => {
                if super::NOT_PROBED.contains(&name) {
                    None
                } else {
                    Some(measured(s, name).unwrap_or(0))
                }
            }
        };
        cache.borrow_mut().insert((vm, name.to_string()), got);
        got
    };
    let found = check_arity(&sites, &allowed, CLIENT_EXTENSIONS, LUA_READS_MORE);
    assert!(
        found.unexplained.is_empty(),
        "{} call sites read more values than the binding gives:\n  {}",
        found.unexplained.len(),
        found.unexplained.join("\n  ")
    );
    assert!(
        found.stale_reads_more.is_empty(),
        "these LUA_READS_MORE rows no site needs any more and must come off: {:?}",
        found.stale_reads_more
    );
    assert!(
        found.wrong_count.is_empty(),
        "these rows state a count other than the largest site they explain:\n  {}",
        found.wrong_count.join("\n  ")
    );
}

/// Each client extension is also true on its hit path, catching cases where empty rungs answer
/// the extended count while the populated rung answers six.
#[test]
fn every_client_extension_answers_its_stated_arity_on_the_hit_path_too() {
    for (name, arity, why) in CLIENT_EXTENSIONS {
        let leg = HIT_LEGS
            .iter()
            .find(|h| h.name == *name)
            .unwrap_or_else(|| panic!("{name} is a CLIENT_EXTENSIONS row with no HIT_LEGS probe"));
        let mut s = benilla_ui::script::UiScript::new().expect("VM");
        (leg.seed)(&mut s);
        let got = s
            .arity(&format!("{name}()"))
            .unwrap_or_else(|e| panic!("{name}() raised on its hit path: {e}"));
        assert_eq!(got, *arity, "{name} answers {got} on the hit path: {why}");
        assert!(
            s.eval::<bool>(&format!("return {}", leg.proof)).unwrap(),
            "{name}: the seed did not reach the hit path, or the extension values are wrong"
        );
    }
    for leg in HIT_LEGS {
        assert!(
            CLIENT_EXTENSIONS.iter().any(|(n, ..)| *n == leg.name),
            "{} has a HIT_LEGS probe but no CLIENT_EXTENSIONS row",
            leg.name
        );
    }
}

/// A variable-length return is measured on the miss rungs by the arity check, which answer 0 or
/// 1; the six rows that exist because of that are held to their stated count on the hit path.
#[test]
fn every_variable_reads_more_row_answers_its_count_on_the_hit_path() {
    let reference = reference();
    for (name, most, _) in LUA_READS_MORE {
        // A row whose reference arity is exact is measured exactly by the arity check.
        let variable = !matches!(reference.arity(Vm::InGame, name), Some(Some(_)));
        let legs: Vec<&ReadsMoreHit> = READS_MORE_HIT_LEGS
            .iter()
            .filter(|h| h.name == *name)
            .collect();
        let unmeasured = NOT_MEASURED_ON_HIT.iter().any(|(n, _)| n == name);
        if !variable {
            assert!(
                legs.is_empty() && !unmeasured,
                "{name} has an exact reference arity: no hit leg or NOT_MEASURED_ON_HIT row"
            );
            continue;
        }
        assert!(
            legs.len() + usize::from(unmeasured) == 1,
            "{name} has a variable reference arity: exactly one READS_MORE_HIT_LEGS probe, or a \
             NOT_MEASURED_ON_HIT row with the reason"
        );
        for leg in legs {
            let mut s = benilla_ui::script::UiScript::new().expect("VM");
            (leg.seed)(&mut s);
            let got = s
                .arity(leg.call)
                .unwrap_or_else(|e| panic!("{} raised on its hit path: {e}", leg.call));
            assert!(
                got >= *most,
                "{}: the hit path answers {got} values, the LUA_READS_MORE row says the Lua reads \
                 {most}",
                leg.call
            );
        }
    }
    for leg in READS_MORE_HIT_LEGS {
        assert!(
            LUA_READS_MORE.iter().any(|(n, ..)| *n == leg.name),
            "{} has a READS_MORE_HIT_LEGS probe but no LUA_READS_MORE row",
            leg.name
        );
    }
    for (name, why) in NOT_MEASURED_ON_HIT {
        assert!(
            LUA_READS_MORE.iter().any(|(n, ..)| n == name),
            "{name} is in NOT_MEASURED_ON_HIT without a LUA_READS_MORE row"
        );
        assert!(
            !why.is_empty(),
            "{name}: NOT_MEASURED_ON_HIT states its reason"
        );
    }
}

/// Every bare global call in `files`, per VM, that no binding in that VM, no Lua file loaded into
/// that VM and no library name accounts for, with its first call (line, file, source line).
fn unbound_calls(
    files: &[LoadedFile],
    bound: &dyn Fn(Vm, &str) -> bool,
    library: &HashSet<String>,
) -> BTreeMap<(Vm, String), (usize, String, String)> {
    let mut defined: HashMap<Vm, HashSet<String>> = HashMap::new();
    let mut calls: BTreeMap<(Vm, String), (usize, String, String)> = BTreeMap::new();
    for f in files {
        lua_defined(&f.lua, defined.entry(f.vm).or_default());
        let locals = lua_locals(&f.lua);
        let mut here = BTreeMap::new();
        scan_calls(&f.lua, &mut here);
        for (n, line) in here {
            if locals.contains(&n) {
                continue; // a local or parameter of this file: not a call to a global here
            }
            let text = f.lua.lines().nth(line - 1).unwrap_or("").trim().to_string();
            calls
                .entry((f.vm, n))
                .or_insert((line, f.path.clone(), text));
        }
    }
    calls.retain(|(vm, n), _| {
        !bound(*vm, n) && !defined.get(vm).is_some_and(|d| d.contains(n)) && !library.contains(n)
    });
    calls
}

/// Every global the loaded Lua calls is bound, defined by some Lua file, or known unbound, each in
/// the VM that loads the calling file.
#[test]
fn every_global_the_loaded_lua_calls_is_bound_defined_or_known_unbound() {
    let files = loaded_or_skip!();
    let reference = reference();
    let (ingame, glue) = (
        benilla_ui::script::UiScript::new().expect("VM"),
        benilla_ui::script::UiScript::new_glue().expect("VM"),
    );
    let bound = |vm: Vm, n: &str| is_bound(if vm == Vm::Glue { &glue } else { &ingame }, n);
    let unbound = unbound_calls(&files, &bound, &reference.library);

    let known: HashSet<(Vm, &str)> = KNOWN_UNBOUND.iter().map(|(vm, n, ..)| (*vm, *n)).collect();
    let new: Vec<String> = unbound
        .iter()
        .filter(|((vm, n), _)| !known.contains(&(*vm, n.as_str())))
        .map(|((vm, n), (line, file, text))| {
            let addr = reference
                .handler(*vm, n)
                .cloned()
                .unwrap_or_else(|| "unknown (not in the 1.12.1 table)".into());
            format!("{n} [{vm:?}] ({file}:{line}), 1.12.1 handler {addr}: {text}")
        })
        .collect();
    assert!(
        new.is_empty(),
        "{} globals are called by the loaded Lua and are neither bound nor defined in their VM: \
         bind them, or add them to KNOWN_UNBOUND with the exe address and reachability:\n  {}",
        new.len(),
        new.join("\n  ")
    );
    let stale: Vec<String> = known
        .iter()
        .filter(|(vm, n)| !unbound.contains_key(&(*vm, n.to_string())))
        .map(|(vm, n)| format!("{n} [{vm:?}]"))
        .collect();
    assert!(
        stale.is_empty(),
        "KNOWN_UNBOUND rows now bound, defined or no longer called in their VM, to remove: {stale:?}"
    );
}

/// Every KNOWN_UNBOUND row states an exe address (or `unknown` with its reason) and reachability.
#[test]
fn every_known_unbound_row_states_its_address_and_reachability() {
    let mut seen = HashSet::new();
    for (vm, name, addr, reach) in KNOWN_UNBOUND {
        assert!(seen.insert((*vm, *name)), "{name} [{vm:?}] is listed twice");
        assert!(
            addr.starts_with("0x") || addr.starts_with("unknown: "),
            "{name}: the address is `0x...` or `unknown: <reason>`, not {addr:?}"
        );
        assert!(
            reach.starts_with("reachable")
                || reach.starts_with("unreachable")
                || reach.starts_with("unknown"),
            "{name}: reachability starts `reachable`, `unreachable` or `unknown`, not {reach:?}"
        );
    }
}

/// A nil-tolerant read is not a client extension: the two lists never share a name.
#[test]
fn the_reads_more_rows_are_not_client_extensions() {
    for (name, ..) in LUA_READS_MORE {
        assert!(
            !CLIENT_EXTENSIONS.iter().any(|(n, ..)| n == name),
            "{name} is both a client extension and a nil-tolerant read"
        );
    }
}

#[cfg(test)]
mod scan_tests {
    use super::*;

    fn sites(lua: &str) -> Vec<(String, usize)> {
        scan_sites(&strip(lua))
            .into_iter()
            .map(|s| (s.callee, s.taken))
            .collect()
    }

    #[test]
    fn a_local_multi_assignment_from_one_global_call_is_a_site() {
        assert_eq!(
            sites("local name, texture, count = GetFoo(1)\nlocal a = Bar()"),
            vec![("GetFoo".to_string(), 3)]
        );
    }

    #[test]
    fn leading_expressions_take_names_off_the_call() {
        assert_eq!(
            sites("local a, b, c = x, GetFoo()"),
            vec![("GetFoo".to_string(), 2)]
        );
        assert!(
            sites("local a, b = x, GetFoo()").is_empty(),
            "one value only"
        );
    }

    #[test]
    fn comments_strings_and_method_calls_are_not_sites() {
        assert!(sites("-- local a, b = GetFoo()\nlocal s = \"a, b = GetFoo()\"").is_empty());
        assert!(sites("local a, b = self:GetFoo()\nlocal c, d = t.GetFoo()").is_empty());
        assert!(sites("local a, b = GetFoo() + 1").is_empty());
    }

    #[test]
    fn a_plain_assignment_after_then_is_a_site() {
        assert_eq!(
            sites("if x then\n  a, b = GetFoo()\nend"),
            vec![("GetFoo".to_string(), 2)]
        );
    }

    #[test]
    fn calls_are_found_and_definitions_are_not() {
        let mut calls = BTreeMap::new();
        scan_calls(
            &strip("function Foo()\n  Bar(1)\n  self:Baz()\n  t.Qux()\nend"),
            &mut calls,
        );
        assert_eq!(calls.keys().collect::<Vec<_>>(), vec!["Bar"]);
    }

    /// Regression shape: the binding answers the reference's six while the Lua takes eight.
    const AUCTION_LUA: &str = "local name, texture, count, quality, canUse, price, maxStack, link = GetAuctionSellItemInfo()";

    fn auction_sites() -> Vec<(Vm, String, Site)> {
        scan_sites(&strip(AUCTION_LUA))
            .into_iter()
            .map(|s| (Vm::InGame, "Blizzard_AuctionUI.lua".to_string(), s))
            .collect()
    }

    #[test]
    fn the_gate_flags_an_under_pushed_extension() {
        let six = |_: Vm, n: &str| (n == "GetAuctionSellItemInfo").then_some(6);
        let found = check_arity(&auction_sites(), &six, &[], &[]);
        assert_eq!(found.unexplained.len(), 1, "{found:?}");
        assert!(found.unexplained[0].contains("GetAuctionSellItemInfo"));
        assert!(found.unexplained[0].contains("8 values"));
    }

    #[test]
    fn a_client_extension_row_explains_the_site_and_a_short_one_does_not() {
        let six = |_: Vm, n: &str| (n == "GetAuctionSellItemInfo").then_some(6);
        let ext: &[(&str, usize, &str)] = &[("GetAuctionSellItemInfo", 8, "x")];
        assert_eq!(
            check_arity(&auction_sites(), &six, ext, &[]),
            ArityFindings::default()
        );
        let short: &[(&str, usize, &str)] = &[("GetAuctionSellItemInfo", 7, "x")];
        assert_eq!(
            check_arity(&auction_sites(), &six, short, &[])
                .unexplained
                .len(),
            1
        );
    }

    #[test]
    fn a_reads_more_row_explains_up_to_its_count_and_goes_stale_when_unused() {
        let six = |_: Vm, n: &str| (n == "GetAuctionSellItemInfo").then_some(6);
        let rm: &[(&str, usize, &str)] = &[("GetAuctionSellItemInfo", 8, "nil-ok")];
        assert_eq!(
            check_arity(&auction_sites(), &six, &[], rm),
            ArityFindings::default()
        );
        let too_few: &[(&str, usize, &str)] = &[("GetAuctionSellItemInfo", 7, "nil-ok")];
        assert_eq!(
            check_arity(&auction_sites(), &six, &[], too_few)
                .unexplained
                .len(),
            1
        );
        let eight = |_: Vm, n: &str| (n == "GetAuctionSellItemInfo").then_some(8);
        assert_eq!(
            check_arity(&auction_sites(), &eight, &[], rm).stale_reads_more,
            vec!["GetAuctionSellItemInfo".to_string()]
        );
    }

    #[test]
    fn a_callee_that_is_not_a_binding_is_left_to_the_bound_check() {
        let none = |_: Vm, _: &str| None;
        assert_eq!(
            check_arity(&auction_sites(), &none, &[], &[]),
            ArityFindings::default()
        );
    }

    #[test]
    fn a_rows_count_must_equal_the_largest_site_it_explains() {
        let six = |_: Vm, n: &str| (n == "GetAuctionSellItemInfo").then_some(6);
        let nine: &[(&str, usize, &str)] = &[("GetAuctionSellItemInfo", 9, "x")];
        let found = check_arity(&auction_sites(), &six, &[], nine);
        assert!(found.unexplained.is_empty() && found.stale_reads_more.is_empty());
        assert_eq!(found.wrong_count.len(), 1, "{found:?}");
        assert!(
            found.wrong_count[0].contains("says 9") && found.wrong_count[0].contains("takes 8")
        );
        // The same for a client extension that states more than any site reads.
        let found = check_arity(&auction_sites(), &six, nine, &[]);
        assert_eq!(found.wrong_count.len(), 1, "{found:?}");
        assert!(found.wrong_count[0].starts_with("CLIENT_EXTENSIONS"));
    }

    #[test]
    fn the_extension_and_nil_rows_explain_in_game_sites_only() {
        let six = |_: Vm, n: &str| (n == "GetAuctionSellItemInfo").then_some(6);
        let ext: &[(&str, usize, &str)] = &[("GetAuctionSellItemInfo", 8, "x")];
        let glue: Vec<(Vm, String, Site)> = auction_sites()
            .into_iter()
            .map(|(_, f, s)| (Vm::Glue, f, s))
            .collect();
        let found = check_arity(&glue, &six, ext, &[]);
        assert_eq!(found.unexplained.len(), 1, "{found:?}");
        assert!(found.unexplained[0].contains("glue VM has no extension"));
    }

    #[test]
    fn a_self_closing_script_tag_does_not_open_a_body() {
        let xml = "<Scripts>\n<Script file=\"X.lua\"/>\n<OnLoad function=\"F\"/>\n<OnShow>\nFoo()\n</OnShow>\n</Scripts>";
        let lua = xml_to_lua(xml);
        let mut calls = BTreeMap::new();
        scan_calls(&strip(&lua), &mut calls);
        assert_eq!(calls.keys().collect::<Vec<_>>(), vec!["Foo"], "{lua:?}");
        assert_eq!(lua.matches('\n').count(), xml.matches('\n').count());
    }

    #[test]
    fn only_a_global_definition_at_statement_start_defines_a_global() {
        let mut d = HashSet::new();
        lua_defined(
            &strip(
                "function A()\nend\n  function B()\nend\nC = 1\nlocal D = 1\nlocal E, F\nt.G = 1\n\
                 function t.H()\nend\n  I = 2\nfunction J(K, L)\nend\nM == 3",
            ),
            &mut d,
        );
        let mut got: Vec<_> = d.iter().map(String::as_str).collect();
        got.sort_unstable();
        assert_eq!(got, ["A", "B", "C", "J"]);
    }

    #[test]
    fn locals_parameters_and_loop_variables_hide_a_name_in_their_file_only() {
        let l = lua_locals(&strip(
            "local function A()\nend\nlocal B, C = 1, 2\nfunction t.F(D, E)\nend\n\
             for k, v in pairs(x) do end\nfor i = 1, 3 do end\nlocal\nG = 1",
        ));
        let mut got: Vec<_> = l.iter().map(String::as_str).collect();
        got.sort_unstable();
        assert_eq!(got, ["A", "B", "C", "D", "E", "i", "k", "v"]);
    }

    fn file(vm: Vm, path: &str, lua: &str) -> LoadedFile {
        LoadedFile {
            path: path.into(),
            vm,
            lua: strip(lua),
        }
    }

    #[test]
    fn a_binding_in_the_other_vm_does_not_satisfy_a_call() {
        let files = [
            file(
                Vm::Glue,
                "ChallengeList.lua",
                "SetSelectedChallengeModes(ids)",
            ),
            file(
                Vm::InGame,
                "Other.lua",
                "SetSelectedChallengeModes(ids)\nHelper()",
            ),
            file(Vm::Glue, "Glue.lua", "function Helper()\nend"),
        ];
        let library = HashSet::new();
        // Bound in the in-game VM only: the glue call stays unbound, the in-game one is satisfied.
        let in_game_only = |vm: Vm, n: &str| vm == Vm::InGame && n == "SetSelectedChallengeModes";
        let unbound = unbound_calls(&files, &in_game_only, &library);
        let keys: Vec<_> = unbound.keys().cloned().collect();
        // `Helper` is defined by a glue file only, so the in-game call is unbound too.
        assert_eq!(
            keys,
            vec![
                (Vm::Glue, "SetSelectedChallengeModes".to_string()),
                (Vm::InGame, "Helper".to_string()),
            ]
        );
        // A glue binding clears the glue call.
        let glue_bound = |vm: Vm, n: &str| vm == Vm::Glue && n == "SetSelectedChallengeModes";
        let keys: Vec<_> = unbound_calls(&files, &glue_bound, &library)
            .keys()
            .cloned()
            .collect();
        assert_eq!(
            keys,
            vec![
                (Vm::InGame, "Helper".to_string()),
                (Vm::InGame, "SetSelectedChallengeModes".to_string()),
            ]
        );
    }

    #[test]
    fn a_local_in_one_file_does_not_hide_the_global_in_another() {
        let files = [
            file(Vm::InGame, "A.lua", "local function Foo()\nend\nFoo()"),
            file(Vm::InGame, "B.lua", "Foo()"),
        ];
        let none = |_: Vm, _: &str| false;
        let unbound = unbound_calls(&files, &none, &HashSet::new());
        assert_eq!(unbound.len(), 1);
        assert_eq!(unbound[&(Vm::InGame, "Foo".to_string())].1, "B.lua");
    }
}
