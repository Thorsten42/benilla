//! FINAL.md D9's model scenes and the core of D10's actors, as ClassicAPI's `model/Scene.cpp`,
//! `model/SceneActor.cpp`, `model/ModelInfo.cpp` and `model/Camera.cpp` answer them.

use benilla_ui::script::pfui_host::model_scene::ActorSource;
use benilla_ui::script::UiScript;

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_screen_size(1024.0, 768.0);
    script
}

#[test]
fn a_scene_projects_its_points_as_classicapis_probe() {
    let script = extended();
    script
        .run(
            r#"
        local function near(a, b) return math.abs(a - b) < 0.05 end
        S = CreateFrame("ModelScene", "Scene")
        S:SetScale(0.7111)
        assert(math.abs(S:GetEffectiveScale() - 0.7111) < 1e-6)
        S:SetWidth(400); S:SetHeight(200)
        S:SetPoint("CENTER", nil, "CENTER", 0, 0)
        assert(S:GetObjectType() == "ModelScene" and S:IsObjectType("Frame"))
        -- The defaults.
        assert(math.abs(S:GetCameraFieldOfView() - 0.9424778) < 1e-5)
        assert(math.abs(S:GetCameraNearClip() - 0.2) < 1e-6 and S:GetCameraFarClip() == 100)
        S:SetCameraPosition(-10, 0, 0)
        S:SetCameraOrientationByYawPitchRoll(0, 0, 0)
        local x, y = S:Project3DPointTo2D(0, 0, 0)
        assert(near(x, 142.22) and near(y, 71.11), x .. " " .. y)
        x, y = S:Project3DPointTo2D(0, 2, 1)
        assert(near(x, 142.22 - 66.49) and near(y, 71.11 + 33.25), x .. " " .. y)
        local ok, err = pcall(S.SetCameraPosition, S, 1, 2)
        assert(not ok and string.find(err, "Usage: self:SetCameraPosition%(position%)"), err)
        ok, err = pcall(S.SetCameraOrientationByAxisVectors, S, 1, 0, 0, 1, 0, 0, 0, 0, 1)
        assert(not ok and string.find(err, "Each vector must be orthonormal"), err)
    "#,
        )
        .unwrap();
}

#[test]
fn an_actor_is_published_where_the_scene_places_it() {
    let mut script = extended();
    script
        .run(
            r#"
        S = CreateFrame("ModelScene", "Scene", UIParent)
        S:SetWidth(200); S:SetHeight(200)
        S:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
        A = S:CreateActor("Horse")
        assert(S:GetNumActors() == 1 and S:GetActorAtIndex(1) == A)
        assert(A:GetObjectType() == "ModelSceneActor")
        assert(A:SetModelByPath("Creature\\Horse\\Horse.mdx") == true)
        assert(A:GetModelPath() == "Creature\\Horse\\Horse.mdx")
        A:SetPosition(1, 2, 3)
        A:SetScale(2)
        A:SetYaw(0.5)
        A:SetAlpha(0.5)
        local ok, err = pcall(A.SetAnimation, A, "run")
        assert(not ok, "a string animation is refused")
        Elapsed = 0
        local timer = S:After(0.05, function() Fired = S:GetSceneTime() end)
    "#,
        )
        .unwrap();
    script.tick(0.1);
    script
        .run("assert(Fired, 'the scene timer fired')")
        .unwrap();
    let scenes = script.model_scenes();
    assert_eq!(scenes.len(), 1);
    let view = &scenes[0].1;
    assert_eq!(view.eye, [0.0, 0.0, 0.0], "the camera's default position");
    assert_eq!(view.forward, [1.0, 0.0, 0.0]);
    assert!(view.clock_ms >= 100, "the scene's clock: {}", view.clock_ms);
    let actor = &view.actors[0];
    assert_eq!(
        actor.source,
        ActorSource::Path("Creature\\Horse\\Horse.mdx".into())
    );
    // The position is published times the scale (`Actor::Place`).
    assert_eq!(actor.position, [2.0, 4.0, 6.0]);
    assert_eq!(actor.scale, 2.0);
    assert!((actor.yaw - 0.5).abs() < 1e-6);
    assert!((actor.alpha - 0.5).abs() < 1e-6);
    // A hidden actor is not drawn.
    script.run("A:Hide()").unwrap();
    script.tick(0.1);
    assert!(script.model_scenes()[0].1.actors.is_empty());
}

#[test]
fn the_model_info_getters_read_the_embedded_rows() {
    let script = extended();
    script
        .run(
            r#"
        local kind, cameras, actors, flags = C_ModelInfo.GetModelSceneInfoByID(4)
        assert(kind == 0 and flags == 0 and type(cameras) == "table" and cameras[1] == 1, kind)
        local cam = C_ModelInfo.GetModelSceneCameraInfoByID(1)
        assert(cam.modelSceneCameraID == 1 and cam.scriptTag == "primary")
        assert(cam.cameraType == "OrbitCamera" and cam.zoomDistance == 14)
        assert(math.abs(cam.target.z - 2.2) < 1e-6)
        assert(C_ModelInfo.GetModelSceneInfoByID(999999) == nil)
    "#,
        )
        .unwrap();
}

#[test]
fn the_pane_camera_takes_its_zoom_and_distance() {
    let script = extended();
    script
        .run(
            r#"
        P = CreateFrame("PlayerModel", "Pane", UIParent)
        P:SetWidth(100); P:SetHeight(100)
        P:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
        local ok, err = pcall(P.SetCamDistanceScale, P, 0)
        assert(not ok and string.find(err, "Scale value must be greater than 0"), err)
        ok, err = pcall(P.SetCamDistanceScale, P, "far")
        assert(not ok and string.find(err, "Usage: SetCamDistanceScale%(scale%)"), err)
        ok, err = pcall(P.SetPortraitZoom, P, "near")
        assert(not ok and string.find(err, "Usage: SetPortraitZoom%(zoom%)"), err)
        P:SetPortraitZoom(1)
        P:SetCamDistanceScale(0.05)
        P:RefreshCamera()
    "#,
        )
        .unwrap();
    let zoom = script
        .character_panes()
        .into_iter()
        .find(|p| p.name.as_deref() == Some("Pane"))
        .expect("the pane is listed")
        .zoom;
    assert_eq!(zoom.portrait, 1.0);
    // Floored at 0.1.
    assert_eq!(zoom.distance, 0.1);
}

#[test]
fn a_scene_draws_among_its_layers_callbacks() {
    use benilla_ui::script::QuadContent;
    let mut script = extended();
    script
        .run(
            r#"
        S = CreateFrame("ModelScene", "Scene", UIParent)
        S:SetWidth(200); S:SetHeight(100)
        S:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
        local bg = S:CreateTexture(nil, "BACKGROUND")
        bg:SetAllPoints(S); bg:SetTexture(0, 0, 1, 1)
        local top = S:CreateTexture(nil, "OVERLAY")
        top:SetAllPoints(S); top:SetTexture(1, 0, 0, 1)
        S:SetCameraPosition(-5, 0, 0)
    "#,
        )
        .unwrap();
    script.tick(0.1);
    script.resolve();
    let quads = script.extract();
    let z_of = |want: fn(&QuadContent) -> bool| {
        quads
            .iter()
            .filter(|q| want(&q.content))
            .map(|q| q.z)
            .collect::<Vec<_>>()
    };
    let scene = z_of(|c| matches!(c, QuadContent::ModelScene { .. }));
    let textures = z_of(|c| matches!(c, QuadContent::Texture { .. }));
    assert_eq!(scene.len(), 1, "the scene publishes one quad");
    assert_eq!(textures.len(), 2);
    let (lo, hi) = (textures[0].min(textures[1]), textures[0].max(textures[1]));
    assert!(lo < scene[0] && scene[0] < hi, "{lo} < {} < {hi}", scene[0]);
    // At BACKGROUND it draws after that layer's quads, still under OVERLAY.
    script.run("S:SetDrawLayer('BACKGROUND')").unwrap();
    script.tick(0.1);
    script.resolve();
    let again = script.extract();
    let z = again
        .iter()
        .find(|q| matches!(q.content, QuadContent::ModelScene { .. }))
        .unwrap()
        .z;
    assert!(lo < z && z < scene[0], "{lo} < {z} < {}", scene[0]);
}
