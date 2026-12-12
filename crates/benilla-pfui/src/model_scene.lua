-- ClassicAPI 1.23's ModelScene frame type and C_MountJournal, as far as this client serves them.
--
-- The ModelScene intrinsic is a frame (lib.rs INTRINSICS) whose scene keeps its flags and draws
-- nothing: actors and cameras come from C_ModelInfo's scene data, which this client does not
-- have, so ModelSceneMixin:SetFromModelSceneID and TransitionToModelSceneID return before they
-- create any, and the dressing room's mount mode, its one user, never opens (see
-- GetMountInfoExtraByID). The frame, its control frame and its scripts work as they do.
-- Follows ClassicAPI's `mount/Journal.cpp` (the scene's `model/Scene.cpp` is FINAL.md's D phase).
BenillaModelSceneMixin = {}
-- A ClassicAPI client has the type itself; here the frame is built as a Frame.
function BenillaModelSceneMixin:GetObjectType()
  return "ModelScene"
end
function BenillaModelSceneMixin:IsObjectType(kind)
  if kind == "ModelScene" then return true end
  return getmetatable(self).__index.IsObjectType(self, kind)
end
function BenillaModelSceneMixin:SetAllowOverlappedModels(allow)
  self.benillaAllowOverlappedModels = allow and true or false
end
function BenillaModelSceneMixin:GetAllowOverlappedModels()
  return self.benillaAllowOverlappedModels or false
end

-- ClassicAPI's C_MountJournal (mount/Journal.cpp): 1.12 has no Mount table, so a mount's ID is
-- its spell ID, and a spell is a mount when one of its effects applies SPELL_AURA_MOUNTED (78),
-- read from Spell.dbc whether known or not. The spell argument is an ID, a "spell:" link or a
-- spellbook name. An item is a mount when its use spell is one; on Turtle every mount item
-- teaches through 46499, which is not, so only the spell resolves.
-- Follows ClassicAPI's `mount/Journal.cpp`.
local SPELL_AURA_MOUNTED = 78
-- Retail Mount rows whose type or scene differs from the defaults (230, scene 4).
local retailRows = {
  [25863] = { 230, 44 }, [25953] = { 241, 44 }, [26054] = { 241, 44 }, [26055] = { 241, 44 },
  [26056] = { 241, 44 }, [26655] = { 230, 44 }, [30174] = { 231, 4 },
}
local function mountSpell(spell)
  if type(spell) ~= "number" and type(spell) ~= "string" then return nil end
  local info = C_Spell.GetSpellInfo(spell)
  local id = info and info.spellID
  local effects = id and C_Spell.GetSpellEffectInfo(id)
  if not effects then return nil end
  for _, effect in ipairs(effects) do
    if effect.auraName == SPELL_AURA_MOUNTED then return id end
  end
  return nil
end
local function int32(value, usage)
  local n = tonumber(value)
  if not n or n ~= n or n < -2147483648 or n > 2147483647 then error(usage, 0) end
  if n >= 0 then return math.floor(n) end
  return math.ceil(n)
end
C_MountJournal = C_MountJournal or {}
function C_MountJournal.GetMountFromSpell(spell)
  return mountSpell(spell)
end
-- An item not cached yet is not a mount until it is; the call starts its load.
function C_MountJournal.GetMountFromItem(itemID)
  local id = int32(itemID, "Usage: local mountID = C_MountJournal.GetMountFromItem(itemID)")
  if id <= 0 then return nil end
  local _, spellID = C_Item.GetItemSpell(id)
  return spellID and mountSpell(spellID) or nil
end
-- `MountDisplayID`: the display of the creature the mount aura names, from the creature cache; an
-- uncached creature starts its load (CREATURE_DATA_LOAD_RESULT) and reads nil, as does display 0.
local function mountDisplay(id)
  local creature
  for _, effect in ipairs(C_Spell.GetSpellEffectInfo(id) or {}) do
    if effect.auraName == SPELL_AURA_MOUNTED then creature = effect.miscValue break end
  end
  if not creature or creature <= 0 or not C_CreatureInfo then return nil end
  local info = C_CreatureInfo.GetCreatureInfoByID(creature)
  if not info then
    C_CreatureInfo.RequestLoadCreatureByID(creature)
    return nil
  end
  if info.displayID == 0 then return nil end
  return info.displayID
end
function C_MountJournal.GetMountInfoExtraByID(mountID)
  local id = int32(mountID, "Usage: local creatureDisplayInfoID, description, source, isSelfMount, "
    .. "mountTypeID, uiModelSceneID, animID, spellVisualKitID, disablePlayerMountPreview = "
    .. "C_MountJournal.GetMountInfoExtraByID(mountID)")
  if id <= 0 or not mountSpell(id) then return end
  local row = retailRows[id]
  return mountDisplay(id), C_Spell.GetSpellDescription(id) or "", "", false, row and row[1] or 230,
    row and row[2] or 4, 91, 0
end
