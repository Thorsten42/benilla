-- Equipment sets on the action bar: a set on the cursor, placed, picked up, drawn and used
-- (a use fires WEAR_EQUIPMENT_SET; equipping is the UI's job). The server keeps no set button,
-- so the placements live beside the character's sets, and a slot the server fills wins.
-- Follows ClassicAPI's `equipmentset/Action.cpp`.
local bridge = ...
local api = C_EquipmentSet
-- The bar's 120 and the layer's own past them.
local BAR_SLOTS, SLOTS = 120, 360
local original = {}
for _, name in ipairs({ 'GetActionInfo', 'GetActionText', 'GetActionTexture', 'HasAction',
  'IsUsableAction', 'GetActionCooldown', 'GetActionCount', 'ActionHasRange', 'IsActionInRange',
  'IsCurrentAction', 'IsAutoRepeatAction', 'IsAttackAction', 'IsConsumableAction',
  'IsEquippedAction', 'GetCursorInfo', 'PickupAction', 'PlaceAction', 'UseAction' }) do
  original[name] = _G[name]
end

-- The slot an argument names: a number, or a string that reads as one, truncated. Nil leaves the
-- call to the engine's own function, its usage error and its bounds.
local function slotArg(value)
  if type(value) ~= 'number' and type(value) ~= 'string' then return end
  local slot = tonumber(value)
  if slot and slot >= 1 and slot < SLOTS + 1 then return math.floor(slot) end
end

-- The character's placements, `buttons[slot] = setID`. One whose set the saved file no longer has
-- goes as they are first read.
local checked
local function buttons()
  if not UnitExists('player') then return end
  local realm, name = GetRealmName(), UnitName('player')
  if not realm or not name then return end
  local equipment = BenillaPfuiDB and BenillaPfuiDB.equipment
  local data = equipment and equipment[realm .. ':' .. name]
  if not data then return end
  data.buttons = data.buttons or {}
  if checked ~= data then
    checked = data
    for slot, id in pairs(data.buttons) do
      if not bridge.setFace(id) then data.buttons[slot] = nil end
    end
  end
  return data.buttons
end
-- The set in a slot: its ID, and its name while it exists.
local function button(value)
  local slot = slotArg(value)
  local placed = slot and buttons()
  local id = placed and placed[slot]
  if not id then return end
  -- A slot the server filled, at a login or since, is the server's (`ActionButtons_h`).
  if bridge.hasServerAction(slot) then placed[slot] = nil return end
  return id, (bridge.setFace(id))
end
-- `IconPath`: the stored name or path's last part, under Interface\Icons.
local function iconPath(id)
  local name, icon = bridge.setFace(id)
  if not name then return end
  local _, _, base = string.find(icon, '([^\\/]*)$')
  return 'Interface\\Icons\\' .. base
end
local function changed(slot) bridge.event('ACTIONBAR_SLOT_CHANGED', slot) end

-- `Pickup`: a set that is gone leaves the cursor as it is.
local function pickup(id)
  local path = iconPath(id)
  if path then bridge.setCursor(id, path) end
end
-- `Pickup_h`, with nothing on the cursor the engine would place: the set goes to the cursor, if
-- it still exists, then the slot is cleared.
local function lift(slot)
  local id = button(slot)
  if not id then return original.PickupAction(slot) end
  pickup(id)
  buttons()[slot] = nil
  changed(slot)
end
-- `PlaceSet`: a set that is gone, or the one the slot already has, only leaves the cursor; else
-- what the slot held is picked up and the set takes its place.
local function placeSet(slot, held)
  local takes = bridge.setFace(held) and button(slot) ~= held
  bridge.setCursor(nil)
  if not takes then return end
  lift(slot)
  buttons()[slot] = held
  changed(slot)
end
-- `Place_h`: the engine's own place, which knows no set. The set it wrote over goes to the cursor.
local function place(slot)
  local displaced = button(slot)
  original.PlaceAction(slot)
  if not displaced or not bridge.hasServerAction(slot) then return end
  buttons()[slot] = nil
  if not bridge.hasCursor() then pickup(displaced) end
end

function api.PickupEquipmentSet(id)
  if type(id) ~= 'number' and type(id) ~= 'string' or not tonumber(id) then
    error('Usage: C_EquipmentSet.PickupEquipmentSet(setID)', 0)
  end
  id = tonumber(id)
  if id >= 1 then pickup(math.floor(id)) end
end
function PlaceAction(slot)
  local at = slotArg(slot)
  if not at then return original.PlaceAction(slot) end
  local held = bridge.heldSet()
  if held then placeSet(at, held) else place(at) end
end
function PickupAction(slot)
  local at = slotArg(slot)
  if not at then return original.PickupAction(slot) end
  local held = bridge.heldSet()
  if held then placeSet(at, held)
  elseif bridge.wouldPlace() then place(at)
  else lift(at) end
end
function UseAction(slot, ...)
  local at = slotArg(slot)
  if at and bridge.flag(arg.n, arg[1], false) then
    local held = bridge.heldSet()
    if held then placeSet(at, held) return end
    if bridge.wouldPlace() then place(at) return end
  end
  local id, name = button(slot)
  if not id then return original.UseAction(slot, unpack(arg, 1, arg.n)) end
  if name then bridge.event('WEAR_EQUIPMENT_SET', id) end
end

function GetCursorInfo()
  -- `PushEquipmentSetCursor`: nothing once the held set is gone.
  local id = bridge.heldSet()
  if not id then return original.GetCursorInfo() end
  local name = bridge.setFace(id)
  if name then return 'equipmentset', name end
end
function GetActionInfo(slot)
  local id, name = button(slot)
  if not id then return original.GetActionInfo(slot) end
  if name then return 'equipmentset', name end
end
function GetActionText(slot)
  local id, name = button(slot)
  if id then return name end
  return original.GetActionText(slot)
end
function GetActionTexture(slot)
  local id = button(slot)
  if id then return iconPath(id) end
  return original.GetActionTexture(slot)
end
function HasAction(slot)
  if button(slot) then return 1 end
  return original.HasAction(slot)
end
function IsUsableAction(slot)
  local id = button(slot)
  if not id then return original.IsUsableAction(slot) end
  return bridge.setUsable(id) and 1 or nil, nil
end
function GetActionCooldown(slot)
  if button(slot) then return 0, 0, 1 end
  return original.GetActionCooldown(slot)
end
function GetActionCount(slot)
  if button(slot) then return 0 end
  return original.GetActionCount(slot)
end
for _, name in ipairs({ 'ActionHasRange', 'IsActionInRange', 'IsCurrentAction',
  'IsAutoRepeatAction', 'IsAttackAction', 'IsConsumableAction', 'IsEquippedAction' }) do
  local query, stock = name, original[name]
  _G[query] = function(slot, ...)
    if button(slot) then return nil end
    return stock(slot, unpack(arg, 1, arg.n))
  end
end

-- `ShowEquipmentSet` (`tooltip/SetAction.cpp`): the answer asks for a refresh while the pointer
-- rests, as the counts move.
local stockTooltip = bridge.tooltips.SetAction
function bridge.tooltips:SetAction(slot)
  local id, name = button(slot)
  if not id then return stockTooltip(self, slot) end
  if not name then return nil end
  self:SetEquipmentSet(name)
  return 1
end

-- The layer's own slots that hold a set, added to `list` (nil for none).
function bridge.extraSets(list)
  for slot in pairs(buttons() or {}) do
    if slot > BAR_SLOTS then
      list = list or {}
      table.insert(list, slot)
    end
  end
  return list
end
-- `Repaint`: a set saved or renamed redraws its own buttons.
function bridge.repaintSet(id)
  local placed = buttons()
  if not placed then return end
  for slot = 1, SLOTS do if placed[slot] == id then changed(slot) end end
end
-- `ClearButtons`: a deleted set's slots are emptied, each with its event.
function bridge.clearSetButtons(id)
  local placed = buttons()
  if not placed then return end
  for slot = 1, SLOTS do
    if placed[slot] == id then
      placed[slot] = nil
      changed(slot)
    end
  end
end
