//! The stacking pass against `nameplate/Stacking.cpp`'s arithmetic, on a 1000 by 750 px screen,
//! whose diagonal is 1250 px.

use super::*;

const SCREEN: Vec2 = Vec2::new(1000.0, 750.0);
const SIZE: Vec2 = Vec2::new(100.0, 20.0);
/// The stock overlap: a 100 by 20 box counts as 80 by 22.
const OVERLAP: Vec2 = Vec2::new(0.8, 1.1);
/// 0.001 of the diagonal.
const GAP_PX: f32 = 1.25;

/// A plate that draws its whole rect, hung at `(x, y)` with y down as the driver has it.
fn plate(guid: u64, x: f32, y: f32) -> Plate {
    Plate {
        guid,
        point: Vec2::new(x, SCREEN.y - y),
        stacks: true,
        focus: false,
        order: (3, guid as usize),
        drawn: Some(PlateBox {
            left: -50.0,
            right: 50.0,
            bottom: -20.0,
            top: 0.0,
        }),
    }
}

/// The plates' tops, y down, once every glide has come to rest.
fn settled(plates: &[Plate]) -> Vec<f32> {
    let mut stacks = PlateStacks::default();
    let mut seats = Vec::new();
    for _ in 0..2000 {
        seats = stacks.seat(OVERLAP, plates, SIZE, SCREEN, 1.0 / 60.0);
    }
    seats.into_iter().map(|(_, rect)| rect.min.y).collect()
}

fn near(got: &[f32], want: &[f32]) {
    let close = got.len() == want.len() && got.iter().zip(want).all(|(g, w)| (g - w).abs() < 0.01);
    assert!(close, "{got:?} is not {want:?}");
}

#[test]
fn a_plate_moves_up_onto_the_one_placed_before_it() {
    // One spot: the first keeps it, the second's box stands on the first's.
    near(
        &settled(&[plate(1, 500.0, 400.0), plate(2, 500.0, 400.0)]),
        &[400.0, 400.0 - 22.0 - GAP_PX],
    );
    // Its order decides, not the list's: a boss before an elite, a player before both.
    let mut boss = plate(2, 500.0, 400.0);
    boss.order.0 = 1;
    let mut elite = plate(1, 500.0, 400.0);
    elite.order.0 = 2;
    let mut player = plate(3, 500.0, 400.0);
    player.order.0 = 0;
    let step = 22.0 + GAP_PX;
    near(
        &settled(&[elite, boss, player]),
        &[400.0 - 2.0 * step, 400.0 - step, 400.0],
    );
}

#[test]
fn plates_whose_boxes_do_not_meet_keep_their_spots() {
    // 85 px aside: the plates themselves overlap, their boxes of 80 px do not.
    near(
        &settled(&[plate(1, 500.0, 400.0), plate(2, 585.0, 405.0)]),
        &[400.0, 405.0],
    );
    // A plate that draws nothing has no box and keeps its own spot, and none stacks on it.
    let mut blank = plate(1, 500.0, 400.0);
    blank.drawn = None;
    near(&settled(&[blank, plate(2, 500.0, 400.0)]), &[400.0, 400.0]);
}

/// The boxes' centres stand apart, not the plates' points: a plate whose box is taller on top
/// (a cast bar, a name of two lines) is stacked by what it draws.
#[test]
fn what_a_plate_draws_makes_its_box() {
    let mut tall = plate(2, 500.0, 400.0);
    tall.drawn = Some(PlateBox {
        left: -50.0,
        right: 50.0,
        bottom: -40.0,
        top: 0.0,
    });
    // Half heights 11 and 22, centres 10 and 20 below the points.
    near(
        &settled(&[plate(1, 500.0, 400.0), tall]),
        &[400.0, 400.0 - (11.0 + 22.0 + GAP_PX + 10.0)],
    );
}

/// Six or more plates close up to 0.7 of the distance, measured from the one below.
#[test]
fn a_tall_stack_closes_up() {
    let stack = |n: u64| -> Vec<Plate> { (1..=n).map(|g| plate(g, 500.0, 600.0)).collect() };
    let five = settled(&stack(5));
    near(&five[4..], &[600.0 - 4.0 * (22.0 + GAP_PX)]);
    let six = settled(&stack(6));
    near(&six[5..], &[600.0 - 5.0 * 44.0 * LONG_STACK_GAP]);
}

/// A plate glides: a sixtieth of a second covers 2.5% of the way, and back once it no longer
/// stacks, when it goes back to the engine's own seat.
#[test]
fn a_plate_glides_to_its_place_and_back() {
    let mut stacks = PlateStacks::default();
    let two = [plate(1, 500.0, 400.0), plate(2, 500.0, 400.0)];
    let step = |stacks: &mut PlateStacks, plates: &[Plate]| -> Vec<(u64, f32)> {
        let seats = stacks.seat(OVERLAP, plates, SIZE, SCREEN, 1.0 / 60.0);
        seats.into_iter().map(|(g, r)| (g, r.min.y)).collect()
    };
    let way = 22.0 + GAP_PX;
    let first = step(&mut stacks, &two);
    near(&[first[1].1], &[400.0 - way * 0.025]);
    let second = step(&mut stacks, &two);
    near(&[second[1].1], &[400.0 - way * (1.0 - 0.975 * 0.975)]);
    // A long frame covers the whole way and no more.
    let there = stacks.seat(OVERLAP, &two, SIZE, SCREEN, 5.0);
    near(&[there[1].1.min.y], &[400.0 - way]);
    // Off: the one at its spot is the engine's at once, the other glides back first.
    let off = two.map(|mut p| {
        p.stacks = false;
        p
    });
    let back = step(&mut stacks, &off);
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].0, 2);
    near(&[back[0].1], &[400.0 - way * 0.975]);
    for _ in 0..2000 {
        step(&mut stacks, &off);
    }
    assert!(step(&mut stacks, &off).is_empty());
    assert!(stacks.0.is_empty());
}

/// A unit whose plate is gone starts anew when it comes back.
#[test]
fn a_plate_no_longer_shown_is_forgotten() {
    let mut stacks = PlateStacks::default();
    let two = [plate(1, 500.0, 400.0), plate(2, 500.0, 400.0)];
    stacks.seat(OVERLAP, &two, SIZE, SCREEN, 5.0);
    assert!(stacks.0[&2] > 20.0);
    stacks.seat(OVERLAP, &two[..1], SIZE, SCREEN, 5.0);
    assert!(!stacks.0.contains_key(&2));
}

/// The screen's edges: a moved plate's bottom stays 8% of the height and half its box below the
/// top edge, a focused one's also 10% and half its box above the bottom edge; a plate at its own
/// spot is only kept half a plate inside.
#[test]
fn moved_plates_stay_off_the_edges() {
    // Bottom at most 750 - 60 - 11 = 679 from the bottom edge, so the top 51 px down.
    let near_top = [plate(1, 500.0, 30.0), plate(2, 500.0, 30.0)];
    near(&settled(&near_top), &[30.0, 51.0]);
    let mut low = [plate(1, 500.0, 740.0), plate(2, 500.0, 740.0)];
    near(&settled(&low), &[730.0, 740.0 - 22.0 - GAP_PX]);
    // Focused: the bottom at least 75 + 11 px up, the top 106 px up.
    low[1].focus = true;
    near(&settled(&low), &[730.0, 750.0 - 106.0]);
}
