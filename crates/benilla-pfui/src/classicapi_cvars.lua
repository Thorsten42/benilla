-- ClassicAPI's CVars, each at the default its C++ registers (src/**/*.cpp, v1.25.5), so its
-- Settings window and the addons that read them find every one. They are the engine's, as
-- ClassicAPI's are, so they leave the scripts' RegisterCVar budget of 30 to the addons; a CVar the
-- client already has keeps its own. `ActionButtonUseKeyDown`, `ShakeStrengthUI` and
-- `addonPerformanceMsgWarning` are read by the addon's Lua alone, `countdownForCooldowns` and
-- `SoftTargetIconGameObject` by nothing, as in the DLL. Those kept with the character are
-- `character_cvars.rs`'s.
-- Follows ClassicAPI's CVar registrations (`CVar::Factory::Register` and the modules' helpers).
local register = ...
local cvars = {
  -- action/UseKeyDown.cpp, ui/ShakeStrength.cpp
  ActionButtonUseKeyDown = "0", ShakeStrengthUI = "1.000000",
  -- target/SoftUnit.cpp, Reason.cpp, SoftTargetIcon.cpp, SoftInteract.cpp
  SoftTargetEnemy = "0", SoftTargetEnemyArc = "2", SoftTargetEnemyRange = "45",
  SoftTargetFriend = "0", SoftTargetFriendArc = "2", SoftTargetFriendRange = "45",
  SoftTargetForce = "1", SoftTargetMatchLocked = "1", SoftTargetWithLocked = "1",
  SoftTargetIconEnemy = "0", SoftTargetIconFriend = "0", SoftTargetIconGameObject = "0",
  SoftTargetIconInteract = "1", SoftTargetLowPriorityIcons = "0", SoftTargetNameplateSize = "19",
  SoftTargetWorldtextFarDist = "40", SoftTargetWorldtextNearDist = "4",
  SoftTargetWorldtextNearScale = "1", SoftTargetWorldtextSize = "32",
  SoftTargetInteract = "0", SoftTargetInteractArc = "0", SoftTargetInteractRange = "10",
  SoftTargetInteractRangeIsHard = "0",
  -- target/SoftTargetTooltip.cpp
  SoftTargetTooltipInteract = "0", SoftTargetTooltipLocked = "0", SoftTargetTooltipEnemy = "0",
  SoftTargetTooltipFriend = "0", SoftTargetTooltipDurationMs = "2000",
  -- nameplate/Filter.cpp, NameColor.cpp; frame/Alpha.cpp
  SoftTargetNameplateFriend = "0", SoftTargetNameplateInteract = "0",
  nameplateShowEnemyGuardians = "1", nameplateShowEnemyMinions = "1",
  nameplateShowEnemyPets = "1", nameplateShowEnemyTotems = "1", nameplateShowFriendlyNpcs = "1",
  nameplateShowFriendlyPlayerGuardians = "1", nameplateShowFriendlyPlayerMinions = "1",
  nameplateShowFriendlyPlayerPets = "1", nameplateShowFriendlyPlayerTotems = "0",
  nameplateShowFriendlyPlayers = "1", nameplateUseClassColorForFriendlyPlayerUnitNames = "0",
  nameplateNotSelectedAlpha = "0.5",
  -- target/Tab.cpp, Priority.cpp
  TargetNearestUseNew = "0", TargetPriorityAllowAnyOnScreen = "0",
  TargetPriorityAutoTargetIgnoreWindow = "500", TargetPriorityCombatLock = "1",
  TargetPriorityCombatLockContextualRelaxation = "1", TargetPriorityContinueFromManualTarget = "1",
  TargetPriorityPvp = "1", TargetPriorityPvpLock = "0",
  -- combatlog/File.cpp, Movement.cpp, History.cpp
  advancedCombatLogging = "0", advancedCombatLoggingMovement = "0", combatLogRetentionTime = "300",
  -- xml/ScriptInherit.cpp
  frameScriptFunctionInheritanceWarningMode = "0",
  -- container/SortBags.cpp
  sortBagsRightToLeft = "0",
  -- autocomplete/Names.cpp, localization/Numbers.cpp, equipmentset/Tooltip.cpp, cursor/Extended.cpp
  autoCompleteResortNamesOnRecency = "1", autoCompleteUseContext = "1",
  autoCompleteWhenEditingFromCenter = "1", breakUpLargeNumbers = "1",
  dontShowEquipmentSetsOnItems = "0", expandedCursors = "0",
  -- spell/AutoPrepare.cpp, Placement.cpp; frame/Cooldown.cpp
  autoDismount = "0", autoStand = "0", autoUnshift = "0", spellClampingEnable = "1",
  spellClampingMinRange = "0.0f", countdownForCooldowns = "0",
  -- voicechat/Tts.cpp (registered through named constants)
  ttsVoice = "0", ttsSpeed = "0", ttsVolume = "100",
  -- gx/MaxFps.cpp, MaxFpsLoading.cpp; profile/Cpu.cpp
  maxFPS = "120", maxFPSBk = "30", maxFPSLoading = "10", useMaxFPS = "0", useMaxFPSBk = "0",
  scriptProfile = "0",
  -- camera/Settings.cpp (ActionCam; the camera follows the stabilizer's and head movement's)
  CameraKeepCharacterCentered = "1", CameraReduceUnexpectedMovement = "0",
  cameraIndirectOffset = "6.000000", cameraIndirectVisibility = "0", cameraZSmooth = "1",
  test_cameraDynamicPitch = "0.000000", test_cameraDynamicPitchBaseFovPad = "0.400000",
  test_cameraDynamicPitchBaseFovPadDownScale = "0.250000",
  test_cameraDynamicPitchSmartPivotCutoffDist = "10.000000",
  test_cameraHeadMovementDeadZone = "0.015000", test_cameraHeadMovementFirstPersonDampRate = "20.000000",
  test_cameraHeadMovementMovingDampRate = "10.000000", test_cameraHeadMovementMovingStrength = "0.500000",
  test_cameraHeadMovementRangeScale = "5.000000", test_cameraHeadMovementStandingDampRate = "10.000000",
  test_cameraHeadMovementStandingStrength = "0.300000", test_cameraHeadMovementStrength = "0.000000",
  test_cameraOverShoulder = "0.000000", test_cameraTargetFocusEnemyEnable = "0",
  test_cameraTargetFocusEnemyStrengthPitch = "0.400000",
  test_cameraTargetFocusEnemyStrengthYaw = "0.500000", test_cameraTargetFocusInteractEnable = "0",
  test_cameraTargetFocusInteractStrengthPitch = "0.750000",
  test_cameraTargetFocusInteractStrengthYaw = "1.000000",
  -- profile/AddOnProfilerApi.cpp; combatlog/File.cpp
  addonPerformanceMsgWarning = "0", classicCombatLogging = "1",
}
for name, value in pairs(cvars) do register(name, value) end
