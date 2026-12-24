//! Frame spell/macro actions stay ordered with ordinary selection and cast calls. A cast at a unit
//! or at the cursor settles the targeting cursor it brings up as the call ends ([`settle`]).
//!
//! Follows ClassicAPI's `frame/Attributes.cpp` (`DispatchVerb`) and `spell/Placement.cpp`
//! (`CommitAtCursor`, `FinishAtUnit`).

use crate::spell::{CastCommit, CastLadder, ScriptCast, TargetingWants};
use crate::ui_action::{toggle, CastFail};
use benilla_ui::script::{
    pfui_host::{
        attributes::{self, ClickAction, Finish},
        placement,
    },
    ScriptCall, SelectionRequest, UiScript,
};

// Whether the running call is a cast the queue releases, from `TryCast` on, past the forks its press
// went through.
#[cfg(feature = "nampower")]
use crate::pfui::spell_queue::releasing as released;
#[cfg(not(feature = "nampower"))]
fn released(_: &UiScript) -> bool {
    false
}

/// A frame action's `target` chain, resolved off the selection as the call applies: `None` when it
/// names nobody, and the call is dropped.
pub(crate) fn normalize_targets(call: ScriptCall, cast: &ScriptCast) -> Option<ScriptCall> {
    Some(match call {
        // `UseItemByName`'s target chain: a chain naming nobody is no target, and the item is
        // still used (`GuidForToken` answers 0); a unit no longer held is refused, as the
        // engine's use refuses a GUID it does not hold.
        ScriptCall::PfuiClick(ClickAction::TargetItem { guid, hops }) => {
            ScriptCall::PfuiClick(match cast.targeting.pfui_chain_guid(hops) {
                Some(unit) => {
                    cast.targeting.pfui_context(unit)?;
                    ClickAction::ItemAtUnit {
                        guid,
                        unit,
                        place_ground: true,
                    }
                }
                None => ClickAction::Item { guid, target: None },
            })
        }
        ScriptCall::PfuiClick(ClickAction::TargetSpell {
            spell_id,
            pet,
            hops,
        }) => {
            let target = cast.targeting.pfui_selected_target(hops)?;
            ScriptCall::PfuiClick(if pet {
                ClickAction::PetSpell { spell_id, target }
            } else {
                ClickAction::Spell { spell_id, target }
            })
        }
        call => call,
    })
}

pub(crate) fn apply(script: &mut UiScript, action: ClickAction, cast: &mut ScriptCast) {
    match action {
        ClickAction::Cast { .. }
        | ClickAction::Item { .. }
        | ClickAction::ItemAtPoint { .. }
        | ClickAction::ItemAtUnit { .. }
        | ClickAction::OpenTradeLink { .. }
        | ClickAction::StartAttack { .. }
        | ClickAction::StopAttack
        | ClickAction::TargetItem { .. }
        | ClickAction::TargetSpell { .. }
        | ClickAction::CancelQueue { .. }
        | ClickAction::QueueScript { .. } => {
            // The queue's own actions, a target chain `normalize_targets` resolved first, and the
            // item, attack and profession-link steps the call host applies itself.
            unreachable!("frame actions are normalized before they apply")
        }
        ClickAction::RunScript { body } => {
            if let Err(error) =
                attributes::run_script(script.lua(), &body, cast.targeting.selection.guid)
            {
                benilla_ui::script::pfui_host::report_error(
                    script.lua(),
                    (format!("Nampower queued script: {error}")).to_string(),
                );
            }
        }
        ClickAction::PetSpell { spell_id, target } => {
            if cast.targeting.pfui_context(target).is_none() {
                return;
            }
            // `Reason::Restore`: the target's reason goes back on with it, and a
            // `SoftTargetForce` target is cleared (the next frame forces it again).
            let back = benilla_ui::script::pfui_host::soft_targets::restore(script.lua())
                .and(cast.targeting.selection.guid);
            let restore = match back {
                Some(guid) => ScriptCall::Select {
                    request: SelectionRequest::PfuiGuid(guid),
                    may_cast: true,
                },
                None => ScriptCall::ClearTarget,
            };
            crate::pfui::requeue(
                script,
                vec![
                    ScriptCall::Select {
                        request: SelectionRequest::PfuiGuid(target),
                        may_cast: true,
                    },
                    ScriptCall::CastPetSpell {
                        spell_id,
                        on_self: false,
                    },
                    restore,
                ],
            );
        }
        ClickAction::TryCast { spell_id, on_self } => try_cast(cast, spell_id, on_self),
        ClickAction::Spell { spell_id, target } => {
            let finish = if ground(&cast.ladder, spell_id) {
                Finish::Place
            } else {
                Finish::Keep
            };
            cast_at_unit(script, cast, spell_id, target, finish);
        }
        ClickAction::CastAt {
            spell_id,
            target,
            finish,
        } => cast_at_unit(script, cast, spell_id, target, finish),
        ClickAction::GroundSpell {
            spell_id,
            point,
            quick,
        } => {
            // A quickcast is a click for the reticle that is already up; every other press casts.
            if !quick || cast.ladder.ground.spell() != Some(spell_id) {
                if released(script) {
                    try_cast(cast, spell_id, false);
                } else {
                    crate::ui_spellbook::cast_spell(cast, spell_id, false);
                }
            }
            owe(
                script,
                Aim {
                    of: Of::Spell(spell_id),
                    at: point.map_or(At::Nowhere, At::Point),
                    cursor: !quick,
                },
            );
        }
        ClickAction::Macro {
            input,
            named,
            target,
            button,
        } => {
            let mut calls = Vec::new();
            if let Some(guid) = target {
                // A disappeared unit never runs the macro against an unrelated selection.
                if cast.targeting.pfui_context(guid).is_none() {
                    return;
                }
                calls.push(ScriptCall::Select {
                    request: SelectionRequest::PfuiGuid(guid),
                    may_cast: true,
                });
            }
            calls.push(ScriptCall::PfuiClick(ClickAction::RunMacro {
                input,
                named,
                button,
            }));
            if target.is_some() {
                calls.push(match cast.targeting.selection.guid {
                    Some(guid) => ScriptCall::Select {
                        request: SelectionRequest::PfuiGuid(guid),
                        may_cast: true,
                    },
                    None => ScriptCall::ClearTarget,
                });
            }
            crate::pfui::requeue(script, calls);
        }
        ClickAction::RunMacro {
            input,
            named,
            button,
        } => {
            if let Err(error) = attributes::run_macro(
                script.lua(),
                &input,
                named,
                cast.targeting.selection.guid,
                button,
            ) {
                benilla_ui::script::pfui_host::report_error(
                    script.lua(),
                    (format!("pfUI click macro: {error}")).to_string(),
                );
            }
        }
    }
}

/// The spell's self-aura toggle (its own cancelable aura up, or the player's form is the spell's),
/// as `CastSpellNoToggle` asks it inside the call (`SpellToggleQuery`).
#[derive(bevy::ecs::system::SystemParam)]
pub(crate) struct SpellToggleLive<'w, 's> {
    spells: Option<bevy::prelude::Res<'w, crate::ui_action::Spells>>,
    me: bevy::prelude::Query<
        'w,
        's,
        &'static crate::net::ObjectStore,
        bevy::prelude::With<crate::net::SelfPlayer>,
    >,
}

/// Whether `spell_id`'s own aura or form toggle is on for the player `store`.
fn aura_toggle_on(
    spells: &crate::ui_action::Spells,
    store: &crate::net::ObjectStore,
    spell_id: u32,
) -> bool {
    let Some(def) = spells.catalog.get(spell_id) else {
        return false;
    };
    let form = store.0.unit_shapeshift_form();
    crate::ui_action::toggle::active_action_toggle(spell_id, def, store)
        || crate::ui_action::toggle::form_recast_disposition(
            def,
            form,
            spells.forms.get(&u32::from(form)),
        )
        .is_some()
}

impl crate::script_calls::live::LiveFamily for SpellToggleLive<'_, '_> {
    fn answer(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        ask.answer(
            |q: &benilla_ui::script::pfui_host::macro_verbs::SpellToggleQuery| {
                let spells = self.spells.as_deref()?;
                let store = self.me.single().ok()?;
                Some(aura_toggle_on(spells, store, q.0))
            },
        )
    }
}

/// What a press of a spell does in place of its cast, by the dispatchers' forks ahead of `TryCast`
/// (`CastSpell 0x4b3300`, `UseAction 0x4e5ee0`).
enum Fork {
    /// Its own cancelable aura is up, and cancels (`0x4b3466`, `0x4e60c1`).
    Aura,
    /// Its targeting cursor is up, and comes down (`0x4b347d`).
    Cursor,
    /// The player's form is its own (`0x4b348b`), and cancels, or does nothing for a stance.
    Form { cancels: bool },
}

fn fork(ladder: &CastLadder, me: Option<&crate::net::ObjectStore>, spell_id: u32) -> Option<Fork> {
    let row = ladder
        .spells
        .as_deref()
        .and_then(|spells| Some((spells, spells.catalog.get(spell_id)?, me?)));
    if row.is_some_and(|(_, def, me)| toggle::active_action_toggle(spell_id, def, me)) {
        return Some(Fork::Aura);
    }
    if ladder.ground.spell() == Some(spell_id) {
        return Some(Fork::Cursor);
    }
    let (spells, def, me) = row?;
    let form = me.0.unit_shapeshift_form();
    toggle::form_recast_disposition(def, form, spells.forms.get(&u32::from(form)))
        .map(|cancels| Fork::Form { cancels })
}

/// Whether a press of `spell_id` from the book, or from the action bar (`bar`), never reaches
/// `TryCast`: it switches something of the spell off. The bar has the running auto-repeat's fork
/// (`0x4e60d1`) and not the form's.
pub(crate) fn switches_off(
    ladder: &CastLadder,
    me: Option<&crate::net::ObjectStore>,
    spell_id: u32,
    bar: bool,
) -> bool {
    match fork(ladder, me, spell_id) {
        Some(Fork::Form { .. }) => !bar,
        Some(Fork::Aura | Fork::Cursor) => true,
        None => bar && ladder.auto_repeat.0 == Some(spell_id),
    }
}

/// `TryCast 0x6e4b60` for the player's own spell, at the selection or the caster.
fn try_cast(cast: &mut ScriptCast, spell_id: u32, on_self: bool) {
    let ScriptCast { targeting, ladder } = cast;
    ladder.send_spell(
        spell_id,
        &targeting.press_context(spell_id, on_self),
        on_self,
    );
}

/// Whether `spell_id` takes a point on the ground.
fn ground(ladder: &CastLadder, spell_id: u32) -> bool {
    ladder
        .spells
        .as_deref()
        .and_then(|spells| spells.catalog.get(spell_id))
        .is_some_and(|def| crate::spell::cast_target::cast_target_mask(def) & 0x60 != 0)
}

/// The spell at the unit `guid` (`0x4b3300` with a guid), its targeting cursor settled as `finish`
/// says.
fn cast_at_unit(
    script: &UiScript,
    cast: &mut ScriptCast,
    spell_id: u32,
    guid: u64,
    finish: Finish,
) {
    let ScriptCast { targeting, ladder } = cast;
    let Some(ctx) = targeting.pfui_context(guid) else {
        placement::settled(script.lua(), Some(false));
        return;
    };
    let fork = fork(ladder, ctx.rel.self_store, spell_id).filter(|_| !released(script));
    match fork {
        Some(Fork::Aura | Fork::Form { cancels: true }) => {
            let _ = ladder
                .commands
                .0
                .send(crate::net::ClientCommand::CancelAura { spell_id });
            return;
        }
        Some(Fork::Cursor) => {
            ladder.stop_targeting();
            return;
        }
        Some(Fork::Form { cancels: false }) => return,
        None => {}
    }
    let feet = ctx.range.target_pos.filter(|feet| feet.is_finite());
    // No attack auto-pick: it could move selection and override the clicked GUID.
    ladder.send(spell_id, &ctx, CastCommit::Spell);
    let at = match finish {
        Finish::Place => feet.map_or(At::Nowhere, |feet| {
            At::Point(benilla_assets::coords::bevy_to_wow(feet))
        }),
        Finish::HoldGround => At::Hold,
        Finish::Keep => return,
    };
    owe(
        script,
        Aim {
            of: Of::Spell(spell_id),
            at,
            cursor: false,
        },
    );
}

/// Where the running call's press puts the targeting cursor it brings up, owed until the call
/// ends: a call parks its cast at the push (`0x6e54f0`), and the cursor comes up only as the call
/// host resumes the cast past the action.
pub(crate) struct Aim {
    of: Of,
    at: At,
    /// The point is the ground under the cursor, which the range clamp may move.
    cursor: bool,
}

/// The press an [`Aim`] belongs to.
#[derive(Clone, Copy)]
enum Of {
    Spell(u32),
    /// An item's use, and the item uses that had gone out ahead of it.
    Item {
        guid: u64,
        sends: u32,
    },
}

#[derive(Clone, Copy)]
enum At {
    /// This ground, in wire coordinates.
    Point([f32; 3]),
    /// No ground is under the cursor.
    Nowhere,
    /// A ground spell's reticle stays for the player's click.
    Hold,
}

/// `SPELL_FAILED_NOT_HERE`.
const NOT_HERE: u8 = 0x35;

fn owe(script: &UiScript, aim: Aim) {
    script.lua().set_app_data(aim);
}

/// Owe the use of the item `guid` the ground at `point`, under the cursor.
pub(crate) fn owe_item_at_cursor(
    script: &UiScript,
    cast: &ScriptCast,
    guid: u64,
    point: Option<[f32; 3]>,
) {
    owe_item(
        script,
        &cast.ladder,
        guid,
        point.map_or(At::Nowhere, At::Point),
        true,
    );
}

/// Owe the use of the item `guid` the ground at `unit`'s feet, or its reticle left up.
pub(crate) fn owe_item_at_unit(
    script: &UiScript,
    cast: &ScriptCast,
    guid: u64,
    unit: u64,
    place_ground: bool,
) {
    let feet = || {
        let ctx = cast.targeting.pfui_context(unit)?;
        ctx.range.target_pos.filter(|feet| feet.is_finite())
    };
    let at = if place_ground {
        feet().map_or(At::Nowhere, |feet| {
            At::Point(benilla_assets::coords::bevy_to_wow(feet))
        })
    } else {
        At::Hold
    };
    owe_item(script, &cast.ladder, guid, at, false);
}

/// Owe the use of the item `guid` a quickcast's click at `point`.
#[cfg(feature = "nampower")]
pub(crate) fn owe_item_click(script: &UiScript, ladder: &CastLadder, guid: u64, point: [f32; 3]) {
    owe_item(script, ladder, guid, At::Point(point), false);
}

fn owe_item(script: &UiScript, ladder: &CastLadder, guid: u64, at: At, cursor: bool) {
    owe(
        script,
        Aim {
            of: Of::Item {
                guid,
                sends: ladder.pending.item_sends(),
            },
            at,
            cursor,
        },
    );
}

/// The aim the call's own press owes, taken before a listener's cast can owe another.
pub(crate) fn take_aim(script: &UiScript) -> Option<Aim> {
    script.lua().remove_app_data::<Aim>()
}

impl Aim {
    /// Whether the targeting cursor that is up is the press's own.
    fn is_up(&self, ladder: &CastLadder) -> bool {
        ladder
            .ground
            .pending()
            .is_some_and(|(spell, commit, _)| match self.of {
                Of::Spell(id) => spell == id && commit == CastCommit::Spell,
                Of::Item { guid, .. } => commit.item_guid() == Some(guid),
            })
    }

    /// The spell and the point `ClampToRange` takes, for a press at the cursor whose reticle is up.
    pub(crate) fn to_clamp(&self, cast: &ScriptCast) -> Option<(u32, [f32; 3])> {
        let At::Point(point) = self.at else {
            return None;
        };
        let spell = cast.ladder.ground.spell()?;
        (self.cursor && self.is_up(&cast.ladder)).then_some((spell, point))
    }

    pub(crate) fn clamped(&mut self, point: [f32; 3]) {
        self.at = At::Point(point);
    }
}

/// `CommitAtCursor` and `FinishAtUnit`: the targeting cursor the call's press brought up lands at
/// its aim, stays, or comes down, and the verb that made the call learns whether the cast landed
/// ([`placement::settled`]).
pub(crate) fn settle(script: &UiScript, cast: &mut ScriptCast, aim: &Aim) {
    let ladder = &mut cast.ladder;
    if !aim.is_up(ladder) {
        // With no reticle a use at a unit began if it went out: `0x5d8d00` answers for its cast
        // alone.
        let began = match aim.of {
            Of::Item { sends, .. } if !aim.cursor => Some(ladder.pending.item_sends() != sends),
            _ => None,
        };
        placement::settled(script.lua(), began);
        return;
    }
    let spell = ladder.ground.spell().unwrap_or_default();
    let landed = if !ladder.ground.wants(TargetingWants::Location) {
        // The spell wants a unit or an item, and did not take the one it was given.
        ladder.stop_targeting();
        false
    } else {
        match aim.at {
            At::Hold => true,
            At::Nowhere => {
                ladder.stop_targeting();
                ladder.report_local(CastFail::local(spell, NOT_HERE));
                false
            }
            // Another cast in flight refuses the commit, as a fresh press is refused (`6e4d97`):
            // only the cursor's own spell may hold the slot when its click commits.
            At::Point(_) if ladder.pending.current().is_some_and(|id| id != spell) => false,
            At::Point(point) => {
                // `BindLocation 0x6e60f0`, as the terrain click runs it.
                if let Some((spell, commit, bound)) = ladder.ground.location_commit(point) {
                    ladder.commit_targeted(spell, commit, bound);
                }
                !ladder.ground.active()
            }
        }
    };
    placement::settled(script.lua(), Some(landed));
}

#[cfg(test)]
#[path = "clicks_tests.rs"]
mod tests;
