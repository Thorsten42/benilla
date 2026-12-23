use super::*;

/// `lod` off: every chunk at level 3.
pub(super) fn full_detail() -> TerrainLod {
    let mut lod = TerrainLod::default();
    lod.on = false;
    lod
}

/// The eye at the origin looking down −Z (WoW north), a 90° square lens with no near offset, so
/// `x/z` and `y/z` are the plain slopes.
fn level_view() -> HorizonView {
    HorizonView::new(
        Vec3::ZERO,
        Vec3::NEG_Z,
        std::f32::consts::FRAC_PI_2,
        1.0,
        0.0,
        1000.0,
    )
    .expect("a level heading")
}

/// A flat chunk at `height` whose north-west corner is WoW `(nw_x, nw_y)`, 145 vertices in
/// stride-17 order.
fn flat_chunk(nw_x: f32, nw_y: f32, height: f32) -> Vec<[f32; 3]> {
    let u = benilla_formats::CHUNK_SIZE / 8.0;
    (0..145)
        .map(|i| {
            let (r, c) = (i / 17, i % 17);
            // Inner vertices (c ≥ 9) sit at the cell centres.
            let (r, c) = if c < 9 {
                (r as f32, c as f32)
            } else {
                (r as f32 + 0.5, (c - 9) as f32 + 0.5)
            };
            [nw_x - r * u, nw_y - c * u, height]
        })
        .collect()
}

fn chunk<'a>(cell: u8, positions: &'a [[f32; 3]], holes: u16) -> Chunk<'a> {
    let pts: Vec<Vec3> = positions.iter().map(|p| wow_to_bevy(*p)).collect();
    let (min, max) = pts[1..]
        .iter()
        .fold((pts[0], pts[0]), |(lo, hi), p| (lo.min(*p), hi.max(*p)));
    Chunk {
        index: usize::from(cell),
        cell: TerrainCell { tile: (0, 0), cell },
        b: ChunkBox { min, max, holes },
        positions,
    }
}

fn horizon_of(view: HorizonView, w: Walk) -> Horizon {
    Horizon {
        walks: vec![WindowWalk {
            view,
            window: None,
            snapshots: w.snapshots,
        }],
        enforce: true,
        hidden_cells: w.hidden_cells,
        stats: w.stats,
        ..Horizon::default()
    }
}

#[test]
fn fistp_rounds_half_to_even_and_stores_the_indefinite() {
    assert_eq!(fistp(0.5), 0);
    assert_eq!(fistp(1.5), 2);
    assert_eq!(fistp(2.5), 2);
    assert_eq!(fistp(-0.5), 0);
    assert_eq!(fistp(f64::NAN), i32::MIN);
    assert_eq!(fistp(1e12), i32::MIN);
}

#[test]
fn columns_are_64_per_unit_slope_about_160() {
    assert_eq!(col(0.0, COL_BIAS), 160);
    assert_eq!(col(1.0 / 64.0, COL_BIAS), 160);
    assert_eq!(col(2.0 / 64.0, COL_BIAS), 162);
    assert_eq!(col(-1.0, COL_BIAS), 96);
    assert_eq!(col(0.0, COL_BIAS + 1), 161);
}

#[test]
fn bands_are_33_yards_near_first_and_stop_at_32() {
    assert_eq!(band_of(-5.0), Some(0));
    assert_eq!(band_of(0.0), Some(0));
    assert_eq!(band_of(33.4), Some(1));
    assert_eq!(band_of(1050.0), Some(31));
    assert_eq!(band_of(1067.0), None);
}

#[test]
fn an_edge_raises_its_columns_to_its_lower_end() {
    let mut buf: Columns = [RESET; HORIZON_COLS];
    insert(&mut buf, &[[0.0, 0.2, 10.0], [0.5, 0.1, 10.0]]);
    assert_eq!(buf[159], RESET);
    assert_eq!(buf[160], 0.1);
    assert_eq!(buf[192], 0.1);
    assert_eq!(buf[193], RESET);
    // A higher edge raises; a lower one leaves the column.
    insert(&mut buf, &[[0.0, 0.3, 10.0], [0.0, 0.3, 10.0]]);
    assert_eq!(buf[160], 0.3);
    insert(&mut buf, &[[0.0, 0.05, 10.0], [0.0, 0.05, 10.0]]);
    assert_eq!(buf[160], 0.3);
}

#[test]
fn an_edge_with_an_end_nearer_than_the_gate_adds_nothing() {
    let mut buf: Columns = [RESET; HORIZON_COLS];
    insert(&mut buf, &[[0.0, 0.2, 2.7], [0.5, 0.1, 10.0]]);
    assert!(buf.iter().all(|&v| v == RESET));
}

#[test]
fn a_box_is_hidden_only_below_every_spanned_column_and_beyond_50() {
    let view = level_view();
    let buf: Columns = [0.1; HORIZON_COLS];
    let low = (Vec3::new(-5.0, -50.0, -110.0), Vec3::new(5.0, 5.0, -100.0));
    assert!(box_hidden(&view, &buf, low.0, low.1, 0));
    let tall = (Vec3::new(-5.0, -50.0, -110.0), Vec3::new(5.0, 20.0, -100.0));
    assert!(!box_hidden(&view, &buf, tall.0, tall.1, 0));
    // A corner nearer than 50 shows the box, unless flag 8 waives it.
    let near = (Vec3::new(-5.0, -50.0, -60.0), Vec3::new(5.0, 2.0, -40.0));
    assert!(!box_hidden(&view, &buf, near.0, near.1, 0));
    assert!(box_hidden(&view, &buf, near.0, near.1, FLAG_NEAR_OK));
    // One low column under the span shows it.
    let mut gap = buf;
    gap[160] = -1.0;
    assert!(!box_hidden(&view, &gap, low.0, low.1, 0));
}

#[test]
fn a_sphere_tops_out_at_its_centre_plus_its_radius() {
    let view = level_view();
    let buf: Columns = [0.1; HORIZON_COLS];
    let c = Vec3::new(0.0, 0.0, -100.0);
    assert!(sphere_hidden(&view, &buf, c, 1.0));
    assert!(!sphere_hidden(&view, &buf, c, 20.0));
    // Below the radius gate, and nearer than 50: both visible.
    assert!(!sphere_hidden(&view, &buf, c, 1e-8));
    assert!(!sphere_hidden(&view, &buf, Vec3::new(0.0, 0.0, -40.0), 1.0));
    // An M2 without bounds.
    assert!(!sphere_hidden(&view, &buf, c, f32::INFINITY));
}

#[test]
fn an_inactive_horizon_hides_nothing() {
    let h = Horizon::default();
    assert!(!h.active());
    assert!(!h.hides_sphere(Vec3::new(0.0, -100.0, -500.0), 1.0));
    assert!(!h.hides_box(Vec3::splat(-1.0), Vec3::splat(1.0)));
    assert!(!h.hides_cell(&TerrainCell {
        tile: (0, 0),
        cell: 0
    }));
}

/// A 30 yd ridge chunk 100 to 133 yd north of a level eye: it hides what lies behind and below
/// its far edge, and nothing in front of it, however low.
#[test]
fn a_ridge_hides_what_lies_behind_it_and_nothing_before_it() {
    let view = level_view();
    let half = benilla_formats::CHUNK_SIZE / 2.0;
    let ridge = flat_chunk(100.0 + benilla_formats::CHUNK_SIZE, half, 30.0);
    let behind = flat_chunk(300.0 + benilla_formats::CHUNK_SIZE, half, 0.0);
    let w = walk(
        &view,
        1000.0,
        [chunk(0, &ridge, 0), chunk(1, &behind, 0)].into_iter(),
        |_, _| true,
    );
    assert_eq!(w.stats.chunks, 2);
    assert_eq!(w.stats.chunks_hidden, 1);
    assert_eq!(w.stats.occluders, 1);
    let h = horizon_of(view, w);
    assert!(!h.hides_cell(&TerrainCell {
        tile: (0, 0),
        cell: 0
    }));
    assert!(h.hides_cell(&TerrainCell {
        tile: (0, 0),
        cell: 1
    }));
    // Behind and below the far edge's 30/133 slope.
    assert!(h.hides_sphere(Vec3::new(0.0, 10.0, -300.0), 2.0));
    // Behind, but above it, or off to the side.
    assert!(!h.hides_sphere(Vec3::new(0.0, 120.0, -300.0), 2.0));
    assert!(!h.hides_sphere(Vec3::new(200.0, 0.0, -300.0), 2.0));
    // In front of the ridge and below its line: an earlier band, which it has not reached.
    assert!(!h.hides_sphere(Vec3::new(0.0, 5.0, -60.0), 1.0));
    // The far tiles test against the whole buffer.
    assert!(h.hides_far_box(Vec3::new(-5.0, 0.0, -900.0), Vec3::new(5.0, 10.0, -890.0)));
}

#[test]
fn a_holed_chunk_draws_but_never_occludes() {
    let view = level_view();
    let half = benilla_formats::CHUNK_SIZE / 2.0;
    let ridge = flat_chunk(100.0 + benilla_formats::CHUNK_SIZE, half, 30.0);
    let behind = flat_chunk(300.0 + benilla_formats::CHUNK_SIZE, half, 0.0);
    let w = walk(
        &view,
        1000.0,
        [chunk(0, &ridge, 1), chunk(1, &behind, 0)].into_iter(),
        |_, _| true,
    );
    // Only the chunk behind, now in the open, occludes.
    assert_eq!(w.stats.occluders, 1);
    assert_eq!(w.stats.chunks_hidden, 0);
    assert!(w.hidden_cells.is_empty());
    // All holes: dropped before the walk.
    let w = walk(
        &view,
        1000.0,
        [chunk(0, &ridge, ALL_HOLES)].into_iter(),
        |_, _| true,
    );
    assert_eq!(w.stats.chunks, 0);
}

#[test]
fn an_occluder_must_lie_inside_the_feed() {
    let view = level_view();
    let half = benilla_formats::CHUNK_SIZE / 2.0;
    let ridge = flat_chunk(100.0 + benilla_formats::CHUNK_SIZE, half, 30.0);
    // A far end nearer than the ridge's nearest point.
    let w = walk(&view, 50.0, [chunk(0, &ridge, 0)].into_iter(), |_, _| true);
    assert_eq!(w.stats.occluders, 0);
}

/// A far chunk adds every second vertex of its rows (`[0x810f70]`), as its coarser mesh draws them:
/// notches between those show what lies behind at the near level and are bridged at the far one.
#[test]
fn a_far_chunks_rows_take_every_second_vertex() {
    let view = level_view();
    let half = benilla_formats::CHUNK_SIZE / 2.0;
    let mut ridge = flat_chunk(100.0 + benilla_formats::CHUNK_SIZE, half, 30.0);
    for k in [1, 3, 5, 7] {
        ridge[k][2] = 0.0;
    }
    let mut far = TerrainLod::default();
    far.set_dist(50.0);
    let hides = |lod| {
        let chunks = [chunk(0, &ridge, 0)].into_iter();
        let w = walk_from(&view, lod, 0.0, 1000.0, chunks, |_, _| true);
        assert_eq!(w.stats.occluders, 1);
        horizon_of(view, w).hides_sphere(Vec3::new(0.0, 5.0, -300.0), 2.0)
    };
    assert!(!hides(full_detail()));
    assert!(hides(far));
}

/// Inside a building the feed starts at the window's reach plus the margin (`0x6811a9`): the ridge
/// short of it hides what lies behind but never occludes through the doorway.
#[test]
fn a_window_walk_takes_no_occluder_short_of_its_reach() {
    let view = level_view();
    let half = benilla_formats::CHUNK_SIZE / 2.0;
    let ridge = flat_chunk(100.0 + benilla_formats::CHUNK_SIZE, half, 30.0);
    let w = walk_from(
        &view,
        full_detail(),
        150.0 + OCCLUDER_FAR_MARGIN,
        1000.0,
        [chunk(0, &ridge, 0)].into_iter(),
        |_, _| true,
    );
    assert_eq!(w.stats.chunks, 1);
    assert_eq!(w.stats.occluders, 0);
    assert_eq!(w.shown_cells.len(), 1, "the ridge itself still draws");
}

/// An object is hidden only when every walk whose window admits it hides it.
#[test]
fn one_window_that_sees_an_object_shows_it() {
    let view = level_view();
    let wall = |slope: f32| WindowWalk {
        view,
        window: None,
        snapshots: vec![[slope; HORIZON_COLS]; BANDS + 1],
    };
    let low = Vec3::new(0.0, 0.0, -100.0);
    let h = |walks: Vec<WindowWalk>| Horizon {
        walks,
        enforce: true,
        ..Horizon::default()
    };
    assert!(h(vec![wall(0.1)]).hides_sphere(low, 1.0));
    assert!(!h(vec![wall(0.1), wall(RESET)]).hides_sphere(low, 1.0));
    // A window that does not reach the object leaves the verdict to the others.
    let clip_from_world = Projection::Perspective(PerspectiveProjection {
        fov: std::f32::consts::FRAC_PI_2,
        aspect_ratio: 1.0,
        near: 0.1,
        far: 1000.0,
        ..default()
    })
    .get_clip_from_view();
    let rect = [0.5, -1.0, 1.0, 1.0];
    let right = WindowWalk {
        window: Some(WindowVolume {
            rect,
            clip_from_world,
            frustum: crate::exterior_cull::window_frustum(rect, &clip_from_world),
        }),
        ..wall(RESET)
    };
    assert!(h(vec![wall(0.1), right]).hides_sphere(low, 1.0));
}

/// A building one window sees is not hidden, and what stands in it is judged window by window: a
/// walk that hides the building submits nothing in it, one that floods it tests in its band.
#[test]
fn a_building_is_judged_window_by_window() {
    let b = Entity::PLACEHOLDER;
    let (min, max) = (
        Vec3::new(-20.0, -60.0, -400.0),
        Vec3::new(20.0, 30.0, -100.0),
    );
    let deep = Vec3::new(0.0, -50.0, -390.0);
    // The building files in band 2, by its sphere's nearest point, 92 yd off.
    let wall = |slope: f32, from: usize| {
        let mut h = Horizon::ridge(Vec3::ZERO, Vec3::NEG_Z, slope, from);
        h.walks.remove(0)
    };
    let h = |walks: Vec<WindowWalk>| {
        Horizon {
            walks,
            enforce: true,
            ..Horizon::default()
        }
        .with_building(b, min, max)
    };
    let hides = |h: &Horizon| (h.hides_building(b), h.hides_sphere_in(b, deep, 2.0));
    assert_eq!(hides(&h(vec![wall(1.0, 0)])), (true, true));
    // Clear of a wall it stands above; the deep sphere is below it in the building's own band.
    assert_eq!(hides(&h(vec![wall(0.1, 0)])), (false, true));
    // The ridge stands past the building's band: neither is hidden.
    assert_eq!(hides(&h(vec![wall(1.0, 3)])), (false, false));
    // One window hides it and another shows it.
    assert_eq!(hides(&h(vec![wall(1.0, 0), wall(1.0, 3)])), (false, false));
    assert_eq!(hides(&h(vec![wall(1.0, 0), wall(0.1, 0)])), (false, true));
    // A building not filed hides nothing.
    let other = Entity::from_raw_u32(1).expect("a valid id");
    assert!(!h(vec![wall(1.0, 0)]).hides_sphere_in(other, deep, 2.0));
}

/// A body on a building's exterior floor is linked to that group as well as filed in its own band,
/// and either pass draws it (`0x6a8b3a`, `0x698a05`): behind the ridge in its own band, it shows
/// where the building's band stands before the ridge.
#[test]
fn a_body_on_a_buildings_street_shows_from_either_pass() {
    let b = Entity::PLACEHOLDER;
    let body = GlobalTransform::from_translation(Vec3::new(0.0, -50.0, -390.0));
    let bound = Aabb::from_min_max(Vec3::splat(-0.5), Vec3::splat(0.5));
    let street = UnitWmoRoom::on_street(b);
    let hides = |from: usize| {
        let h = Horizon::ridge(Vec3::ZERO, Vec3::NEG_Z, 0.1, from).with_building(
            b,
            Vec3::new(-20.0, -60.0, -400.0),
            Vec3::new(20.0, 30.0, -100.0),
        );
        (
            h.hides_body(&body, &bound, Some(&street)),
            h.hides_body(&body, &bound, Some(&UnitWmoRoom::default())),
        )
    };
    // The building files in band 2, the body in band 11.
    assert_eq!(hides(5), (false, true), "the ridge between the two");
    assert_eq!(hides(0), (true, true), "the ridge before both");
}

/// A doodad's box grows its building's (`0x698b70`), turned and scaled as placed.
#[test]
fn a_placed_doodad_grows_its_buildings_box() {
    let mut whole = PlacementBox {
        min: Vec3::ZERO,
        max: Vec3::splat(10.0),
    };
    let smoke = Transform::from_xyz(5.0, 12.0, 5.0)
        .with_rotation(Quat::from_rotation_y(std::f32::consts::FRAC_PI_2))
        .with_scale(Vec3::splat(2.0));
    let local = Aabb::from_min_max(Vec3::new(-1.0, 0.0, -4.0), Vec3::new(1.0, 3.0, 4.0));
    whole.cover(smoke, &local);
    let near = |a: Vec3, b: Vec3| a.distance(b) < 1e-4;
    assert!(near(whole.min, Vec3::new(-3.0, 0.0, 0.0)), "{whole:?}");
    assert!(near(whole.max, Vec3::new(13.0, 18.0, 10.0)), "{whole:?}");
}

/// [`build_horizon`] over one tile holding a 30 yd ridge 100 yd north of the eye, and a building
/// behind it; returns the app and the building.
fn ridge_app(furnished: bool) -> (App, Entity) {
    let half = benilla_formats::CHUNK_SIZE / 2.0;
    let tile = AdtTile {
        shading: Vec::new(),
        layer_array: Handle::default(),
        alpha_array: Handle::default(),
        shadow_array: Handle::default(),
        doodads: Vec::new(),
        wmos: Vec::new(),
        chunks: vec![benilla_formats::ChunkMesh {
            positions: flat_chunk(100.0 + benilla_formats::CHUNK_SIZE, half, 30.0),
            normals: Vec::new(),
            uvs: Vec::new(),
            indices: Vec::new(),
            holes: 0,
            base_texture: None,
            layer_textures: Vec::new(),
            layer_effect_ids: Vec::new(),
            layer_marks: Vec::new(),
            alpha_map: None,
            shadow: None,
            pred_tex: [0; 64],
            no_effect_doodad: [false; 64],
            index_x: 0,
            index_y: 0,
            area_id: 0,
            impassable: false,
            liquids: Vec::new(),
            doodad_uids: Vec::new(),
        }],
    };
    let mut app = App::new();
    app.insert_resource(HorizonMode::Cull)
        .init_resource::<ExteriorWindows>()
        .init_resource::<CameraInteriorClaim>()
        .init_resource::<ViewDistance>()
        .init_resource::<TerrainStreamer>()
        .init_resource::<Assets<AdtTile>>()
        .init_resource::<Horizon>()
        .add_systems(Update, build_horizon);
    app.world_mut().spawn((
        WorldCamera,
        GlobalTransform::IDENTITY,
        Projection::Perspective(PerspectiveProjection {
            fov: std::f32::consts::FRAC_PI_2,
            aspect_ratio: 1.0,
            near: 0.1,
            far: 1000.0,
            ..default()
        }),
    ));
    let handle = app.world_mut().resource_mut::<Assets<AdtTile>>().add(tile);
    let root = app.world_mut().spawn_empty().id();
    app.world_mut()
        .resource_mut::<TerrainStreamer>()
        .put_tile((0, 0), handle, root, furnished);
    let building = app
        .world_mut()
        .spawn(PlacementBox::from_wow([
            [290.0, -5.0, 0.0],
            [310.0, 5.0, 10.0],
        ]))
        .id();
    app.update();
    (app, building)
}

const BEHIND_THE_RIDGE: Vec3 = Vec3::new(0.0, 5.0, -300.0);

/// A tile whose cells are not all up draws no whole hill, so it hides nothing until they are, and
/// the walk notices the change on its own.
#[test]
fn an_unfurnished_tile_hides_nothing() {
    let (mut app, building) = ridge_app(false);
    let hides = |app: &App| {
        let h = app.world().resource::<Horizon>();
        assert!(h.active());
        (
            h.hides_sphere(BEHIND_THE_RIDGE, 2.0),
            h.hides_building(building),
        )
    };
    assert_eq!(hides(&app), (false, false));
    let mut streamer = app.world_mut().resource_mut::<TerrainStreamer>();
    let (key, handle) = ((0, 0), streamer.test_handle((0, 0)));
    streamer.put_tile(key, handle, Entity::PLACEHOLDER, true);
    app.update();
    assert_eq!(hides(&app), (true, true));
}

/// A chunk leaves its band as it is drawn (`0x683c61`), so the ridge one window draws raises no
/// horizon in the next, and what lies behind it shows there.
#[test]
fn a_ridge_drawn_in_one_window_hides_nothing_in_the_next() {
    let (mut app, _) = ridge_app(true);
    let mut through = |windows: usize| {
        app.insert_resource(ExteriorWindows::Windows(vec![
            [-1.0, -1.0, 1.0, 1.0];
            windows
        ]));
        app.update();
        let h = app.world().resource::<Horizon>();
        (h.hides_sphere(BEHIND_THE_RIDGE, 2.0), h.stats.occluders)
    };
    assert_eq!(through(1), (true, 1));
    assert_eq!(through(2), (false, 1));
}

/// Through a doorway only the terrain past it occludes (`0x6811a9`): a ridge short of the portal's
/// reach raises no horizon in its window.
#[test]
fn a_ridge_short_of_the_doorway_hides_nothing_through_it() {
    let (mut app, _) = ridge_app(true);
    app.insert_resource(ExteriorWindows::Windows(vec![[-1.0, -1.0, 1.0, 1.0]]));
    let mut hides = |reach: f32| {
        app.insert_resource(ExteriorWindowReach(vec![reach]));
        app.update();
        let h = app.world().resource::<Horizon>();
        assert!(h.active());
        h.hides_sphere(BEHIND_THE_RIDGE, 2.0)
    };
    assert!(hides(0.0), "a doorway at the eye");
    assert!(!hides(250.0), "one past the ridge");
}

/// The camera's own building is filed in no band (`0x6817c6`): nothing in it is hidden, from the
/// frame the claim lands.
#[test]
fn the_cameras_own_building_is_never_filed() {
    let (mut app, building) = ridge_app(true);
    let body = GlobalTransform::from_translation(BEHIND_THE_RIDGE);
    let bound = Aabb::from_min_max(Vec3::splat(-0.5), Vec3::splat(0.5));
    let room = crate::wmo_portal::WmoRoom {
        instance: building,
        group: 0,
    };
    let hides = |app: &App| {
        let h = app.world().resource::<Horizon>();
        assert!(h.enforced());
        (
            h.hides_building(building),
            h.hides_body(&body, &bound, Some(&UnitWmoRoom::claimed(room))),
            h.hides_body(&body, &bound, None),
        )
    };
    assert_eq!(hides(&app), (true, true, true), "seen from outside it");
    app.world_mut().resource_mut::<CameraInteriorClaim>().0 =
        Some(crate::wmo_portal::InteriorClaim {
            room,
            exterior_visible: true,
        });
    app.update();
    assert_eq!(hides(&app), (false, false, true), "the camera inside it");
}
