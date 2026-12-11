-- ClassicAPI's state events that the client derives from what 1.12 already answers: action range
-- and usability, spell glows and alerts, unit range and distance, and the interruptible flag of a
-- watched cast. UNIT_SPELL_HASTE, PLAYER_MOUNT_DISPLAY_CHANGED and UI_SCALE_CHANGED are the
-- host's, at the field feeds and the scale sink.
-- Follows ClassicAPI's `action/RangeCheck.cpp`, `action/UsableChanged.cpp`,
-- `spell/ActivationOverlay.cpp`, `unit/PolledEvent.cpp`, `unit/InRangeEvent.cpp`,
-- `unit/DistanceCheck.cpp` and `spell/Cast.cpp` (`PollInterruptible`).
local bridge = ...
local fire = bridge.fire

-- One frame runs the world-tick passes after the frame's OnUpdate walk has run its own.
local driver = CreateFrame("Frame")
local passes = {}
local function onFrame(pass) table.insert(passes, pass) end
local function usage(text) error(text, 0) end
local function trunc(n) if n < 0 then return math.ceil(n) end return math.floor(n) end
local function number(v)
  if type(v) == "number" then return v end
  if type(v) == "string" then return tonumber(v) end
end

---------------------------------------------------------------------------------------------------
-- ACTION_RANGE_CHECK_UPDATE: slot, isInRange, checksRange for the slots with an enable count,
-- checked every tick while a frame listens. Each enable makes the slot's next check fire.
---------------------------------------------------------------------------------------------------
local rangeSlots = {}
C_ActionBar = C_ActionBar or {}
function C_ActionBar.EnableActionRangeCheck(slot, enable)
  local n = number(slot)
  if not n then usage("Usage: C_ActionBar.EnableActionRangeCheck(slot, enable)") end
  n = trunc(n)
  if n < 1 or n > 120 then return end
  local s = rangeSlots[n] or { refs = 0, last = "none" }
  rangeSlots[n] = s
  if enable then
    s.refs, s.pending = s.refs + 1, true
  elseif s.refs > 0 then
    s.refs = s.refs - 1
  end
end
onFrame(function()
  if not next(rangeSlots) or not bridge.has_listeners("ACTION_RANGE_CHECK_UPDATE") then return end
  for slot = 1, 120 do
    local s = rangeSlots[slot]
    if s and s.refs > 0 then
      local answer = IsActionInRange(slot)
      local state = answer == nil and "none" or (answer == 1 or answer == true) and "in" or "out"
      if s.pending or state ~= s.last then
        s.pending, s.last = nil, state
        fire("ACTION_RANGE_CHECK_UPDATE", slot, state == "in", state ~= "none")
      end
    end
  end
end)

---------------------------------------------------------------------------------------------------
-- ACTION_USABLE_CHANGED: right after each ACTIONBAR_UPDATE_USABLE walk, the slots whose usable /
-- noMana pair differs from the one stored, as `{ slot, usable, noMana }` entries in one list
-- refilled each time. A slot's own refresh (ACTIONBAR_SLOT_CHANGED) stores its pair silently.
---------------------------------------------------------------------------------------------------
local usable, changes = {}, {}
local function usableOf(slot)
  local u, noMana = IsUsableAction(slot)
  return u and true or false, noMana and true or false
end
local slotFrame = CreateFrame("Frame")
slotFrame:RegisterEvent("ACTIONBAR_SLOT_CHANGED")
slotFrame:SetScript("OnEvent", function()
  local slot = tonumber(arg1)
  if slot and slot >= 1 and slot <= 120 then
    local u, n = usableOf(slot)
    usable[slot] = { u, n }
  end
end)
bridge.after_usable(function()
  local count = 0
  for slot = 1, 120 do
    local u, n = usableOf(slot)
    local was = usable[slot]
    if (was and was[1] or false) ~= u or (was and was[2] or false) ~= n then
      count = count + 1
      local entry = changes[count]
      if type(entry) ~= "table" then entry = {}; changes[count] = entry end
      entry.slot, entry.usable, entry.noMana = slot, u, n
    end
    usable[slot] = { u, n }
  end
  for i = table.getn(changes), count + 1, -1 do changes[i] = nil end
  table.setn(changes, count)
  if count > 0 and bridge.has_listeners("ACTION_USABLE_CHANGED") then
    fire("ACTION_USABLE_CHANGED", changes)
  end
end)

---------------------------------------------------------------------------------------------------
-- Spell glows and alerts, 4.3.4's `CGSpellActivationOverlay` on 1.12's sources: the engine's
-- reactive spells that are usable glow every book spell of their name; Shadow Trance shows its
-- art and glows Shadow Bolt, Clearcasting shows its art. A pass on SPELL_UPDATE_USABLE, on a
-- spellbook change, on an aura change and at world entry; art first, then the glows.
---------------------------------------------------------------------------------------------------
-- Cata's rows whose aura 1.12 has: the aura, its art, Enum.ScreenLocationType.LeftRight (9),
-- scale 1, white, and the spell name its class mask selects (warlock flag 0x1 is Shadow Bolt).
local rows = {
  { aura = 17941, texture = "Textures\\SpellActivationOverlays\\Nightfall", glows = 686 },
  { aura = 16870, texture = "Textures\\SpellActivationOverlays\\Natures_Grace" },
}
local activeRows, usableKey, shownRows, glowing = {}, "", {}, {}
local glowSet = {}
local function playerAuras()
  local ids = {}
  for _, filter in ipairs({ "HELPFUL", "HARMFUL" }) do
    for i = 1, 32 do
      local name, _, _, _, _, _, _, _, _, id = C_UnitAuras.UnitAura("player", i, filter)
      if not name then break end
      if id then ids[id] = true end
    end
  end
  return ids
end
local function spellName(id)
  local name = GetSpellInfo(id)
  return name
end
local function glowTargets(active, reactive)
  local names = {}
  for i, row in ipairs(rows) do
    if active[i] and row.glows then
      local name = spellName(row.glows)
      if name then names[name] = true end
    end
  end
  for _, id in ipairs(reactive) do
    local name = spellName(id)
    if name then names[name] = true end
  end
  local out, seen = {}, {}
  if not next(names) then return out end
  local i = 1
  while true do
    local info = C_SpellBook.GetSpellBookItemInfo(i, 0)
    if not info then break end
    if info.spellID and info.name and names[info.name] and not seen[info.spellID] then
      seen[info.spellID] = true
      table.insert(out, info.spellID)
    end
    i = i + 1
  end
  table.sort(out)
  return out
end
local reconciling, again, againBook = false, false, false
local function step(enterWorld, bookChanged)
  local auras = playerAuras()
  local active = {}
  for i, row in ipairs(rows) do active[i] = auras[row.aura] or nil end
  local reactive = bridge.reactive_usable()
  local key = table.concat(reactive, ",")
  local same = key == usableKey
  for i = 1, table.getn(rows) do same = same and (active[i] == activeRows[i]) end
  if not enterWorld and not bookChanged and same then return end
  activeRows, usableKey = active, key
  if enterWorld then
    fire("SPELL_ACTIVATION_OVERLAY_HIDE")
    shownRows = {}
  end
  local was = shownRows
  shownRows = {}
  for i, row in ipairs(rows) do
    shownRows[i] = active[i]
    if active[i] and not was[i] then
      fire("SPELL_ACTIVATION_OVERLAY_SHOW", row.aura, row.texture,
        Enum.ScreenLocationType.LeftRight, 1, 255, 255, 255)
    elseif not active[i] and was[i] then
      fire("SPELL_ACTIVATION_OVERLAY_HIDE", row.aura)
    end
  end
  -- Published before the events, so a handler's IsSpellOverlayed agrees.
  local before = glowing
  glowing = glowTargets(active, reactive)
  local now = {}
  for _, id in ipairs(glowing) do now[id] = true end
  local prior = glowSet
  glowSet = now
  for _, id in ipairs(before) do
    if not now[id] then fire("SPELL_ACTIVATION_OVERLAY_GLOW_HIDE", id) end
  end
  for _, id in ipairs(glowing) do
    if not prior[id] then fire("SPELL_ACTIVATION_OVERLAY_GLOW_SHOW", id) end
  end
end
-- A handler of one of these events can change what the pass reads; that request runs once the
-- outer pass is done.
local function reconcile(enterWorld, bookChanged)
  if reconciling then
    again, againBook = true, againBook or bookChanged
    return
  end
  reconciling = true
  step(enterWorld, bookChanged)
  while again do
    local book = againBook
    again, againBook = false, false
    step(false, book)
  end
  reconciling = false
end
C_SpellActivationOverlay = C_SpellActivationOverlay or {}
function C_SpellActivationOverlay.IsSpellOverlayed(spellID)
  local n = number(spellID)
  if not n then usage("Usage: IsSpellOverlayed(spellID)") end
  return glowSet[trunc(n)] == true
end
IsSpellOverlayed = C_SpellActivationOverlay.IsSpellOverlayed
local glowFrame = CreateFrame("Frame")
glowFrame:RegisterEvent("SPELL_UPDATE_USABLE")
glowFrame:RegisterEvent("SPELLS_CHANGED")
glowFrame:RegisterEvent("PLAYER_AURAS_CHANGED")
glowFrame:RegisterEvent("PLAYER_ENTERING_WORLD")
glowFrame:SetScript("OnEvent", function()
  if event == "PLAYER_ENTERING_WORLD" then reconcile(true)
  elseif event == "SPELLS_CHANGED" then reconcile(false, true)
  else reconcile(false) end
end)

---------------------------------------------------------------------------------------------------
-- UNIT_IN_RANGE_UPDATE and UNIT_DISTANCE_CHECK_UPDATE, polled every tick while a frame listens:
-- the units are the tokens frames named with RegisterUnitEvent for the event (a plain
-- registration names none) and the GUIDs registered with RegisterGUIDEvent. The answer is kept
-- per GUID: a GUID's first check fires, later ones fire on a change; a fire goes out once for
-- every token naming the GUID, or to the GUID's frames alone when only they asked. The answers
-- are dropped while the player is out of the world.
---------------------------------------------------------------------------------------------------
local function poller(name, check)
  local answers = {}
  return function()
    if not UnitGUID("player") then answers = {}; return end
    if not bridge.unit_listened(name) then return end
    local tokens, lower = {}, {}
    for _, events in pairs(bridge.unit_filters) do
      local units = type(events) == "table" and events[name]
      if type(units) == "table" then
        for _, unit in ipairs(units) do
          local key = string.lower(unit)
          if not lower[key] then lower[key] = true; table.insert(tokens, unit) end
        end
      end
    end
    local units, index = {}, {}
    local function add(guid, byToken)
      local at = index[guid]
      if at then units[at].byToken = units[at].byToken or byToken; return end
      table.insert(units, { guid = guid, byToken = byToken })
      index[guid] = table.getn(units)
    end
    for _, token in ipairs(tokens) do
      local guid = UnitGUID(token)
      if guid then add(guid, true) end
    end
    for _, guid in ipairs(bridge.guid_listeners(name)) do add(guid, false) end
    for _, unit in ipairs(units) do
      local answer = check(unit.guid) and true or false
      local was = answers[unit.guid]
      if was == nil or was ~= answer then
        answers[unit.guid] = answer
        if unit.byToken then bridge.fire_unit(name, unit.guid, answer)
        else bridge.fire_guid(name, unit.guid, answer) end
      end
    end
  end
end
onFrame(poller("UNIT_IN_RANGE_UPDATE", function(guid) return (UnitInRange(guid)) end))
-- Within 250 yards, measured for the player and group units (members and their pets) only;
-- every other unit is in distance, as is a unit with no position.
-- Deviation: a group member on another map reads no position here, so it counts as in distance
-- where the DLL's other-map record answers false.
local function groupUnit(guid)
  for i = 1, GetNumRaidMembers() do
    if UnitGUID("raid" .. i) == guid or UnitGUID("raidpet" .. i) == guid then return true end
  end
  for i = 1, GetNumPartyMembers() do
    if UnitGUID("party" .. i) == guid or UnitGUID("partypet" .. i) == guid then return true end
  end
  return false
end
onFrame(poller("UNIT_DISTANCE_CHECK_UPDATE", function(guid)
  if guid ~= UnitGUID("player") and not groupUnit(guid) then return true end
  local squared = UnitDistanceSquared(guid)
  return squared < 62500
end))

---------------------------------------------------------------------------------------------------
-- UNIT_SPELLCAST_INTERRUPTIBLE / UNIT_SPELLCAST_NOT_INTERRUPTIBLE: the target's and the focus's
-- cast, while a frame listens; a change of notInterruptible within the same cast fires once for
-- every token naming the caster. A focus that is also the target is watched once, as the target.
---------------------------------------------------------------------------------------------------
local watch = {}
local function currentCast(unit)
  local name, _, _, startMs, _, _, _, noInterrupt, spellID = C_Spell.UnitCastingInfo(unit)
  if name then return spellID or name, startMs, noInterrupt and true or false end
  name, _, _, startMs, _, _, noInterrupt, spellID = C_Spell.UnitChannelInfo(unit)
  if name then return spellID or name, startMs, noInterrupt and true or false end
end
onFrame(function()
  if not bridge.unit_listened("UNIT_SPELLCAST_INTERRUPTIBLE")
    and not bridge.unit_listened("UNIT_SPELLCAST_NOT_INTERRUPTIBLE") then
    watch = {}
    return
  end
  local target = UnitGUID("target")
  for i, unit in ipairs({ "target", "focus" }) do
    local guid = UnitGUID(unit)
    if i == 2 and guid == target then guid = nil end
    local spell, start, value
    if guid then spell, start, value = currentCast(unit) end
    local w = watch[i]
    if not spell then
      watch[i] = nil
    else
      if w and w.guid == guid and w.spell == spell and w.start == start and w.value ~= value then
        bridge.fire_unit(value and "UNIT_SPELLCAST_NOT_INTERRUPTIBLE" or "UNIT_SPELLCAST_INTERRUPTIBLE", guid)
      end
      watch[i] = { guid = guid, spell = spell, start = start, value = value }
    end
  end
end)

driver:SetScript("OnUpdate", function()
  local elapsed = arg1
  for _, pass in ipairs(passes) do pass(elapsed) end
end)
