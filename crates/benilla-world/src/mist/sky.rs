//! The mist before the open sky. The world's own shaders draw the mist before what they draw; this
//! draws it where nothing stands: one triangle over the whole screen at the far depth, after the
//! last of the sky and before the far view's water.

use bevy::asset::RenderAssetUsages;
use bevy::camera::visibility::NoFrustumCulling;
use bevy::mesh::{MeshVertexBufferLayoutRef, PrimitiveTopology};
use bevy::pbr::{
    ExtendedMaterial, MaterialExtension, MaterialExtensionKey, MaterialExtensionPipeline,
};
use bevy::prelude::*;
use bevy::render::render_resource::{
    AsBindGroup, Buffer, RenderPipelineDescriptor, SpecializedMeshPipelineError,
};
use bevy::shader::ShaderRef;

use benilla_assets::AssetSet;

use super::Mist;
use crate::dev_state::DebugState;
use crate::lighting::SharedLightBuffer;

const SHADER: &str = "embedded://benilla_world/shaders/mist.wesl";

type MistMaterial = ExtendedMaterial<StandardMaterial, MistExt>;

#[derive(Asset, AsBindGroup, Clone, TypePath)]
struct MistExt {
    /// The shared light buffer, whose last rows are the mist.
    #[storage(90, read_only, buffer, visibility(fragment))]
    light_buf: Buffer,
}

impl MaterialExtension for MistExt {
    /// A vertex stage of its own: the triangle is given in clip space, at the far depth the sky's
    /// ([`crate::sky_order`]) are pinned to.
    fn vertex_shader() -> ShaderRef {
        SHADER.into()
    }

    fn fragment_shader() -> ShaderRef {
        SHADER.into()
    }

    fn specialize(
        _pipeline: &MaterialExtensionPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialExtensionKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        crate::sky_order::sky_pipeline_state(descriptor);
        Ok(())
    }
}

/// What is drawn: the triangle and its material.
#[derive(Resource)]
struct Veil(Mesh3d, MeshMaterial3d<MistMaterial>);

/// The entity that draws it, there only while it is drawn.
#[derive(Component)]
struct MistSky;

pub(super) fn add(app: &mut App) {
    app.add_plugins(MaterialPlugin::<MistMaterial>::default())
        .add_systems(Startup, setup.after(AssetSet::Open))
        .add_systems(
            Update,
            show.after(super::resolve_mist)
                .after(crate::skybox::SkyboxResolve),
        );
}

fn setup(
    mut commands: Commands,
    light: Option<Res<SharedLightBuffer>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<MistMaterial>>,
) {
    let Some(light) = light else {
        return;
    };
    let screen = Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(
        Mesh::ATTRIBUTE_POSITION,
        vec![[-1.0, -1.0, 0.0], [3.0, -1.0, 0.0], [-1.0, 3.0, 0.0]],
    );
    commands.insert_resource(Veil(
        Mesh3d(meshes.add(screen)),
        MeshMaterial3d(materials.add(MistMaterial {
            base: StandardMaterial {
                unlit: true,
                cull_mode: None,
                alpha_mode: AlphaMode::Premultiplied,
                depth_bias: crate::sky_order::MIST_BIAS,
                ..default()
            },
            extension: MistExt {
                light_buf: light.0.clone(),
            },
        })),
    ));
}

/// Drawn with the mist, and gone with the sky it lies before: under a building's own skybox and for
/// the debug toggles, the fog's too, which leaves no mist in the light buffer. Under water there is
/// no mist at all.
fn show(
    mut commands: Commands,
    mist: Res<Mist>,
    debug: Res<DebugState>,
    skybox: Res<crate::skybox::SkyboxWeight>,
    veil: Option<Res<Veil>>,
    drawn: Query<Entity, With<MistSky>>,
) {
    let hidden = debug.lighting.disable_sky_dome || debug.lighting.disable_fog;
    let wanted = mist.air().is_some() && !hidden && !skybox.replaces_celestial();
    match (wanted, drawn.single(), veil) {
        (true, Err(_), Some(veil)) => {
            commands.spawn((veil.0.clone(), veil.1.clone(), NoFrustumCulling, MistSky));
        }
        (false, Ok(sky), _) => commands.entity(sky).despawn(),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// It is drawn from the light buffer's mist rows, which the fog's debug toggle leaves empty.
    #[test]
    fn it_goes_with_the_sky_and_with_the_fog() {
        let zone = benilla_farview::air::Zone {
            fog: [0.5; 3],
            sunlight: [1.0; 3],
            sun_height: 0.5,
            storm: 0.0,
            thick: 1.0,
            tall: 1.0,
            low: 0.0,
        };
        let air = benilla_farview::air::Air {
            layers: zone.layers(),
            floor: 0.0,
            density: 1.0,
            haze: 1.0,
            sink: 0.0,
            drop: 0.0,
            foot: 0.0,
            near: 0.0,
            banks: Default::default(),
            drift: 0.0,
            puffs: benilla_farview::air::Puffs::default(),
            fair: 1.0,
            toward: [0.0, 1.0, 0.0],
            sky: 1000.0,
            veil: 0.0,
            ends: (500.0, 1000.0),
        };
        let mut app = App::new();
        app.insert_resource(Veil(
            Mesh3d(Handle::default()),
            MeshMaterial3d(Handle::default()),
        ))
        .init_resource::<DebugState>()
        .init_resource::<crate::skybox::SkyboxWeight>()
        .add_systems(Update, show);
        let mut drawn = |mist: Option<_>, set: fn(&mut DebugState)| {
            let mut debug = DebugState::default();
            set(&mut debug);
            app.insert_resource(Mist(mist)).insert_resource(debug);
            app.update();
            app.update();
            let world = app.world_mut();
            world.query::<&MistSky>().iter(world).count()
        };
        assert_eq!(drawn(None, |_| {}), 0);
        for hide in [
            |d: &mut DebugState| d.lighting.disable_sky_dome = true,
            |d: &mut DebugState| d.lighting.disable_fog = true,
        ] {
            assert_eq!(drawn(Some(air), |_| {}), 1);
            assert_eq!(drawn(Some(air), hide), 0);
        }
        assert_eq!(drawn(Some(air), |_| {}), 1);
        assert_eq!(drawn(None, |_| {}), 0);
    }

    /// The far depth, pinned at the vertex as the sky's is, so the world stands before it and the
    /// covered pixels cost nothing.
    #[test]
    fn it_lies_at_the_far_depth() {
        let src = include_str!("../shaders/mist.wesl");
        assert!(src.contains("out.position = vec4<f32>(corner, 0.0, 1.0);"));
        assert!(!src.contains("frag_depth"));
    }
}
