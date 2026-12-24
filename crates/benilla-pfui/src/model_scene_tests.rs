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

fn door_facts(anims: &[(u16, u32)]) -> benilla_ui::widget::ModelFileFacts {
    benilla_ui::widget::ModelFileFacts {
        sequences: anims
            .iter()
            .map(
                |&(anim_id, duration_ms)| benilla_ui::widget::SequenceFacts {
                    anim_id,
                    duration_ms,
                    looping: true,
                },
            )
            .collect(),
        bbox: ([-1.0, -1.0, 0.0], [1.0, 1.0, 2.0]),
        cameras: 0,
        motion: None,
    }
}

#[test]
fn a_game_object_state_plays_its_handlers_animations() {
    let mut script = extended();
    // Closed, Open, Opened, Close.
    script.set_model_facts(
        "World\\Door.mdx",
        door_facts(&[(147, 1000), (148, 500), (149, 1000), (146, 500)]),
    );
    // A chest that only opens.
    script.set_model_facts("World\\Chest.mdx", door_facts(&[(0, 1000), (148, 500)]));
    script
        .run(
            r#"
        S = CreateFrame("ModelScene", "Scene", UIParent)
        S:SetWidth(200); S:SetHeight(200)
        S:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
        A = S:CreateActor()
        assert(A:SetModelByPath("World\\Door.mdx") and A:IsLoaded())
        -- Open from closed: the opening animation, then the open one.
        A:SetGameObjectState(0, 1)
        assert(A:GetAnimation() == 148, A:GetAnimation())
        local ok, err = pcall(A.SetGameObjectState, A)
        assert(not ok and string.find(err, "Usage: self:SetGameObjectState%(state %[, previousState%]%)"), err)
        -- An unknown state changes nothing.
        A:SetGameObjectState(7)
        assert(A:GetAnimation() == 148)
    "#,
        )
        .unwrap();
    script.tick(0.3);
    script.run("assert(A:GetAnimation() == 148)").unwrap();
    script.tick(0.3);
    script
        .run(
            r#"
        assert(A:GetAnimation() == 149, A:GetAnimation())
        -- Closed with no previous state: straight to closed.
        A:SetGameObjectState(1)
        assert(A:GetAnimation() == 147)
        -- The script's own animation ends the state's.
        A:SetAnimation(0)
        assert(A:GetAnimation() == 0)
        -- A chest without Close holds Open still for closed.
        B = S:CreateActor()
        B:SetModelByPath("World\\Chest.mdx")
        B:SetGameObjectState(1)
        assert(B:GetAnimation() == 148, B:GetAnimation())
        -- It has Open, so its opened state keeps Opened, which the file lacks.
        B:SetGameObjectState(0)
        assert(B:GetAnimation() == 149, B:GetAnimation())
        -- A display with no game object row leaves the model.
        assert(B:SetModelByGameObjectDisplayID(0) == false)
        assert(B:GetModelPath() == "World\\Chest.mdx")
    "#,
        )
        .unwrap();
}

#[test]
fn an_actors_flags_name_circle_and_reticle_read_back() {
    let mut script = extended();
    script
        .run(
            r#"
        S = CreateFrame("ModelScene", "Scene", UIParent)
        S:SetWidth(200); S:SetHeight(200)
        S:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
        A = S:CreateActor()
        A:SetModelByPath("Creature\\Horse\\Horse.mdx")
        -- Required booleans.
        assert(A:GetUseTransmogSkin() == false and A:GetAutoDress() == true)
        A:SetUseTransmogSkin(true); A:SetAutoDress(false); A:SetObeyHideInTransmogFlag(1)
        assert(A:GetUseTransmogSkin() == true and A:GetAutoDress() == false)
        assert(A:GetObeyHideInTransmogFlag() == true and A:GetUseTransmogChoices() == false)
        local ok, err = pcall(A.SetUseTransmogChoices, A)
        assert(not ok and string.find(err, "Usage: self:SetUseTransmogChoices%(use%)"), err)
        assert(A:ResetNextHandSlot() == nil)
        -- Plain booleans.
        A:SetPlayAnimationSounds(1); A:SetShadowShown(nil)
        assert(A:GetPlayAnimationSounds() == true and A:IsShadowShown() == false)
        ok, err = pcall(A.SetCreatureID, A, "x")
        assert(not ok and string.find(err, "Usage: self:SetCreatureID%(creatureID%)"), err)
        A:SetCreatureID(-5); A:SetAttacking(true); A:SetMoving(nil)
        -- The highlight's two reasons.
        assert(A:IsHighlighted() == false)
        A:SetHighlight("target", true)
        A:SetHighlight("mouseover", true)
        A:SetHighlight("target", false)
        assert(A:IsHighlighted("mouseover") and not A:IsHighlighted("target") and A:IsHighlighted())
        ok, err = pcall(A.SetHighlight, A, "focus", true)
        assert(not ok and string.find(err, 'self:SetHighlight%("target" or "mouseover", highlighted%)'), err)
        -- The name: bytes, NaN reads 1, empty text clears.
        assert(A:GetNameText() == nil)
        A:SetNameText("Steed", 0.5, 2, 0/0)
        local text, r, g, b = A:GetNameText()
        assert(text == "Steed" and r == 128 / 255 and g == 1 and b == 1, tostring(r))
        A:SetNameText("Plain")
        text, r = A:GetNameText()
        assert(text == "Plain" and r == 1)
        A:SetNameText("")
        assert(A:GetNameText() == nil)
        ok, err = pcall(A.SetNameText, A, "x", 1, "y", 1)
        assert(not ok and string.find(err, "Usage: self:SetNameText"), err)
        -- The circle and the reticle.
        assert(A:GetSelectionCircle() == nil)
        A:SetSelectionCircle(1, 0, 0)
        local cr, cg, cb, ca = A:GetSelectionCircle()
        assert(cr == 1 and cg == 0 and cb == 0 and ca == 1)
        A:ClearSelectionCircle()
        assert(A:GetSelectionCircle() == nil)
        A:SetGroundReticle(0)
        local radius, valid = A:GetGroundReticle()
        assert(math.abs(radius - 1.3888889) < 1e-6 and valid == true)
        A:SetGroundReticle(3, false)
        radius, valid = A:GetGroundReticle()
        assert(radius == 3 and valid == false)
        ok, err = pcall(A.SetGroundReticle, A, -1)
        assert(not ok and string.find(err, "Usage: self:SetGroundReticle"), err)
        A:ClearGroundReticle()
        assert(A:GetGroundReticle() == nil)
        -- A file's mount scale is 1; the rider must be an actor.
        assert(A:CalculateMountScale(A) == 1)
        ok, err = pcall(A.CalculateMountScale, A, {})
        assert(not ok and string.find(err, "CalculateMountScale%(rider%)"), err)
    "#,
        )
        .unwrap();
    script.tick(0.1);
    let scenes = script.model_scenes();
    assert!(
        scenes[0].1.actors[0].highlight,
        "the mouseover reason is set"
    );
}

/// A player (GUID 0x10) wearing a chest (item 1000) and a one-hander (2000), the item records and
/// the human male body.
struct Wardrobe;

impl benilla_ui::script::CallHost for Wardrobe {
    fn apply(
        &mut self,
        _: &mut UiScript,
        _: benilla_ui::script::ScriptCall,
    ) -> Option<benilla_ui::script::CallTail> {
        None
    }

    fn read_live(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        use benilla_ui::script::pfui_host::model_scene::{
            DisplayModelQuery, ItemLook, ItemLookQuery, RaceDisplayQuery, UnitLook, UnitLookQuery,
        };
        ask.answer(|q: &UnitLookQuery| {
            Some((q.0 == 0x10).then(|| {
                let mut worn = [(0, 0); 19];
                worn[4] = (1000, 0);
                worn[15] = (2000, 0);
                UnitLook {
                    display: 49,
                    race: 1,
                    sex: 0,
                    skin: 1,
                    face: 2,
                    hair_style: 3,
                    hair_color: 4,
                    facial_hair: 5,
                    player: true,
                    me: true,
                    worn,
                }
            }))
        }) || ask.answer(|q: &ItemLookQuery| {
            let item = |display, inventory_type| ItemLook::Item {
                display,
                inventory_type,
                class: 0,
                subclass: 0,
                sheathe: 0,
            };
            Some(match q.0 {
                1000 => item(5000, 5),
                2000 => item(6000, 13),
                3000 => item(8000, 17),
                4000 => item(7000, 14),
                5000 => item(9000, 2),
                9999 => ItemLook::Pending,
                _ => ItemLook::Missing,
            })
        }) || ask.answer(|q: &RaceDisplayQuery| Some((q.race == 1 && q.sex == 0).then_some(49)))
            || ask.answer(|q: &DisplayModelQuery| {
                Some(
                    (q.0 == 49).then(|| ("Character\\Human\\Male\\HumanMale.mdx".to_string(), 1.0)),
                )
            })
    }
}

fn outfit_of(
    script: &UiScript,
    actor: usize,
) -> Option<benilla_ui::script::pfui_host::model_scene::ActorOutfit> {
    match &script.model_scenes()[0].1.actors[actor].source {
        ActorSource::Outfit(o) => Some(o.clone()),
        _ => None,
    }
}

#[test]
fn a_player_copy_dresses_and_tries_on_as_the_dlls_outfit() {
    let mut script = extended();
    script.set_model_facts(
        "Character\\Human\\Male\\HumanMale.mdx",
        door_facts(&[(0, 1000)]),
    );
    script.set_model_facts("Creature\\Horse\\Horse.mdx", door_facts(&[(0, 1000)]));
    script
        .run(
            r#"
        UnitGUID = function(u) if u == 'player' then return '0x0000000000000010' end end
        ItemTransmogInfoMixin = { IsEqual = function() end }
        Errors = {}
        local e = CreateFrame('Frame')
        e:RegisterEvent('UI_ERROR_MESSAGE')
        e:SetScript('OnEvent', function() table.insert(Errors, arg1) end)
        S = CreateFrame("ModelScene", "Scene", UIParent)
        S:SetWidth(200); S:SetHeight(200)
        S:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
    "#,
        )
        .unwrap();
    let mut world = Wardrobe;
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            A = S:CreateActor()
            assert(A:SetModelByUnit('player') == true and A:IsLoaded())
            local chest = A:GetItemTransmogInfo(5)
            assert(chest.appearanceID == 1000 and chest.illusionID == 0 and chest.IsEqual)
            assert(A:GetItemTransmogInfo(6) == nil)
            local list = A:GetItemTransmogInfoList()
            assert(table.getn(list) == 19 and list[16].appearanceID == 2000)
            assert(list[16].secondaryAppearanceID == -1 and list[5].secondaryAppearanceID == 0)
            assert(A:IsSlotAllowed(5) and A:IsSlotVisible(19) and not A:IsSlotAllowed(11))
            assert(not A:IsSlotAllowed(16))
        "#,
        )
        .unwrap();
        s.tick(0.05);
    });
    assert!(
        outfit_of(&script, 0).is_none(),
        "an untouched copy shows the unit"
    );
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            -- A shield goes to the off hand beside the one-hander.
            assert(A:TryOn(4000) == 0)
            -- An uncached record waits.
            assert(A:TryOn('item:9999:0') == 3)
            -- A neck piece shows nowhere: not equippable, with the error line.
            assert(A:TryOn(5000) == 2 and Errors[1] ~= nil)
            assert(A:TryOn(0) == 2)
        "#,
        )
        .unwrap();
        s.tick(0.05);
    });
    let o = outfit_of(&script, 0).expect("a dressed copy is an outfit");
    assert_eq!((o.display, o.race, o.skin, o.facial_hair), (49, 1, 1, 5));
    assert_eq!(o.equipment[4], (5000, 5), "the chest");
    assert_eq!(o.equipment[15], (6000, 13), "the one-hander");
    assert_eq!(o.equipment[16], (7000, 14), "the shield");
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            -- A two-hander takes the main hand and empties the off hand.
            assert(A:TryOn(3000) == 0)
            assert(A:GetItemTransmogInfo(17) == nil and A:GetItemTransmogInfo(16).appearanceID == 3000)
            -- Weapons hidden: not drawn, still worn.
            A:SetSheathed(true, true)
            assert(A:GetSheathed() == true)
        "#,
        )
        .unwrap();
        s.tick(0.05);
    });
    let o = outfit_of(&script, 0).unwrap();
    assert_eq!(o.equipment[15], (0, 0), "hidden weapons are not drawn");
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            A:Undress()
            assert(A:GetItemTransmogInfo(5) == nil and A:GetItemTransmogInfo(16) == nil)
            -- The player's own chest back on.
            A:DressPlayerSlot(5)
            -- A body by its appearance wears nothing until it tries something on.
            B = S:CreateActor()
            assert(B:SetModelByCharacterAppearance({ raceID = 1, sex = 0, skin = 7, face = -3 }))
            assert(B:SetItemTransmogInfo({ appearanceID = 1000 }) == 0)
            assert(B:SetItemTransmogInfo({ appearanceID = 0 }) == 2)
            assert(B:SetModelByCharacterAppearance({ raceID = 1, sex = 2 }) == false)
            local ok, err = pcall(B.SetModelByCharacterAppearance, B, 1)
            assert(not ok and string.find(err, 'SetModelByCharacterAppearance%(appearance%)'), err)
            -- A file actor shows no armor.
            C = S:CreateActor()
            C:SetModelByPath("Creature\\Horse\\Horse.mdx")
            assert(C:TryOn(1000) == 2 and C:IsSlotAllowed(5) == false)
            ok, err = pcall(C.SetSheathedCategory, C, 16, 4)
            assert(not ok and string.find(err, 'SetSheathedCategory'), err)
        "#,
        )
        .unwrap();
        s.tick(0.05);
    });
    let o = outfit_of(&script, 0).unwrap();
    assert_eq!(o.equipment[4], (5000, 5), "the player's own chest again");
    assert_eq!(o.equipment[15], (0, 0));
    let b = outfit_of(&script, 1).expect("an appearance body is an outfit");
    assert_eq!((b.display, b.skin, b.face), (49, 7, 0));
    assert_eq!(b.equipment[4], (5000, 5));
}

/// A scene host whose actors are all built, with a PlayerNameMounted point (29) at (1, 2, 3)
/// and no PlayerName point (18).
struct Stable;

impl benilla_ui::script::CallHost for Stable {
    fn apply(
        &mut self,
        _: &mut UiScript,
        _: benilla_ui::script::ScriptCall,
    ) -> Option<benilla_ui::script::CallTail> {
        None
    }

    fn read_live(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        use benilla_ui::script::pfui_host::model_scene::{ActorPointQuery, ActorReadyQuery};
        ask.answer(|q: &ActorPointQuery| Some((q.attachment == 29).then_some([1.0, 2.0, 3.0])))
            || ask.answer(|_: &ActorReadyQuery| Some(true))
    }
}

#[test]
fn a_rider_hangs_on_its_mounts_seat_and_names_from_it() {
    let mut script = extended();
    script.set_model_facts("Creature\\Horse\\Horse.mdx", door_facts(&[(0, 1000)]));
    script.set_model_facts(
        "Creature\\Rider\\Rider.mdx",
        door_facts(&[(0, 1000), (91, 1000)]),
    );
    let mut host = Stable;
    script.hosted(&mut host, |s| {
        s.run(
            r#"
            S = CreateFrame("ModelScene", "Scene", UIParent)
            S:SetWidth(200); S:SetHeight(200)
            S:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
            M = S:CreateActor(); M:SetModelByPath("Creature\\Horse\\Horse.mdx")
            R = S:CreateActor(); R:SetModelByPath("Creature\\Rider\\Rider.mdx")
            -- The seat: attachment 0, the Mount animation for 0.
            assert(M:AttachToMount(R, 0) == true)
            assert(R:GetAnimation() == 91, R:GetAnimation())
            -- A mount cannot sit on its own rider, nor an actor of another scene.
            assert(R:AttachToMount(M, 0) == false)
            T = CreateFrame("ModelScene", "Other", UIParent)
            O = T:CreateActor(); O:SetModelByPath("Creature\\Rider\\Rider.mdx")
            assert(M:AttachToMount(O, 0) == false)
            local ok, err = pcall(M.AttachToMount, M, R)
            assert(not ok and string.find(err, "AttachToMount%(rider, animation"), err)
            ok, err = pcall(M.AttachToMount, M, R, 1866)
            assert(not ok, "an animation past the table is refused")
            ok, err = pcall(M.AttachToMount, M, {}, 0)
            assert(not ok, "the rider must be an actor")
            -- A seated rider's name is its mount's mounted point; the mount's own falls back to
            -- 1.25 box heights above its base.
            local x, y, z = R:GetNamePosition()
            assert(x == 1 and y == 2 and z == 3, tostring(x))
            M:SetPosition(1, 0, 0); M:SetScale(2)
            x, y, z = M:GetNamePosition()
            assert(x == 2 and y == 0 and math.abs(z - 5) < 1e-6, x .. " " .. y .. " " .. z)
            x, y, z = M:GetAttachmentPosition(29)
            assert(x == 1 and z == 3)
            assert(M:GetAttachmentPosition(18) == nil)
            ok, err = pcall(M.GetAttachmentPosition, M)
            assert(not ok and string.find(err, "GetAttachmentPosition%(attachmentID%)"), err)
            assert(M:IsGeoReady() == true and S:CreateActor():IsGeoReady() == false)
            assert(M:CalculateMountScale(R) == 1)
        "#,
        )
        .unwrap();
        s.tick(0.05);
    });
    let scenes = script.model_scenes();
    let view = &scenes.iter().find(|(_, v)| v.actors.len() >= 2).unwrap().1;
    let (m, r) = (&view.actors[0], &view.actors[1]);
    assert_eq!(
        r.seat,
        Some((m.id, 0)),
        "the rider hangs on the mount's seat"
    );
    assert_eq!(m.seat, None);
    script.hosted(&mut host, |s| {
        s.run(
            r#"
            assert(M:DetachFromMount(R) == true)
            assert(R:DetachFromActor() == false, "already off")
            assert(R:AttachToActor(M, 5) == true)
            assert(R:DetachFromActor() == true)
            assert(R:AttachToActor(M, -1) == true)
            -- A mount that drops its model unseats its rider.
            M:ClearModel()
            assert(R:DetachFromActor() == false)
            assert(R:AttachToActor(M, 1) == false, "a mount without a model holds nothing")
        "#,
        )
        .unwrap();
        s.tick(0.05);
    });
    script
        .run("assert(R:AttachToActor(S:CreateActor(), 3) == false, 'a parent without a model')")
        .unwrap();
}

#[test]
fn an_actors_marks_are_published_for_the_paint() {
    let mut script = extended();
    script.set_model_facts("Creature\\Horse\\Horse.mdx", door_facts(&[(0, 1000)]));
    let mut host = Stable;
    script.hosted(&mut host, |s| {
        s.run(
            r#"
            S = CreateFrame("ModelScene", "Scene", UIParent)
            S:SetWidth(200); S:SetHeight(200)
            S:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
            M = S:CreateActor(); M:SetModelByPath("Creature\\Horse\\Horse.mdx")
            M:SetPosition(1, 2, 0); M:SetScale(2)
            M:SetNameText("Steed", 1, 0.5, 0)
            M:SetSelectionCircle(0, 1, 0, 0.5)
            M:SetGroundReticle(0, false)
            M:SetShadowShown(true)
            R = S:CreateActor(); R:SetModelByPath("Creature\\Horse\\Horse.mdx")
            R:SetNameText("Rider")
            M:AttachToMount(R, 0)
        "#,
        )
        .unwrap();
        s.tick(0.05);
    });
    let scenes = script.model_scenes();
    let (m, r) = (&scenes[0].1.actors[0], &scenes[0].1.actors[1]);
    assert_eq!(
        m.base,
        [2.0, 4.0, 0.0],
        "the base is the position times the scale"
    );
    let name = m.name.as_ref().expect("a named actor publishes its name");
    assert_eq!((name.text.as_str(), name.color), ("Steed", [255, 128, 0]));
    // No PlayerName point: 1.25 box heights above the base, at scale 2.
    assert_eq!(name.at, [2.0, 4.0, 5.0]);
    assert_eq!(m.selection, Some([0, 255, 0, 128]));
    assert_eq!(m.reticle, Some((0.0, false)));
    assert!(m.shadow);
    // The rider's name stands on its mount's mounted point.
    assert_eq!(r.name.as_ref().map(|n| n.at), Some([1.0, 2.0, 3.0]));
    assert!(r.selection.is_none() && r.reticle.is_none() && !r.shadow);
}

/// A character file for the mover: Stand, Walk, Run, ShuffleLeft, Fall and Sit with their move
/// speeds and boxes, a collision box, a mouth and both twist bones.
fn body_facts() -> benilla_ui::widget::ModelFileFacts {
    let rows: [(u16, u32, f32, f32); 8] = [
        (0, 1000, 0.0, 2.0),
        (4, 1000, 2.5, 2.0),
        (5, 800, 7.0, 2.0),
        (11, 1000, 0.0, 2.0),
        (40, 1000, 0.0, 2.0),
        (97, 1000, 0.0, 1.0),
        (12, 1000, 0.0, 2.0),
        (13, 1000, 2.5, 2.0),
    ];
    benilla_ui::widget::ModelFileFacts {
        sequences: rows
            .iter()
            .map(
                |&(anim_id, duration_ms, _, _)| benilla_ui::widget::SequenceFacts {
                    anim_id,
                    duration_ms,
                    looping: true,
                },
            )
            .collect(),
        bbox: ([-1.0, -1.0, 0.0], [1.0, 1.0, 2.0]),
        cameras: 0,
        motion: Some(benilla_ui::widget::ModelMotionFacts {
            sequences: rows
                .iter()
                .map(|&(_, _, speed, top)| (speed, [-0.5, -0.5, 0.0, 0.5, 0.5, top]))
                .collect(),
            collision: [-0.3, -0.3, 0.0, 0.3, 0.3, 1.8],
            mouth_z: Some(1.5),
            key_bones: [Some(3), Some(7)],
            ..Default::default()
        }),
    }
}

/// The commands' other halves: backward, the strafe and the turn to the right, the stops, and the
/// pitch, which only a swimmer takes.
#[test]
fn an_actors_other_commands_answer_as_the_mover_takes_them() {
    let mut script = extended();
    script.set_model_facts("Char.mdx", body_facts());
    script
        .run(
            r#"
        S = CreateFrame("ModelScene", "Scene", UIParent)
        S:SetWidth(200); S:SetHeight(200)
        S:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
        local function walker()
          local actor = S:CreateActor()
          assert(actor:SetModelByPath("Char.mdx"))
          assert(actor:StartPitchingUp() == nil and actor:StopStrafing() == nil)
          actor:SetMovementEnabled(true)
          return actor
        end
        local a = walker()
        assert(a:StartTurningRight() == true and a:GetAnimation() == 12, a:GetAnimation())
        assert(a:StopTurning() == true and a:GetAnimation() == 0, a:GetAnimation())
        assert(a:StartMovingBackward() == true and a:GetAnimation() == 13, a:GetAnimation())
        local b = walker()
        assert(b:StopStrafing() == false, "nothing to stop")
        assert(b:StartStrafingRight() == true and b:GetAnimation() == 5, b:GetAnimation())
        assert(b:StopStrafing() == false, "in the air a stop waits")
        assert(b:StartPitchingUp() == false and b:StartPitchingDown() == false)
        assert(b:StopPitching() == false)
        assert(select('#', b:StopAnimationKit()) == 0)
        -- A method called on something else raises the engine's own errors.
        local function fails(text, f, ...)
          local ok, err = pcall(f, unpack(arg))
          assert(not ok and err == text, tostring(err))
        end
        fails("Attempt to find 'this' in non-table object (used '.' instead of ':' ?)", b.GetAnimation)
        fails("Attempt to find 'this' in non-framescript object", b.StopAnimationKit, {})
        fails("Wrong object type for member function", b.SetAlpha, S, 1)
        fails("Wrong object type for member function", S.GetCameraPosition, CreateFrame("Frame"))
        fails("Wrong object type for member function", S.CreateActor, b)
    "#,
        )
        .unwrap();
}

/// `GetCursorRay` (`model/Scene.cpp`): the camera's line through the cursor, near clip to far, over
/// the view the paint draws (its insets and translation move it); nothing with the cursor off the
/// frame or the frame hidden.
#[test]
fn the_cursor_ray_runs_through_the_picture() {
    let mut script = extended();
    script
        .run(
            r#"
        S = CreateFrame("ModelScene", "Scene")
        S:SetWidth(200); S:SetHeight(100)
        S:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        S:SetCameraNearClip(1); S:SetCameraFarClip(50)
        S:SetCameraPosition(2, 0, 0)
        function near(a, b) return math.abs(a - b) < 0.01 end
        function rays() return select('#', S:GetCursorRay()) end
    "#,
        )
        .unwrap();
    // The middle of the frame looks straight ahead, along +X.
    script.mouse_move(200.0, 150.0);
    script
        .run(
            r#"
        local x, y, z, fx, fy, fz = S:GetCursorRay()
        local scale = (x - 2)
        assert(scale > 0 and near((fx - 2) / scale, 50), tostring(fx))
        assert(near(y, 0) and near(z, 0) and near(fy, 0) and near(fz, 0), tostring(y))
        -- The left half's middle is the view's with the right half inset.
        S:SetViewInsets(0, 100, 0, 0)
        _, y = S:GetCursorRay()
        assert(math.abs(y) > 0.05, tostring(y))
    "#,
        )
        .unwrap();
    script.mouse_move(150.0, 150.0);
    script
        .run(
            r#"
        local _, y, z = S:GetCursorRay()
        assert(near(y, 0) and near(z, 0), tostring(y))
        S:SetViewTranslation(0, 25)
        _, y, z = S:GetCursorRay()
        assert(near(y, 0) and math.abs(z) > 0.05, tostring(z))
        S:Hide()
        assert(rays() == 0, "hidden")
        S:Show()
        assert(rays() == 6)
    "#,
        )
        .unwrap();
    script.mouse_move(50.0, 150.0);
    script
        .run(r#"assert(rays() == 0, "off the frame")"#)
        .unwrap();
}

#[test]
fn an_actor_with_the_mover_animates_as_a_unit() {
    let mut script = extended();
    script.set_model_facts("Char.mdx", body_facts());
    script
        .run(
            r#"
        local function near(a, b) return math.abs(a - b) < 1e-4 end
        S = CreateFrame("ModelScene", "Scene", UIParent)
        S:SetWidth(200); S:SetHeight(200)
        S:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
        A = S:CreateActor()
        assert(A:SetModelByPath("Char.mdx") and A:IsLoaded())
        -- Without the mover the commands do nothing.
        assert(A:IsMovementEnabled() == false and A:IsFalling() == false and A:IsWalking() == false)
        assert(A:StartMovingForward() == nil and A:KnockBack(0, 0, 1, 1) == false)
        assert(A:GetMovementSpeed("run") == nil)
        A:SetPosition(1, 2, 3)
        A:SetYaw(0.5)
        A:SetMovementEnabled(true)
        assert(A:IsMovementEnabled())
        -- Put down: a fall from rest, which the pick stands through.
        assert(A:IsFalling() == true)
        assert(A:GetAnimation() == 0, A:GetAnimation())
        assert(A:GetMovementSpeed("run") == 7 and A:GetMovementSpeed("walk") == 2.5)
        local ok, err = pcall(A.SetMovementSpeed, A, "fly", 1)
        assert(not ok and string.find(err, 'Usage: self:SetMovementSpeed%("walk"'), err)
        ok, err = pcall(A.SetMovementSpeed, A, "run", 0)
        assert(not ok and string.find(err, 'or "turn", speed%)'), err)
        ok, err = pcall(A.GetMovementSpeed, A)
        assert(not ok and string.find(err, 'Usage: self:GetMovementSpeed'), err)
        -- A turn on the spot shuffles; its stop stands again.
        assert(A:StartTurningLeft() == true and A:GetAnimation() == 11, A:GetAnimation())
        assert(A:StopTurning() == true and A:GetAnimation() == 0, A:GetAnimation())
        -- A start runs at the mover's speed over the sequence's.
        assert(A:StartMovingForward() == true and A:GetAnimation() == 5, A:GetAnimation())
        -- Walking: the walk speed is under twice itself, so Walk.
        A:SetWalking(true)
        assert(A:IsWalking() and A:GetAnimation() == 4, A:GetAnimation())
        A:SetWalking(false)
        assert(not A:IsWalking() and A:GetAnimation() == 5)
        -- In the air a stop waits for the landing.
        assert(A:StopMoving() == false)
        -- A knockback falls at once.
        assert(A:KnockBack(0, 2, 5, 3) == true and A:GetAnimation() == 40, A:GetAnimation())
        local falling, speed = A:IsFalling()
        assert(falling == true and speed == 3, tostring(speed))
        -- The pivot: the mouth plus 7/72, near lowered by the sit's lower top, held at 5/6.
        A:SetMovementEnabled(false)
        assert(not A:IsMovementEnabled())
        assert(near(A:GetCameraPivotHeight(5), 1.5 + 7 / 72))
        A:SetAnimation(97)
        assert(near(A:GetCameraPivotHeight(1), 5 / 6), A:GetCameraPivotHeight(1))
        assert(near(A:GetCameraPivotHeight(5), 1.5 + 7 / 72))
        ok, err = pcall(A.GetCameraPivotHeight, A)
        assert(not ok and string.find(err, 'Usage: self:GetCameraPivotHeight%(distance%)'), err)
        -- The boxes: the sequence's, the collision box when preferred, the header's.
        local x, _, _, _, _, top = A:GetActiveBoundingBox()
        assert(x == -0.5 and top == 1, x .. " " .. top)
        A:SetPreferModelCollisionBounds(true)
        x, _, _, _, _, top = A:GetActiveBoundingBox()
        assert(near(x, -0.3) and near(top, 1.8), x .. " " .. top)
        x = A:GetMaxBoundingBox()
        assert(x == -1, x)

        -- A strafe turns the body a quarter turn aside; the spine and head take the rest.
        B = S:CreateActor()
        assert(B:SetModelByPath("Char.mdx"))
        B:SetMovementEnabled(true)
        assert(B:StartStrafingLeft() == true and B:GetAnimation() == 5, B:GetAnimation())
        assert(B:StartMovingForward() == false, "in the air a second direction waits")
        Finished = 0
        C = S:CreateActor()
        assert(C:SetModelByPath("Char.mdx"))
        C:SetScript("OnMoveFinished", function() Finished = Finished + 1 end)
        C:SetMovementEnabled(true)
        C:MoveTo(6, 0, 0)
    "#,
        )
        .unwrap();
    for _ in 0..30 {
        script.tick(0.05);
    }
    script
        .run(
            r#"
        -- The path is followed by the warp check alone (no ground in a scene): hops along x.
        local x, y = C:GetPosition()
        assert(x > 1 and x <= 6 and math.abs(y) < 1e-3, x .. " " .. y)
        assert(B:GetYaw() == 0, "the mover's facing holds")
    "#,
        )
        .unwrap();
    let scenes = script.model_scenes();
    let view = &scenes[0].1;
    let b = &view.actors[1];
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};
    assert!(
        (b.yaw - FRAC_PI_2).abs() < 1e-2,
        "the body aside: {}",
        b.yaw
    );
    let [spine, head] = b.twist;
    let (spine, head) = (spine.unwrap(), head.unwrap());
    assert_eq!((spine.0, head.0), (3, 7));
    assert!((spine.1 + FRAC_PI_4).abs() < 1e-2, "spine {}", spine.1);
    assert!((head.1 + FRAC_PI_4).abs() < 1e-2, "head {}", head.1);
    // Without the mover no twist is published.
    assert_eq!(view.actors[0].twist, [None, None]);
}

/// A model file with events and attachments: `(animation, ms, events)` rows.
/// A sequence row of a test file: its animation, length in ms and model events.
type SequenceRow<'a> = (u16, u32, &'a [(u32, &'a [u8; 4], u32)]);

fn effect_facts(
    rows: &[SequenceRow<'_>],
    attachments: &[u16],
) -> benilla_ui::widget::ModelFileFacts {
    benilla_ui::widget::ModelFileFacts {
        sequences: rows
            .iter()
            .map(
                |&(anim_id, duration_ms, _)| benilla_ui::widget::SequenceFacts {
                    anim_id,
                    duration_ms,
                    looping: false,
                },
            )
            .collect(),
        bbox: ([-1.0, -1.0, 0.0], [1.0, 1.0, 2.0]),
        cameras: 0,
        motion: Some(benilla_ui::widget::ModelMotionFacts {
            sequences: rows.iter().map(|_| (0.0, [0.0; 6])).collect(),
            events: rows
                .iter()
                .map(|&(_, _, events)| {
                    events
                        .iter()
                        .map(|&(ms, tag, data)| (ms, *tag, data))
                        .collect()
                })
                .collect(),
            attachments: attachments.to_vec(),
            ..Default::default()
        }),
    }
}

/// A fighter's file: Stand, Death, the wounds, the swings with their contact events, a parry, a
/// block, a dodge and a stun, by sequence index 0 to 10.
fn fighter_facts() -> benilla_ui::widget::ModelFileFacts {
    effect_facts(
        &[
            (0, 1000, &[]),
            (1, 1000, &[]),
            (8, 400, &[]),
            (9, 400, &[]),
            (10, 400, &[]),
            (16, 1000, &[(500, b"$CAH", 0)]),
            (17, 1000, &[(300, b"$CPP", 0), (500, b"$CAH", 0)]),
            (21, 500, &[]),
            (24, 500, &[]),
            (30, 500, &[]),
            (14, 2000, &[]),
            (51, 1000, &[]),
            (32, 600, &[]),
        ],
        &[17, 19, 20],
    )
}

/// The player (GUID 0x10) with a sword in the main hand, the kits and spells of the effect tests,
/// and a creature whose record keeps wounds off.
struct Arena;

impl benilla_ui::script::CallHost for Arena {
    fn apply(
        &mut self,
        _: &mut UiScript,
        _: benilla_ui::script::ScriptCall,
    ) -> Option<benilla_ui::script::CallTail> {
        None
    }

    fn read_live(&mut self, ask: &mut benilla_ui::script::live::LiveAsk<'_>) -> bool {
        use benilla_ui::script::pfui_host::data_loads::{CreatureRecord, CreatureRecordQuery};
        use benilla_ui::script::pfui_host::model_scene::{
            DisplayModelQuery, ItemLook, ItemLookQuery, KitFacts, LevelUpEffectQuery,
            SpellVisualFacts, SpellVisualQuery, UnitLook, UnitLookQuery, VisualKitQuery,
        };
        use benilla_ui::script::pfui_host::sounds::SoundKitLoopsQuery;
        ask.answer(|q: &UnitLookQuery| {
            Some((q.0 == 0x10).then(|| {
                let mut worn = [(0, 0); 19];
                worn[15] = (2000, 0);
                UnitLook {
                    display: 49,
                    race: 1,
                    sex: 0,
                    skin: 0,
                    face: 0,
                    hair_style: 0,
                    hair_color: 0,
                    facial_hair: 0,
                    player: true,
                    me: true,
                    worn,
                }
            }))
        }) || ask.answer(|q: &ItemLookQuery| {
            Some(match q.0 {
                // A one-handed sword.
                2000 => ItemLook::Item {
                    display: 6000,
                    inventory_type: 13,
                    class: 2,
                    subclass: 7,
                    sheathe: 3,
                },
                _ => ItemLook::Missing,
            })
        }) || ask.answer(|q: &DisplayModelQuery| {
            Some((q.0 == 49).then(|| ("Fighter.mdx".to_string(), 1.0)))
        }) || ask.answer(|q: &CreatureRecordQuery| {
            Some((q.0 == 500).then(|| CreatureRecord {
                type_flags: 8,
                ..Default::default()
            }))
        }) || ask.answer(|q: &VisualKitQuery| {
            Some(match q.0 {
                // Two effect columns (the model lacks attachment 34), a world effect, an alpha.
                10 => Some(KitFacts {
                    animation: -1,
                    effects: vec![(20, "Fx\\Glow.mdx".into()), (34, "Fx\\Once.mdx".into())],
                    world_effect: Some("Fx\\Ring.mdx".into()),
                    alpha: Some(0.5),
                    ..Default::default()
                }),
                // A stun: its animation pinned, a looping sound, an effect and a world effect.
                11 => Some(KitFacts {
                    animation: 14,
                    sound: 77,
                    effects: vec![(19, "Fx\\Glow.mdx".into())],
                    world_effect: Some("Fx\\Ring.mdx".into()),
                    ..Default::default()
                }),
                // A freeze: animation speed 0.
                12 => Some(KitFacts {
                    animation: -1,
                    anim_speed: Some(0.0),
                    ..Default::default()
                }),
                // A precast's loop, SpellPrecast.
                13 => Some(KitFacts {
                    animation: 51,
                    ..Default::default()
                }),
                // A cast, SpellCastDirected, whose end releases the missile.
                14 => Some(KitFacts {
                    animation: 32,
                    ..Default::default()
                }),
                // An impact: an effect on the target's chest.
                15 => Some(KitFacts {
                    animation: -1,
                    effects: vec![(19, "Fx\\Once.mdx".into())],
                    ..Default::default()
                }),
                // A channel: the stun's animation, held.
                16 => Some(KitFacts {
                    animation: 14,
                    ..Default::default()
                }),
                _ => None,
            })
        }) || ask.answer(|q: &SpellVisualQuery| {
            let state = |kit, roots| SpellVisualFacts {
                kits: [0, 0, 0, kit, 0],
                roots,
                ..Default::default()
            };
            Some(match q.spell {
                100 => Some(state(11, true)),
                101 => Some(state(12, false)),
                102 => Some(state(0, false)),
                // A bolt: a 1.5 s precast, then a missile at 20 yd/s and an impact kit.
                200 => Some(SpellVisualFacts {
                    kits: [13, 14, 15, 0, 0],
                    missile: true,
                    missile_effect: 7,
                    missile_file: Some("Fx\\Bolt.mdx".into()),
                    missile_attachment: 20,
                    speed: 20.0,
                    harmful: true,
                    cast_ms: 1500,
                    ..Default::default()
                }),
                // A channel of 1 s, instant.
                201 => Some(SpellVisualFacts {
                    kits: [0, 0, 0, 0, 16],
                    channeled: true,
                    duration_ms: 1000,
                    ..Default::default()
                }),
                // A spell area.
                202 => Some(SpellVisualFacts {
                    area: true,
                    impact_file: Some("Fx\\Area.mdx".into()),
                    ..Default::default()
                }),
                // A ground effect without a missile.
                203 => Some(SpellVisualFacts {
                    impact_file: Some("Fx\\Ring.mdx".into()),
                    ..Default::default()
                }),
                _ => None,
            })
        }) || ask.answer(|_: &LevelUpEffectQuery| Some(Some("Spells\\LevelUp.mdx".to_string())))
            || ask.answer(|q: &SoundKitLoopsQuery| Some(q.0 == 77))
            || ask.answer(
                |_: &benilla_ui::script::pfui_host::sounds::SoundHandleQuery| {
                    Some(benilla_ui::script::pfui_host::sounds::HandleState::Playing(
                        1.0,
                    ))
                },
            )
    }
}

const ARENA: &str = r#"
    UnitGUID = function(u) if u == 'player' then return '0x0000000000000010' end end
    S = CreateFrame("ModelScene", "Scene", UIParent)
    S:SetWidth(200); S:SetHeight(200)
    S:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
    Finished = {}
    function watch(actor, name)
      Finished[name] = 0
      actor:SetScript('OnAnimFinished', function() Finished[name] = Finished[name] + 1 end)
    end
"#;

fn arena() -> UiScript {
    let mut script = extended();
    script.set_model_facts("Fighter.mdx", fighter_facts());
    script.set_model_facts(
        "Fx\\Glow.mdx",
        effect_facts(&[(0, 500, &[]), (158, 300, &[]), (159, 200, &[])], &[]),
    );
    script.set_model_facts("Fx\\Once.mdx", effect_facts(&[(0, 500, &[])], &[]));
    script.set_model_facts("Fx\\Ring.mdx", effect_facts(&[(0, 500, &[])], &[]));
    script.set_model_facts(
        "Fx\\Bolt.mdx",
        effect_facts(&[(0, 300, &[]), (144, 300, &[])], &[]),
    );
    let mut area = effect_facts(&[(158, 1000, &[])], &[]);
    area.motion.as_mut().unwrap().sphere = 2.0;
    script.set_model_facts("Fx\\Area.mdx", area);
    script.set_model_facts(
        "Spells\\LevelUp.mdx",
        effect_facts(&[(0, 800, &[(100, b"$SND", 888)])], &[]),
    );
    script.run(ARENA).unwrap();
    script
}

/// The published sequence index and play head of the scene's actor `i`.
fn playing(script: &UiScript, i: usize) -> (Option<u16>, u32) {
    let a = &script.model_scenes()[0].1.actors[i];
    (a.sequence, a.play_ms)
}

/// `PlaySwing` plays the swing of the attacker's hands; its `$CPP` event presents the victim's
/// parry, dodge or block and its `$CAH` event wounds the victim of a hit or slows a missed swing;
/// a reaction is the unit's kit animation, which gives the actor's own back with no
/// OnAnimFinished; a dead actor, one under a no-wound creature record and one without the
/// sequence do not react.
#[test]
fn a_swing_plays_its_reactions_on_the_victim() {
    let mut script = arena();
    let mut world = Arena;
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            X = S:CreateActor()
            V = S:CreateActor()
            assert(X:SetModelByUnit('player') and V:SetModelByUnit('player'))
            assert(X:IsLoaded() and V:IsLoaded())
            watch(X, 'x'); watch(V, 'v')
            local ok, err = pcall(X.PlaySwing, X, 1, "HIT")
            assert(not ok and string.find(err, "Usage: self:PlaySwing%(victim, result %[, critical, offHand%]%)"), err)
            ok, err = pcall(X.PlaySwing, X, V)
            assert(not ok and string.find(err, "Usage: self:PlaySwing"), err)
            X:PlaySwing(V, "HIT")
            -- The swing is the spell's, not the script's animation.
            assert(X:GetAnimation() == 0)
        "#,
        )
        .unwrap();
        s.tick(0.35);
    });
    // The sword's swing, Attack1H; the victim stands through `$CPP` of a hit.
    assert_eq!(playing(&script, 0), (Some(6), 350));
    assert_eq!(playing(&script, 1).0, Some(0));
    script.hosted(&mut world, |s| s.tick(0.2));
    // `$CAH`: the victim's StandWound.
    assert_eq!(playing(&script, 1), (Some(2), 0));
    script.hosted(&mut world, |s| s.tick(0.5));
    // The wound ended and gave Stand back; the swing ended too. Neither ran OnAnimFinished.
    assert_eq!(playing(&script, 1).0, Some(0));
    assert_eq!(playing(&script, 0).0, Some(0));
    script
        .run("assert(Finished.x == 0 and Finished.v == 0, Finished.x .. ' ' .. Finished.v)")
        .unwrap();
    // A parry shows at `$CPP`, and the victim's main hand picks it: Parry1H for a sword.
    script.hosted(&mut world, |s| {
        s.run("X:PlaySwing(V, 'PARRY')").unwrap();
        s.tick(0.35);
    });
    assert_eq!(playing(&script, 1), (Some(7), 0));
    // A dodged swing: Dodge at `$CPP`, then the attacker follows through at half speed.
    script.hosted(&mut world, |s| {
        s.tick(1.0);
        s.run("X:PlaySwing(V, 'DODGE')").unwrap();
        s.tick(0.35);
    });
    assert_eq!(playing(&script, 1), (Some(9), 0));
    script.hosted(&mut world, |s| s.tick(0.2));
    assert_eq!(playing(&script, 0), (Some(6), 550));
    script.hosted(&mut world, |s| s.tick(0.2));
    assert_eq!(
        playing(&script, 0),
        (Some(6), 650),
        "half speed after the miss"
    );
    // A swing over a swing doubles the playing one and waits; an attacker plays it at the end.
    script.hosted(&mut world, |s| {
        s.tick(1.0);
        s.run(
            "X:SetAttacking(true) X:PlaySwing(nil, 'MISS') X:PlaySwing(nil, 'MISS', false, true)",
        )
        .unwrap();
        s.tick(0.2);
    });
    assert_eq!(playing(&script, 0), (Some(6), 400), "twice the speed");
    script.hosted(&mut world, |s| s.tick(0.4));
    // The off hand is empty: AttackUnarmedOff, which the file lacks, so Stand's sequence stands in.
    script.run("assert(Finished.x == 0)").unwrap();
    script.hosted(&mut world, |s| {
        s.tick(1.2);
        s.run(
            r#"
            X:SetAttacking(false)
            -- An attacker is wounded in combat; a critical hit has its own.
            V:SetAttacking(true)
            V:PlayWoundAnimation()
        "#,
        )
        .unwrap();
        s.tick(0.05);
    });
    assert_eq!(playing(&script, 1).0, Some(3));
    script.hosted(&mut world, |s| {
        s.run("V:PlayWoundAnimation(true)").unwrap();
        s.tick(0.05);
    });
    assert_eq!(playing(&script, 1).0, Some(4));
    // A creature whose record keeps wounds off, and a dead actor, do not react.
    script.hosted(&mut world, |s| {
        s.tick(1.0);
        s.run("V:SetCreatureID(500) V:PlayWoundAnimation(true) V:PlayParryAnimation()")
            .unwrap();
        s.tick(0.05);
    });
    assert_eq!(playing(&script, 1).0, Some(0));
    script.hosted(&mut world, |s| {
        s.run("V:SetCreatureID(0) V:SetAnimation(1) V:PlayWoundAnimation() V:PlayParryAnimation()")
            .unwrap();
        s.tick(0.05);
    });
    assert_eq!(playing(&script, 1).0, Some(1), "the death plays on");
    // A parry on its own, from a living actor with a sword.
    script.hosted(&mut world, |s| {
        s.run("V:SetAnimation(0) V:PlayParryAnimation()").unwrap();
        s.tick(0.05);
    });
    assert_eq!(playing(&script, 1).0, Some(7));
}

/// A kit's effect models hang on the attachments the model has and its world effect stands where
/// the actor does; a lasting effect holds Hold or plays again, a one-shot one goes at its end;
/// `SetSpellVisualKit` replaces the actor's one kit and `ApplySpellVisualKit` adds to the model.
#[test]
fn a_spell_visual_kit_hangs_its_effects_on_the_actor() {
    let mut script = arena();
    let mut world = Arena;
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            A = S:CreateActor()
            A:SetPosition(1, 2, 0)
            assert(A:SetModelByPath("Fighter.mdx") and A:IsLoaded())
            A:SetSpellVisualKit(10)
            assert(A:GetSpellVisualKit() == 10)
            local ok, err = pcall(A.ApplySpellVisualKit, A)
            assert(not ok and string.find(err, "Usage: self:ApplySpellVisualKit%(spellVisualKitID %[, oneShot%]%)"), err)
        "#,
        )
        .unwrap();
        s.tick(0.1);
        s.tick(0.1);
    });
    let view = script.model_scenes()[0].1.clone();
    assert_eq!(view.actors.len(), 3, "the actor, the glow and the ring");
    let actor = view.actors[0].id;
    assert_eq!(view.actors[0].alpha, 0.5, "the kit's alpha procedure");
    let glow = &view.actors[1];
    assert_eq!(glow.source, ActorSource::Path("Fx\\Glow.mdx".into()));
    assert_eq!(glow.seat, Some((actor, 20)));
    assert_eq!(glow.sequence, Some(0));
    let ring = &view.actors[2];
    assert_eq!(ring.source, ActorSource::Path("Fx\\Ring.mdx".into()));
    assert_eq!((ring.seat, ring.position), (None, [1.0, 2.0, 0.0]));
    // At its end the glow holds Hold; the ring, without one, plays again.
    script.hosted(&mut world, |s| s.tick(0.5));
    let view = script.model_scenes()[0].1.clone();
    assert_eq!(view.actors[1].sequence, Some(1));
    assert_eq!(
        (view.actors[2].sequence, view.actors[2].play_ms),
        (Some(0), 0)
    );
    // The kit goes: its effects and its alpha with it.
    script.hosted(&mut world, |s| {
        s.run("A:SetSpellVisualKit() assert(A:GetSpellVisualKit() == 0)")
            .unwrap();
        s.tick(0.1);
    });
    let view = script.model_scenes()[0].1.clone();
    assert_eq!((view.actors.len(), view.actors[0].alpha), (1, 1.0));
    // A one-shot kit on the model plays once.
    script.hosted(&mut world, |s| {
        s.run("A:SetAlpha(1) A:ApplySpellVisualKit(10, true) A:ApplySpellVisualKit(999)")
            .unwrap();
        s.tick(0.1);
        s.tick(0.1);
    });
    assert_eq!(
        script.model_scenes()[0].1.actors.len(),
        2,
        "no world effect"
    );
    script.hosted(&mut world, |s| s.tick(0.5));
    assert_eq!(script.model_scenes()[0].1.actors.len(), 1);
    // The effects go with the model.
    script.hosted(&mut world, |s| {
        s.run("A:SetSpellVisualKit(10)").unwrap();
        s.tick(0.1);
        s.run("A:ClearModel()").unwrap();
        s.tick(0.1);
    });
    assert!(script.model_scenes()[0].1.actors.is_empty());
}

/// An aura shows its spell's state kit until it is removed: the kit's animation pinned on a
/// standing actor, its looping sound, its world effect following a rooted actor; its end plays the
/// effects' Decay. An aura with an animation speed holds the actor. The level-up glow plays once
/// with its sound, and `PlaySound` answers as the global does.
#[test]
fn an_aura_visual_shows_its_state_kit_until_removed() {
    use benilla_ui::script::pfui_host::sounds::HandledSource;
    use benilla_ui::script::SoundRequest;
    let kits = |sounds: &[SoundRequest]| -> Vec<u32> {
        sounds
            .iter()
            .filter_map(|r| match r {
                SoundRequest::Handled(h) => match h.source {
                    HandledSource::Kit(id) => Some(id),
                    HandledSource::File(_) => None,
                },
                _ => None,
            })
            .collect()
    };
    let mut script = arena();
    let mut world = Arena;
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            A = S:CreateActor()
            assert(A:SetModelByPath("Fighter.mdx") and A:IsLoaded())
            watch(A, 'a')
            local ok, err = pcall(A.AddAuraVisual, A)
            assert(not ok and string.find(err, "Usage: self:AddAuraVisual%(spellID%)"), err)
            assert(A:AddAuraVisual(102) == false and A:AddAuraVisual(999) == false)
            assert(A:AddAuraVisual(100) == true and A:AddAuraVisual(100) == true)
        "#,
        )
        .unwrap();
        s.tick(0.1);
        s.tick(0.1);
    });
    assert_eq!(kits(&script.take_sounds()), [77], "the loop starts once");
    let view = script.model_scenes()[0].1.clone();
    assert_eq!(view.actors.len(), 3);
    assert_eq!(view.actors[0].sequence, Some(10), "the stun is pinned");
    assert_eq!(view.actors[1].seat, Some((view.actors[0].id, 19)));
    // A hidden scene silences the loop; shown again, the loop starts again.
    script.hosted(&mut world, |s| {
        s.run("S:Hide()").unwrap();
        s.tick(0.1);
    });
    assert!(script
        .take_sounds()
        .iter()
        .any(|r| matches!(r, SoundRequest::Stop { fade_secs, .. } if *fade_secs == 0.0)));
    script.hosted(&mut world, |s| {
        s.run("S:Show()").unwrap();
        s.tick(0.1);
    });
    assert_eq!(kits(&script.take_sounds()), [77]);
    // A rooting spell's world effect follows the actor.
    script.hosted(&mut world, |s| {
        s.run("A:SetPosition(5, 0, 0)").unwrap();
        s.tick(0.1);
    });
    assert_eq!(
        script.model_scenes()[0].1.actors[2].position,
        [5.0, 0.0, 0.0]
    );
    // The end: the glow decays, the ring (no Decay) goes at once, the loop fades out.
    script.hosted(&mut world, |s| {
        s.run("A:RemoveAuraVisual(100)").unwrap();
        s.tick(0.1);
    });
    let view = script.model_scenes()[0].1.clone();
    assert_eq!(view.actors.len(), 2);
    assert_eq!(view.actors[1].sequence, Some(2), "Decay");
    assert!(script.take_sounds().iter().any(
        |r| matches!(r, SoundRequest::Stop { fade_secs, .. } if (*fade_secs - 0.15).abs() < 1e-6)
    ));
    script.hosted(&mut world, |s| s.tick(0.2));
    let view = script.model_scenes()[0].1.clone();
    assert_eq!(view.actors.len(), 1);
    // The stun plays on to its sequence's end, then the actor stands.
    assert_eq!(view.actors[0].sequence, Some(10));
    script.hosted(&mut world, |s| s.tick(2.0));
    assert_eq!(playing(&script, 0).0, Some(0));
    // A freeze holds the play head and keeps wounds off; its end lets go.
    script.hosted(&mut world, |s| {
        s.run("assert(A:AddAuraVisual(101) == true) A:PlayWoundAnimation()")
            .unwrap();
        s.tick(0.1);
    });
    let held = playing(&script, 0);
    script.hosted(&mut world, |s| s.tick(0.3));
    assert_eq!(playing(&script, 0), held);
    script.hosted(&mut world, |s| {
        s.run("A:RemoveAuraVisual()").unwrap();
        s.tick(0.3);
    });
    assert_eq!(playing(&script, 0), (held.0, held.1 + 300));
    // The auras stay through a new model and end with ClearModel.
    script.hosted(&mut world, |s| {
        s.run(r#"A:AddAuraVisual(100) A:SetModelByPath("Fighter.mdx")"#)
            .unwrap();
        s.tick(0.1);
        s.tick(0.1);
    });
    assert_eq!(script.model_scenes()[0].1.actors.len(), 3);
    script.hosted(&mut world, |s| {
        s.run(r#"A:ClearModel() A:SetModelByPath("Fighter.mdx")"#)
            .unwrap();
        s.tick(0.1);
        s.tick(0.1);
    });
    assert_eq!(script.model_scenes()[0].1.actors.len(), 1);
    script.take_sounds();
    // The level-up glow, once, with its model's sound event.
    script.hosted(&mut world, |s| {
        s.run("A:PlayLevelUpEffect()").unwrap();
        s.tick(0.05);
        s.tick(0.1);
    });
    let view = script.model_scenes()[0].1.clone();
    assert_eq!(
        view.actors[1].source,
        ActorSource::Path("Spells\\LevelUp.mdx".into())
    );
    assert_eq!(view.actors[1].seat, Some((view.actors[0].id, 19)));
    assert_eq!(kits(&script.take_sounds()), [888]);
    script.hosted(&mut world, |s| s.tick(0.8));
    assert_eq!(script.model_scenes()[0].1.actors.len(), 1);
    // PlaySound at the actor.
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            local willPlay, handle = A:PlaySound(5)
            assert(willPlay == true and type(handle) == "number")
            willPlay, handle = A:PlaySound(0)
            assert(willPlay == false and handle == nil)
            local ok, err = pcall(A.PlaySound, A)
            assert(not ok and string.find(err, "Usage: self:PlaySound%(soundKitID%)"), err)
        "#,
        )
        .unwrap();
    });
    assert_eq!(kits(&script.take_sounds()), [5]);
    script.run("assert(Finished.a >= 1)").unwrap();
}

/// `PlaySpellVisual`: the precast kit's animation loops for the cast time, the cast kit's
/// animation plays and its end releases the missile, which flies from the hand (the caster's
/// origin here) to the target's chest, plays the target's wound and impact kit there, and runs
/// the caster's OnSpellVisualImpact with the spell, the target and the cast ID.
#[test]
fn a_spell_visual_flies_its_missile_to_the_target() {
    let mut script = arena();
    let mut world = Arena;
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            A = S:CreateActor()
            B = S:CreateActor()
            assert(A:SetModelByPath("Fighter.mdx") and B:SetModelByPath("Fighter.mdx"))
            B:SetPosition(10, 0, 0)
            Hits = {}
            A:SetScript('OnSpellVisualImpact', function(self, spell, target, id)
              table.insert(Hits, { spell, target, id })
            end)
            local ok, err = pcall(A.PlaySpellVisual, A)
            assert(not ok and string.find(err, "Usage: self:PlaySpellVisual%(spellID %[, target %[, castTimeMs %[, channelTimeMs%]%]%]%)"), err)
            ok, err = pcall(A.PlaySpellVisual, A, 200, { 1 })
            assert(not ok and string.find(err, "Usage: self:PlaySpellVisual"), err)
            ok, err = pcall(A.PlaySpellVisual, A, 200, B, 'x')
            assert(not ok and string.find(err, "Usage: self:PlaySpellVisual"), err)
            assert(A:PlaySpellVisual(999, B) == nil)
            Cast = A:PlaySpellVisual(200, B)
            assert(type(Cast) == 'number' and Cast > 0)
        "#,
        )
        .unwrap();
        s.tick(1.0);
    });
    // The precast's SpellPrecast.
    assert_eq!(playing(&script, 0).0, Some(11));
    script.hosted(&mut world, |s| s.tick(0.6));
    // The cast: SpellCastDirected; the missile waits for its end, unseen.
    assert_eq!(playing(&script, 0).0, Some(12));
    assert_eq!(script.model_scenes()[0].1.actors.len(), 2);
    script.hosted(&mut world, |s| s.tick(0.4));
    assert_eq!(script.model_scenes()[0].1.actors.len(), 2, "still waiting");
    script.hosted(&mut world, |s| s.tick(0.3));
    // Released at the animation's end: the bolt flies at the chest, its box top times 0.75 (the
    // scene has drawn no attachment 20), at full speed for the time spent waiting.
    let view = script.model_scenes()[0].1.clone();
    assert_eq!(view.actors.len(), 3);
    let bolt = &view.actors[2];
    assert_eq!(bolt.source, ActorSource::Path("Fx\\Bolt.mdx".into()));
    assert_eq!(bolt.position, [0.0, 0.0, 0.0]);
    assert!(
        (bolt.pitch + (1.5f32).atan2(10.0)).abs() < 1e-5,
        "{}",
        bolt.pitch
    );
    script.run("assert(table.getn(Hits) == 0)").unwrap();
    script.hosted(&mut world, |s| s.tick(0.2));
    // Arrived: the target's wound and impact effect, then the caster's script.
    let view = script.model_scenes()[0].1.clone();
    assert_eq!(
        view.actors.len(),
        3,
        "the bolt gone, the impact effect on the target"
    );
    assert_eq!(
        view.actors[2].source,
        ActorSource::Path("Fx\\Once.mdx".into())
    );
    assert_eq!(view.actors[2].seat, Some((view.actors[1].id, 19)));
    script
        .run(
            "assert(table.getn(Hits) == 1 and Hits[1][1] == 200 and Hits[1][2] == B \
             and Hits[1][3] == Cast)",
        )
        .unwrap();
    script.hosted(&mut world, |s| s.tick(0.05));
    assert_eq!(playing(&script, 1).0, Some(2), "StandWound");
}

/// A precast and a channel end with `StopSpellVisual`; a channel without a cast time runs its
/// duration with its kit's animation held; a cast at a point plants its impact model there; a
/// spell area's model is sized to its radius over its sphere and holds Hold.
#[test]
fn spell_visuals_stop_channel_plant_and_size_areas() {
    let mut script = arena();
    let mut world = Arena;
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            A = S:CreateActor()
            B = S:CreateActor()
            assert(A:SetModelByPath("Fighter.mdx") and B:SetModelByPath("Fighter.mdx"))
            Hits = {}
            A:SetScript('OnSpellVisualImpact', function(self, spell, target, id)
              table.insert(Hits, { spell, target or false, id })
            end)
            local c = A:PlaySpellVisual(200, B)
            A:StopSpellVisual(c + 1)
        "#,
        )
        .unwrap();
        s.tick(0.1);
    });
    assert_eq!(
        playing(&script, 0).0,
        Some(11),
        "another cast ID stops nothing"
    );
    script.hosted(&mut world, |s| {
        s.run("A:StopSpellVisual()").unwrap();
        s.tick(0.1);
    });
    assert_eq!(playing(&script, 0).0, Some(0));
    // A channel on the caster, from its duration.
    script.hosted(&mut world, |s| {
        s.run("Channel = A:PlaySpellVisual(201)").unwrap();
        s.tick(0.5);
    });
    assert_eq!(playing(&script, 0).0, Some(10));
    script
        .run("assert(table.getn(Hits) == 1 and Hits[1][1] == 201 and Hits[1][2] == A and Hits[1][3] == Channel)")
        .unwrap();
    script.hosted(&mut world, |s| s.tick(0.6));
    assert_eq!(playing(&script, 0).0, Some(0), "the channel ended");
    // A channel for the time given, stopped early.
    script.hosted(&mut world, |s| {
        s.run("A:PlaySpellVisual(201, nil, 0, 5000)").unwrap();
        s.tick(0.1);
        s.run("A:StopSpellVisual()").unwrap();
        s.tick(0.1);
    });
    assert_eq!(playing(&script, 0).0, Some(0));
    // A ground point: the impact model there, turned by the caster, once.
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            A:SetYaw(1)
            local ok, err = pcall(A.PlaySpellVisualAtPoint, A, 203, 5, 5)
            assert(not ok and string.find(err, "Usage: self:PlaySpellVisualAtPoint%(spellID, x, y, z"), err)
            Point = A:PlaySpellVisualAtPoint(203, 5, 5, 0)
            assert(Point)
        "#,
        )
        .unwrap();
        s.tick(0.1);
    });
    let view = script.model_scenes()[0].1.clone();
    assert_eq!(view.actors.len(), 3);
    assert_eq!(
        view.actors[2].source,
        ActorSource::Path("Fx\\Ring.mdx".into())
    );
    assert_eq!(
        (view.actors[2].position, view.actors[2].yaw),
        ([5.0, 5.0, 0.0], 1.0)
    );
    script
        .run("assert(table.getn(Hits) == 3 and Hits[3][1] == 203 and Hits[3][2] == false and Hits[3][3] == Point)")
        .unwrap();
    script.hosted(&mut world, |s| s.tick(0.6));
    assert_eq!(script.model_scenes()[0].1.actors.len(), 2, "played once");
    // A spell area: radius 8 over a sphere of 2.
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            D = S:CreateActor()
            local ok, err = pcall(D.SetModelBySpellArea, D, 202)
            assert(not ok and string.find(err, "bad argument #2"), err)
            ok, err = pcall(D.SetModelBySpellArea, D, 'x', 8)
            assert(not ok and string.find(err, "bad argument #1"), err)
            ok, err = pcall(D.SetModelBySpellArea, D, 202, 8, 'x')
            assert(not ok and string.find(err, "Usage: local success = self:SetModelBySpellArea%(spellID, radius %[, areaType%]%)"), err)
            assert(D:SetModelBySpellArea(100, 8) == false)
            assert(D:SetModelBySpellArea(202, 8) == true)
            assert(D:GetModelPath() == "Fx\\Area.mdx")
        "#,
        )
        .unwrap();
        s.tick(0.1);
    });
    let view = script.model_scenes()[0].1.clone();
    assert_eq!(
        (view.actors[2].scale, view.actors[2].sequence),
        (4.0, Some(0))
    );
    // An area typed as the world's area spell keeps its size.
    script.hosted(&mut world, |s| {
        s.run("assert(D:SetModelBySpellArea(202, 8, 1))").unwrap();
        s.tick(0.1);
    });
    assert_eq!(script.model_scenes()[0].1.actors[2].scale, 1.0);
}

/// The portrait key each texture region carries, by the region's global name.
fn portrait_keys(script: &UiScript) -> Vec<(f32, String)> {
    let mut keys: Vec<(f32, String)> = script
        .extract()
        .into_iter()
        .filter_map(|q| match q.content {
            benilla_ui::script::QuadContent::Texture {
                portrait_unit: Some(u),
                circular: true,
                ..
            } => Some((q.rect?.left, u)),
            _ => None,
        })
        .collect();
    keys.sort_by(|a, b| a.0.total_cmp(&b.0));
    keys
}

/// ClassicAPI's `model/Portrait.cpp`: `SetPortraitTextureFromCreatureDisplayID` binds a texture
/// to a display's portrait and leaves it alone for a display with no model; an actor's
/// `SetPortraitTexture` binds its model's subject and follows a new model at the next paint,
/// unless the script pointed the texture elsewhere since.
#[test]
fn a_subject_portrait_binds_a_display_and_follows_the_actors_model() {
    let mut script = extended();
    script.set_model_facts(
        "Character\\Human\\Male\\HumanMale.mdx",
        door_facts(&[(0, 1000)]),
    );
    script
        .run(
            r#"
        UnitGUID = function(u) if u == 'player' then return '0x0000000000000010' end end
        S = CreateFrame("ModelScene", "Scene", UIParent)
        S:SetWidth(200); S:SetHeight(200)
        S:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
        F = CreateFrame("Frame", "PF", UIParent)
        F:SetWidth(200); F:SetHeight(64); F:SetPoint("TOPLEFT", 0, 0)
        P = F:CreateTexture(nil, "ARTWORK")
        P:SetWidth(64); P:SetHeight(64); P:SetPoint("TOPLEFT", 0, 0)
        Q = F:CreateTexture(nil, "ARTWORK")
        Q:SetWidth(64); Q:SetHeight(64); Q:SetPoint("TOPLEFT", 100, 0)
    "#,
        )
        .unwrap();
    let mut world = Wardrobe;
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            local ok, err = pcall(SetPortraitTextureFromCreatureDisplayID, P, {})
            assert(not ok and string.find(err, "Usage: SetPortraitTextureFromCreatureDisplayID(texture, displayID)", 1, true), err)
            SetPortraitTextureFromCreatureDisplayID(P, 12)
            SetPortraitTextureFromCreatureDisplayID(P, "49")
            A = S:CreateActor()
            assert(A:SetModelByUnit('player') == true)
            ok, err = pcall(A.SetPortraitTexture, A, F)
            assert(not ok and string.find(err, "bad argument #1 to `SetPortraitTexture' (Usage: self:SetPortraitTexture(texture))", 1, true), err)
            A:SetPortraitTexture(Q)
        "#,
        )
        .unwrap();
        s.tick(0.05);
    });
    assert_eq!(
        portrait_keys(&script),
        [
            (0.0, "DISPLAY:49".to_string()),
            (100.0, "GUID:0000000000000010".to_string())
        ]
    );
    script.hosted(&mut world, |s| {
        s.run("assert(A:SetModelByCreatureDisplayID(49) ~= false)")
            .unwrap();
        s.tick(0.05);
    });
    assert_eq!(
        portrait_keys(&script),
        [
            (0.0, "DISPLAY:49".to_string()),
            (100.0, "DISPLAY:49".to_string())
        ],
        "the new model's subject at the next paint"
    );
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            Q:SetTexture("Interface\\Icons\\INV_Misc_QuestionMark")
            assert(A:SetModelByUnit('player') == true)
        "#,
        )
        .unwrap();
        s.tick(0.05);
    });
    assert_eq!(
        portrait_keys(&script),
        [(0.0, "DISPLAY:49".to_string())],
        "a texture pointed elsewhere keeps what it was given"
    );
}

/// `PlayerModel:ApplySpellVisualKit` (`model/VisualKit.cpp`): a number or the usage line; a kit
/// with no row, or a pane with no model, keeps nothing; the kits stay in apply order with their
/// one-shot flag until the pane builds a new model.
#[test]
fn a_pane_keeps_its_kits_until_a_new_model_replaces_them() {
    let mut script = extended();
    script.set_screen_size(800.0, 600.0);
    script
        .run(
            r#"
        M = CreateFrame("PlayerModel", "Kitted", UIParent)
        M:SetWidth(100); M:SetHeight(100); M:SetPoint("CENTER", 0, 0)
        N = CreateFrame("PlayerModel", "Bare", UIParent)
        N:SetWidth(100); N:SetHeight(100); N:SetPoint("CENTER", 0, 0)
    "#,
        )
        .unwrap();
    let mut world = Arena;
    script.hosted(&mut world, |s| {
        s.run(
            r#"
            local ok, err = pcall(M.ApplySpellVisualKit, M, {})
            assert(not ok and string.find(err, "Usage: ApplySpellVisualKit(spellVisualKitID [, oneShot])", 1, true), err)
            N:ApplySpellVisualKit(10)
            M:SetDisplayInfo(15990)
            M:ApplySpellVisualKit(10)
            M:ApplySpellVisualKit("11", 1)
            M:ApplySpellVisualKit(999)
        "#,
        )
        .unwrap();
    });
    let pane = |script: &UiScript, name: &str| {
        script
            .character_panes()
            .into_iter()
            .find(|p| p.name.as_deref() == Some(name))
            .expect("the pane")
    };
    let kits = |script: &UiScript, name: &str| {
        pane(script, name)
            .kits
            .iter()
            .map(|k| (k.id, k.one_shot, k.serial))
            .collect::<Vec<_>>()
    };
    assert_eq!(kits(&script, "Bare"), vec![]);
    assert_eq!(kits(&script, "Kitted"), vec![(10, false, 1), (11, true, 2)]);
    script.run("M:SetDisplayInfo(15991)").unwrap();
    assert_eq!(kits(&script, "Kitted"), vec![]);
    script.hosted(&mut world, |s| {
        s.run("M:ApplySpellVisualKit(12)").unwrap();
    });
    assert_eq!(kits(&script, "Kitted"), vec![(12, false, 3)]);
}

/// What a `<ModelScene>` node sets itself reaches the scene node by node, a template's first: the
/// layer, the two distances, the first `<FogColor>` and each `<ViewInsets>` in turn, whose own
/// attributes count ahead of an `<AbsInset>`. An unknown layer changes nothing.
#[test]
fn a_scene_element_sets_its_layer_fog_and_insets() {
    let mut script = extended();
    let doc = benilla_ui::framexml::parse(
        r#"<Ui>
          <ModelScene name="FoggedScene" virtual="true" drawLayer="border" fogNear="5" fogFar="40">
            <FogColor r="1" g="0.5" b="0"/>
            <FogColor r="0" g="0" b="1"/>
            <ViewInsets><AbsInset left="1" right="2" top="3"/></ViewInsets>
          </ModelScene>
          <ModelScene name="Inherited" inherits="FoggedScene" drawLayer="NOWHERE" fogFar="50"/>
          <ModelScene name="Inset" inherits="FoggedScene">
            <ViewInsets bottom="7"><AbsInset left="9"/></ViewInsets>
          </ModelScene>
          <ModelScene name="Odd"><ViewInsets><Edge/></ViewInsets></ModelScene>
          <Frame name="Plain" drawLayer="BORDER" fogNear="5"/>
        </Ui>"#,
    )
    .unwrap();
    let report = benilla_ui::loader::load(&script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let said = [
        "Unknown child node in ViewInsets element: Edge",
        "ViewInsets element has no insets",
    ];
    let warnings = script.take_warnings();
    assert_eq!(warnings.len(), said.len(), "{warnings:?}");
    for (warning, said) in warnings.iter().zip(said) {
        assert!(warning.contains(said), "{warnings:?}");
    }
    let of = |name: &str| {
        script
            .eval::<String>(&format!(
                "local s = {name} local l = s:GetDrawLayer() local r, g, b = s:GetFogColor() \
                 return table.concat({{ l, s:GetFogNear(), s:GetFogFar(), \
                 string.format('%.2f/%.2f/%.2f', r, g, b), \
                 table.concat({{ s:GetViewInsets() }}, '/') }}, ' ')"
            ))
            .unwrap()
    };
    assert_eq!(of("Inherited"), "BORDER 5 50 1.00/0.50/0.00 1/2/3/0");
    assert_eq!(of("Inset"), "BORDER 5 40 1.00/0.50/0.00 0/0/0/7");
    assert_eq!(
        of("Odd"),
        "ARTWORK 10000000 100000000 1.00/1.00/1.00 0/0/0/0"
    );
}
