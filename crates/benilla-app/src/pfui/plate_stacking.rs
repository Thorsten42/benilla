//! Nameplates that stack: while `nameplateStackingTypes` holds their side's bit, a plate whose box
//! overlaps one placed before it moves up onto it and glides there, where 1.12's seat pushes a
//! plate off the others in four directions and jumps. The box is what the plate draws, scaled by
//! `nameplateOverlapH` and `nameplateOverlapV`.
//!
//! [`lay_out`] runs ahead of the plates' own seat pass ([`crate::vplates`]): the plates it places
//! are claimed first, so the seat's search moves every other plate off them. It also hands the
//! widget layer the plates' draw order ([`benilla_ui::script::pfui_host::PlateDepth`]).
//!
//! Follows ClassicAPI's `nameplate/Stacking.cpp`, `nameplate/DrawOrder.cpp` and
//! `nameplate/Focus.h`.

use std::collections::HashMap;

use benilla_pfui::cvar_bits;
use benilla_ui::script::pfui_host::{PlateBox, PlateDepth};
use benilla_ui::script::UiScript;
use bevy::math::{Rect, Vec2, Vec3};

use crate::net::ObjectStore;
use crate::smart_rect::SmartBucket;
use crate::vplates::gate::Judge;

/// `Enum.NamePlateStackType`: the bits of `nameplateStackingTypes`.
const BIT_ENEMY: usize = 1;
const BIT_FRIENDLY: usize = 2;
/// A stack this tall closes up.
const LONG_STACK: i32 = 6;
/// The part of two whole boxes' heights that lies between their centres, and in a long stack.
const GAP: f32 = 0.5;
const LONG_STACK_GAP: f32 = 0.35;
/// How far apart stacked boxes stand, and what counts as no offset, of the screen's diagonal.
const SLACK: f32 = 0.001;
const NONZERO: f32 = 2.384_185_8e-7;
/// The part of its way an offset covers in a frame of a sixtieth of a second.
const GLIDE_RATE: f32 = 0.025;
/// How near an offset plate comes to the top edge, and a focused one to the bottom, of the
/// screen's height.
const TOP_INSET: f32 = 0.08;
const FOCUS_BOTTOM_INSET: f32 = 0.1;

/// The creature template's BOSS_MOB bit (`0x612530`).
const CREATURE_TYPE_FLAG_BOSS: u32 = 0x4;

/// The stacking CVars as one frame reads them.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct StackRules {
    enemy: bool,
    friendly: bool,
    overlap: Vec2,
}

impl StackRules {
    pub(crate) fn read(script: &UiScript) -> Self {
        let types = script.cvar("nameplateStackingTypes").unwrap_or_default();
        let number = |name| {
            script
                .cvar(name)
                .and_then(|v| v.trim().parse::<f32>().ok())
                .filter(|v| v.is_finite())
                .unwrap_or(1.0)
        };
        Self {
            enemy: cvar_bits::bit(&types, BIT_ENEMY),
            friendly: cvar_bits::bit(&types, BIT_FRIENDLY),
            overlap: Vec2::new(number("nameplateOverlapH"), number("nameplateOverlapV")),
        }
    }

    /// `IsOn`: some plates stack.
    fn on(&self) -> bool {
        self.enemy || self.friendly
    }
}

/// One plate the gate shows this frame.
pub(crate) struct Shown<'a> {
    pub(crate) guid: u64,
    pub(crate) is_player: bool,
    pub(crate) store: Option<&'a ObjectStore>,
    /// Where its top centre hangs, in window px, y down.
    pub(crate) point: Vec2,
    /// Where its unit stands.
    pub(crate) at: Vec3,
}

/// The screen the plates seat on, lengths in window px.
pub(crate) struct Screen {
    pub(crate) viewport: Vec2,
    /// The plate's own size.
    pub(crate) plate: Vec2,
    /// Px per UI unit, and device px per window px.
    pub(crate) seam: f32,
    pub(crate) scale: f32,
}

/// Each plate this pass places, by unit, with its offset up from its own spot.
#[derive(Default)]
pub(crate) struct PlateStacks(HashMap<u64, f32>);

/// Seat the plates that stack, or still glide back, and claim them into `bucket`: each one's rect
/// by unit, in `shown`'s order. `focus` ranks a unit's plate ([`PlateDepth::focus`]), `eye` is the
/// camera and `dt` the frame's length in seconds.
#[allow(clippy::too_many_arguments)] // the plate driver's view of one frame
pub(crate) fn lay_out(
    script: &mut UiScript,
    stacks: &mut PlateStacks,
    bucket: &mut SmartBucket,
    judge: &Judge,
    focus: impl Fn(u64) -> u8,
    shown: &[Shown],
    screen: &Screen,
    eye: Vec3,
    dt: f32,
) -> Vec<(u64, Rect)> {
    let rules = judge.rules.map(|r| r.stacking()).unwrap_or_default();
    script.order_nameplates(if rules.on() {
        shown
            .iter()
            .map(|p| PlateDepth {
                guid: p.guid,
                focus: focus(p.guid),
                distance_sq: p.at.distance_squared(eye),
            })
            .collect()
    } else {
        Vec::new()
    });
    if !rules.on() && stacks.0.is_empty() {
        return Vec::new();
    }
    let plates: Vec<Plate> = shown
        .iter()
        .map(|p| {
            let on = if is_enemy(judge, p) {
                rules.enemy
            } else {
                rules.friendly
            };
            Plate {
                guid: p.guid,
                point: Vec2::new(p.point.x, screen.viewport.y - p.point.y),
                stacks: on,
                focus: focus(p.guid) != 0,
                order: (
                    order_group(judge, p),
                    script.nameplate_number(p.guid).unwrap_or(usize::MAX),
                ),
                drawn: script
                    .nameplate_box(p.guid)
                    .filter(|_| on)
                    .map(|b| in_px(b, screen.seam)),
            }
        })
        .collect();
    let seats = stacks.seat(rules.overlap, &plates, screen.plate, screen.viewport, dt);
    seats
        .into_iter()
        .map(|(guid, rect)| {
            // The device pixel the seat pass snaps every plate to.
            let left = crate::vplates::device_snap(rect.min.x, screen.scale);
            let top = crate::vplates::device_snap(rect.min.y, screen.scale);
            let rect = Rect::new(left, top, left + rect.width(), top + rect.height());
            bucket.claim(rect);
            (guid, rect)
        })
        .collect()
}

/// `Side::IsEnemyPlate`: the unit takes no friendly plate, or there is no player or no unit.
fn is_enemy(judge: &Judge, p: &Shown) -> bool {
    let pair = p
        .store
        .map(|s| (judge.unit_of)(p.guid, s))
        .zip(judge.me.as_ref());
    pair.is_none_or(|(unit, me)| {
        !crate::target::ring::plate_is_friendly(&judge.rel, &unit, me, p.is_player)
    })
}

/// Which plates are placed first (`OrderGroup`): 0 a player, 1 a boss, by its template's flag or
/// 1.12's own boss rank, 2 an elite, 3 any other unit, 4 none.
fn order_group(judge: &Judge, p: &Shown) -> u8 {
    let Some(store) = p.store else { return 4 };
    if p.is_player {
        return 0;
    }
    let record = store
        .0
        .object_entry()
        .and_then(|entry| judge.names.and_then(|n| n.creature_record(entry)));
    let boss = record.is_some_and(|r| r.type_flags & CREATURE_TYPE_FLAG_BOSS != 0);
    match crate::names::gated_rank(record, Some(store)) {
        _ if boss => 1,
        3 => 1,
        1 | 2 => 2,
        _ => 3,
    }
}

fn in_px(b: PlateBox, seam: f32) -> PlateBox {
    PlateBox {
        left: b.left * seam,
        right: b.right * seam,
        bottom: b.bottom * seam,
        top: b.top * seam,
    }
}

/// One plate as the pass takes it: lengths in px, y up from the screen's bottom edge.
struct Plate {
    guid: u64,
    /// Where its top centre hangs.
    point: Vec2,
    stacks: bool,
    /// The target or a soft target.
    focus: bool,
    /// Its place in the order: its group, then its `nameplateN` number.
    order: (u8, usize),
    /// The rect its box is made from, off the point; `None` while it draws nothing.
    drawn: Option<PlateBox>,
}

/// One plate's box, at its own spot.
struct Boxed {
    centre: Vec2,
    half: Vec2,
    order: (u8, usize),
    /// Whether it takes part: it stacks and draws something.
    takes_part: bool,
    /// How far up it goes.
    target: f32,
    /// The plate it sits on.
    below: Option<usize>,
    /// The length of the longest stack it is part of; -1 once a long stack moved it.
    depth: i32,
}

impl Boxed {
    fn up(&self) -> f32 {
        self.centre.y + self.target
    }

    fn overlaps(&self, other: &Boxed) -> bool {
        (self.centre.x - other.centre.x).abs() < self.half.x + other.half.x
            && (self.up() - other.up()).abs() < self.half.y + other.half.y
    }
}

/// `Stack`: each stacking plate, in order, moves up onto every placed plate its box overlaps; then
/// a tall stack closes up.
fn stack(plates: &mut [Boxed], slack: f32) {
    let mut order: Vec<usize> = (0..plates.len())
        .filter(|&i| plates[i].takes_part)
        .collect();
    order.sort_by_key(|&i| plates[i].order);

    // Placed plates, lowest centre first.
    let mut placed: Vec<usize> = Vec::with_capacity(order.len());
    for i in order {
        for &j in &placed {
            if !plates[i].overlaps(&plates[j]) {
                continue;
            }
            let apart = plates[i].half.y + plates[j].half.y + slack;
            plates[i].target = plates[j].up() + apart - plates[i].centre.y;
            plates[i].below = Some(j);
        }
        let up = plates[i].up();
        let at = placed
            .iter()
            .position(|&k| up < plates[k].up())
            .unwrap_or(placed.len());
        placed.insert(at, i);
    }

    // The length of the longest stack each plate is part of, counted from each top plate down.
    let down = |plates: &[Boxed], from: usize| -> Vec<usize> {
        std::iter::successors(Some(from), |&k| plates[k].below).collect()
    };
    for &top in placed.iter().skip(1).rev() {
        if plates[top].depth != 0 {
            continue;
        }
        let stack = down(plates, top);
        let length = stack.len() as i32;
        for k in stack {
            plates[k].depth = plates[k].depth.max(length);
        }
    }

    // Lowest first: a plate in a long stack sits closer on the one below it, and a plate on one
    // that moved here follows it.
    for i in placed {
        let Some(below) = plates[i].below else {
            plates[i].depth = 0;
            continue;
        };
        let gap = if plates[i].depth >= LONG_STACK {
            LONG_STACK_GAP
        } else if plates[below].depth == -1 {
            GAP
        } else {
            plates[i].depth = 0;
            continue;
        };
        let apart = (plates[i].half.y + plates[below].half.y) * 2.0 * gap;
        plates[i].target = (plates[below].up() + apart - plates[i].centre.y).max(0.0);
        plates[i].depth = -1;
    }
}

impl PlateStacks {
    /// The rect, in window px and y down, of each plate placed here: it stacks, or still glides
    /// back to its own spot.
    fn seat(
        &mut self,
        overlap: Vec2,
        plates: &[Plate],
        size: Vec2,
        viewport: Vec2,
        dt: f32,
    ) -> Vec<(u64, Rect)> {
        let diag = viewport.length();
        // A plate back at its own spot that no longer stacks goes back to the engine, and one no
        // longer shown is forgotten.
        self.0.retain(|guid, offset| {
            plates
                .iter()
                .any(|p| p.guid == *guid && (p.stacks || *offset != 0.0))
        });
        for p in plates.iter().filter(|p| p.stacks) {
            self.0.entry(p.guid).or_insert(0.0);
        }
        let mut boxes: Vec<Boxed> = plates
            .iter()
            .map(|p| {
                let (centre, half) = match p.drawn {
                    Some(b) => (
                        p.point + Vec2::new(b.left + b.right, b.bottom + b.top) * 0.5,
                        Vec2::new(b.right - b.left, b.top - b.bottom) * overlap * 0.5,
                    ),
                    // For the screen's edges.
                    None => (p.point, Vec2::new(0.0, size.y * overlap.y * 0.5)),
                };
                Boxed {
                    centre,
                    half,
                    order: p.order,
                    takes_part: p.stacks && p.drawn.is_some(),
                    target: 0.0,
                    below: None,
                    depth: 0,
                }
            })
            .collect();
        stack(&mut boxes, SLACK * diag);
        let step = (dt * GLIDE_RATE * 60.0).clamp(0.0, 1.0);
        plates
            .iter()
            .zip(&boxes)
            .filter_map(|(p, b)| {
                let offset = self.0.get_mut(&p.guid)?;
                *offset = (1.0 - step) * *offset + step * b.target;
                if (b.target - *offset).abs() < NONZERO * diag {
                    *offset = b.target;
                }
                let mut top = p.point.y + *offset;
                if offset.abs() >= NONZERO * diag {
                    let highest = viewport.y - viewport.y * TOP_INSET - b.half.y;
                    let lowest = viewport.y * FOCUS_BOTTOM_INSET + b.half.y;
                    let mut bottom = top - size.y;
                    if p.focus && bottom < lowest {
                        bottom = lowest;
                    } else if highest <= bottom {
                        bottom = highest;
                    }
                    top = bottom + size.y;
                }
                let (left, down) = (p.point.x - size.x * 0.5, viewport.y - top);
                let rect = Rect::new(left, down, left + size.x, down + size.y);
                Some((p.guid, crate::smart_rect::seat(rect, size, viewport)))
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "plate_stacking_tests.rs"]
mod tests;
