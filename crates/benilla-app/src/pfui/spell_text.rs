//! The host's half of ClassicAPI's `C_Spell.GetSpellDescription`
//! ([`benilla_ui::script::pfui_host::spell_description`]): a spell's description with its
//! `$`-tokens expanded outside a unit context, at the record's base values, as ClassicAPI
//! documents it: level 0, no spell modifiers, no caster's cost, gender 0, no home inn.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use benilla_ui::script::pfui_host::spell_description::SpellDescriptionQuery;
use benilla_ui::script::pfui_host::spell_effective::{SpellEffective, SpellEffectiveQuery};
use benilla_ui::script::TooltipText;

#[derive(SystemParam)]
pub(crate) struct SpellTextLive<'w> {
    spells: Option<Res<'w, crate::ui_action::Spells>>,
}

impl SpellTextLive<'_> {
    fn describe(&self, id: u32) -> Option<TooltipText> {
        let spells = self.spells.as_deref()?;
        let d = spells.catalog.get(id)?;
        let text = d.description.as_deref().filter(|t| !t.is_empty())?;
        let ctx = benilla_formats::TokenContext {
            durations: &spells.durations,
            radii: &spells.radii,
            ranges: Some(&spells.ranges),
            level: &|_| 0,
            lookup: &|i| spells.catalog.get(i),
            mods: None,
            power_cost: &|_| -1,
            power_per_second: &|d| {
                crate::spell::usable::per_second_cost(d, crate::spell::SpellLevel::Known(0))
            },
            unmodified_points: false,
            gender: &|| 0,
            home_area: &|| None,
            // Never read: the parts leave each template to the VM's read.
            global: &|_| None,
            printf: &crate::ui_script::token_printf,
        };
        let parts =
            benilla_formats::substitute_parts(text, d, &ctx, benilla_formats::ExpandAt::default());
        Some(crate::ui_tooltip::tooltip_text(parts)).filter(|t| !t.is_empty())
    }
}

impl crate::script_calls::live::LiveFamily for SpellTextLive<'_> {
    fn answer(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(|q: &SpellDescriptionQuery| Some(self.describe(q.0)))
    }
}

/// The host's half of [`SpellEffectiveQuery`]: the active player's cost, per-second cost, cast
/// time and range for a spell, through the same helpers the cast path and the tooltip use.
#[derive(SystemParam)]
pub(crate) struct SpellInfoLive<'w, 's> {
    spells: Option<Res<'w, crate::ui_action::Spells>>,
    mods: Option<Res<'w, crate::spell::SpellModifiers>>,
    items: Option<Res<'w, crate::items::Items>>,
    skill_lines: Option<Res<'w, crate::ui_spellbook::SkillLines>>,
    me: Query<'w, 's, &'static crate::net::ObjectStore, With<crate::net::SelfPlayer>>,
    range_units: crate::spell::RangeUnits<'w, 's>,
}

/// `SPELL_ATTR_PASSIVE`: `ReadSpellInfo` reads no cast time for it.
const ATTR_PASSIVE: u32 = 0x40;
/// `SpellRange.dbc`'s melee flag: the getter reads such a row as 0 to 0.
const RANGE_MELEE: u32 = 0x1;

impl SpellInfoLive<'_, '_> {
    fn read(&self, id: u32) -> Option<SpellEffective> {
        let spells = self.spells.as_deref()?;
        let mods = self.mods.as_deref()?;
        let d = spells.catalog.get(id)?;
        let me = self.me.single().ok();
        let skills = crate::spell::PlayerSkills {
            lines: self.skill_lines.as_deref().map(|s| &s.catalog),
            spells: Some(&spells.catalog),
            items: self.items.as_deref(),
        };
        let level = crate::spell::SpellLevel::Player { me, skills };
        let cost = me.map_or(-1, |store| {
            crate::spell::usable::power_cost(d, store, skills, mods)
        });
        let cast_ms = if d.attributes & ATTR_PASSIVE != 0 {
            0
        } else {
            spells.cast_time_unclamped_ms(d, me.map(|store| &store.0), level, mods)
        };
        let row = spells.ranges.get(d.range_index);
        let range = if row.is_some_and(|row| row.flags & RANGE_MELEE != 0) {
            (0.0, 0.0)
        } else {
            let targets = benilla_formats::RangeTargets {
                target: None,
                attack_target: self.range_units.caster_attack_target(),
            };
            mods.min_max_range(d, row, self.range_units.caster(), targets)
                .unwrap_or((0.0, 0.0))
        };
        Some(SpellEffective {
            cost,
            per_second: crate::spell::usable::per_second_cost(d, level),
            cast_ms,
            range,
        })
    }
}

impl crate::script_calls::live::LiveFamily for SpellInfoLive<'_, '_> {
    fn answer(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(|q: &SpellEffectiveQuery| Some(self.read(q.0)))
    }
}
