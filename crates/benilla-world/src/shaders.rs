//! The engine's WESL, embedded in the binary; the game's shaders are embedded by `benilla-app`.
//! These calls must stay in a file directly under `src/`: `embedded_asset!` derives the served
//! path from `file!()` without normalizing it, so a call from a submodule would serve the shader
//! under that module's directory instead of `embedded://benilla_world/shaders/<name>.wesl`.

use bevy::prelude::*;

/// Embed the engine's WESL files under `embedded://benilla_world/shaders/`. The first member of
/// [`crate::world_plugins::WorldPlugins`]; it needs `DefaultPlugins`, which creates the asset
/// registry, added first.
pub(crate) fn plugin(app: &mut App) {
    bevy::asset::embedded_asset!(app, "shaders/sky_vertex.wesl");
    bevy::asset::embedded_asset!(app, "shaders/sky.wesl");
    bevy::asset::embedded_asset!(app, "shaders/star.wesl");
    bevy::asset::embedded_asset!(app, "shaders/cloud.wesl");
    bevy::asset::embedded_asset!(app, "shaders/celestial.wesl");
    bevy::asset::embedded_asset!(app, "shaders/ffx_glow.wesl");
    bevy::asset::embedded_asset!(app, "shaders/wow_effect.wesl");
    bevy::asset::embedded_asset!(app, "shaders/effect_velocity.wesl");
    bevy::asset::embedded_asset!(app, "shaders/static_gx.wesl");
    bevy::asset::embedded_asset!(app, "shaders/mist.wesl");
}

#[cfg(test)]
mod tests {
    use bevy::asset::io::AssetSourceId;
    use bevy::prelude::*;

    /// Reads each file on disk back through the embedded source a `ShaderRef` uses, so a shader
    /// that is unregistered, or registered from a submodule, fails here instead of drawing nothing.
    #[test]
    fn every_engine_shader_answers_at_its_embedded_path() {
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
            let path = format!("benilla_world/shaders/{name}");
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
        // One per `embedded_asset!` line in `plugin`.
        assert_eq!(found, 9, "the engine's shader set changed size");
    }

    /// Every `.wgsl` file under `dir` of the embedded source.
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
            } else if path.extension().is_some_and(|e| e == "wgsl") {
                let text = bevy::tasks::block_on(async {
                    let mut bytes = Vec::new();
                    reader
                        .read(&path)
                        .await
                        .ok()?
                        .read_to_end(&mut bytes)
                        .await
                        .ok()?;
                    String::from_utf8(bytes).ok()
                });
                let name: Vec<_> = path
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect();
                out.push((name.join("/"), text.expect("a shader is text")));
            }
        }
    }

    /// tortoise: every world shader takes its fog from one module (`air.wesl`), and no gate draws
    /// a frame: each is composed with it here as the pipeline cache does, in every variant that
    /// changes the code around the fog, and must validate and translate.
    #[test]
    #[expect(
        clippy::result_large_err,
        reason = "bevy's `ShaderCache` fixes the module loader's `PipelineCacheError` return"
    )]
    fn every_fogged_shader_composes_with_the_air() {
        use bevy::shader::{Shader, ShaderCache, ShaderCacheSource, ShaderDefVal};
        let mut app = App::new();
        app.add_plugins(
            crate::boot::tuned_default_plugins(Window::default())
                .disable::<bevy::winit::WinitPlugin>()
                .disable::<bevy::log::LogPlugin>()
                .set(bevy::window::WindowPlugin {
                    primary_window: None,
                    exit_condition: bevy::window::ExitCondition::DontExit,
                    ..default()
                })
                .set(bevy::render::RenderPlugin {
                    render_creation: bevy::render::settings::WgpuSettings {
                        backends: None,
                        ..default()
                    }
                    .into(),
                    ..default()
                }),
        );
        benilla_assets::materials::register_shaders(&mut app);
        app.add_plugins(super::plugin);
        // Some of bevy's shader libraries register as their plugins finish.
        app.finish();
        let server = app.world().resource::<AssetServer>();
        let source = server.get_source(AssetSourceId::from("embedded")).unwrap();
        let mut files = Vec::new();
        embedded_shaders(source, std::path::Path::new(""), &mut files);

        let mut cache: ShaderCache<naga::Module, ()> = ShaderCache::new(
            bevy::render::render_resource::WgpuFeatures::SHADER_EARLY_DEPTH_TEST,
            bevy::render::render_resource::DownlevelFlags::all(),
            |_, source, _| match source {
                ShaderCacheSource::Naga(module) => Ok(module),
                _ => panic!("a WGSL shader composes to a naga module"),
            },
        );
        let mut ids = std::collections::BTreeMap::new();
        for (i, (path, text)) in files.into_iter().enumerate() {
            let id = AssetId::<Shader>::Uuid {
                uuid: bevy::asset::uuid::Uuid::from_u128(i as u128 + 1),
            };
            cache.set_shader(id, Shader::from_wgsl(text, format!("embedded://{path}")));
            ids.insert(path, id);
        }

        // The vertex layouts of bevy's mesh pipeline, and each shader's own switches.
        const MESH: &[&str] = &[
            "VERTEX_POSITIONS",
            "VERTEX_NORMALS",
            "VERTEX_UVS",
            "VERTEX_UVS_A",
            "VERTEX_UVS_B",
            "VERTEX_COLORS",
        ];
        // A device that takes no promise about the depth gets none, or the shader fails there.
        const FAR: &[&[&str]] = &[&[], &["DEPTH_PROMISE"]];
        /// A shader, its vertex layout and each of its variants.
        type Case<'a> = (&'a str, &'a [&'a str], &'a [&'a [&'a str]]);
        let shaders: &[Case] = &[
            ("benilla_assets/shaders/terrain.wesl", MESH, &[&[]]),
            (
                "benilla_assets/shaders/wow_model.wesl",
                MESH,
                &[
                    &[],
                    &["WOW_RIG_SKIN"],
                    &["WOW_MERGED_FADE", "WOW_MERGED_SLOT"],
                ],
            ),
            ("benilla_assets/shaders/liquid.wesl", MESH, &[&[]]),
            ("benilla_assets/shaders/wdl.wesl", MESH, &[&[]]),
            ("benilla_assets/shaders/far_tile.wesl", MESH, FAR),
            ("benilla_assets/shaders/far_water.wesl", MESH, FAR),
            ("benilla_assets/shaders/far_object.wesl", MESH, FAR),
            (
                "benilla_world/shaders/mist.wesl",
                &["VERTEX_POSITIONS"],
                &[&[]],
            ),
            (
                "benilla_world/shaders/static_gx.wesl",
                &[],
                &[&[], &["GX_CUTOUT"]],
            ),
            (
                "benilla_world/shaders/wow_effect.wesl",
                &[],
                &[
                    &["BLEND_ADD"],
                    &["BLEND_OPAQUE"],
                    &["BLEND_ALPHAKEY", "EFFECT_LIT"],
                    &["BLEND_MULTIPLY", "DECAL_WORLD_CLIP"],
                    &["BLEND_MOD2X", "WOW_PARTICLE_FLAT"],
                ],
            ),
        ];
        let limits = bevy::render::settings::WgpuLimits::default();
        for &(path, layout, variants) in shaders {
            let id = *ids
                .get(path)
                .unwrap_or_else(|| panic!("{path} is embedded"));
            for variant in variants {
                let mut defs: Vec<ShaderDefVal> = layout
                    .iter()
                    .chain(*variant)
                    .chain(&["MESH_PIPELINE", "VERTEX_OUTPUT_INSTANCE_INDEX"])
                    .map(|&d| d.into())
                    .collect();
                for (name, value) in [
                    (
                        "MATERIAL_BIND_GROUP",
                        bevy::pbr::MATERIAL_BIND_GROUP_INDEX as u32,
                    ),
                    (
                        "AVAILABLE_STORAGE_BUFFER_BINDINGS",
                        limits.max_storage_buffers_per_shader_stage,
                    ),
                    ("MAX_DIRECTIONAL_LIGHTS", 10),
                    ("MAX_CASCADES_PER_LIGHT", 4),
                ] {
                    defs.push(ShaderDefVal::UInt(name.into(), value));
                }
                let module = cache
                    .get(&(), 0, id, &defs)
                    .unwrap_or_else(|e| panic!("{path} {variant:?} does not compose: {e:?}"));
                let promises = module
                    .entry_points
                    .iter()
                    .any(|e| e.early_depth_test.is_some());
                assert_eq!(promises, variant.contains(&"DEPTH_PROMISE"), "{path}");
                // The mist's rows stand where `LightStd430` writes them, and are as many.
                let mist = module.types.iter().find_map(|(_, ty)| match &ty.inner {
                    naga::TypeInner::Struct { members, .. } => {
                        members.iter().find(|m| m.name.as_deref() == Some("mist"))
                    }
                    _ => None,
                });
                let mist = mist.unwrap_or_else(|| panic!("{path} reads the mist"));
                let bytes = module.types[mist.ty].inner.size(module.to_ctx());
                assert_eq!((mist.offset, bytes), crate::lighting::MIST_ROWS, "{path}");
                let info = naga::valid::Validator::new(
                    naga::valid::ValidationFlags::all(),
                    naga::valid::Capabilities::all(),
                )
                .validate(&module)
                .unwrap_or_else(|e| panic!("{path} {variant:?} does not validate: {e:?}"));
                naga::back::spv::write_vec(
                    &module,
                    &info,
                    &naga::back::spv::Options {
                        capabilities: None,
                        ..Default::default()
                    },
                    None,
                )
                .unwrap_or_else(|e| panic!("{path} {variant:?} does not translate: {e:?}"));
            }
        }
    }

    /// The lines of `src` that take an implicit derivative (`textureSample`, `textureSampleBias`,
    /// `textureSampleCompare`, and the explicit builtins `dpdx`, `dpdy`, `fwidth` with their
    /// `Coarse` and `Fine` variants) below a function body's top level. WGSL allows them only in
    /// uniform control flow, and a branch on a fragment input is not. This reads text: it does not
    /// follow helper calls, a sample after a `return` inside a branch, or `/* */` comments.
    fn derivatives_in_nested_blocks(src: &str) -> Vec<usize> {
        const IMPLICIT: [&str; 12] = [
            "textureSample",
            "textureSampleBias",
            "textureSampleCompare",
            "dpdx",
            "dpdxCoarse",
            "dpdxFine",
            "dpdy",
            "dpdyCoarse",
            "dpdyFine",
            "fwidth",
            "fwidthCoarse",
            "fwidthFine",
        ];
        let mut depth = 0usize;
        let mut hits = Vec::new();
        for (n, line) in src.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            let mut word = String::new();
            for c in code.chars().chain(std::iter::once(' ')) {
                if c.is_alphanumeric() || c == '_' {
                    word.push(c);
                    continue;
                }
                if depth > 1 && IMPLICIT.contains(&word.as_str()) {
                    hits.push(n + 1);
                }
                word.clear();
                match c {
                    '{' => depth += 1,
                    '}' => depth = depth.saturating_sub(1),
                    _ => {}
                }
            }
        }
        hits
    }

    /// naga's check for this is compiled out of the fragment stage
    /// (`DISABLE_UNIFORMITY_REQ_FOR_FRAGMENT_STAGE`, naga 27 and 30), so these shaders validate
    /// natively and fail in a browser's compiler. This reads the text instead: no sample that
    /// takes implicit derivatives sits in a nested block, where a branch on a fragment input
    /// would make it non-uniform. Hoist the sample and `select` after.
    #[test]
    fn derivative_samples_stay_in_uniform_control_flow() {
        let bad = "fn fragment(in: V) -> vec4<f32> {\n    if (in.flag != 0u) {\n        let c = textureSampleBias(t, s, in.uv, 0.0);\n    }\n    let d = textureSample(t, s, in.uv);\n}\n";
        assert_eq!(
            derivatives_in_nested_blocks(bad),
            [3],
            "the scanner finds the nested sample"
        );

        let root = env!("CARGO_MANIFEST_DIR");
        for path in [
            "/src/shaders/static_gx.wesl",
            "/../benilla-assets/src/shaders/terrain.wesl",
        ] {
            let src = std::fs::read_to_string(format!("{root}{path}")).expect(path);
            assert_eq!(
                derivatives_in_nested_blocks(&src),
                Vec::<usize>::new(),
                "{path}"
            );
        }
    }
}
