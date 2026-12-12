-- The engine functions that read namespaces the rest of the install builds (C_Item, C_Spell,
-- C_Container, C_EquipmentSet): loaded last, before the ClassicAPI table is taken.
-- Follows ClassicAPI's files named at each function (`container/Search.cpp`, `item/Arg.cpp`,
-- `lossofcontrol/Info.cpp`, `spell/Cancel.cpp` and the rest).
local bridge = ...
local strfind = string.find
function IsChatAFK() return UnitIsAFK("player") and true or false end
function IsChatDND() return UnitIsDND("player") and true or false end

-- ClassicAPI's `C_AddOns` (addons/Info.cpp, addons/EnableState.cpp, addons/Metadata.cpp), as the
-- 3.80.2 client has it, on 1.12's own record. Each function resolves its addon argument through
-- `bridge.addon_record` (an index out of range or a value of another type raises the function's
-- usage as a first-argument error; an unknown name answers that function's value for it). This
-- client keeps one enable list, so a `character` argument is checked and names no other.
C_AddOns = C_AddOns or {}
local addonRecord = bridge.addon_record
local function argError(slot, fn, message)
  error('bad argument #' .. slot .. ' to `' .. fn .. "' (" .. message .. ')', 0)
end
-- `character`: nil, a string or a number.
local function characterArg(value, slot, fn, usage)
  local kind = type(value)
  if kind ~= 'nil' and kind ~= 'string' and kind ~= 'number' then argError(slot, fn, usage) end
end
local function record(addon, fn, usage)
  local name, r, err = addonRecord(addon, usage, fn)
  if err then error(err, 0) end
  return name, r
end
-- The load check of `GetAddOnInfo` and `IsAddOnLoadable`: MISSING; then 1.12's own check
-- (DISABLED, BANNED, INSECURE, INTERFACE_VERSION, `DEP_<reason>`); last DEMAND_LOADED for a
-- load-on-demand addon unless `demandLoaded`. It never asks whether the addon is loaded.
local function loadCheck(r, demandLoaded)
  if not r then return false, "MISSING" end
  local _, _, _, _, loadable, reason = GetAddOnInfo(r.name)
  if not loadable then return false, reason or "" end
  if not demandLoaded and r.loadOnDemand then return false, "DEMAND_LOADED" end
  return true, ""
end
-- 3.80.2's parser seeds Title with the folder name: a known addon without `## Title:` answers it.
local function titleOf(r)
  if r.title and r.title ~= "" then return r.title end
  return r.name
end
function C_AddOns.GetAddOnName(addon)
  local _, r = record(addon, 'GetAddOnName', 'Usage: local name = C_AddOns.GetAddOnName(index)')
  return r and r.name or nil
end
function C_AddOns.GetAddOnTitle(addon)
  local _, r = record(addon, 'GetAddOnTitle', 'Usage: local title = C_AddOns.GetAddOnTitle(name)')
  return r and titleOf(r) or nil
end
function C_AddOns.GetAddOnNotes(addon)
  local _, r = record(addon, 'GetAddOnNotes', 'Usage: local notes = C_AddOns.GetAddOnNotes(name)')
  return r and r.notes or nil
end
-- 0 secure, 1 insecure (an unknown name too), 2 banned.
function C_AddOns.GetAddOnSecurity(addon)
  local _, r = record(addon, 'GetAddOnSecurity', 'Usage: local security = C_AddOns.GetAddOnSecurity(name)')
  return r and r.security or 1
end
function C_AddOns.DoesAddOnExist(addon)
  local _, r = record(addon, 'DoesAddOnExist', 'Usage: local exists = C_AddOns.DoesAddOnExist(name)')
  return r ~= nil
end
-- `loadedOrLoading, loaded`: the loaded flag, set as a load starts; `loaded` false while the addon
-- is inside its own load call (`AddOns::LoadState`).
function C_AddOns.IsAddOnLoaded(addon)
  local _, r = record(addon, 'IsAddOnLoaded',
    'Usage: local loadedOrLoading, loaded = C_AddOns.IsAddOnLoaded(name)')
  local started = r ~= nil and r.loaded
  return started, started and not r.loading
end
-- 1.12's LoadAddOn, its 1 or nil as true or false; an unknown name false, "MISSING".
function C_AddOns.LoadAddOn(addon)
  local _, r = record(addon, 'LoadAddOn', 'Usage: local loaded, value = C_AddOns.LoadAddOn(name)')
  if not r then return false, "MISSING" end
  local loaded, reason = LoadAddOn(addon)
  return loaded and true or false, reason
end
function C_AddOns.GetAddOnDependencies(addon)
  local _, r = record(addon, 'GetAddOnDependencies',
    'Usage: local (unpackedPrimitiveType)* = C_AddOns.GetAddOnDependencies(name)')
  if r then return unpack(r.dependencies) end
end
function C_AddOns.GetAddOnOptionalDependencies(addon)
  local _, r = record(addon, 'GetAddOnOptionalDependencies',
    'Usage: local (unpackedPrimitiveType)* = C_AddOns.GetAddOnOptionalDependencies(name)')
  if r then return unpack(r.optionalDependencies) end
end
function C_AddOns.GetAddOnInterfaceVersion(addon)
  local _, r = record(addon, 'GetAddOnInterfaceVersion',
    'Usage: local interfaceVersion = C_AddOns.GetAddOnInterfaceVersion(name)')
  return r and r.interface or 0
end
local LOADABLE_USAGE = 'Usage: local loadable, reason = C_AddOns.IsAddOnLoadable(name [, character, demandLoaded])'
function C_AddOns.IsAddOnLoadable(addon, character, demandLoaded)
  local _, r = record(addon, 'IsAddOnLoadable', LOADABLE_USAGE)
  characterArg(character, 2, 'IsAddOnLoadable', LOADABLE_USAGE)
  return loadCheck(r, demandLoaded and true or false)
end
-- Six values; an unknown name answers the argument, nil, nil, false, "MISSING", "INSECURE".
function C_AddOns.GetAddOnInfo(addon)
  local name, r = record(addon, 'GetAddOnInfo',
    'Usage: local name, title, notes, loadable, reason, security = C_AddOns.GetAddOnInfo(name)')
  local loadable, reason = loadCheck(r, false)
  if not r then return name, nil, nil, false, reason, "INSECURE" end
  return name, titleOf(r), r.notes, loadable, reason, r.securityToken
end
function C_AddOns.IsAddOnLoadOnDemand(addon)
  local _, r = record(addon, 'IsAddOnLoadOnDemand',
    'Usage: local loadOnDemand = C_AddOns.IsAddOnLoadOnDemand(name)')
  return r ~= nil and r.loadOnDemand
end
-- `## DefaultState:`; an unknown name false.
function C_AddOns.IsAddOnDefaultEnabled(addon)
  local _, r = record(addon, 'IsAddOnDefaultEnabled',
    'Usage: local defaultEnabled = C_AddOns.IsAddOnDefaultEnabled(name)')
  return r ~= nil and r.defaultState
end
-- `addons/LoadError.cpp`: whether a script error or a failed file marked the addon while it
-- loaded; the name compared case and all; an unknown name false.
function C_AddOns.DoesAddOnHaveLoadError(addon)
  local name = record(addon, 'DoesAddOnHaveLoadError',
    'Usage: local hadError = C_AddOns.DoesAddOnHaveLoadError(name)')
  return bridge.load_error(name)
end
-- `addons/LocalTable.cpp`: a loaded addon's private table, when its TOC allows access; no value
-- otherwise.
function C_AddOns.GetAddOnLocalTable(addon)
  local _, r = record(addon, 'GetAddOnLocalTable',
    'Usage: local table = C_AddOns.GetAddOnLocalTable(name)')
  if not r then return end
  return bridge.local_table(r.name)
end
C_AddOns.GetNumAddOns = GetNumAddOns
-- `C_AddOns.GetAddOnMetadata(addon, key)`: the TOC's value (the parser also keeps ClassicAPI's
-- generic keys, `toc.rs`); an addon with no `## Group:` belongs to the nearest earlier addon of the
-- name-sorted list (same first letter) whose name begins this one's and which either lists as a
-- required or optional dependency, else to itself.
local function dependsOn(r, other)
  other = string.lower(other)
  for _, list in ipairs({ r.dependencies, r.optionalDependencies }) do
    for _, dep in ipairs(list) do
      if string.lower(dep) == other then return true end
    end
  end
  return false
end
local function autoGroup(r)
  local names = {}
  for i = 1, GetNumAddOns() do names[i] = (GetAddOnInfo(i)) end
  table.sort(names, function(a, b) return string.lower(a) < string.lower(b) end)
  local lower = string.lower(r.name)
  local at
  for i, n in ipairs(names) do
    if string.lower(n) == lower then at = i; break end
  end
  if not at then return r.name end
  for i = at - 1, 1, -1 do
    local earlier = string.lower(names[i])
    if string.sub(earlier, 1, 1) ~= string.sub(lower, 1, 1) then break end
    if string.sub(lower, 1, string.len(earlier)) == earlier then
      local _, other = addonRecord(names[i], '', 'GetAddOnMetadata')
      if dependsOn(r, names[i]) or (other and dependsOn(other, r.name)) then return names[i] end
    end
  end
  return r.name
end
local METADATA_USAGE = 'Usage: local value = C_AddOns.GetAddOnMetadata(name, variable)'
function C_AddOns.GetAddOnMetadata(addon, key)
  local _, r = record(addon, 'GetAddOnMetadata', METADATA_USAGE)
  if type(key) ~= "string" and type(key) ~= "number" then argError(2, 'GetAddOnMetadata', METADATA_USAGE) end
  if not r then return nil end
  key = tostring(key)
  local value = GetAddOnMetadata(r.name, key)
  if (value == nil or value == "") and string.lower(key) == "group" then return autoGroup(r) end
  return value
end
-- `Enum.AddOnEnableState`: 0 none, 2 all; an unknown name 0.
local function enableUsage(verb) return 'Usage: C_AddOns.' .. verb .. '(name [, character])' end
function C_AddOns.GetAddOnEnableState(addon, character)
  local usage = 'Usage: local state = C_AddOns.GetAddOnEnableState(name [, character])'
  local _, r = record(addon, 'GetAddOnEnableState', usage)
  characterArg(character, 2, 'GetAddOnEnableState', usage)
  return r and r.enabled and 2 or 0
end
-- An unknown name keeps a row of its own in the list, as 1.12's setter stores one.
function C_AddOns.EnableAddOn(addon, character)
  local name, r = record(addon, 'EnableAddOn', enableUsage('EnableAddOn'))
  characterArg(character, 2, 'EnableAddOn', enableUsage('EnableAddOn'))
  if r then EnableAddOn(r.name) elseif name then EnableAddOn(name) end
end
-- A secure addon cannot be disabled.
function C_AddOns.DisableAddOn(addon, character)
  local _, r = record(addon, 'DisableAddOn', enableUsage('DisableAddOn'))
  if r and r.security == 0 then error("DisableAddOn(): Cannot disable a Secure AddOn", 0) end
  characterArg(character, 2, 'DisableAddOn', enableUsage('DisableAddOn'))
  if r then DisableAddOn(r.name) end
end
function C_AddOns.EnableAllAddOns(character)
  characterArg(character, 1, 'EnableAllAddOns', 'Usage: C_AddOns.EnableAllAddOns([character])')
  EnableAllAddOns()
end
function C_AddOns.DisableAllAddOns(character)
  characterArg(character, 1, 'DisableAllAddOns', 'Usage: C_AddOns.DisableAllAddOns([character])')
  DisableAllAddOns()
end
-- The list written now, when a verb changed it.
C_AddOns.SaveAddOns = bridge.save_addons
-- The changes not saved dropped.
C_AddOns.ResetAddOns = ResetDisabledAddOns
C_AddOns.ResetDisabledAddOns = ResetDisabledAddOns
-- The `checkAddonVersion` CVar, on unless its number is 0 (on when it is not registered); the
-- setter takes any value but nil, by its Lua truth, and writes nothing to a CVar not registered.
function C_AddOns.IsAddonVersionCheckEnabled()
  local ok, value = pcall(GetCVar, "checkAddonVersion")
  return (ok and tonumber(value) or 1) ~= 0
end
function C_AddOns.SetAddonVersionCheck(...)
  if arg.n < 1 or arg[1] == nil then
    argError(1, 'SetAddonVersionCheck', 'Usage: C_AddOns.SetAddonVersionCheck(enabled)')
  end
  pcall(SetCVar, "checkAddonVersion", arg[1] and "1" or "0")
end

-- ClassicAPI's `C_AddOnProfiler` (profile/AddOnProfilerApi.cpp).
-- Deviation: this engine does not time addons, so the profiler reads as off and every metric 0.
C_AddOnProfiler = C_AddOnProfiler or {}
function C_AddOnProfiler.IsEnabled() return false end
function C_AddOnProfiler.GetTicksPerSecond() return 1000 end
function C_AddOnProfiler.GetAddOnMetric() return 0 end
function C_AddOnProfiler.GetApplicationMetric() return 0 end
function C_AddOnProfiler.GetOverallMetric() return 0 end
function C_AddOnProfiler.GetTopKAddOnsForMetric() return {} end

-- ClassicAPI's bag search (container/Search.cpp), 4.3.4's: one search over every container. The
-- text is folded once (case, and accents for the client's locale) and fires
-- INVENTORY_SEARCH_UPDATE when the folded text changes; an empty string clears it. An item
-- matches when the folded text is part of, in order: the name of an equipment set that saved this
-- very item; its full name, random suffix included; its subclass's short name (not for cloaks nor
-- the subclasses flagged 0x1, the melee weapons); its equip slot's name. An item whose record is
-- not cached matches. The folded text is kept by the engine until logout, so a /reload keeps it.
local itemSearch, equipment = bridge.item_search, bridge.equipment
local INVTYPE_CLOAK, NO_SEARCH_NAME = 16, 1
local INVTYPE_KEYS = {
  "INVTYPE_HEAD", "INVTYPE_NECK", "INVTYPE_SHOULDER", "INVTYPE_BODY", "INVTYPE_CHEST",
  "INVTYPE_WAIST", "INVTYPE_LEGS", "INVTYPE_FEET", "INVTYPE_WRIST", "INVTYPE_HAND",
  "INVTYPE_FINGER", "INVTYPE_TRINKET", "INVTYPE_WEAPON", "INVTYPE_SHIELD", "INVTYPE_RANGED",
  "INVTYPE_CLOAK", "INVTYPE_2HWEAPON", "INVTYPE_BAG", "INVTYPE_TABARD", "INVTYPE_ROBE",
  "INVTYPE_WEAPONMAINHAND", "INVTYPE_WEAPONOFFHAND", "INVTYPE_HOLDABLE", "INVTYPE_AMMO",
  "INVTYPE_THROWN", "INVTYPE_RANGEDRIGHT", "INVTYPE_QUIVER", "INVTYPE_RELIC",
}
local function trunc(n) if n < 0 then return math.ceil(n) end return math.floor(n) end
local function fold(text) return itemSearch.fold(text, GetLocale and GetLocale() or "") end
local function contains(text)
  if type(text) ~= "string" or text == "" then return false end
  return strfind(fold(text), itemSearch.text(), 1, true) ~= nil
end
-- `IsItemFiltered`, the item in `bag`/`slot` with its id and display name.
local function filtered(bag, slot, itemID, name)
  if itemSearch.text() == "" then return false end
  for _, set in ipairs(equipment.setsHolding(bag, slot)) do
    if contains(set) then return false end
  end
  local record = itemID > 0 and itemSearch.record(itemID)
  if not record then return false end
  if contains(name) then return false end
  if record.invType ~= INVTYPE_CLOAK and math.mod(record.subClassFlags, 2) ~= NO_SEARCH_NAME
    and contains(record.shortName) then
    return false
  end
  local key = INVTYPE_KEYS[record.invType]
  local slotName = key and getglobal(key)
  return not contains(type(slotName) == "string" and slotName or "")
end
function C_Container.SetItemSearch(text)
  if type(text) ~= "string" and type(text) ~= "number" then
    error("Usage: C_Container.SetItemSearch(searchString)", 0)
  end
  local folded = fold(tostring(text))
  if folded == itemSearch.text() then return end
  itemSearch.set_text(folded)
  bridge.fire("INVENTORY_SEARCH_UPDATE")
end
local function numberArgs(a, b) return tonumber(a) ~= nil and tonumber(b) ~= nil end
-- `GetSetList`: the names of the sets that saved the item, joined by PLAYER_LIST_DELIMITER.
function C_Container.GetContainerItemEquipmentSetInfo(bag, slot)
  if not numberArgs(bag, slot) then
    error("Usage: C_Container.GetContainerItemEquipmentSetInfo(containerIndex, slotIndex)", 0)
  end
  local names = equipment.setsHolding(trunc(tonumber(bag)), trunc(tonumber(slot)))
  if table.getn(names) == 0 then return false, nil end
  local delimiter = PLAYER_LIST_DELIMITER
  return true, table.concat(names, type(delimiter) == "string" and delimiter or ", ")
end
-- ClassicAPI's `C_Container.GetContainerItemInfo` (container/ItemInfo.cpp): the item's live fields
-- always, its record's (icon, quality, hasLoot, hasNoValue, name) only while it is cached; nil
-- for an empty slot. Does not ask for the record.
local ITEM_FLAG_LOOTABLE = 4
function C_Container.GetContainerItemInfo(bag, slot)
  if not numberArgs(bag, slot) then
    error("Usage: C_Container.GetContainerItemInfo(containerIndex, slotIndex)", 0)
  end
  bag, slot = trunc(tonumber(bag)), trunc(tonumber(slot))
  local itemID, bound, name = itemSearch.slot(bag, slot)
  if not itemID then return nil end
  local _, count, locked, _, readable = GetContainerItemInfo(bag, slot)
  local record = itemSearch.record(itemID)
  local link = GetContainerItemLink(bag, slot)
  return {
    iconFileID = record and record.icon, stackCount = count or 1,
    isLocked = locked and true or false, quality = record and record.quality,
    isReadable = readable and true or false,
    hasLoot = record and math.mod(math.floor(record.flags / ITEM_FLAG_LOOTABLE), 2) == 1 or false,
    hyperlink = link ~= "" and link or nil, isFiltered = filtered(bag, slot, itemID, name),
    hasNoValue = record and record.sellPrice == 0 or false, itemID = itemID, isBound = bound,
    itemName = name or record and record.name ~= "" and record.name or nil,
  }
end

-- ClassicAPI's C_SettingsUtil (settings/Panel.cpp), the C side of its Settings window: each fires
-- its event inside the call. OpenSettingsPanel's two arguments ride SETTINGS_PANEL_OPEN as given
-- (a category id or an addon's category name); the registrar calls NotifySettingsLoaded once
-- every registrant has run.
C_SettingsUtil = C_SettingsUtil or {}
function C_SettingsUtil.OpenSettingsPanel(categoryID, scrollToElementName)
  bridge.fire("SETTINGS_PANEL_OPEN", categoryID, scrollToElementName)
end
function C_SettingsUtil.NotifySettingsLoaded()
  bridge.fire("SETTINGS_LOADED")
end

-- `CLASSIC_API_VERSION` (`api/Version.cpp`): the version an addon's load gate reads.
-- Deviation: ClassicAPI sets its own version at load; the layer claims 1.15.10 until the
-- `!!!ClassicAPI` addon (its Lua half) has loaded, and 1.24.3 after, the newest version whose
-- surface the layer builds in full (FINAL.md: 12505 once phase D is done).
local versionFrame = CreateFrame("Frame")
versionFrame:RegisterEvent("ADDON_LOADED")
versionFrame:SetScript("OnEvent", function()
  if arg1 == "!!!ClassicAPI" then
    CLASSIC_API_VERSION = 12403
    BenillaClassicAPICompatibility.apiVersion = "1.24.3"
    versionFrame:UnregisterEvent("ADDON_LOADED")
  end
end)

-- `C_PaperDollInfo.GetInventorySlotInfoForInvSlot(invSlot)` (`paperdoll/SlotInfo.cpp`): the paper
-- doll slot's row for an inventory slot number (truncated), the reverse of GetInventorySlotInfo:
-- the slot, its empty icon, whether it is the relic slot (18) and its name; nothing for another.
local slotNames = {
  "HeadSlot", "NeckSlot", "ShoulderSlot", "ShirtSlot", "ChestSlot", "WaistSlot", "LegsSlot",
  "FeetSlot", "WristSlot", "HandsSlot", "Finger0Slot", "Finger1Slot", "Trinket0Slot",
  "Trinket1Slot", "BackSlot", "MainHandSlot", "SecondaryHandSlot", "RangedSlot", "TabardSlot",
  "Bag0Slot", "Bag1Slot", "Bag2Slot", "Bag3Slot",
}
slotNames[0] = "AmmoSlot"
C_PaperDollInfo = C_PaperDollInfo or {}
function C_PaperDollInfo.GetInventorySlotInfoForInvSlot(invSlot)
  if tonumber(invSlot) == nil then
    error("Usage: C_PaperDollInfo.GetInventorySlotInfoForInvSlot(invSlotValue)", 0)
  end
  invSlot = tonumber(invSlot)
  invSlot = invSlot < 0 and math.ceil(invSlot) or math.floor(invSlot)
  local name = slotNames[invSlot]
  if not name then return end
  local id, texture = GetInventorySlotInfo(name)
  return id, texture, invSlot == 18, name
end

-- ClassicAPI's `C_LossOfControl` (lossofcontrol/Info.cpp): 3.80.2's list of the player's
-- loss-of-control effects, which 1.12 never sends, found once a frame: each live school lockout
-- (an interrupt's uniform SMSG_SPELL_COOLDOWN batch, per school), then one entry per control-loss
-- effect of the player's debuffs, in UnitDebuff's order. The list keeps 3.80.2's insert order
-- and fires LOSS_OF_CONTROL_ADDED("player", index) at each insert and one
-- LOSS_OF_CONTROL_UPDATE("player") in a frame that changed it. An aura entry is keyed by the
-- debuff's aura slot, a school lockout by -1.
local LOC_TYPES = {
  [0] = { "NONE", 0, 0 }, { "POSSESS", 5, 2 }, { "CONFUSE", 5, 2 }, { "CHARM", 5, 2 },
  { "FEAR", 5, 2 }, { "STUN", 5, 2 }, { "PACIFY", 3, 1 }, { "ROOT", 1, 0 }, { "SILENCE", 3, 1 },
  { "PACIFYSILENCE", 4, 1 }, { "DISARM", 3, 1 }, { "SCHOOL_INTERRUPT", 2, 1 },
}
local SCHOOL_INTERRUPT = 11
-- The control-loss type of an effect's aura type (SPELL_AURA_MOD_POSSESS 2 ... MOD_DISARM 67).
local LOC_AURAS = { [2] = 1, [5] = 2, [6] = 3, [7] = 4, [12] = 5, [25] = 6, [26] = 7, [27] = 8,
  [60] = 9, [67] = 10 }
-- 3.80.2's mechanic names, the keys of the display strings; 1.12's SpellMechanic ids.
local MECHANICS = {
  "Charm", "Disorient", "Disarm", "Distract", "Fear", "Death Grip/Knockback", "Root", "Pacify",
  "Silence", "Sleep", "Snare", "Stun", "Freeze", "Incapacitate", "Bleed", "Provoke", "Polymorph",
  "Banish", "HW: Shield", "Shackle Undead", "Mounted", "Encounter 0", "Turn Undead", "Horror",
  "Invulnerability", "Interrupt", "Daze", "Discovery (alchemy)", "Magical Immunity", "Sap",
  "Enrage", "Wound", "Encounter 1", "Encounter 2", "Encounter 3", "Taunt",
}
-- LOSS_OF_CONTROL_DISPLAY_<name>: the mechanic's name, else the locType, upper-cased with every
-- non-letter made `_`; the key itself when that global is missing or empty.
local function displayText(locType, mechanic)
  local name = MECHANICS[mechanic] or LOC_TYPES[locType][1]
  local key = "LOSS_OF_CONTROL_DISPLAY_" .. string.gsub(string.upper(name), "%A", "_")
  local text = getglobal(key)
  if type(text) == "number" then text = tostring(text) end
  if type(text) ~= "string" or text == "" then return key end
  return text
end
local spellControl = bridge.spell_control
-- The live school lockouts, by school index 0..6: `{ starts, ends }` on the GetTime clock.
local function lockouts() return bridge.school_lockout() or {} end
local function collect(now)
  local out = {}
  local locks = lockouts()
  for school = 0, 6 do
    local lock = locks[school]
    if lock and lock.ends > now then
      tinsert(out, { type = SCHOOL_INTERRUPT, spellID = 0, key = -1, effect = school,
        mechanic = 0, lockoutSchool = math.pow(2, school), ends = lock.ends,
        duration = lock.ends - lock.starts })
    end
  end
  local slots = bridge.player_harmful_slots()
  for i = 1, table.getn(slots) do
    local aura = C_UnitAuras.GetAuraDataByIndex("player", i, "HARMFUL")
    if not aura then break end
    local spellID = aura.spellId or 0
    local record = spellID ~= 0 and spellControl(spellID)
    if record then
      local timed = (aura.duration or 0) > 0 and (aura.expirationTime or 0) > 0
      for fx = 1, 3 do
        local effect = record.effects[fx]
        local locType = effect and LOC_AURAS[effect.aura]
        if locType then
          local mechanic = effect.mechanic ~= 0 and effect.mechanic or record.mechanic
          tinsert(out, { type = locType, spellID = spellID,
            key = slots[i], effect = fx - 1, mechanic = mechanic,
            lockoutSchool = 0, ends = timed and aura.expirationTime or 0,
            duration = timed and aura.duration or 0, auraInstanceID = aura.auraInstanceID or 0 })
        end
      end
    end
  end
  return out
end
local list = {}
local function same(a, b) return a.key == b.key and a.effect == b.effect and a.spellID == b.spellID end
-- 3.80.2's insert: a full-screen entry goes before the first entry with a lower priority, one
-- not full screen, or one of the same priority whose timer ends before the new one's; every other
-- entry at the back. Returns the 1-based position.
local function insert(e)
  local t = LOC_TYPES[e.type]
  if t[3] == 2 then
    for i, n in ipairs(list) do
      local nt = LOC_TYPES[n.type]
      if nt[2] < t[2] or nt[3] ~= 2 or (nt[2] == t[2] and n.ends ~= 0 and n.ends < e.ends) then
        tinsert(list, i, e)
        return i
      end
    end
  end
  tinsert(list, e)
  return table.getn(list)
end
local lossFrame = CreateFrame("Frame")
lossFrame:SetScript("OnUpdate", function()
  local now = GetTime()
  local current = collect(now)
  local changed = false
  local i = 1
  while list[i] do
    local live = false
    for _, e in ipairs(current) do live = live or same(list[i], e) end
    if live then i = i + 1 else tremove(list, i) changed = true end
  end
  for _, e in ipairs(current) do
    local at
    for j, old in ipairs(list) do if same(old, e) then at = j end end
    if not at then
      if e.ends == 0 or e.ends > now then
        local index = insert(e)
        changed = true
        bridge.fire("LOSS_OF_CONTROL_ADDED", "player", index)
      end
    else
      local old = list[at]
      local expired = e.ends == 0 and old.ends ~= 0 and now >= old.ends
      if not expired and not (old.ends == e.ends and old.duration == e.duration
          and old.auraInstanceID == e.auraInstanceID) then
        -- A refresh: out and in again, ADDED only when the new end is later.
        tremove(list, at)
        local index = insert(e)
        changed = true
        if old.ends < e.ends then bridge.fire("LOSS_OF_CONTROL_ADDED", "player", index) end
      end
    end
  end
  if changed then bridge.fire("LOSS_OF_CONTROL_UPDATE", "player") end
end)
C_LossOfControl = C_LossOfControl or {}
function C_LossOfControl.GetActiveLossOfControlDataCount() return table.getn(list) end
-- `[filterMask]`: these schools only, 0 or none for all. The locked schools, and while any is
-- locked the seconds until the last of them is clear.
function C_LossOfControl.GetSchoolLockout(filterMask)
  local filter = 127
  if tonumber(filterMask) then
    local n = tonumber(filterMask)
    n = n < 0 and math.ceil(n) or math.floor(n)
    if n ~= 0 then filter = bit.band(n, 127) end
  end
  local now, locked, longest = GetTime(), 0, 0
  local locks = lockouts()
  for school = 0, 6 do
    local bitValue = math.pow(2, school)
    local lock = locks[school]
    if bit.band(filter, bitValue) ~= 0 and lock and lock.ends > now then
      locked = locked + bitValue
      longest = math.max(longest, lock.ends - now)
    end
  end
  if locked == 0 then return 0 end
  return locked, longest
end
local DATA_USAGE = "Usage: local event = C_LossOfControl.GetActiveLossOfControlData(index)"
function C_LossOfControl.GetActiveLossOfControlData(index)
  local n = tonumber(index)
  if not n or not (n >= 0 and n <= 4294967295) then
    argError(1, "GetActiveLossOfControlData", DATA_USAGE)
  end
  local e = list[math.floor(n)]
  if not e then return nil end
  local t = LOC_TYPES[e.type]
  local record = e.spellID ~= 0 and spellControl(e.spellID)
  local data = {
    locType = t[1], spellID = e.spellID, displayText = displayText(e.type, e.mechanic),
    iconTexture = record and record.icon or "", lockoutSchool = e.lockoutSchool,
    priority = t[2], displayType = t[3],
  }
  if e.ends ~= 0 then
    data.startTime = e.ends - e.duration
    data.timeRemaining = math.max(0, e.ends - GetTime())
    data.duration = e.duration
  end
  if e.auraInstanceID and e.auraInstanceID ~= 0 then data.auraInstanceID = e.auraInstanceID end
  return data
end

-- ClassicAPI's `CopyToClipboard(text [, removeMarkup])` (clipboard/Copy.cpp): a string or a
-- number; with `removeMarkup` the edit box's copy strip (colours, links and icons go, `|n` is a
-- line break, `||` one pipe). Answers the bytes copied.
-- Deviation: the client writes the text once this frame's scripts are done, so a clipboard that
-- cannot be opened still answers the length (ClassicAPI answers 0).
function CopyToClipboard(text, removeMarkup)
  if type(text) ~= "string" and type(text) ~= "number" then
    error("Usage: CopyToClipboard(text [, removeMarkup])", 0)
  end
  text = tostring(text)
  if removeMarkup then text = bridge.strip_copy(text) end
  bridge.clipboard(text)
  return string.len(text)
end

-- ClassicAPI's `GetClickFrame(name)` (frame/ClickFrame.cpp), 3.3.5's `/click` resolver: the
-- global `name` when it is a UI object whose own name (never a Lua GetName an addon set) is
-- `name`, so a reassigned global never stands in for it; else nil. A number is read as its text.
function GetClickFrame(...)
  if arg.n < 1 then error('Usage: GetClickFrame("name")', 0) end
  local name = arg[1]
  if type(name) ~= "string" and type(name) ~= "number" then return nil end
  name = tostring(name)
  local frame = getglobal(name)
  if type(frame) ~= "table" then return nil end
  local isObject, own = bridge.object_name(frame)
  if isObject and own == name then return frame end
  return nil
end

-- The macro slash commands' item and aura helpers (the ClassicAPI addon's
-- Util\SlashCommandsRegistry.lua).
-- `Item::Arg::Resolve` (item/Arg.cpp): an item id from a number, an `item:` string or a link,
-- else a plain string's name. `Item::Location::MatchesArg`: by id, else the decorated name (random
-- suffix included), any case.
local function itemRef(item)
  if type(item) ~= "number" and type(item) ~= "string" then return nil end
  local id = C_Item.GetItemIDForItemInfo(item)
  if id then return id end
  if type(item) == "string" then return nil, strlower(item) end
end
local function linkMatches(link, id, name)
  if not link then return false end
  local _, _, have = strfind(link, "item:(%d+)")
  if id then return tonumber(have) == id end
  local _, _, linked = strfind(link, "%[(.-)%]")
  return linked ~= nil and strlower(linked) == name
end
-- `FindByArgInBags`: the first bag slot (bags 0 to 4) holding the item.
local function findInBags(id, name)
  if not id and not name then return nil end
  for bag = 0, 4 do
    for slot = 1, GetContainerNumSlots(bag) do
      if linkMatches(GetContainerItemLink(bag, slot), id, name) then return bag, slot end
    end
  end
end
-- `Item::Location::FindItemArgOrLocation`: a location table, an item GUID string (`0x` and 16
-- hex digits) or a reference found in the bags; `(bag, slot)` or `(nil, nil, equipmentSlot)`.
local function findItem(item)
  if type(item) == "table" then
    local eq = tonumber(item.equipmentSlotIndex)
    if eq then
      eq = trunc(eq)
      if GetInventoryItemLink("player", eq) then return nil, nil, eq end
      return nil
    end
    local bag, slot = tonumber(item.bagID), tonumber(item.slotIndex)
    if bag and slot and GetContainerItemLink(trunc(bag), trunc(slot)) then
      return trunc(bag), trunc(slot)
    end
    return nil
  end
  if type(item) == "string" and strfind(item, "^0[xX]%x%x%x%x%x%x%x%x%x%x%x%x%x%x%x%x$") then
    local location = C_Item.GetItemLocation(item)
    if not location then return nil end
    if location.equipmentSlotIndex then return nil, nil, location.equipmentSlotIndex end
    return location.bagID, location.slotIndex
  end
  return findInBags(itemRef(item))
end

-- `C_Item.EquipItemByName(item [, dstSlot])`: whatever the cursor held goes back first; with a
-- `dstSlot` (a number, truncated) the item moves there from a bag or an equipment slot; without
-- one a bag item is picked up and auto-equipped, an equipped one stays.
function C_Item.EquipItemByName(item, dstSlot)
  ClearCursor()
  local bag, slot, equipped = findItem(item)
  if not bag and not equipped then return end
  dstSlot = tonumber(dstSlot)
  if dstSlot then
    -- The DLL swaps without the cursor and the server refuses a slot outside 1-19; here the swap
    -- rides the cursor, so such a slot moves nothing.
    dstSlot = trunc(dstSlot)
    if dstSlot < 1 or dstSlot > 19 then return end
    if equipped then
      PickupInventoryItem(equipped)
    else
      PickupContainerItem(bag, slot)
    end
    EquipCursorItem(dstSlot)
  elseif bag then
    PickupContainerItem(bag, slot)
    AutoEquipCursorItem()
  end
end

-- `IsEquippableItem(item)` (3.3.5's): the item's cached record has an inventory type, bags and
-- ammo included; a name names a carried or banked item. An uncached item is not, and is not asked
-- for. The global answers 1/nil, `C_Item.IsEquippableItem` a boolean.
local function equippable(item)
  local id, name = itemRef(item)
  if not id and name then
    local bag, slot = findInBags(nil, name)
    if not bag then
      for _, b in ipairs({ -1, 5, 6, 7, 8, 9, 10 }) do
        for s = 1, GetContainerNumSlots(b) do
          if linkMatches(GetContainerItemLink(b, s), nil, name) then bag, slot = b, s break end
        end
        if bag then break end
      end
    end
    if not bag then
      for s = 1, 19 do
        if linkMatches(GetInventoryItemLink("player", s), nil, name) then
          local _, _, have = strfind(GetInventoryItemLink("player", s), "item:(%d+)")
          id = tonumber(have)
          break
        end
      end
    else
      local _, _, have = strfind(GetContainerItemLink(bag, slot), "item:(%d+)")
      id = tonumber(have)
    end
  end
  local record = id and itemSearch.record(id)
  return record ~= nil and record ~= false and record.invType ~= 0
end
function C_Item.IsEquippableItem(item) return equippable(item) end
function IsEquippableItem(item) return equippable(item) and 1 or nil end

-- ClassicAPI's `C_Item.GetItemSpell(item)` (item/Spell.cpp): `(name, spellID)` of the cached
-- item's first on-use spell, by an id, an `item:` string, a link or a carried item's name (a
-- deviation, see `items::use_spell`); nothing for an item without one or an uncached item (which
-- is asked for).
function C_Item.GetItemSpell(item)
  local spellID = bridge.item_use_spell(item)
  local name = spellID and GetSpellInfo(spellID)
  if not name then return nil end
  return name, spellID
end
if not GetItemSpell then GetItemSpell = C_Item.GetItemSpell end

-- ClassicAPI's `C_ActionBar.GetSpell(actionID)` (action/Info.cpp): the spell a 1-based slot casts:
-- a spell its own, a macro the spell its button shows (`GetMacroSpell`), an item its on-use spell;
-- 0 for an empty slot, one without a spell, one outside 1-120, or an item not cached yet (not
-- asked for: the engine's resolver only reads the cache). A number, truncated.
C_ActionBar = C_ActionBar or {}
function C_ActionBar.GetSpell(slot)
  if tonumber(slot) == nil then error("Usage: C_ActionBar.GetSpell(actionID)", 0) end
  slot = trunc(tonumber(slot))
  if slot < 1 or slot > 120 then return 0 end
  local kind, id = GetActionInfo(slot)
  local spell
  if kind == "spell" then
    spell = id
  elseif kind == "macro" and id then
    spell = select(3, GetMacroSpell(id))
  elseif kind == "item" and id and itemSearch.record(id) then
    spell = bridge.item_use_spell(id)
  end
  return spell or 0
end

-- ClassicAPI's `CancelSpellByName(name)` (spell/Cancel.cpp), 3.80.2's name pass: the text up to
-- the first "(" names any rank; the first of the player's auras in slot order, buffs then
-- debuffs, whose spell name equals it, any case, is cancelled through its spell.
-- Deviation: spaces before the "(" are dropped too, so "Name (Rank 3)" matches; ClassicAPI keeps
-- them and matches nothing (CLASSICAPI-FINDINGS.md 4).
function CancelSpellByName(name)
  if type(name) ~= "string" and type(name) ~= "number" then return end
  name = tostring(name)
  if name == "" then return end
  local paren = strfind(name, "(", 1, true)
  if paren then name = string.gsub(strsub(name, 1, paren - 1), "%s+$", "") end
  local wanted = strlower(name)
  for _, filter in ipairs({ "HELPFUL", "HARMFUL" }) do
    for i = 1, 32 do
      local aura = C_UnitAuras.GetAuraDataByIndex("player", i, filter)
      if not aura then break end
      local spellName = aura.spellId and GetSpellInfo(aura.spellId)
      if spellName and strlower(spellName) == wanted then
        C_Spell.CancelSpellByID(aura.spellId)
        return
      end
    end
  end
end

-- `UnitSelectionType(unit [, useExtendedColors])`: the rung of the selection colour's ladder, as
-- ClassicAPI reads it. A unit no player controls takes its reaction to the player (0 hostile,
-- 1 unfriendly, 2 neutral, 3 friendly), 9 when dead with the extended ladder. A player-controlled
-- one: 0 when each can attack the other, 4 (5 extended) when only it can attack the player, 2 when
-- only the player can attack it, else 3 when PvP-flagged and 4 (5) when not; the extended ladder
-- puts a party or raid member (not the player) on 6, or 7 when PvP-flagged, and a friends-list
-- player on 8. A unit the client holds no object for (a party member out of range) takes 4.3.4's
-- no-object branch: the party and friend rungs on the extended ladder, else 3 when PvP-flagged
-- and 4 (5) when not. A number is read as its text; the dead rung is health below 1.
local reactionTypes = { [1] = 0, [2] = 0, [3] = 1, [4] = 2, [5] = 3, [6] = 3, [7] = 3, [8] = 3 }
local function onFriendsList(unit)
  local name = UnitName(unit)
  if not name then return false end
  for i = 1, GetNumFriends() do
    if GetFriendInfo(i) == name then return true end
  end
  return false
end
local function groupType(unit, pvp)
  if UnitInParty(unit) or UnitInRaid(unit) then return pvp and 7 or 6 end
  if onFriendsList(unit) then return 8 end
end
local function selectionType(unit, extended, usage)
  if type(unit) ~= "string" and type(unit) ~= "number" then error(usage, 0) end
  unit = tostring(unit)
  local player = extended and 5 or 4
  if not UnitExists(unit) then return player end
  if not UnitIsVisible(unit) then
    local pvp = UnitIsPVP(unit) and true or false
    return extended and groupType(unit, pvp) or (pvp and 3 or player)
  end
  if not UnitPlayerControlled(unit) then
    if extended and (UnitHealth(unit) or 0) < 1 then return 9 end
    return reactionTypes[UnitReaction(unit, "player") or 4] or 2
  end
  if UnitCanAttack(unit, "player") then
    return UnitCanAttack("player", unit) and 0 or player
  end
  if UnitCanAttack("player", unit) then return 2 end
  local pvp = UnitIsPVP(unit) and true or false
  if extended and not UnitIsUnit(unit, "player") then
    local rung = groupType(unit, pvp)
    if rung then return rung end
  end
  return pvp and 3 or player
end
function UnitSelectionType(unit, extended)
  return selectionType(unit, extended, 'Usage: UnitSelectionType("unit")')
end

-- `UnitSelectionColor(unit [, useExtendedColors])`: r, g, b, a of that rung. Hostile, unfriendly,
-- neutral and friendly are the reaction colours, a player pure blue (#6060FF extended), a party
-- member #AAAAFF (#AAFFAA PvP-flagged), a friend #53C8FF, the dead #7F7F7F.
local selectionColors = {
  [0] = { 1, 0, 0 }, { 1, 128 / 255, 0 }, { 1, 1, 0 }, { 0, 1, 0 }, { 0, 0, 1 },
  { 96 / 255, 96 / 255, 1 }, { 170 / 255, 170 / 255, 1 }, { 170 / 255, 1, 170 / 255 },
  { 83 / 255, 200 / 255, 1 }, { 127 / 255, 127 / 255, 127 / 255 },
}
function UnitSelectionColor(unit, extended)
  local c = selectionColors[selectionType(unit, extended, 'Usage: UnitSelectionColor("unit")')]
  return c[1], c[2], c[3], 1
end

-- `GetSpellLink(spell [, bookType])`: the spell's link, with the trailing sub-data field modern
-- links carry, and its id.
function GetSpellLink(spell, book)
  local name, _, _, _, _, _, _, _, _, id = GetSpellInfo(spell, book)
  if not name or not id then return nil end
  return "|cff71d5ff|Hspell:" .. id .. ":0|h[" .. name .. "]|h|r", id
end

-- ClassicAPI's `ExpandAllFactionHeaders()` / `CollapseAllFactionHeaders()` (faction/Headers.cpp):
-- the engine's header call with an index past the entries, which sets every header at once and
-- sorts (one UPDATE_FACTION). The stock functions are held as loaded, so an addon's hook on them
-- is not called, as the DLL calls the engine directly.
local expandHeader, collapseHeader = ExpandFactionHeader, CollapseFactionHeader
local PAST_THE_ENTRIES = 2147483647
function ExpandAllFactionHeaders() expandHeader(PAST_THE_ENTRIES) end
function CollapseAllFactionHeaders() collapseHeader(PAST_THE_ENTRIES) end

-- ClassicAPI's `GetInstanceInfo()` (instance/Info.cpp): the current map's Map.dbc name and
-- instance type ("none", "party", "raid", "pvp", "arena"), difficulty 1 "Normal", the type's
-- usual cap (5, 40, 40, 5; 0 in the open world) as maxPlayers and group size, no dynamic
-- difficulty, and the map id; a map with no row answers "" and "none" with cap 0.
local instanceTypes = { [0] = "none", "party", "raid", "pvp", "arena" }
local instanceCaps = { [1] = 5, [2] = 40, [3] = 40, [4] = 5 }
function GetInstanceInfo()
  local mapID, name, kind = bridge.current_map()
  mapID = mapID or 0
  if not name then return "", "none", 1, "Normal", 0, 0, false, mapID, 0 end
  local cap = instanceCaps[kind] or 0
  return name, instanceTypes[kind] or "none", 1, "Normal", cap, 0, false, mapID, cap
end

-- ClassicAPI's `C_TTSSettings` (voicechat/Tts.cpp) over the ttsVoice/ttsSpeed/ttsVolume CVars,
-- read as integers. This client has no speech engine and so no voices: the saved voice has no
-- name, a voice chosen by name never matches, a refresh finds nothing new, and the voice clamps
-- to 0. A setter takes a number, truncated; the CVars' change callbacks clamp every write (rate
-- -10 to 10, volume 0 to 100), a plain SetCVar's too.
C_TTSSettings = C_TTSSettings or {}
local function cvar_int(name, default)
  local ok, value = pcall(GetCVar, name)
  if not ok or value == nil then return default end
  local n = tonumber(value)
  return n and trunc(n) or 0
end
function C_TTSSettings.GetSpeechRate() return cvar_int("ttsSpeed", 0) end
function C_TTSSettings.GetSpeechVolume() return cvar_int("ttsVolume", 100) end
function C_TTSSettings.GetSpeechVoiceID() return cvar_int("ttsVoice", 0) end
function C_TTSSettings.GetVoiceOptionName() return "" end
local function cvar_setter(name, lo, hi)
  return function(value)
    if tonumber(value) == nil then return end
    local n = math.max(lo, math.min(hi, trunc(tonumber(value))))
    pcall(SetCVar, name, tostring(n))
  end
end
C_TTSSettings.SetSpeechRate = cvar_setter("ttsSpeed", -10, 10)
C_TTSSettings.SetSpeechVolume = cvar_setter("ttsVolume", 0, 100)
C_TTSSettings.SetVoiceOption = cvar_setter("ttsVoice", 0, 0)
function C_TTSSettings.SetVoiceOptionByName() end
function C_TTSSettings.RefreshVoices() end
-- Voice 1 when more than one voice is installed (never here), else 0; rate 0, volume 100.
function C_TTSSettings.SetDefaultSettings()
  pcall(SetCVar, "ttsVoice", "0")
  pcall(SetCVar, "ttsSpeed", "0")
  pcall(SetCVar, "ttsVolume", "100")
  bridge.fire("VOICE_CHAT_TTS_VOICES_UPDATE")
end

-- ClassicAPI's `C_Macro.GetMacroIcon(macroSlot)` (macro/IconPath.cpp): the icon path a macro slot
-- (a number, truncated, 1-36) shows, nil for an empty slot; a question-mark icon shows the icon of
-- the spell its #showtooltip names (`GetMacroSpell`).
-- Deviation: an item a #show names keeps the question mark until `GetMacroItem` is built
-- (FINAL.md D4), and a spell shows its base icon where ClassicAPI shows an active stance's.
C_Macro = C_Macro or {}
function C_Macro.GetMacroIcon(slot)
  if not tonumber(slot) then error("Usage: C_Macro.GetMacroIcon(macroSlot)", 0) end
  slot = trunc(tonumber(slot))
  if slot < 1 or slot > 36 then return nil end
  local name, icon = GetMacroInfo(slot)
  if not name or not icon or icon == "" then return nil end
  if string.find(string.lower(icon), "inv_misc_questionmark", 1, true) then
    local _, _, spell = GetMacroSpell(slot)
    local texture = spell and C_Spell.GetSpellTexture(spell)
    if texture then return texture end
  end
  return icon
end

-- ClassicAPI's aura lists (`aura/Api.cpp`), over `GetAuraDataByIndex`: `GetUnitAuras` and
-- `GetUnitAuraInstanceIDs(unit, filter [, maxCount, sortRule, sortDirection])` collect the buffs,
-- then the debuffs, that the filter selects (a filter naming neither HELPFUL nor HARMFUL selects
-- both), sort them by the rule (own first, then canApplyAura, then the expiration with the
-- soonest first and none last, or the name; the instance ID breaks ties), reverse them for
-- Reverse and cut them to maxCount. `GetUnitAuraBySpellID` / `GetPlayerAuraBySpellID` are the
-- first aura of that spell; `GetBuffDataByIndex` / `GetDebuffDataByIndex` the indexed one of
-- that polarity.
do
  local api = C_UnitAuras
  local function rest_of(filter)
    local parts, helpful, harmful = {}, false, false
    for word in string.gfind(strupper(filter or ""), "[^|%s]+") do
      if word == "HELPFUL" or word == "!HARMFUL" then helpful = true
      elseif word == "HARMFUL" or word == "!HELPFUL" then harmful = true
      else table.insert(parts, word) end
    end
    if not helpful and not harmful then helpful, harmful = true, true end
    return table.concat(parts, "|"), helpful, harmful
  end
  local function collect(unit, filter)
    local rest, helpful, harmful = rest_of(filter)
    local list = {}
    for _, polarity in ipairs({ helpful and "HELPFUL" or false, harmful and "HARMFUL" or false }) do
      if polarity then
        local f = rest == "" and polarity or polarity .. "|" .. rest
        for i = 1, 40 do
          local aura = api.GetAuraDataByIndex(unit, i, f)
          if not aura then break end
          table.insert(list, aura)
        end
      end
    end
    return list
  end
  local function own(a) return a.sourceUnit == "player" end
  local function lead(a, b)
    if own(a) ~= own(b) then return own(a) and -1 or 1 end
    if (a.canApplyAura and true) ~= (b.canApplyAura and true) then return a.canApplyAura and -1 or 1 end
    return 0
  end
  local function expiration(a, b)
    local ea, eb = (a.expirationTime or 0) > 0, (b.expirationTime or 0) > 0
    if ea ~= eb then return ea and -1 or 1 end
    if not ea or a.expirationTime == b.expirationTime then return 0 end
    return a.expirationTime < b.expirationTime and -1 or 1
  end
  local function names(a, b)
    local na, nb = a.name, b.name
    if not na or not nb then return na and -1 or nb and 1 or 0 end
    local la, lb = strlower(na), strlower(nb)
    if la ~= lb then return la < lb and -1 or 1 end
    if na == nb then return 0 end
    return na < nb and -1 or 1
  end
  local rules = {
    [1] = lead,
    [2] = function(a, b)
      if own(a) ~= own(b) then return own(a) and 1 or -1 end
      return -expiration(a, b)
    end,
    [3] = function(a, b) local c = lead(a, b); if c ~= 0 then return c end return expiration(a, b) end,
    [4] = expiration,
    [5] = function(a, b) local c = lead(a, b); if c ~= 0 then return c end return names(a, b) end,
    [6] = names,
  }
  local function listed(usage, unit, filter, maxCount, rule, direction)
    local function enum(v, count)
      if v == nil then return 0 end
      if type(v) ~= "number" or v < 0 or v >= count then error(usage, 0) end
      return math.floor(v)
    end
    rule, direction = enum(rule, 7), enum(direction, 2)
    if type(unit) ~= "string" then return {} end
    local list = collect(unit, filter)
    local compare = rules[rule]
    if compare then
      for i, a in ipairs(list) do a.__order = i end
      table.sort(list, function(a, b)
        local c = compare(a, b)
        if c ~= 0 then return c < 0 end
        local ia, ib = a.auraInstanceID or 0, b.auraInstanceID or 0
        if ia ~= ib then return ia < ib end
        return a.__order < b.__order
      end)
      for _, a in ipairs(list) do a.__order = nil end
    end
    if direction == 1 then
      local n = table.getn(list)
      for i = 1, math.floor(n / 2) do list[i], list[n + 1 - i] = list[n + 1 - i], list[i] end
    end
    if type(maxCount) == "number" then
      for i = table.getn(list), math.max(math.floor(maxCount), 0) + 1, -1 do table.remove(list, i) end
    end
    return list
  end
  function api.GetUnitAuras(unit, filter, maxCount, rule, direction)
    return listed("Usage: local auras = C_UnitAuras.GetUnitAuras(unit, filter [, maxCount, sortRule, sortDirection])",
      unit, filter, maxCount, rule, direction)
  end
  function api.GetUnitAuraInstanceIDs(unit, filter, maxCount, rule, direction)
    local ids = {}
    for _, aura in ipairs(listed("Usage: local auraInstanceIDs = C_UnitAuras.GetUnitAuraInstanceIDs(unit, filter [, maxCount, sortRule, sortDirection])",
      unit, filter, maxCount, rule, direction)) do
      if aura.auraInstanceID then table.insert(ids, aura.auraInstanceID) end
    end
    return ids
  end
  function api.GetUnitAuraBySpellID(unit, spellID)
    if type(unit) ~= "string" or type(spellID) ~= "number" or spellID <= 0 then return nil end
    for _, aura in ipairs(collect(unit, "")) do
      if aura.spellId == spellID then return aura end
    end
  end
  function api.GetPlayerAuraBySpellID(spellID) return api.GetUnitAuraBySpellID("player", spellID) end
  function api.GetBuffDataByIndex(unit, index, filter)
    local rest = rest_of(filter)
    return api.GetAuraDataByIndex(unit, index, rest == "" and "HELPFUL" or "HELPFUL|" .. rest)
  end
  function api.GetDebuffDataByIndex(unit, index, filter)
    local rest = rest_of(filter)
    return api.GetAuraDataByIndex(unit, index, rest == "" and "HARMFUL" or "HARMFUL|" .. rest)
  end
end

-- ClassicAPI's `C_DamageMeter` (`damagemeter/`) keeps combat sessions for its meter window
-- (`ClassicAPI_DamageMeter`).
-- Deviation: this client keeps no sessions yet (FINAL.md E6), so the meter reads as unavailable,
-- with the reason the options page shows under its checkboxes; the DLL answers `true, ""`.
C_DamageMeter = C_DamageMeter or {}
function C_DamageMeter.IsDamageMeterAvailable()
  return false, "The damage meter is not available in this client yet."
end

-- ClassicAPI's trailing `buf` (v1.24, lua/PushOutTable): a getter given a table writes its answer
-- into it and returns it, making no new table; with no answer it returns nil and leaves the table
-- as it was. A record keeps its other keys, except that an AuraData's optional fields absent from
-- the answer are set to nil; a list writes its entries, and sets those after its last to nil.
-- `GetUnitAuras` refills an entry that is already a table as a record (aura/Api.cpp); the
-- nameplate lists put each frame or GUID in its place (nameplate/Info.cpp).
-- Deviation: the answer is still built as a new table and copied in, so the call makes the
-- garbage the C getters avoid; what the caller sees is the same.
local auraOptional = { "sourceUnit", "sourceGUID", "auraInstanceID" }
local function fillRecord(buf, answer, optional)
  if answer == nil then return nil end
  for key, value in pairs(answer) do buf[key] = value end
  if optional then
    for _, key in ipairs(optional) do
      if answer[key] == nil then buf[key] = nil end
    end
  end
  return buf
end
local function fillList(buf, answer, optional, refill)
  if answer == nil then return nil end
  local n = table.getn(answer)
  for i = 1, n do
    if refill and type(buf[i]) == "table" and type(answer[i]) == "table" then
      fillRecord(buf[i], answer[i], optional)
    else
      buf[i] = answer[i]
    end
  end
  local i = n + 1
  while buf[i] ~= nil do
    buf[i] = nil
    i = i + 1
  end
  return buf
end
local function takesBuf(namespace, name, at, fill, optional, refill)
  local api = getglobal(namespace)
  local getter = api and api[name]
  if type(getter) ~= "function" then return end
  api[name] = function(...)
    local buf = arg[at]
    if type(buf) ~= "table" then return getter(unpack(arg, 1, arg.n)) end
    return fill(buf, (getter(unpack(arg, 1, at - 1))), optional, refill)
  end
end
for _, row in ipairs({
  { "C_UnitAuras", "GetAuraDataByIndex", 4 }, { "C_UnitAuras", "GetBuffDataByIndex", 4 },
  { "C_UnitAuras", "GetDebuffDataByIndex", 4 }, { "C_UnitAuras", "GetAuraDataBySlot", 3 },
  { "C_UnitAuras", "GetAuraDataByAuraInstanceID", 3 }, { "C_UnitAuras", "GetUnitAuraBySpellID", 3 },
  { "C_UnitAuras", "GetPlayerAuraBySpellID", 2 }, { "C_UnitAuras", "GetAuraDataBySpellName", 4 },
}) do takesBuf(row[1], row[2], row[3], fillRecord, auraOptional) end
takesBuf("C_UnitAuras", "GetUnitAuras", 6, fillList, auraOptional, true)
takesBuf("C_UnitAuras", "GetUnitAuraInstanceIDs", 6, fillList)
takesBuf("C_Spell", "GetSpellInfo", 2, fillRecord)
takesBuf("C_Spell", "GetSpellCooldown", 2, fillRecord)
takesBuf("C_Spell", "GetSpellLossOfControlCooldownInfo", 2, fillRecord)
takesBuf("C_SpellBook", "GetSpellBookItemLossOfControlCooldownInfo", 3, fillRecord)
takesBuf("C_ActionBar", "GetActionLossOfControlCooldownInfo", 2, fillRecord)
takesBuf("C_Container", "GetContainerItemInfo", 3, fillRecord,
  { "iconFileID", "quality", "hyperlink", "itemName" })
takesBuf("C_NamePlate", "GetNamePlates", 2, fillList)
takesBuf("C_NamePlate", "GetNamePlateGUIDs", 1, fillList)

-- ClassicAPI's `mapvalues(func, ...)` (baselib/MapValues.cpp): func's first result for each value,
-- in order, nil where it returns nothing.
function mapvalues(func, ...)
  if type(func) ~= "function" then
    error(string.format("bad argument #1 to `mapvalues' (function expected, got %s)",
      type(func) == "nil" and "no value" or type(func)), 0)
  end
  local out = {}
  for i = 1, arg.n do out[i] = (func(arg[i])) end
  return unpack(out, 1, arg.n)
end

-- ClassicAPI's `C_Minimap.GetViewRadius()` (minimap/View.cpp): the engine's own minimap radius in
-- yards, at the live zoom of the indoor or outdoor view.
C_Minimap = C_Minimap or {}
function C_Minimap.GetViewRadius() return bridge.minimap_radius() end

-- ClassicAPI's monitor queries (screen/Monitor.cpp), built from the host's monitors at each
-- call: index 1 is the primary monitor's copy, each monitor has an index from 2 on.
function GetMonitorCount() return bridge.monitor_count() end
function GetMonitorName(index) return bridge.monitor_name(index) end
function GetMonitorAspectRatio(index) return bridge.monitor_aspect_ratio(index) end
