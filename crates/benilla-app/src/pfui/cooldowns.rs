//! The optional Nampower clock reads the GCD leg, never the longest spell cooldown.

use bevy::platform::time::Instant;
use std::time::Duration;

impl super::Record {
    /// What is left of the record's GCD, which runs from its recovery's start.
    fn gcd_remaining(&self, now: Instant) -> Duration {
        (self.recovery.start + self.gcd).saturating_duration_since(now)
    }
}

impl super::Cooldowns {
    pub(crate) fn pfui_gcd_remaining_ms(&self, category: u32) -> f64 {
        let now = Instant::now();
        self.records
            .iter()
            .filter(|record| record.gcd_category == category)
            .map(|record| record.gcd_remaining(now).as_secs_f64() * 1000.0)
            .fold(0.0, f64::max)
    }

    pub(crate) fn pfui_gcd_end(&self, category: u32, clock: &crate::ui_script::UiClock) -> f64 {
        let now = Instant::now();
        self.records
            .iter()
            .filter(|record| {
                record.gcd_category == category && !record.gcd_remaining(now).is_zero()
            })
            .max_by_key(|record| record.gcd_remaining(now))
            .map_or(0.0, |record| {
                // The GCD runs from the recovery's start ([`super::Cooldowns`]' `Record::gcd`).
                let end = record.recovery.start + record.gcd;
                let offset = if end >= clock.anchor {
                    end.duration_since(clock.anchor).as_secs_f64()
                } else {
                    -clock.anchor.duration_since(end).as_secs_f64()
                };
                clock.ui_now + offset
            })
    }
}

impl super::Cooldowns {
    /// Nampower's `GetCooldownFromSpellHistory`: the spell's own, category and global legs still
    /// running, a parked one from now. `item_category` replaces the spell's own category.
    /// Deviation: where two records run the same category, the one with the longest time left
    /// answers, because Nampower takes whichever its walk meets last.
    pub(crate) fn nampower_legs(
        &self,
        spell_id: u32,
        item_id: u32,
        item_category: u32,
        spell: &benilla_formats::SpellDisplay,
        clock: &crate::ui_script::UiClock,
    ) -> benilla_pfui::nampower_items::CooldownLegs {
        use benilla_pfui::nampower_items::{CooldownLegs, Leg};
        let now = Instant::now();
        let ms = |time: Duration| time.as_millis().min(u128::from(u32::MAX)) as u32;
        let longest = |best: &mut Option<Leg>, held: bool, start: Instant, duration: Duration| {
            let start = if held { now } else { start };
            let remaining = ms((start + duration).saturating_duration_since(now));
            if remaining == 0 || best.is_some_and(|leg| leg.remaining >= remaining) {
                return;
            }
            let ahead = start.saturating_duration_since(clock.anchor).as_secs_f64();
            let behind = clock.anchor.saturating_duration_since(start).as_secs_f64();
            *best = Some(Leg {
                start: ((clock.ui_now + ahead - behind) * 1000.0).round() as i64,
                duration: ms(duration),
                remaining,
            });
        };
        let category = match item_category {
            0 => spell.category,
            category => category,
        };
        let mut legs = CooldownLegs {
            base: [
                spell.recovery_ms,
                spell.category_recovery_ms,
                spell.start_recovery_ms,
            ],
            category_id: category,
            gcd_category_id: spell.start_recovery_category,
            ..Default::default()
        };
        for record in &self.records {
            let (held, start) = (record.on_hold, record.recovery.start);
            if record.spell_id == spell_id && record.item_id == item_id {
                longest(&mut legs.own, held, start, record.recovery.duration);
            }
            if category != 0 && record.category == category {
                let timer = record.category_recovery;
                longest(&mut legs.category, held, timer.start, timer.duration);
            }
            if spell.start_recovery_category != 0
                && record.gcd_category == spell.start_recovery_category
            {
                longest(&mut legs.gcd, held, start, record.gcd);
            }
        }
        legs
    }
}
