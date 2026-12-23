//! Nampower's attempt reads: the refusals the cast reports hold for a spell, which a call's
//! attempt left before its host signals them.

impl super::CastReports {
    /// How many refusals of `spell` wait to be signalled.
    pub(crate) fn pfui_refusals(&self, spell: u32) -> usize {
        self.0
            .iter()
            .filter(|(_, report)| {
                matches!(report, super::CastReport::Refused(f) if f.spell_id == spell)
            })
            .count()
    }
}
