//! A texture's masks on the screen: the file of `texture:SetMask` and the `MaskTexture`s added to it
//! ([`benilla_ui::script::TextureMasks`]). Each masked run draws with a material of its own, the
//! quad material's colours and blend modes with up to four further images, each laid over the
//! screen where its mask lies.
//!
//! Follows ClassicAPI's `texture/Mask.cpp`.

use bevy::render::render_resource::ShaderType;

use super::*;

/// The most images that cut one texture: its file and three mask textures.
const MOST: usize = 4;

/// What cuts a [`UiQuad`], the same for each piece of one texture.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct QuadMasks {
    /// The first one's alpha stands in for the texture's own, and its colour counts for nothing.
    pub file: bool,
    pub masks: Vec<QuadMask>,
}

/// One image that cuts a [`UiQuad`], its edges continued outside of its corners.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct QuadMask {
    /// `None` is white.
    pub texture: Option<Handle<Image>>,
    /// Times the image, client-space sRGB.
    pub color: [f32; 4],
    /// Where its bottom left, bottom right and top left lie, in [`UiQuad::rect`]'s y-down pixels.
    pub corners: [Vec2; 3],
}

impl QuadMask {
    /// The rows that take a device pixel to the image's `u`, along the bottom edge, and its `v`, down
    /// from the top.
    fn rows(&self, to_device: impl Fn(Vec2) -> Vec2) -> [Vec4; 2] {
        let [bl, br, tl] = self.corners.map(to_device);
        let (along, up) = (br - bl, tl - bl);
        let area = along.perp_dot(up);
        let u = Vec2::new(up.y, -up.x) / area;
        let v = Vec2::new(along.y, -along.x) / area;
        [
            u.extend(-u.dot(bl)).extend(0.0),
            v.extend(1.0 - v.dot(bl)).extend(0.0),
        ]
    }
}

/// `masked.wesl`'s uniform.
#[derive(Clone, Debug, Default, PartialEq, ShaderType)]
struct MaskedState {
    uv_clamp: Vec4,
    /// Each mask's two rows ([`QuadMask::rows`]) and its colour.
    u: [Vec4; MOST],
    v: [Vec4; MOST],
    tints: [Vec4; MOST],
    blend: u32,
    circular: u32,
    desaturate: u32,
    premultiplied: u32,
    count: u32,
    file: u32,
}

/// The masked quad's material. It draws through [`UiQuadMaterial`]'s two blend states.
#[derive(Asset, TypePath, AsBindGroup, Clone, Debug, PartialEq)]
#[bind_group_data(UiQuadKey)]
pub(crate) struct MaskedQuadMaterial {
    #[uniform(0)]
    state: MaskedState,
    #[texture(1)]
    #[sampler(2)]
    texture: Option<Handle<Image>>,
    #[texture(3)]
    #[sampler(4)]
    mask_0: Option<Handle<Image>>,
    #[texture(5)]
    #[sampler(6)]
    mask_1: Option<Handle<Image>>,
    #[texture(7)]
    #[sampler(8)]
    mask_2: Option<Handle<Image>>,
    #[texture(9)]
    #[sampler(10)]
    mask_3: Option<Handle<Image>>,
}

impl From<&MaskedQuadMaterial> for UiQuadKey {
    fn from(m: &MaskedQuadMaterial) -> Self {
        Self {
            modulate: m.state.blend == BlendMode::Mod as u32,
        }
    }
}

impl Material2d for MaskedQuadMaterial {
    fn fragment_shader() -> ShaderRef {
        "embedded://benilla_app/ui_pass/masked.wesl".into()
    }

    fn alpha_mode(&self) -> bevy::sprite_render::AlphaMode2d {
        bevy::sprite_render::AlphaMode2d::Blend
    }

    fn specialize(
        pipeline: &bevy::sprite_render::Material2dPipeline,
        descriptor: &mut bevy::render::render_resource::RenderPipelineDescriptor,
        layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        key: Material2dKey<Self>,
    ) -> Result<(), bevy::render::render_resource::SpecializedMeshPipelineError> {
        let key = Material2dKey {
            mesh_key: key.mesh_key,
            bind_group_data: key.bind_group_data,
        };
        UiQuadMaterial::specialize(pipeline, descriptor, layout, key)
    }
}

impl MaskedQuadMaterial {
    fn new(run: &Run, cut: &QuadMasks, to_device: impl Fn(Vec2) -> Vec2 + Copy) -> Self {
        let mut state = MaskedState {
            uv_clamp: run.uv_clamp.map_or(UV_CLAMP_OFF, Vec4::from_array),
            blend: run.blend as u32,
            circular: u32::from(run.circular),
            desaturate: u32::from(run.desaturated),
            premultiplied: u32::from(run.premultiplied),
            count: cut.masks.len().min(MOST) as u32,
            file: u32::from(cut.file),
            ..default()
        };
        for (i, mask) in cut.masks.iter().take(MOST).enumerate() {
            [state.u[i], state.v[i]] = mask.rows(to_device);
            state.tints[i] = Vec4::from_array(mask.color);
        }
        let image = |i: usize| cut.masks.get(i).and_then(|m| m.texture.clone());
        Self {
            state,
            texture: Some(run.texture.clone()),
            mask_0: image(0),
            mask_1: image(1),
            mask_2: image(2),
            mask_3: image(3),
        }
    }

    fn images(&self) -> impl Iterator<Item = AssetId<Image>> + '_ {
        let masks = [&self.mask_0, &self.mask_1, &self.mask_2, &self.mask_3];
        let all = std::iter::once(&self.texture).chain(masks);
        all.flatten().map(Handle::id)
    }

    /// A quad whose pipeline is the masked batches', for the warm-up behind the loading cover.
    pub(crate) fn sample(image: Handle<Image>) -> (Self, Mesh) {
        let mut run = Run::new(image, &UiQuad::default());
        run.push_quad(
            Rect::new(-0.5, -0.5, 0.5, 0.5),
            UvRect::FULL,
            [[1.0; 4]; 4],
            0.0,
            |p| p,
        );
        let cut = QuadMasks {
            file: false,
            masks: Vec::new(),
        };
        (Self::new(&run, &cut, |p| p), Drawn::of(run, 0.0).mesh())
    }
}

/// What a batch's mesh holds.
#[derive(PartialEq)]
struct Drawn {
    positions: Vec<[f32; 3]>,
    uvs: Vec<[f32; 2]>,
    colors: Vec<[f32; 4]>,
    indices: Vec<u32>,
    z: f32,
}

impl Drawn {
    fn of(run: Run, z: f32) -> Self {
        Self {
            positions: run.positions,
            uvs: run.uvs,
            colors: run.colors,
            indices: run.indices,
            z,
        }
    }

    fn mesh(&self) -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::default(),
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions.clone())
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.uvs.clone())
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colors.clone())
        .with_inserted_indices(Indices::U32(self.indices.clone()))
    }
}

/// One masked run's entity with what it was last written.
struct Batch {
    entity: Entity,
    mesh: Handle<Mesh>,
    material: Handle<MaskedQuadMaterial>,
    drawn: Drawn,
}

/// The masked runs' batches, rewritten in place where a run changed.
#[derive(Default)]
pub(super) struct MaskedBatches {
    batches: Vec<Batch>,
    used: usize,
}

impl MaskedBatches {
    /// Draw a masked run at `z`; `to_device` takes the quads' pixels to the target's.
    pub(super) fn draw(
        &mut self,
        run: Run,
        z: f32,
        to_device: impl Fn(Vec2) -> Vec2 + Copy,
        meshes: &mut Assets<Mesh>,
        materials: &mut Assets<MaskedQuadMaterial>,
        commands: &mut Commands,
    ) {
        let Some(cut) = run.masks.clone() else { return };
        let material = MaskedQuadMaterial::new(&run, &cut, to_device);
        let drawn = Drawn::of(run, z);
        let at = Transform::from_xyz(0.0, 0.0, z);
        if let Some(batch) = self.batches.get_mut(self.used) {
            if materials.get(&batch.material) != Some(&material) {
                let _ = materials.insert(batch.material.id(), material);
            }
            if batch.drawn != drawn {
                if batch.drawn.z != z {
                    commands.entity(batch.entity).insert(at);
                }
                let _ = meshes.insert(batch.mesh.id(), drawn.mesh());
                batch.drawn = drawn;
            }
        } else {
            let mesh = meshes.add(drawn.mesh());
            let material = materials.add(material);
            let entity = commands.spawn((
                UiQuadBatch,
                Mesh2d(mesh.clone()),
                MeshMaterial2d(material.clone()),
                at,
                ui_render_layers(),
            ));
            self.batches.push(Batch {
                entity: entity.id(),
                mesh,
                material,
                drawn,
            });
        }
        self.used += 1;
    }

    /// End a rebuild: the batches it drew nothing with go.
    pub(super) fn finish(&mut self, commands: &mut Commands) {
        let used = std::mem::take(&mut self.used);
        for batch in self.batches.drain(used..) {
            commands.entity(batch.entity).despawn();
        }
    }

    /// Mark each material over one of these images as modified, so that it is prepared again over
    /// the new pixels.
    pub(super) fn images_replaced(
        &self,
        replaced: &[AssetId<Image>],
        materials: &mut Assets<MaskedQuadMaterial>,
    ) {
        for batch in &self.batches {
            let over = materials
                .get(&batch.material)
                .is_some_and(|m| m.images().any(|image| replaced.contains(&image)));
            if over {
                // `into_inner` marks it; an `AssetMut` that is only dropped does not.
                let _ = materials
                    .get_mut(&batch.material)
                    .map(bevy::asset::AssetMut::into_inner);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use bevy::ecs::message::MessageCursor;

    use super::super::tests::rebuild_app;
    use super::*;

    fn mask(corners: [Vec2; 3]) -> QuadMask {
        QuadMask {
            texture: None,
            color: [1.0; 4],
            corners,
        }
    }

    /// The image's corners land on the mask's, a turned mask's too, on the device's own pixels.
    #[test]
    fn a_masks_rows_lay_its_image_over_its_corners() {
        let upright = [(10.0, 40.0), (50.0, 40.0), (10.0, 20.0)];
        let turned = [(50.0, 40.0), (50.0, 10.0), (20.0, 40.0)];
        let slanted = [(0.0, 0.0), (30.0, 10.0), (-10.0, -40.0)];
        for corners in [upright, turned, slanted] {
            let mask = mask(corners.map(Vec2::from));
            let device = |p: Vec2| p * Vec2::new(3.0, 1.5);
            let [u, v] = mask.rows(device);
            let at = |p: Vec2| {
                let p = device(p).extend(1.0);
                Vec2::new(u.truncate().dot(p), v.truncate().dot(p))
            };
            let [bl, br, tl] = mask.corners;
            for (p, want) in [
                (bl, Vec2::new(0.0, 1.0)),
                (br, Vec2::new(1.0, 1.0)),
                (tl, Vec2::ZERO),
                (br + tl - bl, Vec2::new(1.0, 0.0)),
                ((br + tl) * 0.5, Vec2::splat(0.5)),
            ] {
                let got = at(p);
                assert!((got - want).length() < 1e-4, "{corners:?}: {p} is {got}");
            }
        }
    }

    fn quad(at: u8, masks: Option<Arc<QuadMasks>>) -> UiQuad {
        let x = f32::from(at) * 10.0;
        UiQuad {
            rect: Rect::new(x, 0.0, x + 10.0, 10.0),
            z_key: u128::from(at),
            masks,
            ..default()
        }
    }

    fn show(app: &mut App, quads: Vec<UiQuad>) {
        let mut q = app.world_mut().resource_mut::<UiQuads>();
        q.quads = quads;
        q.dirty = true;
        app.update();
    }

    /// Each batch in draw order, and whether it is a masked one.
    fn drawn(app: &mut App) -> Vec<(Entity, bool)> {
        let mut batches: Vec<_> = app
            .world_mut()
            .query_filtered::<(Entity, &Transform, Has<MeshMaterial2d<MaskedQuadMaterial>>), With<UiQuadBatch>>()
            .iter(app.world())
            .map(|(entity, at, masked)| (at.translation.z, entity, masked))
            .collect();
        batches.sort_by(|a, b| a.0.total_cmp(&b.0));
        batches
            .into_iter()
            .map(|(_, e, masked)| (e, masked))
            .collect()
    }

    fn rewritten<A: Asset>(app: &App, since: &mut MessageCursor<AssetEvent<A>>) -> usize {
        let events = app.world().resource::<Messages<AssetEvent<A>>>();
        let modified = |e: &&AssetEvent<A>| matches!(e, AssetEvent::Modified { .. });
        since.read(events).filter(modified).count()
    }

    #[test]
    fn a_masked_run_draws_between_its_neighbours_with_its_own_material() {
        let mut app = rebuild_app();
        let lies = |x: f32| {
            let corners = [(x, 10.0), (x + 10.0, 10.0), (x, 0.0)];
            Arc::new(QuadMasks {
                file: false,
                masks: vec![mask(corners.map(Vec2::from))],
            })
        };
        let (cut, moved) = (lies(10.0), lies(12.0));
        let scene = |cut: &Arc<QuadMasks>| {
            vec![
                quad(0, None),
                quad(1, Some(cut.clone())),
                quad(2, Some(cut.clone())),
                quad(3, None),
            ]
        };
        show(&mut app, scene(&cut));
        let first = drawn(&mut app);
        let kinds: Vec<bool> = first.iter().map(|b| b.1).collect();
        assert_eq!(kinds, [false, true, false], "one batch for the two pieces");

        // The same again rewrites nothing; a mask that moved rewrites the material alone.
        let (mut materials, mut meshes) = (MessageCursor::default(), MessageCursor::default());
        app.update();
        rewritten::<MaskedQuadMaterial>(&app, &mut materials);
        rewritten::<Mesh>(&app, &mut meshes);
        for (scene, writes) in [(scene(&cut), 0), (scene(&moved), 1)] {
            show(&mut app, scene);
            app.update();
            assert_eq!(
                rewritten::<MaskedQuadMaterial>(&app, &mut materials),
                writes
            );
            assert_eq!(rewritten::<Mesh>(&app, &mut meshes), 0);
        }
        assert_eq!(drawn(&mut app), first, "drawn with the same entities");

        // Gone with the mask, and back with it.
        show(&mut app, vec![quad(1, None)]);
        assert_eq!(drawn(&mut app).len(), 1);
        show(&mut app, vec![quad(1, Some(cut.clone()))]);
        let alone = drawn(&mut app);
        assert!(alone.len() == 1 && alone[0].1, "{alone:?}");
        show(&mut app, Vec::new());
        assert!(drawn(&mut app).is_empty());
    }

    /// An image written anew is another texture on the device, which the material must bind.
    #[test]
    fn a_mask_over_an_image_written_anew_is_prepared_again() {
        let mut app = rebuild_app();
        let image = app
            .world_mut()
            .resource_mut::<Assets<Image>>()
            .add(Image::default());
        let cut = Arc::new(QuadMasks {
            file: true,
            masks: vec![QuadMask {
                texture: Some(image.clone()),
                ..mask([Vec2::ZERO, Vec2::X, Vec2::Y])
            }],
        });
        show(&mut app, vec![quad(0, Some(cut))]);
        app.update();
        let mut materials = MessageCursor::default();
        rewritten::<MaskedQuadMaterial>(&app, &mut materials);
        let _ = app
            .world_mut()
            .resource_mut::<Assets<Image>>()
            .get_mut(&image)
            .map(bevy::asset::AssetMut::into_inner);
        for _ in 0..3 {
            app.update();
        }
        assert_eq!(rewritten::<MaskedQuadMaterial>(&app, &mut materials), 1);
    }
}
