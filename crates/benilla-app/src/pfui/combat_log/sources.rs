//! ClassicAPI's `Aura::Source` as the combat log needs it: who cast the aura a slot holds, and
//! which auras the server set back to their full time. `SMSG_SPELL_GO` names a caster and no slot,
//! an aura's arrival in the unit's fields a slot and no caster, in that order. An aura no cast
//! names takes its caster from what armed its unit a moment before (a trigger's cast, a
//! judgement, a talent of the player's), and a refresh the server sends nobody is known from the
//! packet that caused it.
//!
//! Follows ClassicAPI's `aura/Source.cpp`, `aura/JudgementRefresh.cpp`,
//! `turtle/StingingNettle.cpp` and `turtle/DarkHarvest.cpp`.

use std::time::{Duration, Instant};

/// `kSeatWindowMs`: how long a cast's capture waits for its application, a server tick for an
/// instant and a missile's flight for one that travels.
const SEAT_WINDOW: Duration = Duration::from_millis(3000);
/// `kEvictGraceMs`: a cast's capture names an aura the unit's fields do not list yet.
const EVICT_GRACE: Duration = Duration::from_millis(2000);
/// `kJudgeArmTtlMs`, `kTrigAuraArmTtlMs`, `kTrigAppArmTtlMs`, `kPendingModTtlMs`: an arm waits
/// this long for the application it names.
const ARM_TTL: Duration = Duration::from_millis(2000);
/// `kRecentCastTtlMs` and `kRecentCastCount`.
const PLAYER_CAST_TTL: Duration = Duration::from_millis(1500);
const PLAYER_CASTS: usize = 16;
/// `kCacheSize`.
const MAX_INSTANCES: usize = 2048;
/// `kPendingRefreshMax`.
const MAX_REFRESHES: usize = 32;
/// `UNIT_AURA_TOTAL`.
pub(super) const SLOTS: usize = 48;
/// `kCompressStateMax`.
const MAX_COMPRESSED: usize = 16;
/// How often a compressed instance's end moves: the DLL's signal cadence.
const COMPRESS_STEP: Duration = Duration::from_millis(1000);

/// The spells a rule or an arm names: a `SpellFamilyName`, with a `SpellFamilyFlags` mask and a
/// `SpellIconID`, either of which 0 leaves out (`AffectedMatchesRaw`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Selector {
    pub family: u32,
    pub mask: u64,
    pub icon: u32,
}

/// A duration rule's edit (`ApplyModOp`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Edit {
    Refresh,
    Set(Duration),
    Reduce(Duration),
    Remove,
}

/// The `Spell.dbc` facts the rules read.
pub(super) trait Facts {
    /// `SpellAppliesAura`: one of the three effects names an aura.
    fn applies_aura(&self, spell: u32) -> bool;
    /// `SpellDurationMs`: the spell's duration as `caster` casts it, `None` for a spell with
    /// none or a permanent one.
    fn duration(&self, spell: u32, caster: u64) -> Option<Duration>;
    /// `IsJudgementSpell`: a paladin spell that always hits, which only the judgement debuffs are.
    fn judgement(&self, spell: u32) -> bool;
    fn fits(&self, spell: u32, to: Selector) -> bool;
    /// `HasPeriodicDamageOrLeech`: an effect applies periodic damage (3) or periodic leech (53).
    fn drains(&self, spell: u32) -> bool;
    /// `OneHolderPerTarget`: the server keeps one aura of the spell on a unit, whoever casts it
    /// (Sunder Armor, Faerie Fire, most buffs), where two casters' damage over time stand side by
    /// side.
    fn one_holder(&self, spell: u32) -> bool;
    /// `DescriptorSlotOf`: the unit's first slot that holds the spell now.
    fn slot_of(&self, unit: u64, spell: u32) -> Option<u8>;
    /// Whether the unit's `slot` holds the spell now.
    fn holds(&self, unit: u64, slot: u8, spell: u32) -> bool;
}

/// A tick-speed compression (`TickCompression`): while an aura of `trigger` is up, its caster's
/// `affected` auras on the same target tick `percent` faster and keep their tick count, so they
/// lose that share of the time that passes. Turtle's Dark Harvest is the one rule.
#[derive(Clone, Copy, Debug)]
pub(super) struct Compression {
    pub trigger: Selector,
    pub affected: Selector,
    pub percent: u32,
}

/// `CompressState`: one instance under compression, anchored at the end it had when the
/// compression began or when something else last wrote it.
#[derive(Clone, Copy, Debug)]
struct Compressed {
    target: u64,
    caster: u64,
    spell: u32,
    start: Instant,
    anchor: Instant,
    /// The end this table wrote last: another value means a recast or a rule re-stamped it.
    written: Instant,
    stepped: Option<Instant>,
    touched: bool,
}

impl Compressed {
    fn end(&self, now: Instant, percent: u32) -> Instant {
        let cut = now.saturating_duration_since(self.start) * percent / 100;
        self.anchor.checked_sub(cut).unwrap_or(self.anchor)
    }
}

/// One aura instance, identified as the server identifies one: target, spell and caster, or target
/// and spell alone for a spell it keeps once per target ([`Facts::one_holder`]). A cast captures it
/// without a slot; its application seats it in one.
#[derive(Clone, Debug)]
struct Instance {
    target: u64,
    spell: u32,
    /// 0 for an aura nothing named.
    caster: u64,
    /// `casterFromArm`: the caster came from an arm and no cast, so the next application decides
    /// it again.
    from_arm: bool,
    slot: Option<u8>,
    /// `stampMs`: the last write.
    at: Instant,
    /// `durationMs` and `expirationMs`, `None` for an aura with no time.
    duration: Option<Duration>,
    expires: Option<Instant>,
}

impl Instance {
    fn timed(&mut self, duration: Option<Duration>, now: Instant) {
        self.duration = duration;
        self.expires = duration.map(|d| now + d);
    }
}

/// A short table of one-shot arms, each a key with what it carries: arming a key again renews
/// it, a full table gives up its first, and a consumed or timed-out arm is free.
struct Arms<K, V, const MAX: usize>(Vec<(K, V, Instant)>);

impl<K, V, const MAX: usize> Default for Arms<K, V, MAX> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<K: PartialEq, V, const MAX: usize> Arms<K, V, MAX> {
    fn arm(&mut self, key: K, value: V, now: Instant) {
        let fresh = (key, value, now + ARM_TTL);
        let found = self
            .0
            .iter()
            .position(|a| a.0 == fresh.0)
            .or_else(|| self.0.iter().position(|a| a.2 <= now));
        match found {
            Some(i) => self.0[i] = fresh,
            None if self.0.len() < MAX => self.0.push(fresh),
            None => self.0[0] = fresh,
        }
    }

    fn consume(&mut self, now: Instant, fits: impl Fn(&K, &V) -> bool) -> Option<(K, V)> {
        let i = self.0.iter().position(|a| a.2 > now && fits(&a.0, &a.1))?;
        let (key, value, _) = self.0.remove(i);
        Some((key, value))
    }
}

#[derive(Default)]
pub(super) struct Sources {
    list: Vec<Instance>,
    /// `g_trigAuraArms`: `(victim, aura, caster)`, the aura a trigger's cast may land.
    triggered: Arms<(u64, u32, u64), (), 8>,
    /// `g_judgeArms`: `(victim, paladin)`.
    judged: Arms<(u64, u64), (), 4>,
    /// `g_trigAppArms`: `(victim, the auras)`, with the percent of their time the player's
    /// trigger gives them.
    scaled: Arms<(u64, Selector), u32, 8>,
    /// `g_pendingMods`: `(target, the auras)`, with the caster and the edit of a rule whose
    /// trigger makes the aura it edits.
    pending: Arms<(u64, Selector), (u64, Edit), 8>,
    /// `g_recentCasts`: the player's aura casts.
    player_casts: Vec<(u32, Instant)>,
    /// `g_pendingRefreshes`: `(unit, spell, slot)`.
    refreshed: Vec<(u64, u32, Option<u8>)>,
    /// `g_compressStates`, each with its rule's percent.
    compressed: Vec<(Compressed, u32)>,
    /// The losses this frame's packets still bring, `(unit, spell, slot)`: the unit's fields no
    /// longer show such an aura, which the DLL still reads there at an earlier packet.
    leaving: std::collections::HashSet<(u64, u32, u8)>,
}

impl Sources {
    /// `FindByCaster`.
    fn by_caster(&self, target: u64, spell: u32, caster: u64) -> Option<usize> {
        self.list
            .iter()
            .position(|i| i.target == target && i.spell == spell && i.caster == caster)
    }

    /// `FindOldestUnbound`: the capture an application seats, the oldest one still waiting
    /// inside the seat window, as the server gives slots in cast order.
    fn oldest_unbound(&self, target: u64, spell: u32, now: Instant) -> Option<usize> {
        self.list
            .iter()
            .enumerate()
            .filter(|(_, i)| {
                i.target == target
                    && i.spell == spell
                    && i.slot.is_none()
                    && now.saturating_duration_since(i.at) <= SEAT_WINDOW
            })
            .min_by_key(|(_, i)| i.at)
            .map(|(at, _)| at)
    }

    /// `FindSole`: the one instance of `spell` on `target`, none when there are several.
    fn sole(&self, target: u64, spell: u32) -> Option<usize> {
        let mut of = self
            .list
            .iter()
            .enumerate()
            .filter(|(_, i)| i.target == target && i.spell == spell);
        let (first, _) = of.next()?;
        of.next().is_none().then_some(first)
    }

    /// `FindHolder`: the unit's one instance of a spell the server keeps once per target, whoever
    /// cast it: the one seated in a slot that holds the spell, else a capture still waiting for its
    /// slot. One seated in a slot that has since changed is stale, so it is never the holder.
    fn holder(&self, target: u64, spell: u32, facts: &impl Facts) -> Option<usize> {
        let mut waiting = None;
        for (at, i) in self.list.iter().enumerate() {
            if i.target != target || i.spell != spell {
                continue;
            }
            match i.slot {
                None => waiting = waiting.or(Some(at)),
                Some(slot)
                    if self.leaving.contains(&(target, spell, slot))
                        || facts.holds(target, slot, spell) =>
                {
                    return Some(at);
                }
                Some(_) => {}
            }
        }
        waiting
    }

    /// The losses the frame's packets bring, before the first of them is read.
    pub(super) fn leaving(&mut self, losses: impl IntoIterator<Item = (u64, u32, u8)>) {
        self.leaving.clear();
        self.leaving.extend(losses);
    }

    /// `FindInstance`: the instance seated in `slot`, else the unit's sole one of the spell.
    fn instance(&self, target: u64, spell: u32, slot: u8) -> Option<usize> {
        self.list
            .iter()
            .position(|i| i.target == target && i.spell == spell && i.slot == Some(slot))
            .or_else(|| self.sole(target, spell))
    }

    /// `SignalEntryRefreshed`.
    fn signal(&mut self, i: usize) {
        let Instance {
            target,
            spell,
            slot,
            ..
        } = self.list[i];
        self.refreshed(target, spell, slot);
    }

    /// `SignalRefreshed`: one refresh of a unit's spell a frame, in the slot first named.
    pub(super) fn refreshed(&mut self, unit: u64, spell: u32, slot: Option<u8>) {
        if unit == 0 || spell == 0 {
            return;
        }
        let known = self
            .refreshed
            .iter()
            .position(|(u, s, _)| (*u, *s) == (unit, spell));
        match known {
            Some(i) => self.refreshed[i].2 = self.refreshed[i].2.or(slot),
            None if self.refreshed.len() < MAX_REFRESHES => {
                self.refreshed.push((unit, spell, slot));
            }
            None => {}
        }
    }

    /// `RestampPlayerChannel`: the player's channel `spell` pushed back to `remaining` ends its
    /// auras on every target it hit then too (the server's `DelaySpellAuraHolder`).
    pub(super) fn restamp_channel(
        &mut self,
        player: u64,
        spell: u32,
        remaining: Duration,
        now: Instant,
    ) {
        if player == 0 || spell == 0 {
            return;
        }
        for i in &mut self.list {
            if i.caster == player && i.spell == spell {
                i.expires = Some(now + remaining);
                i.at = now;
            }
        }
    }

    /// The frame's refreshes, for `FlushRefreshes`.
    pub(super) fn take_refreshed(&mut self) -> Vec<(u64, u32, Option<u8>)> {
        std::mem::take(&mut self.refreshed)
    }

    /// `ApplyModOp`.
    fn edit(&mut self, i: usize, edit: Edit, now: Instant) {
        match edit {
            Edit::Refresh => {
                if let Some(duration) = self.list[i].duration {
                    self.list[i].expires = Some(now + duration);
                    self.signal(i);
                }
            }
            Edit::Set(duration) => {
                self.list[i].timed(Some(duration), now);
                self.signal(i);
            }
            // Shaved to its end or past it, the server removes the aura.
            Edit::Reduce(by) => {
                if let Some(end) = self.list[i].expires {
                    if end.saturating_duration_since(now) > by {
                        self.list[i].expires = Some(end - by);
                    } else {
                        self.list.swap_remove(i);
                    }
                }
            }
            Edit::Remove => {
                self.list.swap_remove(i);
            }
        }
    }

    /// `ConsumePendingMods`: the edit a rule armed for an aura its trigger makes, which also
    /// names the trigger's caster on an aura that has none.
    fn consume_pending(&mut self, i: usize, now: Instant, facts: &impl Facts) {
        let Instance {
            target,
            spell,
            caster,
            ..
        } = self.list[i];
        let Some((_, (by, edit))) = self.pending.consume(now, |(unit, to), (by, _)| {
            *unit == target && (caster == 0 || caster == *by) && facts.fits(spell, *to)
        }) else {
            return;
        };
        self.list[i].caster = by;
        self.edit(i, edit, now);
    }

    /// `StoreFromCast`: a cast's hit. A second caster of the spell opens its own instance; a
    /// recast by the same caster, or the first cast seen on a lone instance without a caster,
    /// is that one's refresh. Of a spell the server keeps once per target, any cast is the
    /// holder's refresh and makes it this caster's: often no aura field changes then.
    pub(super) fn cast(
        &mut self,
        target: u64,
        spell: u32,
        caster: u64,
        now: Instant,
        facts: &impl Facts,
    ) {
        if target == 0 || spell == 0 {
            return;
        }
        let duration = facts.duration(spell, caster);
        let found = if facts.one_holder(spell) {
            self.holder(target, spell, facts)
        } else {
            self.by_caster(target, spell, caster).or_else(|| {
                self.sole(target, spell)
                    .filter(|&i| self.list[i].caster == 0)
            })
        };
        let i = match found {
            Some(i) => {
                let instance = &mut self.list[i];
                (instance.at, instance.caster, instance.from_arm) = (now, caster, false);
                instance.timed(duration, now);
                self.signal(i);
                i
            }
            None => {
                self.list.push(Instance {
                    target,
                    spell,
                    caster,
                    from_arm: false,
                    slot: None,
                    at: now,
                    duration,
                    expires: duration.map(|d| now + d),
                });
                self.list.len() - 1
            }
        };
        self.consume_pending(i, now, facts);
    }

    /// `RememberPlayerCast`: an aura cast of the player's, for an application its capture was
    /// not filed under (a cast with no hit list is filed under the caster).
    pub(super) fn player_cast(&mut self, spell: u32, now: Instant) {
        if let Some(known) = self.player_casts.iter_mut().find(|c| c.0 == spell) {
            known.1 = now;
            return;
        }
        if self.player_casts.len() == PLAYER_CASTS {
            self.player_casts.remove(0);
        }
        self.player_casts.push((spell, now));
    }

    /// `StampApplication` and `StoreFromApplication`: `spell` arrived in `slot`, or its stack
    /// count there changed. The caster is asked of what armed the unit, in the DLL's order: the
    /// player's scaled trigger, a trigger's cast, the player's own cast of the spell, a
    /// judgement, and `carrier`, who carries a party aura. It names an aura no cast owns: an
    /// instance a cast captured keeps its caster.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply(
        &mut self,
        target: u64,
        spell: u32,
        slot: u8,
        me: u64,
        now: Instant,
        facts: &impl Facts,
        carrier: impl FnOnce() -> u64,
    ) {
        if target == 0 || spell == 0 || !facts.applies_aura(spell) {
            return;
        }
        let (mut caster, mut duration, mut from_arm) = (0, None, false);
        if let Some((_, percent)) = self.scaled.consume(now, |(unit, to), _| {
            *unit == target && facts.fits(spell, *to)
        }) {
            if let Some(base) = facts.duration(spell, me) {
                caster = me;
                duration = Some(scale(base, percent));
            }
        }
        if caster == 0 {
            if let Some(((_, _, by), ())) = self
                .triggered
                .consume(now, |(unit, aura, _), _| *unit == target && *aura == spell)
            {
                (caster, from_arm) = (by, by != 0);
                duration = facts.duration(spell, by);
            }
        }
        if caster == 0 {
            let mine = self
                .player_casts
                .iter()
                .any(|c| c.0 == spell && now.saturating_duration_since(c.1) <= PLAYER_CAST_TTL);
            caster = if mine { me } else { 0 };
            duration = facts.duration(spell, caster);
            if caster == 0 && facts.judgement(spell) {
                caster = self
                    .judged
                    .consume(now, |(unit, _), _| *unit == target)
                    .map_or(0, |((_, paladin), ())| paladin);
            }
        }
        if caster == 0 {
            caster = carrier();
            if caster != 0 {
                duration = facts.duration(spell, caster);
            }
        }
        let found = self
            .list
            .iter()
            .position(|i| i.target == target && i.spell == spell && i.slot == Some(slot))
            .or_else(|| self.oldest_unbound(target, spell, now));
        let Some(i) = found else {
            self.list.push(Instance {
                target,
                spell,
                caster,
                from_arm,
                slot: Some(slot),
                at: now,
                duration,
                expires: duration.map(|d| now + d),
            });
            self.consume_pending(self.list.len() - 1, now, facts);
            return;
        };
        (self.list[i].at, self.list[i].slot) = (now, Some(slot));
        // A rule's edit is newer than the cast the instance came from, and adopts it.
        self.consume_pending(i, now, facts);
        let instance = &mut self.list[i];
        if instance.caster != 0 && !instance.from_arm {
            return;
        }
        if caster != 0 || instance.from_arm {
            instance.caster = caster;
        }
        instance.from_arm = from_arm;
        instance.timed(duration, now);
    }

    /// The caster of the instance `slot` holds, 0 for none.
    pub(super) fn caster(&self, target: u64, spell: u32, slot: u8) -> u64 {
        self.instance(target, spell, slot)
            .map_or(0, |i| self.list[i].caster)
    }

    /// `Get`: the caster, applied duration and expiry of the instance `slot` holds (the seated
    /// one, else the unit's sole one of the spell), as `UnitAura` reports them.
    pub(super) fn get(
        &self,
        target: u64,
        spell: u32,
        slot: u8,
    ) -> Option<(u64, Option<Duration>, Option<Instant>)> {
        let i = &self.list[self.instance(target, spell, slot)?];
        Some((i.caster, i.duration, i.expires))
    }

    /// `RefreshDurationByFamily`: `caster`'s first instance on `unit` of the auras `to` names
    /// goes back to its own applied time (the server's `RefreshHolder`), one with no caster is
    /// claimed, and the refresh is signalled; an instance with no time is left. Its spell, if any.
    pub(super) fn refresh_family(
        &mut self,
        unit: u64,
        to: Selector,
        caster: u64,
        now: Instant,
        facts: &impl Facts,
    ) -> Option<u32> {
        if unit == 0 || (to.mask == 0 && to.icon == 0) || caster == 0 {
            return None;
        }
        let i = self.list.iter().position(|e| {
            e.target == unit
                && (e.caster == 0 || e.caster == caster)
                && facts.fits(e.spell, to)
                && e.duration.is_some()
        })?;
        let e = &mut self.list[i];
        if e.caster == 0 {
            e.caster = caster;
        }
        e.expires = e.duration.map(|d| now + d);
        e.at = now;
        let spell = e.spell;
        self.signal(i);
        Some(spell)
    }

    /// The units any instance names.
    pub(super) fn units(&self) -> std::collections::HashSet<u64> {
        self.list.iter().map(|i| i.target).collect()
    }

    /// `Evict`: the aura left `slot`, and its instance goes. An aura the server keeps once per
    /// target can have moved instead: another caster's copy takes the first free slot, and the
    /// unit's fields list it there already. The instance that copy's cast just wrote follows it;
    /// an older one is the replaced holder's.
    pub(super) fn remove(
        &mut self,
        target: u64,
        spell: u32,
        slot: u8,
        now: Instant,
        facts: &impl Facts,
    ) {
        self.leaving.remove(&(target, spell, slot));
        let Some(i) = self.instance(target, spell, slot) else {
            return;
        };
        let seated = |to: u8| {
            self.list
                .iter()
                .any(|e| (e.target, e.spell, e.slot) == (target, spell, Some(to)))
        };
        let moved = facts.slot_of(target, spell).filter(|&to| {
            to != slot
                && now.saturating_duration_since(self.list[i].at) <= SEAT_WINDOW
                && !seated(to)
                && facts.one_holder(spell)
        });
        if moved.is_some() {
            self.list[i].slot = moved;
        } else {
            self.list.swap_remove(i);
        }
    }

    /// `ArmJudgementAttribution`: `paladin`'s Judgement went off at `victim`, and the debuff the
    /// server casts for it, with no packet, is theirs.
    pub(super) fn arm_judgement(&mut self, victim: u64, paladin: u64, now: Instant) {
        self.judged.arm((victim, paladin), (), now);
    }

    /// `RefreshJudgementsImpl`: the server sets `attacker`'s judgement debuffs on `unit` back to
    /// their full time, at a Judgement cast and at each melee swing that dealt damage. The cast
    /// is proof of ownership, so with `adopt` it also claims a debuff with no caster; a swing
    /// is none.
    pub(super) fn judgements(
        &mut self,
        unit: u64,
        attacker: u64,
        adopt: bool,
        now: Instant,
        facts: &impl Facts,
    ) {
        if unit == 0 || attacker == 0 {
            return;
        }
        for i in 0..self.list.len() {
            let e = &mut self.list[i];
            if e.target != unit || (e.caster != attacker && !(adopt && e.caster == 0)) {
                continue;
            }
            let Some(duration) = e.duration.filter(|_| facts.judgement(e.spell)) else {
                continue;
            };
            (e.caster, e.at, e.expires) = (attacker, now, Some(now + duration));
            self.signal(i);
        }
    }

    /// `ApplyTriggeredAuras`, one unit a cast hit: `aura` is a spell an effect of the cast
    /// triggers, whose own cast packet may never come. Its application is armed for `caster`;
    /// the instance on the unit it refreshes, by [`Sources::cast`]'s identity (`listed`: the
    /// unit's fields still show the spell), is cast again in place.
    pub(super) fn triggered(
        &mut self,
        victim: u64,
        aura: u32,
        caster: u64,
        listed: bool,
        now: Instant,
        facts: &impl Facts,
    ) {
        self.triggered.arm((victim, aura, caster), (), now);
        let held = if facts.one_holder(aura) {
            self.holder(victim, aura, facts)
        } else {
            self.by_caster(victim, aura, caster)
        };
        if listed && held.is_some() {
            self.cast(victim, aura, caster, now, facts);
        }
    }

    /// `ArmTargetTriggers`, one unit a spell of the player's hit: a talent of theirs may cast
    /// `aura` on it, with no packet. A talent that always does (`certain`) refreshes the copy
    /// the player holds there (`RefreshCertainTrigger`; `held` reads a slot of the unit's as
    /// `(spell, stacks)`), and at the aura's most stacks nothing more will come, so no arm is
    /// left for another caster's copy to take.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn target_trigger(
        &mut self,
        victim: u64,
        aura: u32,
        me: u64,
        certain: bool,
        max_stacks: u32,
        held: impl Fn(u8) -> Option<(u32, u32)>,
        now: Instant,
        facts: &impl Facts,
    ) {
        let mut at_max = false;
        let mine = self
            .by_caster(victim, aura, me)
            .filter(|_| certain)
            .and_then(|i| Some((i, self.list[i].slot?)))
            .and_then(|(i, slot)| Some((i, held(slot).filter(|(spell, _)| *spell == aura)?.1)));
        if let Some((i, stacks)) = mine {
            if let Some(duration) = facts.duration(aura, me) {
                self.list[i].at = now;
                self.list[i].timed(Some(duration), now);
                self.signal(i);
                at_max = max_stacks <= 1 || stacks >= max_stacks;
            }
        }
        if !at_max {
            self.triggered.arm((victim, aura, me), (), now);
        }
    }

    /// `ArmTriggeredApplications`, one unit a trigger of the player's hit: the server adds one
    /// of `auras` there at `percent` of its time, with no cast (Turtle's Stinging Nettle). One
    /// the player already holds there, or one with no caster, is added again in place
    /// (`RefreshTriggeredExisting`) unless the player's has more time left than that; a fresh
    /// one is armed.
    pub(super) fn scaled_trigger(
        &mut self,
        victim: u64,
        me: u64,
        auras: Selector,
        percent: u32,
        now: Instant,
        facts: &impl Facts,
    ) {
        for i in 0..self.list.len() {
            let e = &self.list[i];
            let mine = e.caster == me;
            if e.target != victim || !(mine || e.caster == 0) || !facts.fits(e.spell, auras) {
                continue;
            }
            let Some(base) = facts.duration(e.spell, me) else {
                continue;
            };
            let span = scale(base, percent);
            if mine
                && e.expires
                    .is_some_and(|end| end.saturating_duration_since(now) > span)
            {
                continue;
            }
            let e = &mut self.list[i];
            (e.caster, e.at) = (me, now);
            e.timed(Some(span), now);
            self.signal(i);
            break;
        }
        self.scaled.arm((victim, auras), percent, now);
    }

    /// `ApplyDurationModifiers`, one rule on one unit its trigger hit: the first of `auras`
    /// there that is `caster`'s, or no one's and then theirs, takes the edit; a refresh or a
    /// set is also armed for an aura the trigger itself makes.
    pub(super) fn rule(
        &mut self,
        target: u64,
        caster: u64,
        auras: Selector,
        edit: Edit,
        now: Instant,
        facts: &impl Facts,
    ) {
        let found = self.list.iter().position(|e| {
            e.target == target
                && (e.caster == 0 || e.caster == caster)
                && facts.fits(e.spell, auras)
        });
        if let Some(i) = found {
            self.list[i].caster = caster;
            self.edit(i, edit, now);
        }
        if matches!(edit, Edit::Refresh | Edit::Set(_)) {
            self.pending.arm((target, auras), (caster, edit), now);
        }
    }

    /// `ApplyTickCompressions`, each world tick ahead of the sweep: under each of `rules`, an
    /// instance of the trigger that is still up (its caster known, its time not run out) drains
    /// its caster's affected instances on the same target. The math is anchored: an instance's end
    /// is its anchor less the share of the time since, so the frame rate cannot drift it; a
    /// trigger that ended leaves the end where it drained to.
    //
    // Deviation: a compressed instance's end moves once a second, where the DLL moves it every
    // tick and signals once a second, because here a moved end is itself the `UNIT_AURA` (the
    // getters read the published copy) and one a frame would flood the listeners.
    pub(super) fn compress(&mut self, now: Instant, rules: &[Compression], facts: &impl Facts) {
        if rules.is_empty() && self.compressed.is_empty() {
            return;
        }
        for (state, _) in &mut self.compressed {
            state.touched = false;
        }
        for rule in rules {
            let triggers: Vec<(u64, u64)> = self
                .list
                .iter()
                .filter(|t| t.caster != 0 && !t.expires.is_some_and(|end| now >= end))
                .filter(|t| facts.fits(t.spell, rule.trigger))
                .map(|t| (t.target, t.caster))
                .collect();
            for (target, caster) in triggers {
                for i in 0..self.list.len() {
                    let e = &self.list[i];
                    let Some(end) = e.expires else { continue };
                    if (e.target, e.caster) != (target, caster)
                        || !facts.fits(e.spell, rule.affected)
                        || !facts.drains(e.spell)
                    {
                        continue;
                    }
                    let key = (target, caster, e.spell);
                    let known = self
                        .compressed
                        .iter()
                        .position(|(s, _)| (s.target, s.caster, s.spell) == key);
                    let at = match known {
                        Some(at) => at,
                        None if self.compressed.len() < MAX_COMPRESSED => {
                            let fresh = Compressed {
                                target,
                                caster,
                                spell: e.spell,
                                start: now,
                                anchor: end,
                                written: end,
                                stepped: None,
                                touched: false,
                            };
                            self.compressed.push((fresh, rule.percent));
                            self.compressed.len() - 1
                        }
                        None => continue,
                    };
                    let (state, percent) = &mut self.compressed[at];
                    *percent = rule.percent;
                    if end != state.written {
                        (state.start, state.anchor) = (now, end);
                    }
                    state.touched = true;
                    let due = state
                        .stepped
                        .is_none_or(|at| now.saturating_duration_since(at) >= COMPRESS_STEP);
                    if due {
                        state.written = state.end(now, *percent);
                        state.stepped = Some(now);
                        self.list[i].expires = Some(state.written);
                    } else {
                        state.written = end;
                    }
                }
            }
        }
        // The trigger is gone: the instance keeps the end it drained to by now.
        let (live, done): (Vec<_>, Vec<_>) = std::mem::take(&mut self.compressed)
            .into_iter()
            .partition(|(state, _)| state.touched);
        self.compressed = live;
        for (state, percent) in done {
            let found = self.list.iter_mut().find(|e| {
                (e.target, e.caster, e.spell) == (state.target, state.caster, state.spell)
                    && e.expires == Some(state.written)
            });
            if let Some(e) = found {
                e.expires = Some(state.end(now, percent));
            }
        }
    }

    /// `OnWorldTick`'s sweep, `EvictAbsent` and `Claim`'s order when the table is full. `slots`
    /// reads a unit's aura slots when it is in view. An instance whose time ran out goes unless
    /// its unit still shows the spell; on a unit showing any aura, one older than the grace goes
    /// when its slot no longer holds its spell (unseated: when no slot does).
    //
    // Deviation: `EvictAbsent` runs here for every unit in view, where the DLL runs it for a unit
    // whose auras a script asks for, because the combat log names casters on units no script asks
    // about.
    pub(super) fn sweep(&mut self, now: Instant, slots: impl Fn(u64) -> Option<[u32; SLOTS]>) {
        let mut orphans = Vec::new();
        let mut index = 0;
        self.list.retain(|e| {
            let ids = slots(e.target);
            let listed = ids.is_some_and(|ids| ids.contains(&e.spell));
            let seated = match (ids, e.slot) {
                (Some(ids), Some(slot)) => ids.get(usize::from(slot)) == Some(&e.spell),
                _ => listed,
            };
            let ran_out = e.expires.is_some_and(|end| now >= end) && !listed;
            let absent = ids.is_some_and(|ids| ids.iter().any(|id| *id != 0))
                && now.saturating_duration_since(e.at) >= EVICT_GRACE
                && !seated;
            let keep = !ran_out && !absent;
            if keep {
                if !listed {
                    orphans.push(index);
                }
                index += 1;
            }
            keep
        });
        // A full table gives up the instances no unit in view backs, oldest first, then the
        // oldest of all.
        while self.list.len() > MAX_INSTANCES {
            let oldest = |of: &mut dyn Iterator<Item = usize>| of.min_by_key(|&i| self.list[i].at);
            let Some(i) =
                oldest(&mut orphans.iter().copied()).or_else(|| oldest(&mut (0..self.list.len())))
            else {
                break;
            };
            self.list.remove(i);
            orphans.retain(|o| *o != i);
            for o in &mut orphans {
                *o -= usize::from(*o > i);
            }
        }
    }
}

/// `max(1, base * percent / 100)`, the server's scaled duration.
fn scale(base: Duration, percent: u32) -> Duration {
    (base * percent / 100).max(Duration::from_millis(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Corruption 172 and Mark of the Wild 1126 last 18 s, the judgement debuff 21183 10 s,
    /// Serpent Sting 1978 15 s; Fire Vulnerability 22959 lasts 30 s and Scorch 2948 applies no
    /// aura. The server keeps one Sunder Armor 7386, of 18 s here, on a unit. No unit is in view.
    struct Dbc;

    const STING: Selector = Selector {
        family: 9,
        mask: 0x4000,
        icon: 0,
    };

    impl Facts for Dbc {
        fn applies_aura(&self, spell: u32) -> bool {
            spell != 2948
        }
        fn duration(&self, spell: u32, _: u64) -> Option<Duration> {
            let secs = match spell {
                21183 => 10,
                1978 => 15,
                22959 => 30,
                2948 | 13159 => return None,
                _ => 18,
            };
            Some(Duration::from_secs(secs))
        }
        fn judgement(&self, spell: u32) -> bool {
            spell == 21183
        }
        fn fits(&self, spell: u32, to: Selector) -> bool {
            (to == STING && spell == 1978)
                || (to == HARVEST && spell == 52550)
                || (to == AFFLICTION && spell == 172)
        }
        fn drains(&self, spell: u32) -> bool {
            spell == 172
        }
        fn one_holder(&self, spell: u32) -> bool {
            spell == 7386
        }
        fn slot_of(&self, _: u64, _: u32) -> Option<u8> {
            None
        }
        fn holds(&self, _: u64, _: u8, _: u32) -> bool {
            false
        }
    }

    /// [`Dbc`] with units in view: what their fields show, `(unit, slot, spell)`.
    struct Shown<'a>(&'a [(u64, u8, u32)]);

    impl Facts for Shown<'_> {
        fn applies_aura(&self, spell: u32) -> bool {
            Dbc.applies_aura(spell)
        }
        fn duration(&self, spell: u32, caster: u64) -> Option<Duration> {
            Dbc.duration(spell, caster)
        }
        fn judgement(&self, spell: u32) -> bool {
            Dbc.judgement(spell)
        }
        fn fits(&self, spell: u32, to: Selector) -> bool {
            Dbc.fits(spell, to)
        }
        fn drains(&self, spell: u32) -> bool {
            Dbc.drains(spell)
        }
        fn one_holder(&self, spell: u32) -> bool {
            Dbc.one_holder(spell)
        }
        fn slot_of(&self, unit: u64, spell: u32) -> Option<u8> {
            let shown = self.0.iter().find(|s| (s.0, s.2) == (unit, spell));
            shown.map(|s| s.1)
        }
        fn holds(&self, unit: u64, slot: u8, spell: u32) -> bool {
            self.0.contains(&(unit, slot, spell))
        }
    }

    /// Sunder Armor: another warrior's cast on the unit that has one makes it theirs with its full
    /// time, though no aura field changes.
    #[test]
    fn a_second_casters_copy_of_a_shared_aura_is_its_refresh() {
        let ms = clock();
        let mut sources = Sources::default();
        let shown = Shown(&[(9, 32, 7386)]);
        let full = Some(Duration::from_secs(18));
        sources.cast(9, 7386, 1, ms(0), &Shown(&[]));
        sources.apply(9, 7386, 32, 7, ms(100), &shown, NOBODY);
        assert_eq!(sources.get(9, 7386, 32), Some((1, full, Some(ms(18_000)))));
        assert!(sources.take_refreshed().is_empty());
        sources.cast(9, 7386, 2, ms(10_000), &shown);
        assert_eq!(sources.take_refreshed(), [(9, 7386, Some(32))]);
        assert_eq!(sources.get(9, 7386, 32), Some((2, full, Some(ms(28_000)))));
        // The stack it added keeps the caster.
        sources.apply(9, 7386, 32, 7, ms(10_100), &shown, NOBODY);
        assert_eq!(sources.caster(9, 7386, 32), 2);
        // A trigger's cast is the holder's refresh too.
        sources.triggered(9, 7386, 3, true, ms(11_000), &shown);
        assert_eq!(sources.caster(9, 7386, 32), 3);
        assert_eq!(sources.list.len(), 1);
        // Its slot changed while the unit was out of sight: a cast waits for a slot of its own.
        sources.cast(9, 7386, 4, ms(12_000), &Shown(&[(9, 32, 172)]));
        assert_eq!(sources.list.len(), 2);
        assert_eq!(sources.list[1].slot, None);
    }

    /// The new copy can take a lower free slot, which comes as a loss and an arrival, and the
    /// fields show both by the time the frame's packets are read.
    #[test]
    fn a_shared_aura_that_moves_keeps_the_caster_its_cast_gave_it() {
        let ms = clock();
        let mut sources = Sources::default();
        let after = Shown(&[(9, 33, 7386)]);
        sources.cast(9, 7386, 1, ms(0), &Shown(&[]));
        sources.apply(9, 7386, 35, 7, ms(100), &Shown(&[(9, 35, 7386)]), NOBODY);
        sources.leaving([(9, 7386, 35)]);
        sources.cast(9, 7386, 2, ms(20_000), &after);
        sources.remove(9, 7386, 35, ms(20_000), &after);
        sources.apply(9, 7386, 33, 7, ms(20_000), &after, NOBODY);
        assert_eq!(sources.list.len(), 1);
        assert_eq!(
            sources.get(9, 7386, 33),
            Some((2, Some(Duration::from_secs(18)), Some(ms(38_000))))
        );
        // With no cast seen it is the replaced holder's, and goes with its slot.
        sources.remove(9, 7386, 33, ms(40_000), &Shown(&[(9, 32, 7386)]));
        assert!(sources.list.is_empty());
    }

    const HARVEST: Selector = Selector {
        family: 5,
        mask: 0x40_0000_0000,
        icon: 0,
    };
    const AFFLICTION: Selector = Selector {
        family: 5,
        mask: 0x2,
        icon: 0,
    };

    /// Turtle's Dark Harvest: while the warlock's channel is on the target, their Corruption there
    /// loses 30 % of the time that passes, a second at a step; another caster's does not, and the
    /// channel's end leaves the drained time standing.
    #[test]
    fn a_tick_compression_drains_the_casters_own_dots_while_its_trigger_is_up() {
        let at = clock();
        let rules = [Compression {
            trigger: HARVEST,
            affected: AFFLICTION,
            percent: 30,
        }];
        let mut sources = Sources::default();
        let (lock, other, mob) = (7, 8, 0xF130_0000_0000_0001);
        for (caster, slot) in [(lock, 32), (other, 33)] {
            sources.cast(mob, 172, caster, at(0), &Dbc);
            sources.apply(mob, 172, slot, lock, at(0), &Dbc, NOBODY);
        }
        let end = |s: &Sources, slot| s.get(mob, 172, slot).and_then(|(_, _, end)| end);
        assert_eq!(end(&sources, 32), Some(at(18_000)));
        // No trigger up: nothing moves.
        sources.compress(at(1_000), &rules, &Dbc);
        assert_eq!(end(&sources, 32), Some(at(18_000)));
        // The channel lands at 2 s: the first step anchors, a second later 300 ms are gone.
        sources.cast(mob, 52550, lock, at(2_000), &Dbc);
        sources.apply(mob, 52550, 34, lock, at(2_000), &Dbc, NOBODY);
        sources.compress(at(2_000), &rules, &Dbc);
        assert_eq!(end(&sources, 32), Some(at(18_000)));
        sources.compress(at(2_500), &rules, &Dbc);
        assert_eq!(end(&sources, 32), Some(at(18_000)), "inside the step");
        sources.compress(at(3_000), &rules, &Dbc);
        assert_eq!(end(&sources, 32), Some(at(17_700)));
        assert_eq!(
            end(&sources, 33),
            Some(at(18_000)),
            "another warlock's stays"
        );
        // The channel ends at 4.5 s: the end is where 2.5 s of it drained to, and stays.
        sources.remove(mob, 52550, 34, at(4_500), &Dbc);
        sources.compress(at(4_500), &rules, &Dbc);
        assert_eq!(end(&sources, 32), Some(at(17_250)));
        sources.compress(at(9_000), &rules, &Dbc);
        assert_eq!(end(&sources, 32), Some(at(17_250)));
    }

    fn clock() -> impl Fn(u64) -> Instant {
        let start = Instant::now();
        move |ms| start + Duration::from_millis(ms)
    }

    const NOBODY: fn() -> u64 = || 0;

    /// A cast's capture is seated by the aura's arrival, two casters' captures in cast order,
    /// and a recast refreshes its own instance.
    #[test]
    fn an_aura_is_bound_to_the_cast_that_applied_it() {
        let ms = clock();
        let mut sources = Sources::default();
        // Two warlocks' Corruption on one mob: two captures, seated first cast first.
        sources.cast(9, 172, 1, ms(0), &Dbc);
        sources.cast(9, 172, 2, ms(50), &Dbc);
        assert!(sources.take_refreshed().is_empty());
        sources.apply(9, 172, 32, 7, ms(100), &Dbc, NOBODY);
        sources.apply(9, 172, 33, 7, ms(100), &Dbc, NOBODY);
        assert_eq!(sources.caster(9, 172, 32), 1);
        assert_eq!(sources.caster(9, 172, 33), 2);
        // The second warlock's recast refreshes the instance in slot 33; nothing new waits.
        sources.cast(9, 172, 2, ms(5000), &Dbc);
        assert_eq!(sources.take_refreshed(), [(9, 172, Some(33))]);
        assert_eq!(sources.list.len(), 2);
        // Each loss takes its own instance.
        sources.remove(9, 172, 32, ms(6000), &Dbc);
        assert_eq!(sources.caster(9, 172, 33), 2);
        sources.remove(9, 172, 33, ms(6000), &Dbc);
        assert!(sources.list.is_empty());
    }

    /// `RestampPlayerChannel`: a pushback ends the player's channel's auras on every target at
    /// the new remaining time, and leaves another caster's and another spell's alone.
    #[test]
    fn a_channel_pushback_shortens_the_players_channel_auras() {
        let ms = clock();
        let mut sources = Sources::default();
        for target in [8, 9] {
            sources.cast(target, 689, 7, ms(0), &Dbc);
            sources.apply(target, 689, 32, 7, ms(100), &Dbc, NOBODY);
        }
        sources.cast(9, 689, 2, ms(0), &Dbc);
        sources.apply(9, 689, 33, 7, ms(100), &Dbc, NOBODY);
        sources.restamp_channel(7, 689, Duration::from_secs(2), ms(1000));
        for target in [8, 9] {
            assert_eq!(sources.get(target, 689, 32).unwrap().2, Some(ms(3000)));
        }
        assert_eq!(sources.get(9, 689, 33).unwrap().2, Some(ms(18000)));
    }

    /// An aura no cast named has no caster until a cast adopts its lone instance; a capture
    /// past the seat window is not the one an arriving aura belongs to; and the player's own
    /// cast, filed under another unit, still names them.
    #[test]
    fn an_unnamed_aura_is_adopted_by_a_recast_and_a_stale_capture_seats_nothing() {
        let ms = clock();
        let mut sources = Sources::default();
        sources.apply(9, 1126, 0, 7, ms(0), &Dbc, NOBODY);
        assert_eq!(sources.caster(9, 1126, 0), 0);
        sources.cast(9, 1126, 4, ms(100), &Dbc);
        assert_eq!(sources.caster(9, 1126, 0), 4);
        assert_eq!(sources.take_refreshed(), [(9, 1126, Some(0))]);
        // A cast whose aura never came (immune at the effect) leaves a capture; the same spell
        // arriving four seconds later, from a cast out of sight, is not its aura.
        sources.cast(8, 339, 5, ms(0), &Dbc);
        sources.apply(8, 339, 32, 7, ms(4000), &Dbc, NOBODY);
        assert_eq!(sources.list.iter().filter(|i| i.target == 8).count(), 2);
        // The player's cast with no hit list is filed under the player; its aura on another
        // unit is theirs for a second and a half.
        sources.player_cast(467, ms(5000));
        sources.apply(6, 467, 1, 7, ms(5200), &Dbc, NOBODY);
        assert_eq!(sources.caster(6, 467, 1), 7);
        sources.apply(5, 467, 1, 7, ms(7000), &Dbc, NOBODY);
        assert_eq!(sources.caster(5, 467, 1), 0);
        // Who carries a party aura is asked last, and only of an aura nothing else named.
        sources.apply(5, 13159, 2, 7, ms(7000), &Dbc, || 3);
        assert_eq!(sources.caster(5, 13159, 2), 3);
    }

    /// A trigger's cast arms the aura it may land: the application is the caster's, once, for
    /// two seconds. What an arm named is decided again at the next application, as the server
    /// keeps one holder of such an aura and another caster's replaces it in its slot.
    #[test]
    fn a_triggered_aura_is_its_triggers_casters_until_the_next_application_says_otherwise() {
        let ms = clock();
        let mut sources = Sources::default();
        // Pounce's bleed (9007): armed by the druid 3's Pounce, landed 200 ms later.
        sources.triggered(9, 9007, 3, false, ms(0), &Dbc);
        sources.apply(9, 9007, 32, 7, ms(200), &Dbc, NOBODY);
        assert_eq!(sources.caster(9, 9007, 32), 3);
        // The arm is spent: the same bleed on the same unit in another slot has no caster.
        sources.apply(9, 9007, 33, 7, ms(300), &Dbc, NOBODY);
        assert_eq!(sources.caster(9, 9007, 33), 0);
        // An arm nothing consumed is gone after two seconds.
        sources.triggered(8, 9007, 3, false, ms(0), &Dbc);
        sources.apply(8, 9007, 32, 7, ms(2000), &Dbc, NOBODY);
        assert_eq!(sources.caster(8, 9007, 32), 0);
        // A second Pounce on a unit holding the druid's bleed casts it again in place.
        assert!(sources.take_refreshed().is_empty());
        sources.triggered(9, 9007, 3, true, ms(4000), &Dbc);
        assert_eq!(sources.take_refreshed(), [(9, 9007, Some(32))]);
        // A stack change with no arm behind it clears a caster an arm gave; a cast's stays.
        sources.triggered(6, 22959, 7, false, ms(5000), &Dbc);
        sources.apply(6, 22959, 40, 7, ms(5100), &Dbc, NOBODY);
        assert_eq!(sources.caster(6, 22959, 40), 7);
        sources.apply(6, 22959, 40, 7, ms(9000), &Dbc, NOBODY);
        assert_eq!(sources.caster(6, 22959, 40), 0);
        sources.cast(6, 172, 2, ms(9000), &Dbc);
        sources.apply(6, 172, 41, 7, ms(9100), &Dbc, NOBODY);
        sources.apply(6, 172, 41, 7, ms(9900), &Dbc, NOBODY);
        assert_eq!(sources.caster(6, 172, 41), 2);
    }

    /// A talent that always procs refreshes the player's copy at each hit, and leaves an arm
    /// only while a stack can still come.
    #[test]
    fn a_certain_talent_refreshes_the_players_copy_and_arms_below_the_most_stacks() {
        let ms = clock();
        let mut sources = Sources::default();
        let stacks = |n: u32| move |slot: u8| (slot == 40).then_some((22959, n));
        // The first Scorch: nothing held, an arm, and the application is the player's.
        sources.target_trigger(6, 22959, 7, true, 5, stacks(0), ms(0), &Dbc);
        sources.apply(6, 22959, 40, 7, ms(100), &Dbc, NOBODY);
        assert_eq!(sources.caster(6, 22959, 40), 7);
        assert!(sources.take_refreshed().is_empty());
        // At three stacks: a refresh and an arm, which the stack change consumes.
        sources.target_trigger(6, 22959, 7, true, 5, stacks(3), ms(2000), &Dbc);
        assert_eq!(sources.take_refreshed(), [(6, 22959, Some(40))]);
        sources.apply(6, 22959, 40, 7, ms(2100), &Dbc, NOBODY);
        assert_eq!(sources.caster(6, 22959, 40), 7);
        // At five: a refresh and no arm, so another mage's copy landing next is not the
        // player's.
        sources.target_trigger(6, 22959, 7, true, 5, stacks(5), ms(4000), &Dbc);
        assert_eq!(sources.take_refreshed(), [(6, 22959, Some(40))]);
        sources.apply(6, 22959, 40, 7, ms(4100), &Dbc, NOBODY);
        assert_eq!(sources.caster(6, 22959, 40), 0);
        // A talent that rolls only arms.
        sources.target_trigger(5, 22959, 7, false, 5, stacks(0), ms(5000), &Dbc);
        assert!(sources.take_refreshed().is_empty());
        sources.apply(5, 22959, 40, 7, ms(5100), &Dbc, NOBODY);
        assert_eq!(sources.caster(5, 22959, 40), 7);
    }

    /// A Judgement cast names the debuff that follows it, claims one with no caster and sets
    /// the paladin's back to its full time; a swing refreshes only what is the attacker's.
    #[test]
    fn a_judgement_is_its_paladins_and_their_swings_refresh_it() {
        let ms = clock();
        let mut sources = Sources::default();
        sources.judgements(9, 1, true, ms(0), &Dbc);
        sources.arm_judgement(9, 1, ms(0));
        sources.apply(9, 21183, 32, 7, ms(150), &Dbc, NOBODY);
        assert_eq!(sources.caster(9, 21183, 32), 1);
        assert!(sources.take_refreshed().is_empty());
        // Another paladin's swing is no refresh of it; its own paladin's is.
        sources.judgements(9, 2, false, ms(1000), &Dbc);
        assert!(sources.take_refreshed().is_empty());
        sources.judgements(9, 1, false, ms(1000), &Dbc);
        assert_eq!(sources.take_refreshed(), [(9, 21183, Some(32))]);
        // A debuff seen with no caster: a swing proves nothing, a Judgement cast claims it.
        sources.apply(8, 21183, 32, 7, ms(2000), &Dbc, NOBODY);
        sources.judgements(8, 2, false, ms(2100), &Dbc);
        assert_eq!(sources.caster(8, 21183, 32), 0);
        sources.judgements(8, 2, true, ms(2200), &Dbc);
        assert_eq!(sources.caster(8, 21183, 32), 2);
        assert_eq!(sources.take_refreshed(), [(8, 21183, Some(32))]);
        // An arm is for a judgement debuff alone.
        sources.arm_judgement(6, 1, ms(3000));
        sources.apply(6, 172, 32, 7, ms(3100), &Dbc, NOBODY);
        assert_eq!(sources.caster(6, 172, 32), 0);
    }

    /// A trigger of the player's that makes the server add an aura at a share of its time: a
    /// fresh one is theirs, and one already there is added again unless theirs has longer left.
    #[test]
    fn a_scaled_trigger_names_the_player_and_adds_a_shorter_copy_again() {
        let ms = clock();
        let mut sources = Sources::default();
        sources.scaled_trigger(5, 7, STING, 40, ms(0), &Dbc);
        sources.apply(5, 1978, 32, 7, ms(100), &Dbc, NOBODY);
        assert_eq!(sources.caster(5, 1978, 32), 7);
        assert_eq!(sources.list[0].duration, Some(Duration::from_secs(6)));
        // The player's own cast, 15 s: with 14 s left it is kept, with 5 s left the 6 s copy
        // takes its place.
        sources.cast(9, 1978, 7, ms(0), &Dbc);
        sources.apply(9, 1978, 32, 7, ms(100), &Dbc, NOBODY);
        sources.scaled_trigger(9, 7, STING, 40, ms(1000), &Dbc);
        assert!(sources.take_refreshed().is_empty());
        sources.scaled_trigger(9, 7, STING, 40, ms(10_000), &Dbc);
        assert_eq!(sources.take_refreshed(), [(9, 1978, Some(32))]);
        assert_eq!(sources.list[1].duration, Some(Duration::from_secs(6)));
        // Another hunter's sting is not touched; one with no caster is the player's from the
        // trigger on.
        sources.cast(8, 1978, 2, ms(11_000), &Dbc);
        sources.apply(8, 1978, 32, 7, ms(11_100), &Dbc, NOBODY);
        sources.scaled_trigger(8, 7, STING, 40, ms(12_000), &Dbc);
        assert!(sources.take_refreshed().is_empty());
        assert_eq!(sources.caster(8, 1978, 32), 2);
        sources.apply(6, 1978, 32, 7, ms(13_000), &Dbc, NOBODY);
        sources.scaled_trigger(6, 7, STING, 40, ms(13_100), &Dbc);
        assert_eq!(sources.caster(6, 1978, 32), 7);
        assert_eq!(sources.take_refreshed(), [(6, 1978, Some(32))]);
    }

    /// A duration rule edits the caster's aura on the unit its trigger hit, or one with no
    /// caster, which is then theirs; a refresh or a set also waits for an aura the trigger
    /// makes; a reduction past the end drops the instance, as the server removes the aura.
    #[test]
    fn a_duration_rule_refreshes_reduces_and_waits_for_the_aura_its_trigger_makes() {
        let ms = clock();
        let mut sources = Sources::default();
        sources.cast(9, 1978, 7, ms(0), &Dbc);
        sources.apply(9, 1978, 32, 7, ms(100), &Dbc, NOBODY);
        sources.rule(9, 2, STING, Edit::Refresh, ms(1000), &Dbc);
        assert!(sources.take_refreshed().is_empty(), "another caster's");
        sources.rule(9, 7, STING, Edit::Refresh, ms(3000), &Dbc);
        assert_eq!(sources.take_refreshed(), [(9, 1978, Some(32))]);
        // 15 s from the refresh at 3 s: a reduction by 3 s leaves 9 s at 6 s, and one by 10 s
        // then ends it.
        sources.rule(
            9,
            7,
            STING,
            Edit::Reduce(Duration::from_secs(3)),
            ms(6000),
            &Dbc,
        );
        assert_eq!(sources.caster(9, 1978, 32), 7);
        sources.rule(
            9,
            7,
            STING,
            Edit::Reduce(Duration::from_secs(10)),
            ms(6000),
            &Dbc,
        );
        assert!(sources.list.is_empty());
        assert!(sources.take_refreshed().is_empty());
        // The trigger makes the aura: its application takes the armed set and the caster.
        sources.rule(
            8,
            4,
            STING,
            Edit::Set(Duration::from_secs(18)),
            ms(7000),
            &Dbc,
        );
        sources.apply(8, 1978, 0, 7, ms(7200), &Dbc, NOBODY);
        assert_eq!(sources.caster(8, 1978, 0), 4);
        assert_eq!(sources.list[0].duration, Some(Duration::from_secs(18)));
        assert_eq!(sources.take_refreshed(), [(8, 1978, Some(0))]);
        sources.rule(8, 4, STING, Edit::Remove, ms(8000), &Dbc);
        assert!(sources.list.is_empty());
    }

    /// Carnage's refresh (`RefreshDurationByFamily`): the caster's own instance goes back to its
    /// own applied time from now, a caster-less one is claimed, another caster's and one with no
    /// time are left; `get` reads what the getters are given.
    #[test]
    fn a_family_refresh_restores_the_casters_own_applied_time() {
        let ms = clock();
        let mut sources = Sources::default();
        sources.cast(9, 1978, 2, ms(0), &Dbc);
        sources.apply(9, 1978, 32, 7, ms(100), &Dbc, NOBODY);
        assert_eq!(
            sources.refresh_family(9, STING, 7, ms(5000), &Dbc),
            None,
            "another caster's"
        );
        assert_eq!(
            sources.refresh_family(9, STING, 2, ms(5000), &Dbc),
            Some(1978)
        );
        assert_eq!(
            sources.get(9, 1978, 32),
            Some((2, Some(Duration::from_secs(15)), Some(ms(20_000))))
        );
        assert_eq!(sources.take_refreshed(), [(9, 1978, Some(32))]);
        // Nothing named the second unit's sting: the refresh claims it.
        sources.apply(8, 1978, 33, 7, ms(6000), &Dbc, NOBODY);
        sources.list[1].timed(Some(Duration::from_secs(12)), ms(6000));
        assert_eq!(sources.caster(8, 1978, 33), 0);
        assert_eq!(
            sources.refresh_family(8, STING, 2, ms(7000), &Dbc),
            Some(1978)
        );
        assert_eq!(sources.get(8, 1978, 33).map(|g| g.0), Some(2));
        assert_eq!(sources.get(8, 1978, 33).and_then(|g| g.2), Some(ms(19_000)));
        assert_eq!(sources.refresh_family(8, STING, 0, ms(7000), &Dbc), None);
    }

    /// The sweep drops an instance whose time ran out on a unit no longer showing its spell,
    /// and one whose slot holds something else once the grace is over; a capture waiting for
    /// its aura and an instance its unit still shows stay.
    #[test]
    fn the_sweep_drops_what_ran_out_unseen_and_what_its_slot_no_longer_holds() {
        let ms = clock();
        let mut sources = Sources::default();
        let mut shown = [0u32; SLOTS];
        shown[32] = 172;
        let slots = |unit: u64| (unit == 9).then_some(shown);
        // Seated in slot 32 and shown there; seated in 33, which is empty; a fresh capture.
        sources.cast(9, 172, 1, ms(0), &Dbc);
        sources.apply(9, 172, 32, 7, ms(0), &Dbc, NOBODY);
        sources.cast(9, 172, 2, ms(0), &Dbc);
        sources.apply(9, 172, 33, 7, ms(0), &Dbc, NOBODY);
        sources.cast(9, 1126, 3, ms(0), &Dbc);
        // On a unit out of view: timed, and one with no time.
        sources.cast(8, 172, 4, ms(0), &Dbc);
        sources.cast(8, 13159, 5, ms(0), &Dbc);
        sources.sweep(ms(1000), slots);
        assert_eq!(sources.list.len(), 5, "inside the grace");
        sources.sweep(ms(2500), slots);
        let left: Vec<(u64, u32, u64)> = sources
            .list
            .iter()
            .map(|i| (i.target, i.spell, i.caster))
            .collect();
        assert_eq!(left, [(9, 172, 1), (8, 172, 4), (8, 13159, 5)]);
        // Thirty seconds on: the shown one outlives its time, the unseen timed one does not.
        sources.sweep(ms(30_000), slots);
        let left: Vec<u64> = sources.list.iter().map(|i| i.caster).collect();
        assert_eq!(left, [1, 5]);
    }
}
