-- The newer clients' reads of an action slot under `C_ActionBar`, for slots 1 to 360: the bar's own
-- 120 and the layer's past them, which the globals below answer alike. A macro that shows an item
-- (`#showtooltip`, `#show`) answers that item's cooldown, count and consumable test. A slot that is no
-- number raises the usage; one outside 1 to 360 answers nothing, or false for the two dispositions.
-- Follows ClassicAPI's `action/BarReads.cpp` and `action/ExtendedApi.cpp`.
-- Deviation: the 1.12 globals (`HasAction`, `GetActionCooldown` and their kin) answer slots 121 to 360
-- too, where ClassicAPI's keep to 1 to 120, because the host holds every slot in one store.
local slots = ...
local api = C_ActionBar
local LAST_SLOT = 360

local read = {}
for _, name in ipairs({ "HasAction", "GetActionTexture", "GetActionInfo", "GetActionCooldown",
  "GetActionCount", "GetActionText", "IsUsableAction", "IsActionInRange", "ActionHasRange",
  "IsCurrentAction", "IsAutoRepeatAction", "IsAttackAction", "IsEquippedAction",
  "IsConsumableAction" }) do
  read[name] = _G[name]
end
local createDuration = C_DurationUtil.CreateDuration
local slotSpell, stackable = api.GetSpell, slots.stackable
local castCount, usesReagents = C_Spell.GetSpellCastCount, C_Spell.IsConsumableSpell
local isHarmful, isHelpful = C_Spell.IsSpellHarmful, C_Spell.IsSpellHelpful

-- The slot an argument names, cut toward zero; nil outside the slots.
local function slotArg(value, usage)
  local slot = tonumber(value)
  if slot == nil then error("Usage: " .. usage, 0) end
  slot = slot < 0 and math.ceil(slot) or math.floor(slot)
  if slot >= 1 and slot <= LAST_SLOT then return slot end
end
local function truth(value) return value and true or false end

-- `Slot::SpellFor`: the slot's spell, 0 for none, whether a macro's is the pet's, and what the slot
-- holds.
local function spellOf(slot)
  local kind, id = read.GetActionInfo(slot)
  local pet
  if kind == "macro" then _, _, pet = slots.binding(id) end
  return slotSpell(slot), truth(pet), kind
end
-- `ReagentSpell`: the player's spell of a slot with no item behind it.
local function reagentSpell(slot)
  if slots.slot_item(slot) then return 0 end
  local spell, pet = spellOf(slot)
  return pet and 0 or spell
end
local function useCount(slot)
  if slots.slot_item(slot) then return read.GetActionCount(slot) or 0 end
  return castCount(reagentSpell(slot))
end
local function consumable(slot)
  if slots.slot_item(slot) then return truth(read.IsConsumableAction(slot)) end
  return truth(usesReagents(reagentSpell(slot)))
end

function api.HasAction(slot)
  slot = slotArg(slot, "C_ActionBar.HasAction(actionID)")
  if slot then return truth(read.HasAction(slot)) end
end
function api.GetActionTexture(slot)
  slot = slotArg(slot, "C_ActionBar.GetActionTexture(actionID)")
  if slot then return (read.GetActionTexture(slot)) end
end

-- A `SpellCooldownInfo`; an item's has no category, no global flag and no time left.
local function cooldownOf(slot)
  local start, duration, enable = read.GetActionCooldown(slot)
  local spell, pet = spellOf(slot)
  if slots.slot_item(slot) then spell = 0 end
  return slots.cooldown_info(start or 0, duration or 0, enable ~= nil and enable ~= 0, spell, pet)
end
function api.GetActionCooldown(slot)
  slot = slotArg(slot, "local cooldownInfo = C_ActionBar.GetActionCooldown(actionID)")
  if slot then return cooldownOf(slot) end
end
function api.GetActionCooldownDuration(slot, ignoreGCD)
  slot = slotArg(slot,
    "local duration = C_ActionBar.GetActionCooldownDuration(actionID [, ignoreGCD])")
  if not slot then return end
  local info, span = cooldownOf(slot), createDuration()
  if info.isActive and not (ignoreGCD and info.isOnGCD) then
    span:SetTimeFromStart(info.startTime, info.duration)
  else
    span:SetTimeFromStart(0, 0)
  end
  return span
end
-- No action has charges.
function api.GetActionCharges(slot)
  slot = slotArg(slot, "local chargeInfo = C_ActionBar.GetActionCharges(actionID)")
  if not slot then return end
  return { currentCharges = 0, maxCharges = 0, cooldownStartTime = 0, cooldownDuration = 0,
    chargeModRate = 1, isActive = false }
end

function api.IsUsableAction(slot)
  slot = slotArg(slot,
    "local isUsable, isLackingResources = C_ActionBar.IsUsableAction(actionID)")
  if not slot then return end
  local usable, noMana = read.IsUsableAction(slot)
  return truth(usable), truth(noMana)
end
-- A given unit takes the place of the macro's and of the target; nil without an answer.
function api.IsActionInRange(slot, target)
  slot = slotArg(slot, "local isInRange = C_ActionBar.IsActionInRange(actionID [, target])")
  if not slot then return end
  if type(target) == "string" or type(target) == "number" then
    local spell, pet = spellOf(slot)
    local named, inRange = slots.range_against(spell, pet, tostring(target))
    if named then return inRange end
  end
  local inRange = read.IsActionInRange(slot)
  if inRange == nil then return nil end
  return inRange == 1
end
function api.HasRangeRequirements(slot)
  slot = slotArg(slot, "local hasRangeRequirements = C_ActionBar.HasRangeRequirements(actionID)")
  if slot then return truth(read.ActionHasRange(slot)) end
end

-- A macro's or an equipment set's name; nothing for any other action.
function api.GetActionText(slot)
  slot = slotArg(slot, "local text = C_ActionBar.GetActionText(actionID)")
  local text = slot and read.GetActionText(slot)
  if text then return text end
end
function api.GetActionUseCount(slot)
  slot = slotArg(slot, "local count = C_ActionBar.GetActionUseCount(actionID)")
  if slot then return useCount(slot) end
end
function api.GetActionDisplayCount(slot, limit, replacement)
  local usage = "local displayCount = C_ActionBar.GetActionDisplayCount(actionID [, "
    .. "maxDisplayCount, replacementString])"
  slot = slotArg(slot, usage)
  limit, replacement = slots.display_limit(limit, replacement, usage)
  if not slot then return end
  local count = useCount(slot)
  if not consumable(slot) and not stackable(slot) and (slots.slot_item(slot) or count < 1) then
    return ""
  end
  return count > limit and replacement or string.format("%d", count)
end

for name, answer in pairs({ IsCurrentAction = "isCurrentAction",
  IsAutoRepeatAction = "isAutoRepeatAction", IsAttackAction = "isAttackAction",
  IsEquippedAction = "isEquippedAction" }) do
  local test = read[name]
  local usage = "local " .. answer .. " = C_ActionBar." .. name .. "(actionID)"
  api[name] = function(slot)
    slot = slotArg(slot, usage)
    if slot then return truth(test(slot)) end
  end
end
function api.IsConsumableAction(slot)
  slot = slotArg(slot, "local isConsumableAction = C_ActionBar.IsConsumableAction(actionID)")
  if slot then return consumable(slot) end
end
function api.IsItemAction(slot)
  slot = slotArg(slot, "local isItemAction = C_ActionBar.IsItemAction(actionID)")
  if slot then return read.GetActionInfo(slot) == "item" end
end

-- `Classified`: a spell or an item, and as harmful the attack or a ranged repeat too, by its spell:
-- harmful before helpful, else neutral, which counts where asked for.
local function classified(slot, useNeutral, harmful)
  if not slot then return false end
  local spell, _, kind = spellOf(slot)
  if kind ~= "spell" and kind ~= "item"
    and not (harmful and (read.IsAttackAction(slot) or slots.ranged_repeat(spell))) then
    return false
  end
  if isHarmful(spell) then return harmful end
  if isHelpful(spell) then return not harmful end
  return truth(useNeutral)
end
function api.IsHelpfulAction(slot, useNeutral)
  slot = slotArg(slot, "local isHelpful = C_ActionBar.IsHelpfulAction(actionID, useNeutral)")
  return classified(slot, useNeutral, false)
end
function api.IsHarmfulAction(slot, useNeutral)
  slot = slotArg(slot, "local isHarmful = C_ActionBar.IsHarmfulAction(actionID, useNeutral)")
  return classified(slot, useNeutral, true)
end
