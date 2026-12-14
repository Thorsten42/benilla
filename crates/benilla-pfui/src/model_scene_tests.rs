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
    let rows: [(u16, u32, f32, f32); 6] = [
        (0, 1000, 0.0, 2.0),
        (4, 1000, 2.5, 2.0),
        (5, 800, 7.0, 2.0),
        (11, 1000, 0.0, 2.0),
        (40, 1000, 0.0, 2.0),
        (97, 1000, 0.0, 1.0),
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
        }),
    }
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
