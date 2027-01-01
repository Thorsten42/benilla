//! The game's five WESL shaders, embedded in the binary. Registered from the root of `src/`: the
//! macro does not normalize paths, so a call from a submodule would bake its directory into the
//! served path.

use bevy::prelude::*;

/// Register the five shaders under `embedded://benilla_app/shaders/…`; added after `DefaultPlugins`
/// creates the registry it fills.
pub(crate) fn plugin(app: &mut App) {
    bevy::asset::embedded_asset!(app, "shaders/ui_quad.wesl");
    bevy::asset::embedded_asset!(app, "shaders/ui_gamma.wesl");
    bevy::asset::embedded_asset!(app, "shaders/ui_node_gamma.wesl");
    bevy::asset::embedded_asset!(app, "shaders/ui_slice_gamma.wesl");
    bevy::asset::embedded_asset!(app, "shaders/name_text.wesl");
    #[cfg(feature = "pfui")]
    bevy::asset::embedded_asset!(app, "ui_pass/masked.wesl");
}

#[cfg(test)]
mod tests {
    use bevy::asset::io::AssetSourceId;
    use bevy::prelude::*;

    /// Reads every file in the directory back from its embedded path.
    #[test]
    fn every_game_shader_answers_at_its_embedded_path() {
        let mut app = App::new();
        app.add_plugins(bevy::asset::AssetPlugin::default());
        app.add_plugins(super::plugin);
        let server = app.world().resource::<AssetServer>();
        let source = server.get_source(AssetSourceId::from("embedded")).unwrap();

        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/src/shaders");
        let mut found = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            if !name.ends_with(".wesl") {
                continue;
            }
            found += 1;
            let path = format!("benilla_app/shaders/{name}");
            let read = bevy::tasks::block_on(async {
                source
                    .reader()
                    .read(bevy::asset::CowArc::Borrowed(std::path::Path::new(&path)))
                    .await
            });
            assert!(
                read.is_ok(),
                "embedded://{path} does not resolve — {name} is on disk but not registered in \
                 `shaders::plugin`, or was registered from a file that is not directly under src/"
            );
        }
        assert_eq!(found, 5, "the game's shader set changed size");
    }

    /// Every `.wesl` file under `dir` of the embedded source, as the asset server would serve it.
    fn embedded_shaders(
        source: &bevy::asset::io::AssetSource,
        dir: &std::path::Path,
        out: &mut Vec<(String, String)>,
    ) {
        use bevy::tasks::futures_lite::StreamExt;
        let reader = source.reader();
        let entries: Vec<std::path::PathBuf> = bevy::tasks::block_on(async {
            match reader.read_directory(dir).await {
                Ok(stream) => stream.collect().await,
                Err(_) => Vec::new(),
            }
        });
        for path in entries {
            if bevy::tasks::block_on(reader.is_directory(&path)).unwrap_or(false) {
                embedded_shaders(source, &path, out);
            } else if path.extension().is_some_and(|e| e == "wesl") {
                let text = bevy::tasks::block_on(async {
                    let mut bytes = Vec::new();
                    let mut r = reader
                        .read(bevy::asset::CowArc::Borrowed(&path))
                        .await
                        .ok()?;
                    r.read_to_end(&mut bytes).await.ok()?;
                    String::from_utf8(bytes).ok()
                });
                // An asset path is `/`-separated on every platform, but the in-memory reader joins
                // a child with the platform's separator (`PathBuf::join`), `\` on Windows.
                let asset_path = path
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/");
                if let Some(text) = text {
                    out.push((asset_path, text));
                }
            }
        }
    }

    /// No gate draws a frame, so every shader benilla ships is composed here as the pipeline cache
    /// composes it: bevy's `ShaderCache` over every embedded shader, its WESL compiler resolving
    /// the imports, under each variant's defs (the vertex layouts the mesh pipelines give, and each
    /// shader's own flags). The result must parse, validate and translate for the backend this
    /// platform renders with.
    #[test]
    fn every_shader_composes_validates_and_translates() {
        use bevy::shader::{
            Shader, ShaderCache, ShaderCacheError, ShaderCacheSource, ShaderDefVal,
        };
        let app = crate::game_plugins::schedule_tests::headless_client_unrun();
        let server = app.world().resource::<AssetServer>();
        let source = server.get_source(AssetSourceId::from("embedded")).unwrap();
        let mut files = Vec::new();
        embedded_shaders(source, std::path::Path::new(""), &mut files);

        // The cache is generic over its device; the test loads into naga alone.
        let mut cache: ShaderCache<naga::Module, ()> =
            ShaderCache::new((), |_, source, _| match source {
                ShaderCacheSource::Wgsl(text) => naga::front::wgsl::parse_str(&text)
                    .map_err(|e| ShaderCacheError::ProcessShaderError(e.emit_to_string(&text))),
                ShaderCacheSource::SpirV(_) => panic!("a WESL shader composes to WGSL"),
            });
        let mut ids = std::collections::HashMap::new();
        for (i, (path, text)) in files.into_iter().enumerate() {
            let id = AssetId::<Shader>::Uuid {
                uuid: bevy::asset::uuid::Uuid::from_u128(i as u128 + 1),
            };
            cache.set_shader(id, Shader::from_wesl(text, format!("embedded://{path}")));
            ids.insert(path, id);
        }

        let storage =
            bevy::render::settings::WgpuLimits::default().max_storage_buffers_per_shader_stage;
        let with = |group: u32, defs: &[&'static str]| -> Vec<ShaderDefVal> {
            let mut v: Vec<ShaderDefVal> = defs.iter().map(|&d| d.into()).collect();
            v.push(ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), group));
            v.push(ShaderDefVal::UInt(
                "AVAILABLE_STORAGE_BUFFER_BINDINGS".into(),
                storage,
            ));
            v
        };
        // The 3D mesh pipeline's layout for a mesh with positions, normals and both UV sets, as
        // every model, terrain and liquid mesh carries, beside the two defs `MeshPipeline` always
        // sets; bevy's material group is 3.
        const MESH: [&str; 8] = [
            "MESH_PIPELINE",
            "VERTEX_OUTPUT_INSTANCE_INDEX",
            "VERTEX_POSITIONS",
            "VERTEX_NORMALS",
            "VERTEX_UVS",
            "VERTEX_UVS_A",
            "VERTEX_UVS_B",
            "MAY_DISCARD",
        ];
        let mesh = |extra: &[&'static str]| {
            let mut d = MESH.to_vec();
            d.extend_from_slice(extra);
            with(3, &d)
        };
        let plain = |defs: &[&'static str]| -> Vec<ShaderDefVal> {
            defs.iter().map(|&d| d.into()).collect()
        };
        #[cfg_attr(
            not(feature = "pfui"),
            expect(unused_mut, reason = "the layer adds its shader")
        )]
        let mut cases: Vec<(&str, Vec<Vec<ShaderDefVal>>)> = vec![
            (
                "benilla_app/shaders/ui_quad.wesl",
                vec![
                    with(2, &["VERTEX_POSITIONS", "VERTEX_UVS", "VERTEX_COLORS"]),
                    with(2, &["VERTEX_POSITIONS", "VERTEX_NORMALS", "VERTEX_UVS"]),
                ],
            ),
            ("benilla_app/shaders/ui_gamma.wesl", vec![plain(&[])]),
            (
                "benilla_app/shaders/ui_node_gamma.wesl",
                vec![plain(&[]), plain(&["ANTI_ALIAS"])],
            ),
            ("benilla_app/shaders/ui_slice_gamma.wesl", vec![plain(&[])]),
            // The name mesh carries one UV set, and each letter's cell as vertex colour.
            (
                "benilla_app/shaders/name_text.wesl",
                vec![with(
                    3,
                    &[
                        "MESH_PIPELINE",
                        "VERTEX_OUTPUT_INSTANCE_INDEX",
                        "VERTEX_POSITIONS",
                        "VERTEX_NORMALS",
                        "VERTEX_UVS",
                        "VERTEX_UVS_A",
                        "VERTEX_COLORS",
                    ],
                )],
            ),
            (
                "benilla_assets/shaders/wow_model.wesl",
                vec![
                    mesh(&[]),
                    mesh(&["VERTEX_COLORS"]),
                    mesh(&["VERTEX_COLORS", "WOW_RIG_SKIN"]),
                    mesh(&["WOW_MERGED_FADE", "WOW_MERGED_SLOT"]),
                    mesh(&["WOW_SKY_DEPTH", "WOW_WATER_CLIP"]),
                ],
            ),
            // Terrain chunks carry the alpha-map layer indices as vertex colours.
            (
                "benilla_assets/shaders/terrain.wesl",
                vec![mesh(&["VERTEX_COLORS"])],
            ),
            (
                "benilla_assets/shaders/liquid.wesl",
                vec![mesh(&[]), mesh(&["VERTEX_COLORS"])],
            ),
            ("benilla_assets/shaders/wdl.wesl", vec![mesh(&[])]),
            // tortoise: a far view's tiles, water and landmarks, each with and without the promise
            // about its depth (`promise_depth`); a device that takes none gets the shader without.
            (
                "benilla_assets/shaders/far_tile.wesl",
                vec![
                    mesh(&["VERTEX_COLORS"]),
                    mesh(&["VERTEX_COLORS", "DEPTH_PROMISE"]),
                ],
            ),
            (
                "benilla_assets/shaders/far_water.wesl",
                vec![
                    mesh(&["VERTEX_COLORS"]),
                    mesh(&["VERTEX_COLORS", "DEPTH_PROMISE"]),
                ],
            ),
            (
                "benilla_assets/shaders/far_object.wesl",
                vec![
                    mesh(&[]),
                    mesh(&["VERTEX_COLORS"]),
                    mesh(&["DEPTH_PROMISE"]),
                    mesh(&["VERTEX_COLORS", "DEPTH_PROMISE"]),
                ],
            ),
            // tortoise: the mist's sheet draws positions alone.
            (
                "benilla_world/shaders/mist.wesl",
                vec![with(
                    3,
                    &[
                        "MESH_PIPELINE",
                        "VERTEX_OUTPUT_INSTANCE_INDEX",
                        "VERTEX_POSITIONS",
                    ],
                )],
            ),
            (
                "benilla_world/shaders/sky_vertex.wesl",
                vec![mesh(&[]), mesh(&["VERTEX_COLORS"])],
            ),
            ("benilla_world/shaders/sky.wesl", vec![mesh(&[])]),
            ("benilla_world/shaders/star.wesl", vec![mesh(&[])]),
            (
                "benilla_world/shaders/cloud.wesl",
                vec![mesh(&[]), mesh(&["VERTEX_COLORS"])],
            ),
            ("benilla_world/shaders/celestial.wesl", vec![mesh(&[])]),
            (
                "benilla_world/shaders/ffx_glow.wesl",
                vec![plain(&[]), plain(&["GAMMA_OUT"])],
            ),
            (
                "benilla_world/shaders/static_gx.wesl",
                vec![plain(&[]), plain(&["GX_CUTOUT"])],
            ),
            // tortoise: the drawn shadows' picture, of bodies and of what stands still.
            (
                "benilla_world/shaders/shades_cast.wesl",
                vec![plain(&[]), plain(&["SHADE_BODY"])],
            ),
            // tortoise: the rays of the drawn shadows' highest step: what the eye sees, the scene,
            // and the light.
            (
                "benilla_world/shaders/rays_seen.wesl",
                vec![
                    plain(&[]),
                    plain(&["GX_CUTOUT"]),
                    plain(&["RAYS_GROUND"]),
                ],
            ),
            ("benilla_world/shaders/rays_scene.wesl", vec![plain(&[])]),
            ("benilla_world/shaders/rays_shade.wesl", vec![plain(&[])]),
            // tortoise: the sunbeams' march and add.
            ("benilla_world/shaders/sun_shafts.wesl", vec![plain(&[])]),
            ("benilla_world/shaders/water_scene.wesl", vec![plain(&[])]),
            // tortoise: the cloud banks' march and lay.
            ("benilla_world/shaders/cloud_banks.wesl", vec![plain(&[])]),
            // tortoise: the lamps' halos.
            ("benilla_world/shaders/lamp_halos.wesl", vec![plain(&[])]),
            (
                "benilla_world/shaders/wow_effect.wesl",
                vec![
                    plain(&[]),
                    plain(&["DECAL_WORLD_CLIP", "BLEND_ADD"]),
                    plain(&["WOW_PARTICLE_FLAT"]),
                    plain(&["BLEND_OPAQUE", "EFFECT_LIT"]),
                    plain(&["BLEND_ALPHAKEY"]),
                    plain(&["BLEND_MULTIPLY"]),
                    plain(&["BLEND_MOD2X"]),
                ],
            ),
        ];
        #[cfg(feature = "pfui")]
        cases.push((
            "benilla_app/ui_pass/masked.wesl",
            vec![with(
                2,
                &["VERTEX_POSITIONS", "VERTEX_UVS", "VERTEX_COLORS"],
            )],
        ));
        let mut ours: Vec<&str> = ids
            .keys()
            .map(String::as_str)
            .filter(|p| p.starts_with("benilla_"))
            // tortoise: the fog module has no entry point; every world shader's case composes it.
            .filter(|p| *p != "benilla_assets/shaders/air.wesl")
            // tortoise: nor has the lamps' module.
            .filter(|p| *p != "benilla_assets/shaders/lamps.wesl")
            // tortoise: nor has the one both waters share.
            .filter(|p| *p != "benilla_assets/shaders/water.wesl")
            // tortoise: nor has the drawn shadows' reading.
            .filter(|p| *p != "benilla_assets/shaders/shade.wesl")
            // tortoise: nor has the lava's.
            .filter(|p| *p != "benilla_assets/shaders/lava.wesl")
            .collect();
        ours.sort_unstable();
        let mut named: Vec<&str> = cases.iter().map(|(p, _)| *p).collect();
        named.sort_unstable();
        assert_eq!(ours, named, "every embedded benilla shader has a case");
        for (pipeline, (path, variants)) in cases.into_iter().enumerate() {
            let id = *ids
                .get(path)
                .unwrap_or_else(|| panic!("{path} is embedded"));
            for defs in variants {
                let module = cache
                    .get(pipeline, id, &defs)
                    .unwrap_or_else(|e| panic!("{path} {defs:?}: does not compose: {e}"));
                // tortoise: the promise stands on the entry point exactly when it was asked for.
                let promises = module
                    .entry_points
                    .iter()
                    .any(|e| e.early_depth_test.is_some());
                let asked = defs
                    .iter()
                    .any(|d| matches!(d, ShaderDefVal::Bool(n, true) if n == "DEPTH_PROMISE"));
                assert_eq!(promises, asked, "{path} {defs:?}: the depth promise");
                let info = naga::valid::Validator::new(
                    naga::valid::ValidationFlags::all(),
                    naga::valid::Capabilities::default()
                        | naga::valid::Capabilities::EARLY_DEPTH_TEST
                        | naga::valid::Capabilities::RAY_QUERY,
                )
                .validate(&module)
                .unwrap_or_else(|e| panic!("{path} {defs:?}: does not validate: {e:?}"));
                if path == "benilla_app/shaders/ui_quad.wesl" {
                    // One buffer a material (`UiQuadMaterial`): the flags share binding 0.
                    let buffers: Vec<u32> = module
                        .global_variables
                        .iter()
                        .filter(|(_, v)| v.space == naga::AddressSpace::Uniform)
                        .filter_map(|(_, v)| v.binding.as_ref())
                        .filter(|b| b.group == 2)
                        .map(|b| b.binding)
                        .collect();
                    assert_eq!(buffers, [0], "{defs:?}: the material's uniform buffers");
                }
                #[cfg(target_os = "macos")]
                naga::back::msl::write_string(
                    &module,
                    &info,
                    // wgpu's Metal backend writes at the device's MSL 2.x; 1.0, the default, lacks
                    // the instance index every mesh shader reads.
                    &naga::back::msl::Options {
                        lang_version: (2, 4),
                        ..Default::default()
                    },
                    &naga::back::msl::PipelineOptions::default(),
                )
                .unwrap_or_else(|e| panic!("{path} {defs:?}: does not translate to MSL: {e:?}"));
                #[cfg(not(target_os = "macos"))]
                naga::back::spv::write_vec(
                    &module,
                    &info,
                    &naga::back::spv::Options::default(),
                    None,
                )
                .unwrap_or_else(|e| panic!("{path} {defs:?}: does not translate to SPIR-V: {e:?}"));
            }
        }
    }
}
