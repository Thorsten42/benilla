-- Equipment sets on the action bar: a set on the cursor, placed, picked up, drawn and used
-- (a use fires WEAR_EQUIPMENT_SET; equipping is the UI's job). The server keeps no set button,
-- so the placements live beside the character's sets, and a slot the server fills wins.
-- Follows ClassicAPI's `equipmentset/Action.cpp`.
local bridge = ...
local api = C_EquipmentSet
local original = {}
for _,name in ipairs({'GetActionInfo','GetActionText','GetActionTexture','HasAction',
  'IsUsableAction','GetActionCooldown','GetActionCount','ActionHasRange','IsActionInRange',
  'IsCurrentAction','IsAutoRepeatAction','IsAttackAction','IsConsumableAction','IsEquippedAction',
  'GetCursorInfo','PickupAction','PlaceAction','UseAction'}) do original[name]=_G[name] end

local function buttons()
  if not UnitExists('player') then return end
  local realm,name=GetRealmName(),UnitName('player')
  if not realm or not name then return end
  local equipment = BenillaPfuiDB and BenillaPfuiDB.equipment
  local data = equipment and equipment[realm..':'..name]
  if not data then return end
  data.buttons = data.buttons or {}
  return data.buttons
end
local function valid(slot)
  return type(slot)=='number' and slot>=1 and slot<=120 and slot==math.floor(slot)
end
local function button(slot)
  slot=tonumber(slot)
  if not valid(slot) then return end
  local bindings=buttons()
  local id=bindings and bindings[slot]
  if not id then return end
  local name=api.GetEquipmentSetInfo(id)
  -- A later server login can replace a slot from another client. Its real action takes priority.
  if not name or bridge.hasServerAction(slot) then bindings[slot]=nil; return end
  return id,name
end
-- `IconPath`: the stored name or path's last part, under Interface\Icons.
local function icon(id)
  local _,path=api.GetEquipmentSetInfo(id)
  if not path then return end
  local _,_,base=string.find(path,'([^\\/]*)$')
  return 'Interface\\Icons\\'..base
end
local function changed(slot) bridge.event('ACTIONBAR_SLOT_CHANGED',slot) end
function api.PickupEquipmentSet(id)
  if type(id)~='number' and not (type(id)=='string' and tonumber(id)) then
    error('Usage: C_EquipmentSet.PickupEquipmentSet(setID)',0)
  end
  id=math.floor(tonumber(id))
  if id<1 or not api.GetEquipmentSetInfo(id) then return end
  bridge.setCursor(id,icon(id))
end
function GetCursorInfo()
  -- `PushEquipmentSetCursor`: nothing once the held set is gone.
  local id=bridge.heldSet()
  if id then
    local name=api.GetEquipmentSetInfo(id)
    if name then return 'equipmentset',name end
    return
  end
  return original.GetCursorInfo()
end
function GetActionInfo(slot)
  local id,name=button(slot)
  if id then return 'equipmentset',name end
  return original.GetActionInfo(slot)
end
function GetActionText(slot)
  local id,name=button(slot)
  if id then return name end
  return original.GetActionText(slot)
end
function GetActionTexture(slot)
  local id=button(slot)
  if id then return icon(id) end
  return original.GetActionTexture(slot)
end
function HasAction(slot)
  if button(slot) then return 1 end
  return original.HasAction(slot)
end
function IsUsableAction(slot)
  local id=button(slot)
  if id then
    if bridge.setUsable(id) then return 1,nil end
    return nil,nil
  end
  return original.IsUsableAction(slot)
end
function GetActionCooldown(slot)
  if button(slot) then return 0,0,1 end
  return original.GetActionCooldown(slot)
end
function GetActionCount(slot)
  if button(slot) then return 0 end
  return original.GetActionCount(slot)
end
for _,name in ipairs({'ActionHasRange','IsActionInRange','IsCurrentAction','IsAutoRepeatAction',
  'IsAttackAction','IsConsumableAction','IsEquippedAction'}) do
  local query,stock=name,original[name]
  _G[query]=function(slot,...)
    if button(slot) then return nil end
    return stock(slot,unpack(arg,1,arg.n))
  end
end
function PlaceAction(slot)
  slot=tonumber(slot)
  if not valid(slot) then return false end
  local held=bridge.heldSet()
  local displaced=button(slot)
  if held then
    local bindings=buttons()
    -- `PlaceSet`: a set deleted while held only leaves the cursor.
    if not bindings or not api.GetEquipmentSetInfo(held) then ClearCursor(); return false end
    -- Remove a real server action through its existing clear queue, retaining it on the cursor.
    bridge.displaceServerAction(slot)
    bindings[slot]=held
    if displaced then api.PickupEquipmentSet(displaced) end
    changed(slot)
    return true
  elseif displaced and bridge.hasCursor() then
    -- Let the stock filters reject passive spells and non-placeable items without losing the set.
    -- The stock verb answers nothing, as in 1.12; the slot says whether it took the payload.
    original.PlaceAction(slot)
    local placed=bridge.hasServerAction(slot)
    if placed then
      buttons()[slot]=nil
      api.PickupEquipmentSet(displaced)
      changed(slot)
    end
    return placed
  end
  return original.PlaceAction(slot)
end
function PickupAction(slot)
  slot=tonumber(slot)
  if not valid(slot) then return false end
  if bridge.hasCursor() then return PlaceAction(slot) end
  local id=button(slot)
  if id then
    buttons()[slot]=nil
    api.PickupEquipmentSet(id)
    changed(slot)
    return true
  end
  return original.PickupAction(slot)
end
function UseAction(slot,checkCursor,onSelf)
  if bridge.hasCursor() and checkCursor and checkCursor~=0 then return PlaceAction(slot) end
  local id=button(slot)
  if id then bridge.event('WEAR_EQUIPMENT_SET',id); return end
  return original.UseAction(slot,checkCursor,onSelf)
end
local stockTooltip=bridge.tooltips.SetAction
function bridge.tooltips:SetAction(slot)
  local id,name=button(slot)
  if id then self:SetEquipmentSet(name); return end
  return stockTooltip(self,slot)
end
-- `Repaint` and `ClearButtons`: a change redraws the set's buttons, a deleted set's go.
local events=CreateFrame('Frame')
events:RegisterEvent('EQUIPMENT_SETS_CHANGED')
events:SetScript('OnEvent',function()
  local bindings=buttons()
  if not bindings then return end
  for slot,setID in pairs(bindings) do
    if not api.GetEquipmentSetInfo(setID) then bindings[slot]=nil end
    changed(slot)
  end
end)
