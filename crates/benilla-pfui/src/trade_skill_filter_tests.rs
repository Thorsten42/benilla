//! `tradeskill/Filter.cpp`: the profession window's filters over 1.12's own list.

use benilla_ui::script::pfui_host::{session, trade_skill_filter};
use benilla_ui::script::{
    ItemSpellLine, ItemTemplateView, TradeSkillDifficulty, TradeSkillReagent, TradeSkillRecipe,
    TradeSkillState, UiScript,
};

const TAILORING: u32 = 197;
const COOKING: u32 = 185;

const ROBE: u32 = 5000;
const BELT: u32 = 5001;
const BOLT: u32 = 2996;

const EVERYTHING: &str =
    "[Consumable] Basic Campfire [Cloth] Silk Robe, Linen Belt [Trade Goods] Bolt of Linen";

fn recipe(
    (spell_id, name): (u32, &str),
    product_item: u32,
    group: (u32, u32, &str),
    difficulty: TradeSkillDifficulty,
    (reagent, have): (Option<&str>, u32),
) -> TradeSkillRecipe {
    TradeSkillRecipe {
        group: Some((group.0, group.1, group.2.into())),
        spell_id,
        name: name.into(),
        difficulty,
        num_available: have,
        icon: None,
        icon_pending: None,
        min_made: 1,
        max_made: 1,
        cooldown: None,
        product_item,
        product_inv_type: 0,
        product_item_level: 1,
        reagents: reagent
            .map(|name| TradeSkillReagent {
                item: 1,
                name: Some(name.into()),
                icon: None,
                need: 1,
                have,
            })
            .into_iter()
            .collect(),
        tools: Vec::new(),
        tools_pending: Vec::new(),
    }
}

/// Four recipes of three groups: a robe that can be made, a belt that is grey, a bolt at a loom,
/// and a fire that needs nothing and makes no item.
fn tailoring(line: u32) -> TradeSkillState {
    use TradeSkillDifficulty::{Easy, Medium, Optimal, Trivial};
    let cloth = (4, 1, "Cloth");
    let mut bolt = recipe(
        (102, "Bolt of Linen"),
        BOLT,
        (7, 0, "Trade Goods"),
        Easy,
        (Some("Linen Cloth"), 0),
    );
    bolt.tools = vec![("Loom".into(), true)];
    TradeSkillState {
        line,
        line_name: "Tailoring".into(),
        rank: 100,
        max_rank: 150,
        recipes: vec![
            recipe(
                (100, "Silk Robe"),
                ROBE,
                cloth,
                Optimal,
                (Some("Silk Thread"), 2),
            ),
            recipe(
                (101, "Linen Belt"),
                BELT,
                cloth,
                Trivial,
                (Some("Linen Cloth"), 0),
            ),
            bolt,
            recipe(
                (103, "Basic Campfire"),
                0,
                (0, 0, "Consumable"),
                Medium,
                (None, 0),
            ),
        ],
    }
}

/// The window open over [`tailoring`], its items' records in the cache and the interface's strings
/// for their texts; `Heard` keeps the two events.
fn stage(store: &session::SessionStore) -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    session::retain(script.lua(), store.clone());
    super::install(&script).unwrap();
    let item = |name: &str, required_level| ItemTemplateView {
        name: name.into(),
        required_level,
        ..Default::default()
    };
    script.set_item_template(
        ROBE,
        ItemTemplateView {
            stats: vec![(7, 6)],
            spell_lines: vec![ItemSpellLine {
                block: 0,
                trigger: 1,
                spell_id: 9,
                text: "Increases healing done by 4.".into(),
                ..Default::default()
            }],
            ..item("Silk Robe", 20)
        },
    );
    script.set_item_template(
        BELT,
        ItemTemplateView {
            resistances: [0, 0, 4, 0, 0, 0],
            description: "It smells of sheep".into(),
            ..item("Linen Belt", 5)
        },
    );
    script.set_item_template(BOLT, item("Bolt of Linen", 0));
    script
        .run(
            r#"
        ITEM_MOD_STAMINA = "%c%d Stamina"
        ITEM_RESIST_SINGLE = "%c%d %s Resistance"
        SPELL_SCHOOL3_CAP = "Nature"
        ITEM_SPELL_TRIGGER_ONEQUIP = "Equip:"
        Heard = ""
        local f = CreateFrame("Frame")
        f:RegisterEvent("TRADE_SKILL_UPDATE")
        f:RegisterEvent("TRADE_SKILL_FILTER_UPDATE")
        f:SetScript("OnEvent", function() Heard = Heard .. event .. " " end)
        function List()
            local out = ""
            for i = 1, GetNumTradeSkills() do
                local name, kind = GetTradeSkillInfo(i)
                if kind == "header" then
                    out = out .. (i > 1 and " " or "") .. "[" .. name .. "] "
                elseif string.sub(out, -1) == " " then
                    out = out .. name
                else
                    out = out .. ", " .. name
                end
            end
            return out
        end
        "#,
        )
        .unwrap();
    script.set_trade_skill(Some(tailoring(TAILORING)));
    script
}

/// The list after `chunk`, and the events it raised.
fn after(script: &UiScript, chunk: &str) -> (String, String) {
    script
        .eval(&format!(
            "Heard = '' {chunk} local heard = Heard return List(), heard"
        ))
        .unwrap()
}

fn list(script: &UiScript, chunk: &str) -> String {
    after(script, chunk).0
}

/// Makeable and skill-ups: a group with nothing left loses its header, a recipe that needs nothing
/// is always makeable, and a flag that stands says nothing.
#[test]
fn the_two_switches_hide_recipes_and_emptied_groups() {
    let store = session::SessionStore::default();
    let script = stage(&store);
    assert_eq!(list(&script, ""), EVERYTHING);
    assert_eq!(
        after(&script, "TradeSkillOnlyShowMakeable(true)"),
        (
            "[Consumable] Basic Campfire [Cloth] Silk Robe".into(),
            "TRADE_SKILL_UPDATE ".into()
        )
    );
    assert_eq!(after(&script, "TradeSkillOnlyShowMakeable()").1, "", "on");
    assert_eq!(
        list(&script, "TradeSkillOnlyShowMakeable(false)"),
        EVERYTHING
    );
    assert_eq!(
        list(&script, "TradeSkillOnlyShowSkillUps(true)"),
        "[Consumable] Basic Campfire [Cloth] Silk Robe [Trade Goods] Bolt of Linen"
    );
    // A folded group keeps its header while something of it is left.
    assert_eq!(
        list(&script, "CollapseTradeSkillSubClass(3)"),
        "[Consumable] Basic Campfire [Cloth]  [Trade Goods] Bolt of Linen"
    );
}

/// The level a recipe's item asks of its wearer; 0 is no bound, and one that makes no item stands.
#[test]
fn the_level_filter_reads_the_items_required_level() {
    let store = session::SessionStore::default();
    let script = stage(&store);
    assert_eq!(
        after(&script, "SetTradeSkillItemLevelFilter(10, 30)"),
        (
            "[Consumable] Basic Campfire [Cloth] Silk Robe".into(),
            "TRADE_SKILL_UPDATE ".into()
        )
    );
    assert_eq!(
        script
            .eval::<(i64, i64)>("return GetTradeSkillItemLevelFilter()")
            .unwrap(),
        (10, 30)
    );
    assert_eq!(
        list(&script, "SetTradeSkillItemLevelFilter(0, 5)"),
        "[Consumable] Basic Campfire [Cloth] Linen Belt [Trade Goods] Bolt of Linen"
    );
    assert_eq!(
        after(&script, "SetTradeSkillItemLevelFilter(0, 5)").1,
        "",
        "the same range"
    );
    assert_eq!(
        list(&script, "SetTradeSkillItemLevelFilter(0, 0)"),
        EVERYTHING
    );
    script
        .run(
            r#"
        local ok, err = pcall(SetTradeSkillItemLevelFilter, 1)
        assert(not ok and string.find(err,
            "Usage: SetTradeSkillItemLevelFilter%(minLevel, maxLevel%)"), err)
        "#,
        )
        .unwrap();
}

/// A name is looked for in the recipe, its reagents and tools, and all its item says.
#[test]
fn the_name_filter_reads_a_recipe_and_its_item() {
    let store = session::SessionStore::default();
    let script = stage(&store);
    for (text, found) in [
        ("ROBE", "[Cloth] Silk Robe"),
        ("silk thr", "[Cloth] Silk Robe"),
        ("loom", "[Trade Goods] Bolt of Linen"),
        ("+6 stamina", "[Cloth] Silk Robe"),
        ("equip: increases healing", "[Cloth] Silk Robe"),
        ("+4 nature resist", "[Cloth] Linen Belt"),
        ("sheep", "[Cloth] Linen Belt"),
        ("campfire", "[Consumable] Basic Campfire"),
        ("dragon", ""),
    ] {
        let (rows, heard) = after(&script, &format!("SetTradeSkillItemNameFilter('{text}')"));
        assert_eq!(rows, found, "{text}");
        assert_eq!(heard, "TRADE_SKILL_FILTER_UPDATE ", "{text}");
    }
    let name = "return GetTradeSkillItemNameFilter()";
    assert_eq!(
        script.eval::<Option<String>>(name).unwrap().as_deref(),
        Some("dragon")
    );
    assert_eq!(
        after(&script, "SetTradeSkillItemNameFilter('DRAGON')").1,
        "",
        "the same text folded"
    );
    assert_eq!(list(&script, "SetTradeSkillItemNameFilter()"), EVERYTHING);
    assert_eq!(script.eval::<Option<String>>(name).unwrap(), None);
}

/// Another skill line clears what belongs to the last one and keeps the skill-up switch; a reload
/// keeps all of it, and a logout forgets the name.
#[test]
fn the_filters_stand_for_their_skill_line() {
    let store = session::SessionStore::default();
    let mut script = stage(&store);
    script
        .run(
            "TradeSkillOnlyShowMakeable(true) TradeSkillOnlyShowSkillUps(true) \
             SetTradeSkillItemNameFilter('robe') SetTradeSkillItemLevelFilter(1, 60)",
        )
        .unwrap();
    assert_eq!(list(&script, ""), "[Cloth] Silk Robe");
    let set =
        "local a, b = GetTradeSkillItemLevelFilter() return a, b, GetTradeSkillItemNameFilter()";
    let reloaded = stage(&store);
    assert_eq!(list(&reloaded, ""), "[Cloth] Silk Robe", "after a reload");
    assert_eq!(
        reloaded.eval::<(i64, i64, Option<String>)>(set).unwrap(),
        (1, 60, Some("robe".into()))
    );
    script.set_trade_skill(Some(tailoring(COOKING)));
    assert_eq!(
        list(&script, ""),
        "[Consumable] Basic Campfire [Cloth] Silk Robe [Trade Goods] Bolt of Linen"
    );
    assert_eq!(
        script.eval::<(i64, i64, Option<String>)>(set).unwrap(),
        (0, 0, None)
    );
    script.run("SetTradeSkillItemNameFilter('robe')").unwrap();
    trade_skill_filter::logout(&store);
    script.set_trade_skill(Some(tailoring(COOKING)));
    assert_eq!(
        script.eval::<(i64, i64, Option<String>)>(set).unwrap(),
        (0, 0, None)
    );
}
