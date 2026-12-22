-- Nampower's addon surface, built by the layer rather than a loaded DLL.
-- Follows Nampower's `main.cpp`, `spell_scripts.cpp`, `player_scripts.cpp` and `misc_scripts.cpp`.
local bridge = ...
local error = error
local register = bridge.registerCVar
local originalStopCasting = SpellStopCasting
local originalSetRaidTarget = SetRaidTarget
local type, tonumber, tostring, floor = type, tonumber, tostring, math.floor

-- Nampower 4.6.1's settings, registered as engine CVars with its defaults (`main.cpp`), so they
-- are saved with the others and `GetCVar`/`SetCVar` answer them as any CVar. A value is kept as
-- written; Nampower reads its integer (`atoi`).
for _, row in ipairs({
  { "NP_QueueCastTimeSpells", "1" }, { "NP_QueueInstantSpells", "1" },
  { "NP_QueueChannelingSpells", "1" }, { "NP_QueueTargetingSpells", "1" },
  { "NP_QueueOnSwingSpells", "0" }, { "NP_QueueSpellsOnCooldown", "1" },
  { "NP_InterruptChannelsOutsideQueueWindow", "0" }, { "NP_RetryServerRejectedSpells", "1" },
  { "NP_QuickcastTargetingSpells", "0" }, { "NP_MinBufferTimeMs", "55" },
  { "NP_NonGcdBufferTimeMs", "100" }, { "NP_MaxBufferIncreaseMs", "30" },
  { "NP_SpellQueueWindowMs", "500" }, { "NP_ChannelQueueWindowMs", "1500" },
  { "NP_TargetingQueueWindowMs", "500" }, { "NP_CooldownQueueWindowMs", "250" },
  { "NP_EnableUnitEventsPet", "1" }, { "NP_EnableUnitEventsParty", "1" },
  { "NP_EnableUnitEventsRaid", "1" }, { "NP_EnableUnitEventsMouseover", "1" },
  { "NP_EnableUnitEventsGuid", "1" }, { "NP_EnableUnitEventsGuidFiltering", "0" },
  { "NP_EnableAuraCastEvents", "0" }, { "NP_EnableAutoAttackEvents", "0" },
  { "NP_EnableSpellStartEvents", "0" }, { "NP_EnableSpellGoEvents", "0" },
  { "NP_EnableSpellHealEvents", "0" }, { "NP_EnableSpellEnergizeEvents", "0" },
  { "NP_PreventMountingWhenBuffCapped", "1" }, { "NP_OnSwingBufferCooldownMs", "500" },
  { "NP_ReplaceMatchingNonGcdCategory", "0" }, { "NP_OptimizeBufferUsingPacketTimings", "0" },
  { "NP_PreventRightClickTargetChange", "0" }, { "NP_PreventRightClickPvPAttack", "0" },
  { "NP_DoubleCastToEndChannelEarly", "0" }, { "NP_QuickcastOnDoubleCast", "0" },
  { "NP_SpamProtectionEnabled", "1" }, { "NP_ChannelLatencyReductionPercentage", "75" },
  -- `std::to_string` of the game's float, 20.
  { "NP_NameplateDistance", "20.000000" }, { "NP_ChatBubbleDistance", "20.000000" },
  { "NP_ChatBubblesWhisper", "0" }, { "NP_ChatBubblesRaid", "0" },
  { "NP_ChatBubblesBattleground", "0" }, { "NP_EnableEnhancedTooltips", "1" },
  { "NP_EnableLocalSetRaidTarget", "1" }, { "NP_PreserveGreaterDemonAutocast", "1" },
  { "NP_FelguardAutocastData", "" }, { "NP_DoomguardAutocastData", "" },
  { "NP_InfernalAutocastData", "" },
}) do
  register(row[1], row[2])
end

-- lua_isnumber, then the C cast's truncation toward zero.
local function int(value)
  local n = tonumber(value)
  -- NaN, an infinity or a number past a double's whole range is no integer.
  if not n or not (math.abs(n) <= 9007199254740992) then return nil end
  return n < 0 and -floor(-n) or floor(n)
end

function GetNampowerVersion() return 3, 0, 0 end
-- Every by-name cast runs through the engine's CastSpellByName, whose usage error Nampower adds.
local function named(name, target, policy)
  if type(name) ~= "string" and type(name) ~= "number" then
    error("Usage: CastSpellByName(name [, onSelfOrUnit])", 0)
  end
  bridge.namedCast(tostring(name), target, policy)
end
function CastSpellByName(name, target) named(name, target, "automatic") end
function CastSpell(spell, book, unit)
  bridge.bookCast(spell, book, unit, "automatic")
end
function QueueSpellByName(name, target) named(name, target, "force") end
function CastSpellByNameNoQueue(name, target) named(name, target, "never") end
function CastSpellNoQueue(spell, book, unit)
  bridge.bookCast(spell, book, unit, "never")
end
function QueueScript(body, priority)
  bridge.queueScript(body, priority)
end
-- Nampower's hook clears its queues on every call, then runs the engine's, which stops only a
-- cast in flight. It does not hook SpellStopTargeting.
function SpellStopCasting()
  bridge.cancelQueue(false)
  return originalStopCasting()
end
-- Deviation: SpellStopTargeting also drops the layer's pending ground casts, then runs the
-- engine's. Nampower retries a failed terrain cast inside the same call (`spellcast.cpp`), so
-- nothing of it is left when the player presses Escape; the layer waits for the server's verdict
-- across frames, and without this a retry would still land after the stop.
local originalStopTargeting = SpellStopTargeting
function SpellStopTargeting()
  bridge.cancelQueue(true)
  return originalStopTargeting()
end
-- The red line of a mount spell held back (`NP_PreventMountingWhenBuffCapped`, `spellcast.cpp`).
NP_MOUNT_BUFF_CAP = "Preventing mounting due to buff cap (breaks dismount)"
-- Outside a group the server takes no mark, so the client keeps its own.
function SetRaidTarget(unit, index)
  if (int(GetCVar("NP_EnableLocalSetRaidTarget")) or 0) ~= 0
    and GetNumRaidMembers() == 0 and GetNumPartyMembers() == 0 then
    return SetLocalRaidTargetIndex(unit, index)
  end
  return originalSetRaidTarget(unit, index)
end
BenillaNampowerCompatibility = {
  implementation = "Benilla", apiVersion = "3.0.0", emulated = true,
  spellEvents = true, auraEvents = true, healEvents = true, spellQueue = true,
  fullNampower = false,
}
function GetCastInfo() return bridge.castInfo() end
function GetWowTimeMs() return math.floor(GetTime() * 1000) end
-- 1 when the aura was cancelled; with no `ignoreMissing` of 1 only a spell in the player's first
-- 32 aura slots is.
function CancelPlayerAuraSpellId(spellId, ignoreMissing)
  local id = int(spellId)
  if not id then error("Usage: CancelPlayerAuraSpellId(spellId, [ignoreMissing])", 0) end
  if id == 0 then return 0 end
  if id < 0 or id > 4294967295 then return 0 end
  if int(ignoreMissing) ~= 1 and not bridge.playerAuraIn32(id) then return 0 end
  C_Spell.CancelSpellByID(id)
  return 1
end
-- The slot's spell, its time left and its expiry in ms; nil past the 48 slots or with no player.
function GetPlayerAuraDuration(slot)
  local index = int(slot)
  if not index then error("Usage: GetPlayerAuraDuration(auraSlot)", 0) end
  local result = bridge.auraDuration(index)
  if result then return unpack(result) end
end
