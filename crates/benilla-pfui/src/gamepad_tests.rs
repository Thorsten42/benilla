//! `gamepad/*.cpp` with no gamepad connected: the settings and what they say, the frames that take
//! its input, freelook, the configs, the action storage, and the keys it names.

use benilla_ui::script::pfui_host::gamepad;
use benilla_ui::script::UiScript;

fn stage() -> UiScript {
    let script = UiScript::new().unwrap();
    super::install(&script).unwrap();
    script
        .run(
            r#"
        Seen = {}
        local f = CreateFrame("Frame")
        for _, event in ipairs({ "GAME_PAD_CONFIGS_CHANGED", "GAMEPAD_POSSESS_BAR_OVERRIDE_CHANGED",
            "GAMEPAD_STANCE_BAR_OVERRIDE_CHANGED", "GAME_PAD_ACTIVE_CHANGED",
            "GAME_PAD_ALLOW_HOVER_EVENTS_WITH_FREE_LOOK_CHANGED" }) do
          f:RegisterEvent(event)
        end
        f:SetScript("OnEvent", function(self, event, a, b)
          tinsert(Seen, event .. " " .. tostring(a) .. " " .. tostring(b))
        end)
        function Took() local out = table.concat(Seen, "; ") Seen = {} return out end
        function Fails(fn, ...)
          local ok, err = pcall(fn, unpack(arg))
          return ok and "no error" or err
        end
    "#,
        )
        .unwrap();
    script
}

fn text(script: &UiScript, code: &str) -> String {
    script.eval::<String>(code).unwrap()
}

#[test]
fn a_settings_event_comes_a_frame_later_with_its_first_and_last_value() {
    let mut script = stage();
    script
        .run(r#"SetCVar("GamepadPossessBarOverride", "2") SetCVar("GamepadPossessBarOverride", "0")"#)
        .unwrap();
    assert_eq!(text(&script, "return Took()"), "");
    script.tick(0.1);
    assert_eq!(
        text(&script, "return Took()"),
        "GAMEPAD_POSSESS_BAR_OVERRIDE_CHANGED 1 0"
    );
    // Back where it was: nothing to say.
    script
        .run(r#"SetCVar("GamepadStanceBarOverride", "1") SetCVar("GamepadStanceBarOverride", "3")"#)
        .unwrap();
    script.tick(0.1);
    assert_eq!(text(&script, "return Took()"), "");

    // The configs are announced as support comes on, and by the sticks' setting while it is.
    script
        .run(r#"SetCVar("GamePadStickAxisButtons", "1")"#)
        .unwrap();
    script.tick(0.1);
    assert_eq!(text(&script, "return Took()"), "");
    script.run(r#"SetCVar("GamePadEnable", "1")"#).unwrap();
    assert!(script.eval::<bool>("return C_GamePad.IsEnabled()").unwrap());
    script.tick(0.1);
    assert_eq!(
        text(&script, "return Took()"),
        "GAME_PAD_CONFIGS_CHANGED nil nil"
    );
    script
        .run(r#"SetCVar("GamePadStickAxisButtons", "0")"#)
        .unwrap();
    script.tick(0.1);
    assert_eq!(
        text(&script, "return Took()"),
        "GAME_PAD_CONFIGS_CHANGED nil nil"
    );
    script.run(r#"SetCVar("GamePadEnable", "0")"#).unwrap();
    script.tick(0.1);
    assert_eq!(text(&script, "return Took()"), "");
}

#[test]
fn a_frame_takes_the_input_its_scripts_ask_for() {
    let script = stage();
    script
        .run(
            r#"
        local f = CreateFrame("Frame")
        assert(f:IsGamePadButtonEnabled() == false and f:IsGamePadStickEnabled() == false)
        f:SetScript("OnGamePadButtonDown", function() end)
        assert(f:IsGamePadButtonEnabled() == true and f:IsGamePadStickEnabled() == false)
        f:HookScript("OnGamePadStick", function() end)
        assert(f:IsGamePadStickEnabled() == true)
        f:EnableGamePadButton(false)
        assert(f:IsGamePadButtonEnabled() == false)
        f:EnableGamePadButton()
        assert(f:IsGamePadButtonEnabled() == true)
        assert(f:HasScript("OnGamePadButtonUp"))
    "#,
        )
        .unwrap();
}

#[test]
fn freelook_is_ended_by_the_mouse_and_by_support_with_no_gamepad() {
    let mut script = stage();
    script
        .run("SetGamePadFreeLook(true) SetGamePadFreeLook(true)")
        .unwrap();
    script.tick(0.1);
    assert_eq!(
        text(&script, "return Took()"),
        "GAME_PAD_ACTIVE_CHANGED true nil"
    );
    script
        .run(
            r#"
        assert(IsGamePadFreelookEnabled() == true and IsUsingMouse() == false)
        assert(CanAutoSetGamePadCursorControl(true) == true)
        assert(CanAutoSetGamePadCursorControl(false) == false)
        assert(CanGamePadControlCursor() == false and IsUsingGamepad() == false)
    "#,
        )
        .unwrap();
    gamepad::mouse_moved(script.lua());
    assert_eq!(
        text(&script, "return Took()"),
        "GAME_PAD_ACTIVE_CHANGED false nil"
    );
    // The mouse is in use for `GamePadOverlapMouseMs`, two seconds.
    assert!(script.eval::<bool>("return IsUsingMouse()").unwrap());
    script.tick(1.9);
    assert!(script.eval::<bool>("return IsUsingMouse()").unwrap());
    script.tick(0.2);
    assert!(!script.eval::<bool>("return IsUsingMouse()").unwrap());

    script
        .run(r#"SetCVar("GamePadEnable", "1") SetGamePadFreeLook(true)"#)
        .unwrap();
    script.tick(0.1);
    assert_eq!(
        text(&script, "return Took()"),
        "GAME_PAD_ACTIVE_CHANGED true nil; GAME_PAD_CONFIGS_CHANGED nil nil; \
         GAME_PAD_ACTIVE_CHANGED false nil"
    );
    script
        .run(
            r#"
        assert(C_GamePad.GetAllowHoverEventsWithFreeLook() == true)
        C_GamePad.SetAllowHoverEventsWithFreeLook(true)
        assert(Took() == "")
        C_GamePad.SetAllowHoverEventsWithFreeLook(false)
        assert(C_GamePad.GetAllowHoverEventsWithFreeLook() == false)
        assert(Took() == "GAME_PAD_ALLOW_HOVER_EVENTS_WITH_FREE_LOOK_CHANGED false nil")
    "#,
        )
        .unwrap();
}

/// The readers' messages: '?' in the functions the newer client runs protected, the function's name
/// in the others, and the field and stack slot a value was read from.
#[test]
fn a_bad_argument_names_its_slot_and_field() {
    let script = stage();
    let set = "Usage: C_GamePad.SetConfig(config)";
    let field = |slot: u32, field: &str| {
        format!("bad argument #{slot} to '?' (Current Field: [{field}], {set})")
    };
    for (call, message) in [
        ("SetConfig", format!("bad argument #1 to '?' ({set})")),
        ("SetConfig, {}", field(2, "configID")),
        (
            "SetConfig, { configID = {} }",
            field(2, "rawButtonMappings"),
        ),
        (
            "SetConfig, { configID = {}, rawButtonMappings = { 5 } }",
            field(3, "rawButtonMappings"),
        ),
        (
            "SetConfig, { configID = {}, rawButtonMappings = { {} } }",
            field(4, "rawButtonMappings,rawIndex"),
        ),
        (
            "GetConfig, 5",
            "bad argument #1 to '?' (Usage: local config = C_GamePad.GetConfig(configID))".into(),
        ),
        (
            "SetVibration",
            "bad argument #1 to 'SetVibration' (Usage: C_GamePad.SetVibration(vibrationType, \
             intensity))"
                .into(),
        ),
        (
            "ButtonIndexToBinding, -1",
            "bad argument #1 to 'ButtonIndexToBinding' (outside of expected range 0 to \
             4294967295 - Usage: local bindingName = \
             C_GamePad.ButtonIndexToBinding(buttonIndex))"
                .into(),
        ),
    ] {
        assert_eq!(
            text(&script, &format!("return Fails(C_GamePad.{call})")),
            message,
            "{call}"
        );
    }
}

#[test]
fn a_config_merges_into_the_one_of_its_id() {
    let script = stage();
    script
        .run(
            r#"
        local function config(vendor, product, name, buttons, axes)
          return { name = name, configID = { vendorID = vendor, productID = product },
            rawButtonMappings = buttons or {}, rawAxisMappings = {}, axisConfigs = axes or {},
            stickConfigs = {} }
        end
        C_GamePad.SetConfig(config(1356, 3302, "Late", {
          { rawIndex = 3, button = "PAD1", comment = "cross" },
          { rawIndex = 1, button = "Face2" },
          { rawIndex = 2, button = "no such", axis = "LTrigger", axisValue = 0.5 },
        }, { { axis = "lstickx", scale = 2, buttonThreshold = 0.25, buttonPos = "PADLSTICKRIGHT" } }))
        C_GamePad.SetConfig(config(nil, nil, "Every"))
        C_GamePad.SetConfig(config(1356, 5, "Early"))
        local ids = C_GamePad.GetAllConfigIDs()
        assert(getn(ids) == 3 and ids[1].vendorID == nil and ids[2].productID == 5
          and ids[3].productID == 3302)

        -- The second config of an id adds what it has.
        C_GamePad.SetConfig(config(1356, 3302, nil, { { rawIndex = 3, button = "PAD4" } },
          { { axis = "LStickX", deadzone = 0.125 } }))
        local c = C_GamePad.GetConfig({ vendorID = 1356, productID = 3302 })
        assert(c.name == "Late" and getn(c.rawButtonMappings) == 3)
        local b = c.rawButtonMappings
        assert(b[1].rawIndex == 1 and b[1].button == "PAD2" and b[2].button == nil)
        assert(b[2].axis == "LTrigger" and b[2].axisValue == 0.5)
        assert(b[3].button == "PAD4" and b[3].comment == "cross")
        local a = c.axisConfigs[1]
        assert(a.axis == "LStickX" and a.scale == 2 and a.deadzone == 0.125)
        assert(a.buttonThreshold == 0.25 and a.buttonPos == "PADLSTICKRIGHT" and a.buttonNeg == nil)

        C_GamePad.DeleteConfig({ vendorID = 1356, productID = 5 })
        assert(C_GamePad.GetConfig({ vendorID = 1356, productID = 5 }) == nil)
        assert(getn(C_GamePad.GetAllConfigIDs()) == 2)
    "#,
        )
        .unwrap();
}

#[test]
fn names_storage_and_devices_are_the_newer_clients() {
    let script = stage();
    script
        .run(
            r#"
        assert(C_GamePad.ButtonIndexToBinding(4) == "PAD1" and C_GamePad.ButtonIndexToBinding(260) == "PAD1")
        assert(C_GamePad.ButtonIndexToBinding(32) == nil)
        assert(C_GamePad.ButtonBindingToIndex("padback") == 29 and C_GamePad.ButtonBindingToIndex("Face1") == nil)
        assert(C_GamePad.ButtonIndexToConfigName(4) == "Face1")
        assert(C_GamePad.AxisIndexToConfigName(8) == "LTrigger" and C_GamePad.StickIndexToConfigName(4) == "Movement")
        assert(C_GamePad.GetActiveDeviceID() == 5 and C_GamePad.GetCombinedDeviceID() == 5)
        assert(getn(C_GamePad.GetAllDeviceIDs()) == 0 and C_GamePad.GetDeviceMappedState() == nil)
        assert(C_GamePad.GetPowerLevel() == Enum.GamePadPowerLevel.Unknown)
        C_GamePad.SetLedColor({ r = 1, g = 0.5, b = -1 })
        local c = C_GamePad.GetLedColor()
        assert(c.r == 1 and math.abs(c.g - 128 / 255) < 1e-6 and c.b == 0)

        assert(C_GamepadUI.GetFirstGamepadActionStorageSlotIndex() == 181)
        assert(C_GamepadUI.GetFirstGamepadPetActionStorageSlotIndex() == 11)
        assert(C_GamepadUI.GetFirstGamepadActionBarStorageSlotIndexForActiveStance() == nil)
        assert(C_GamepadUI.IsValidGamepadActionStorageSlotIndex(360) == true)
        assert(C_GamepadUI.IsValidGamepadActionStorageSlotIndex(180) == false)
        assert(C_GamepadUI.IsValidGamepadPossessBarStorageSlotIndex(18) == true)
        assert(C_GamepadUI.IsValidGamepadPossessBarStorageSlotIndex(19) == false)
        assert(C_GamepadTargeting.Disable() == false)
    "#,
        )
        .unwrap();
}

/// `Buttons.cpp`'s `IsValidKey_h`: a gamepad button binds, alone or with modifiers.
#[test]
fn a_gamepad_button_is_a_key_to_bind() {
    let script = stage();
    script
        .run(
            r#"
        assert(SetBinding("PAD1", "JUMP") == 1 and SetBinding("SHIFT-CTRL-PADLTRIGGER", "JUMP") == 1)
        assert(GetBindingAction("PAD1") == "JUMP" and GetBindingAction("SHIFT-CTRL-PADLTRIGGER") == "JUMP")
        assert(SetBinding("PAD7", "JUMP") == nil and SetBinding("PADDLE1", "JUMP") == nil)
        assert(IsBindingForGamePad("SHIFT-PAD1") == true and IsBindingForGamePad("NUMPAD1") == false)
    "#,
        )
        .unwrap();
}

/// The glue screens have `C_GamePad` whole.
#[test]
fn the_glue_screens_have_c_gamepad() {
    let glue = UiScript::new().unwrap();
    super::install_glue(&glue).unwrap();
    glue.run(
        r#"
        assert(C_GamePad.IsEnabled() == false and C_GamePad.GetCombinedDeviceID() == 5)
        assert(C_GamePad.ButtonIndexToBinding(0) == "PADDUP")
        C_GamePad.StopVibration()
    "#,
    )
    .unwrap();
}

/// `SetUnitCursorTexture`'s fifth argument (`unit/CursorTexture.cpp`): the interact button's icon
/// on the one unit `SetPreferredGamepadInteractTarget` named, the cursor's own picture on others.
#[test]
fn the_preferred_unit_gets_the_interact_buttons_icon() {
    let mut script = stage();
    script.set_unit_guids(&benilla_ui::script::UnitGuids {
        player: 7,
        target: 42,
        held: [(7, 42), (42, 0)].into(),
        ..Default::default()
    });
    script
        .run(
            r#"icon = CreateFrame("Frame"):CreateTexture()
            function shown(unit, gamepad)
                local has = SetUnitCursorTexture(icon, unit, nil, nil, gamepad)
                local file = icon:GetTexture()
                return has, file ~= nil and strfind(strlower(file), "xbox_x", 1, true) ~= nil
            end"#,
        )
        .unwrap();
    let shown = |script: &UiScript, args: &str| {
        script
            .eval::<(bool, bool)>(&format!("return shown({args})"))
            .unwrap()
    };
    assert_eq!(shown(&script, "'target', true"), (false, false));
    script
        .run("SetPreferredGamepadInteractTarget('target')")
        .unwrap();
    assert_eq!(shown(&script, "'target', true"), (true, true));
    assert_eq!(shown(&script, "'target'"), (false, false));
    assert_eq!(shown(&script, "'player', true"), (false, false));
    script.run("SetPreferredGamepadInteractTarget()").unwrap();
    assert_eq!(shown(&script, "'target', true"), (false, false));
}
