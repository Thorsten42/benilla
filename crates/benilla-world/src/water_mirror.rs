//! tortoise: the second view of the world, which the water mirrors (`waterReflections`,
//! [`crate::view::own::Own::reflections`]).
//!
//! A sheet of water shows an eye what an eye under it would see: one as far below the sheet as the
//! real one stands over it, looking up by as much as that one looks down ([`mirror_pose`]). A
//! camera of its own draws the world from there before the world camera draws, cut off at the
//! sheet ([`cut_at`]), and the water reads that picture at its own pixel, left and right changed
//! over. So the tower over the picture's upper edge, the far shore and what stands beside the
//! picture are all in the water, where the march through the frame ([`crate::water_scene`]) knows
//! only what the frame shows.
//!
//! One height a frame is mirrored: that of the water which fills most of the view ([`fullest`]).
//! Water at another height keeps the march, and the change from one height to the next fades.
//!
//! The camera draws what the world camera would, less what no mirror image shows: water, ground
//! cover ([`prune`]) and what hangs on the world camera's own passes. The retained trees and
//! buildings have a walk of their own ([`crate::static_gx`]). Off, there is no camera at all and
//! the picture is one texel.

use bevy::asset::{AssetMut, RenderAssetUsages};
use bevy::camera::visibility::{VisibilitySystems, VisibleEntities};
use bevy::camera::{CameraUpdateSystems, Hdr, RenderTarget};
use bevy::core_pipeline::tonemapping::{DebandDither, Tonemapping};
use bevy::image::ImageSampler;
use bevy::light::SimulationLightSystems;
use bevy::prelude::*;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
use bevy::transform::TransformSystems;

use benilla_assets::materials::{FarWaterMaterial, LiquidMaterial};

use crate::liquid::{LiquidAssets, LiquidSurface, Underwater, WaterChunkInfo};
use crate::view::{ViewDistance, WorldCamera};

/// The least the eye stands over the water it sees itself mirrored in, in yards: closer, the sheet
/// is seen along its edge, and the camera dips through it.
const LEAST_HEIGHT: f32 = 0.5;

/// How far under the sheet the mirrored world is cut off, in yards: a shore's foot goes on a little
/// way below the water, or the waves that lean the image would show a slit at the waterline.
const CUT_BELOW: f32 = 0.3;

/// How much more of the view another height has to fill before it is mirrored in this one's place.
const MORE: f32 = 1.5;

/// Two heights so close, in yards, are one river going downhill: the mirrored plane slides from
/// one to the other, where a jump would show.
const SLIDE: f32 = 1.5;
/// The yards a second it slides at.
const SLIDE_RATE: f32 = 1.5;

/// Seconds in which the picture comes and goes.
const FADE: f32 = 0.4;

/// What is added to half the picture's corner angle when the water before the eye is looked for,
/// in radians, so that the picture stands when the first sheet comes round the edge.
const WIDER: f32 = 0.175;

/// Seconds without any water before the eye after which the second view rests.
const REST: f32 = 1.0;

/// Yards past the draw distance to which water is looked for: a chunk reaches past it.
const PAST_FARCLIP: f32 = 133.0;

/// The camera under the water.
#[derive(Component)]
pub struct MirrorCamera;

/// The mirrored view: its picture, its height and how much the water shows of it.
#[derive(Resource)]
pub struct WaterMirror {
    /// What the camera under the water draws and every water material binds.
    picture: Handle<Image>,
    /// The mirrored water's height; `None` before there was any.
    plane: Option<f32>,
    /// How much of the picture the water shows, 0 to 1.
    share: f32,
    /// Seconds since there was water before the eye.
    idle: f32,
    /// The picture is drawn this frame.
    on: bool,
}

impl WaterMirror {
    /// A session's mirror with its picture, a texel until the setting asks for one.
    pub fn new(images: &mut Assets<Image>) -> Self {
        Self {
            picture: images.add(picture(UVec2::ONE)),
            plane: None,
            share: 0.0,
            idle: REST,
            on: false,
        }
    }

    /// The picture, for the water's materials.
    pub fn picture(&self) -> Handle<Image> {
        self.picture.clone()
    }

    /// The row of `air.wesl`'s `Air` that tells the shaders of it: the water's height, how much of
    /// the picture the water shows, and 1 while it is drawn. By the height and the last one a
    /// shader knows that it draws the picture itself: the eye is under the water, as the world
    /// camera never is while this is on.
    pub(crate) fn row(&self) -> [f32; 4] {
        match self.plane {
            Some(plane) if self.on => [plane, self.share, 1.0, 0.0],
            _ => [0.0; 4],
        }
    }
}

/// The picture at `size`, black and clear.
fn picture(size: UVec2) -> Image {
    let mut image = Image::new_fill(
        Extent3d {
            width: size.x,
            height: size.y,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0; 8],
        TextureFormat::Rgba16Float,
        RenderAssetUsages::default(),
    );
    image.texture_descriptor.usage =
        TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST | TextureUsages::RENDER_ATTACHMENT;
    image.sampler = ImageSampler::linear();
    image
}

/// The size of the picture for a world view of `world`: at the setting's second step the view's
/// own, at the first half of it each way, and a texel without.
fn picture_size(wanted: bool, reflections: f32, world: Option<UVec2>) -> UVec2 {
    match world {
        Some(world) if wanted && reflections >= 1.5 => world.max(UVec2::ONE),
        Some(world) if wanted => (world / 2).max(UVec2::ONE),
        _ => UVec2::ONE,
    }
}

/// Whether the settings ask for a second view at all.
fn wanted(view: &ViewDistance) -> bool {
    view.reflections >= 0.5 && view.water_detail > 0.0
}

/// The eye under the water for an eye at `world` and water at the height `plane`: the same place
/// mirrored in the sheet, looking where the mirror image of that one's look goes. It is turned and
/// not mirrored itself, so front faces stay front faces; its picture has left and right changed
/// over for it.
fn mirror_pose(world: &Transform, plane: f32) -> Transform {
    let flip = |v: Vec3| Vec3::new(v.x, -v.y, v.z);
    let at = world.translation;
    Transform::from_xyz(at.x, 2.0 * plane - at.y, at.z)
        .looking_to(flip(*world.forward()), flip(*world.up()))
}

/// The near plane, in the view space of `pose`, that leaves only what stands over the height
/// `plane`, as [`PerspectiveProjection::near_clip_plane`] has it.
fn cut_at(pose: &Transform, plane: f32) -> Vec4 {
    let view_from_world = pose.to_matrix().inverse();
    let normal = view_from_world
        .transform_vector3(Vec3::Y)
        .normalize_or_zero();
    let point = view_from_world.transform_point3(Vec3::new(0.0, plane, 0.0));
    normal.extend(-normal.dot(point))
}

/// The eye that looks for water: where it is, where it looks, how wide round that and how far.
struct Look {
    eye: Vec3,
    forward: Vec3,
    cone: f32,
    reach: f32,
}

impl Look {
    /// Whether any of the ball round `at` may be before the eye.
    fn meets(&self, at: Vec3, radius: f32) -> bool {
        let way = at - self.eye;
        let far = way.length();
        if far <= radius {
            return true;
        }
        if way.dot(self.forward) - radius > self.reach {
            return false;
        }
        self.forward.angle_between(way) - (radius / far).asin() < self.cone
    }
}

/// The height of the water that fills most of the view. Each sheet of `sheets`, its middle and half
/// its side, counts by the share of the view it takes up, and sheets of one height count together.
/// `now`, the height mirrored already, stays until another fills [`MORE`] as much.
fn fullest(
    look: &Look,
    now: Option<f32>,
    sheets: impl Iterator<Item = (Vec3, f32)>,
) -> Option<f32> {
    let mut by_height: Vec<(f32, f32)> = Vec::new();
    for (middle, half) in sheets {
        let over = look.eye.y - middle.y;
        if over < LEAST_HEIGHT || !look.meets(middle, half * std::f32::consts::SQRT_2) {
            continue;
        }
        let far = (look.eye.distance(middle) - half).max(over);
        let fills = half * half * over / (far * far * far);
        match by_height
            .iter_mut()
            .find(|(height, _)| (height - middle.y).abs() < 0.05)
        {
            Some((_, sum)) => *sum += fills,
            None => by_height.push((middle.y, fills)),
        }
    }
    let (best, most) = by_height
        .iter()
        .copied()
        .max_by(|a, b| a.1.total_cmp(&b.1))?;
    let kept = now.and_then(|now| {
        by_height
            .iter()
            .copied()
            .find(|(height, _)| (height - now).abs() < 0.05)
    });
    match kept {
        Some((height, fills)) if fills * MORE >= most => Some(height),
        _ => Some(best),
    }
}

impl WaterMirror {
    /// Moves the height and the share by `dt` seconds toward what the eye sees: `found` is the
    /// height of the water before it, `None` for no water. An eye too low over the mirrored
    /// sheet shows none of it.
    fn step(&mut self, found: Option<f32>, eye_y: f32, dt: f32) {
        self.idle = if found.is_some() { 0.0 } else { self.idle + dt };
        let target = found.or(self.plane);
        let settled = match (self.plane, target) {
            (Some(plane), Some(target)) if (plane - target).abs() < SLIDE => {
                let most = SLIDE_RATE * dt;
                self.plane = Some(plane + (target - plane).clamp(-most, most));
                true
            }
            // Another sheet: the picture goes, and comes back from there.
            (Some(_), Some(target)) if self.share <= 0.0 => {
                self.plane = Some(target);
                true
            }
            (None, Some(target)) => {
                self.plane = Some(target);
                self.share = 0.0;
                true
            }
            _ => false,
        };
        let stands = self
            .plane
            .is_some_and(|plane| eye_y - plane >= LEAST_HEIGHT);
        if !stands || self.idle >= REST {
            self.share = 0.0;
            self.on = false;
            return;
        }
        let way = if settled { dt / FADE } else { -dt / FADE };
        self.share = (self.share + way).clamp(0.0, 1.0);
        self.on = true;
    }

    /// Nothing is mirrored.
    fn rest(&mut self) {
        self.share = 0.0;
        self.idle = REST;
        self.on = false;
    }
}

/// Spawns the camera under the water while the setting asks for one, and takes it away after.
fn raise(
    mut commands: Commands,
    view: Res<ViewDistance>,
    mirror: Option<Res<WaterMirror>>,
    world: Query<(&Msaa, &Projection), With<WorldCamera>>,
    own: Query<Entity, With<MirrorCamera>>,
) {
    let (Some(mirror), true) = (mirror, wanted(&view)) else {
        for camera in &own {
            commands.entity(camera).despawn();
        }
        return;
    };
    let (Some((msaa, projection)), true) = (world.iter().next(), own.is_empty()) else {
        return;
    };
    commands.spawn((
        MirrorCamera,
        // The world camera's shape, so both views draw with the same pipelines.
        Camera3d::default(),
        Camera {
            order: -1,
            is_active: false,
            ..default()
        },
        RenderTarget::Image(mirror.picture.clone().into()),
        *msaa,
        projection.clone(),
        Hdr,
        Tonemapping::None,
        DebandDither::Disabled,
        bevy::light::cluster::ClusterConfig::None,
        crate::static_gx::StaticGxView { mirror: true },
    ));
}

/// Gives the picture the size the setting and the window ask for. A water material, near or far,
/// holds the image it was made with, so each is made again after the new one.
fn fit(
    view: Res<ViewDistance>,
    mirror: Option<Res<WaterMirror>>,
    world: Query<&Camera, With<WorldCamera>>,
    liquid: Option<Res<LiquidAssets>>,
    mut images: ResMut<Assets<Image>>,
    mut waters: ResMut<Assets<LiquidMaterial>>,
    mut far: ResMut<Assets<FarWaterMaterial>>,
    mut stale: Local<u8>,
) {
    let Some(mirror) = mirror else {
        return;
    };
    let world = world.iter().next().and_then(Camera::physical_viewport_size);
    let size = picture_size(wanted(&view), view.reflections, world);
    let now = images.get(&mirror.picture).map(Image::size);
    if now != Some(size) {
        if images.insert(&mirror.picture, picture(size)).is_err() {
            return;
        }
        // This frame, and the next one should the material be made before its image.
        *stale = 2;
    }
    if *stale > 0 {
        *stale -= 1;
        for water in liquid.iter().flat_map(|l| l.handles()) {
            touch(&mut waters, water);
        }
        let _ = far.iter_mut().count();
    }
}

/// Marks an asset as changed without changing it, which has its bindings made again. Borrowing it
/// mutably alone does not: the mark comes with the first write through the borrow.
fn touch<A: Asset>(assets: &mut Assets<A>, id: impl Into<AssetId<A>>) {
    let _ = assets.get_mut(id).map(AssetMut::into_inner);
}

/// The world's own camera, beside the one under the water.
type WorldEye<'w, 's> = Query<
    'w,
    's,
    (&'static Camera, &'static Transform, &'static Projection),
    (With<WorldCamera>, Without<MirrorCamera>),
>;

/// The camera under the water.
type WaterEye<'w, 's> = Query<
    'w,
    's,
    (
        &'static mut Camera,
        &'static mut Transform,
        &'static mut Projection,
    ),
    (With<MirrorCamera>, Without<WorldCamera>),
>;

/// Looks for the water before the eye and puts the camera under it. After every system that moves
/// the world camera, before the frame's transforms and cameras are worked out.
fn drive(
    time: Res<Time>,
    view: Res<ViewDistance>,
    under: Option<Res<Underwater>>,
    mirror: Option<ResMut<WaterMirror>>,
    world: WorldEye,
    sheets: Query<(&WaterChunkInfo, &InheritedVisibility), With<LiquidSurface>>,
    mut own: WaterEye,
) {
    let Some(mut mirror) = mirror else {
        return;
    };
    let seen = world.iter().next().filter(|(camera, ..)| camera.is_active);
    let (
        Some((_, pose, Projection::Perspective(optic))),
        Ok((mut camera, mut place, mut projection)),
    ) = (seen, own.single_mut())
    else {
        if mirror.on {
            mirror.rest();
        }
        return;
    };
    if under.is_some_and(|u| u.0.any()) {
        mirror.rest();
    } else {
        let half = (optic.fov * 0.5).tan();
        let look = Look {
            eye: pose.translation,
            forward: *pose.forward(),
            cone: (half * half * (1.0 + optic.aspect_ratio * optic.aspect_ratio))
                .sqrt()
                .atan()
                + WIDER,
            reach: view.farclip + PAST_FARCLIP,
        };
        let found = fullest(
            &look,
            mirror.plane,
            sheets
                .iter()
                .filter(|(_, shown)| shown.get())
                .filter_map(|(info, _)| info.sheet()),
        );
        mirror.step(found, pose.translation.y, time.delta_secs());
    }
    if camera.is_active != mirror.on {
        camera.is_active = mirror.on;
    }
    let (true, Some(plane)) = (mirror.on, mirror.plane) else {
        return;
    };
    *place = mirror_pose(pose, plane);
    *projection = Projection::Perspective(PerspectiveProjection {
        near_clip_plane: cut_at(&place, plane - CUT_BELOW),
        ..optic.clone()
    });
}

/// What the second view leaves out: water, near and far, which would lie before everything, and the
/// ground cover, whose image the waves would tear up.
type LeftOut = Or<(
    With<LiquidSurface>,
    With<MeshMaterial3d<FarWaterMaterial>>,
    With<crate::clutter::ClutterChunk>,
)>;

/// Takes [`LeftOut`] from what the second view draws.
fn prune(
    mut own: Query<(&Camera, &mut VisibleEntities), With<MirrorCamera>>,
    left_out: Query<(), LeftOut>,
    parents: Query<&ChildOf>,
) {
    for (camera, mut seen) in &mut own {
        if !camera.is_active {
            continue;
        }
        for list in seen.entities.values_mut() {
            list.retain(|&e| {
                // The tufts of a chunk hang on it.
                !left_out.contains(e)
                    && !parents
                        .get(e)
                        .is_ok_and(|up| left_out.contains(up.parent()))
            });
        }
    }
}

pub(crate) struct WaterMirrorPlugin;

impl Plugin for WaterMirrorPlugin {
    fn build(&self, app: &mut App) {
        // The camera and its picture are made ready at a frame's end for the next one: in `Update`
        // they would have to be ordered against all that touches a camera or a picture.
        app.add_systems(Last, (raise, fit).chain()).add_systems(
            PostUpdate,
            (
                // Ahead of what poses the bodies as well, which shares `Transform` with it alone.
                drive
                    .before(crate::rig_anim::AnimationSystems)
                    .before(CameraUpdateSystems)
                    .before(TransformSystems::Propagate),
                prune
                    .after(VisibilitySystems::CheckVisibility)
                    .before(SimulationLightSystems::CheckLightVisibility),
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eye() -> Transform {
        Transform::from_xyz(10.0, 12.0, -3.0).looking_at(Vec3::new(60.0, 2.0, 40.0), Vec3::Y)
    }

    fn optic() -> PerspectiveProjection {
        PerspectiveProjection {
            aspect_ratio: 1.6,
            ..default()
        }
    }

    /// Where a place lies on the picture of a view, -1 to 1 and y up, and its depth.
    fn on_picture(pose: &Transform, optic: &PerspectiveProjection, at: Vec3) -> Vec3 {
        use bevy::camera::CameraProjection;
        (optic.get_clip_from_view() * pose.to_matrix().inverse()).project_point3(at)
    }

    fn close(a: Vec3, b: Vec3) -> bool {
        a.distance(b) < 1.0e-3
    }

    /// The view from under the water shows a thing where the eye sees its mirror image, left and
    /// right changed over, and that is how the water reads it.
    #[test]
    fn a_thing_stands_in_the_mirrored_view_where_its_image_stands_in_the_eyes() {
        let (world, plane) = (eye(), 1.5);
        let under = mirror_pose(&world, plane);
        assert!(close(under.translation, Vec3::new(10.0, -9.0, -3.0)));
        for at in [Vec3::new(50.0, 9.0, 30.0), Vec3::new(44.0, 30.0, 41.0)] {
            let image = Vec3::new(at.x, 2.0 * plane - at.y, at.z);
            let seen = on_picture(&world, &optic(), image);
            let below = on_picture(&under, &optic(), at);
            assert!(close(
                Vec3::new(-below.x, below.y, 0.0),
                Vec3::new(seen.x, seen.y, 0.0)
            ));
        }
        // Turned and not mirrored: what faces the camera goes on facing it.
        assert!((under.rotation.length() - 1.0).abs() < 1.0e-5);
        assert_eq!(under.scale, Vec3::ONE);
    }

    /// The cut leaves what stands over the water, whatever way the eye looks, and nothing under it.
    #[test]
    fn the_cut_lies_level_at_the_water() {
        let plane = 1.5;
        let under = mirror_pose(&eye(), plane);
        let cut = PerspectiveProjection {
            near_clip_plane: cut_at(&under, plane),
            ..optic()
        };
        let depth = |at: Vec3| on_picture(&under, &cut, at).z;
        // Everywhere on the picture, near and far; beside it a depth means nothing.
        let half = (cut.fov * 0.5).tan();
        for (x, y) in (0..81).map(|i| ((i % 9) as f32 / 4.0 - 1.0, (i / 9) as f32 / 4.0 - 1.0)) {
            let way = under.rotation * Vec3::new(x * half * cut.aspect_ratio, y * half, -1.0);
            let mut last = f32::INFINITY;
            for far in [2.0, 9.0, 30.0, 80.0, 250.0, 900.0, 4000.0] {
                let at = under.translation + way * far;
                if (at.y - plane).abs() < 0.05 {
                    continue;
                }
                let z = depth(at);
                assert_eq!((0.0..=1.0).contains(&z), at.y > plane, "{at}: {z}");
                // Nearer is more, as the depth test has it.
                assert!(z < last);
                last = z;
            }
        }
    }

    /// A far surface is pushed back to the wall where the detailed land ends. With the cut a depth is
    /// the projection's share over the distance and a part of its ray's own, so the depth of a
    /// ray's place at the wall follows from any other place on it, as `air::at_the_wall` has it.
    #[test]
    fn a_rays_depth_at_the_wall_follows_from_any_place_on_it() {
        use bevy::camera::CameraProjection;
        let plane = 1.5;
        let under = mirror_pose(&eye(), plane);
        let cut = PerspectiveProjection {
            near_clip_plane: cut_at(&under, plane),
            ..optic()
        };
        let near = cut.get_clip_from_view().w_axis.z;
        let half = (cut.fov * 0.5).tan();
        let wall = 777.0;
        for (x, y) in [(0.0, 0.0), (0.6, 0.3), (-0.8, -0.2), (0.3, 0.9)] {
            let way = under.rotation * Vec3::new(x * half * cut.aspect_ratio, y * half, -1.0);
            let depth = |far: f32| on_picture(&under, &cut, under.translation + way * far).z;
            for eye_z in [300.0, 900.0, 5000.0] {
                let at_wall = depth(eye_z) - near / eye_z + near / wall;
                assert!((at_wall - depth(wall)).abs() < 1.0e-5, "{x} {y} {eye_z}");
            }
        }
    }

    fn look() -> Look {
        Look {
            eye: Vec3::new(0.0, 10.0, 0.0),
            forward: Vec3::new(1.0, -0.2, 0.0).normalize(),
            cone: 0.7,
            reach: 500.0,
        }
    }

    /// The water that fills most of the view is mirrored: a pond at the eye's feet before the far
    /// sea. What lies behind the eye, over it or out of reach does not count.
    #[test]
    fn the_water_that_fills_the_view_is_the_mirrored_one() {
        let pond = (Vec3::new(25.0, 4.0, 0.0), 16.0);
        let sea = (Vec3::new(300.0, 0.0, 0.0), 16.0);
        let find = |now, sheets: &[(Vec3, f32)]| fullest(&look(), now, sheets.iter().copied());
        assert_eq!(find(None, &[pond, sea]), Some(4.0));
        assert_eq!(find(None, &[sea]), Some(0.0));
        assert_eq!(find(None, &[]), None);
        assert_eq!(find(None, &[(Vec3::new(-40.0, 4.0, 0.0), 16.0)]), None);
        assert_eq!(find(None, &[(Vec3::new(30.0, 9.8, 0.0), 5.0)]), None);
        assert_eq!(find(None, &[(Vec3::new(900.0, 0.0, 0.0), 16.0)]), None);
        // Many sheets of one height count as one water.
        let wide: Vec<_> = (0..60)
            .map(|i| {
                (
                    Vec3::new(
                        60.0 + 33.0 * (i / 8) as f32,
                        0.0,
                        33.0 * (i % 8) as f32 - 115.0,
                    ),
                    16.7,
                )
            })
            .chain([(Vec3::new(40.0, 5.0, 0.0), 8.0)])
            .collect();
        assert_eq!(find(None, &wide), Some(0.0));
    }

    /// The mirrored height stays until another water fills clearly more of the view.
    #[test]
    fn two_waters_of_a_size_do_not_take_turns() {
        let (a, b) = (
            (Vec3::new(50.0, 1.0, -12.0), 16.0),
            (Vec3::new(50.0, 3.0, 12.0), 16.0),
        );
        let find = |now| fullest(&look(), now, [a, b].into_iter());
        assert_eq!((find(Some(1.0)), find(Some(3.0))), (Some(1.0), Some(3.0)));
    }

    fn mirror() -> WaterMirror {
        WaterMirror {
            picture: Handle::default(),
            plane: None,
            share: 0.0,
            idle: REST,
            on: false,
        }
    }

    /// The image fades in, slides down a river, and goes and comes back for another water.
    #[test]
    fn the_image_comes_goes_and_follows_a_river() {
        let mut m = mirror();
        assert_eq!(m.row(), [0.0; 4]);
        m.step(Some(2.0), 10.0, 0.1);
        assert_eq!((m.plane, m.on), (Some(2.0), true));
        for _ in 0..10 {
            m.step(Some(2.0), 10.0, 0.1);
        }
        assert_eq!(m.row(), [2.0, 1.0, 1.0, 0.0]);
        // A yard down the river: no fade, and not at once.
        m.step(Some(1.0), 10.0, 0.1);
        assert_eq!(m.share, 1.0);
        assert!(m.plane.is_some_and(|p| p > 1.5 && p < 2.0));
        // Another lake: gone first, and its height only then.
        m.step(Some(7.0), 10.0, 0.1);
        assert!(m.share < 1.0 && m.plane.is_some_and(|p| p < 2.0));
        for _ in 0..20 {
            m.step(Some(7.0), 10.0, 0.1);
        }
        assert_eq!(m.row(), [7.0, 1.0, 1.0, 0.0]);
    }

    /// Without water before the eye the second view rests after a second, and at once where the
    /// eye comes down to the sheet.
    #[test]
    fn the_second_view_rests_without_water() {
        let mut m = mirror();
        for _ in 0..10 {
            m.step(Some(2.0), 10.0, 0.1);
        }
        m.step(None, 10.0, 0.5);
        assert!(m.on, "a look aside");
        m.step(None, 10.0, 0.6);
        assert_eq!((m.on, m.row()), (false, [0.0; 4]));
        m.step(Some(2.0), 10.0, 0.5);
        assert!(m.on);
        m.step(Some(2.0), 2.3, 0.1);
        assert!(!m.on, "the eye is at the water");
    }

    /// A water material that is not marked as changed goes on showing the picture from before the
    /// window had its size.
    #[test]
    fn a_touched_material_counts_as_changed() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, AssetPlugin::default()))
            .init_asset::<Image>();
        let mut images = app.world_mut().resource_mut::<Assets<Image>>();
        let (one, _other) = (
            images.add(picture(UVec2::ONE)),
            images.add(picture(UVec2::ONE)),
        );
        app.update();
        app.world_mut()
            .resource_mut::<Messages<AssetEvent<Image>>>()
            .clear();
        touch(&mut app.world_mut().resource_mut::<Assets<Image>>(), &one);
        app.update();
        let mut events = app
            .world_mut()
            .resource_mut::<Messages<AssetEvent<Image>>>();
        let seen: Vec<_> = events.drain().collect();
        assert_eq!(seen, [AssetEvent::Modified { id: one.id() }]);
    }

    /// Half the size each way at the first step, the view's own at the second, a texel without.
    #[test]
    fn the_picture_takes_the_size_of_its_step() {
        let world = Some(UVec2::new(1920, 1201));
        assert_eq!(picture_size(true, 1.0, world), UVec2::new(960, 600));
        assert_eq!(picture_size(true, 2.0, world), UVec2::new(1920, 1201));
        assert_eq!(picture_size(false, 2.0, world), UVec2::ONE);
        assert_eq!(picture_size(true, 2.0, None), UVec2::ONE);
    }
}
