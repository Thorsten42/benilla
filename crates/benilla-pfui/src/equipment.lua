-- C_EquipmentSet, GameTooltip:SetEquipmentSet and GetInventoryItemsForSlot. A set names its
-- items by GUID, kept as "0x..." strings (a Lua number cannot hold 64 bits): `false` marks an
-- ignored slot, nil an empty one, and `details[slot].id` the item ID saved beside the GUID.
-- Follows ClassicAPI's `equipmentset/Api.cpp`, `equipmentset/Data.cpp`,
-- `equipmentset/Locations.cpp`, `equipmentset/Pending.cpp`, `equipmentset/Tooltip.cpp`,
-- `equipmentset/Text.cpp` and `item/InventoryItemsForSlot.cpp`.
local bridge = ...
local api, ignored, owner = {}, {}, nil
C_EquipmentSet = api
local SLOTS, EQUIPPED = 19, -100
local LOC_PLAYER, LOC_BAGS, LOC_BANK = 1048576, 2097152, 4194304

-- Deviation: the sets live in the saved variable BenillaPfuiDB, keyed by realm and character,
-- where the DLL writes one WTF file per character; the layer has no file writer of its own.
local function storage()
  if not UnitExists('player') then return end
  local realm, name = GetRealmName(), UnitName('player')
  if not realm or not name then return end
  local key = realm .. ':' .. name
  -- `Data::EnsureLoaded`: the ignored slots belong to the character they were set on.
  if owner ~= key then owner, ignored = key, {} end
  BenillaPfuiDB = BenillaPfuiDB or {}
  BenillaPfuiDB.equipment = BenillaPfuiDB.equipment or {}
  local data = BenillaPfuiDB.equipment[key]
  if not data then
    data = { sets = {} }
    BenillaPfuiDB.equipment[key] = data
  end
  return data
end
local function get(id)
  local data = storage()
  if not data or not id then return end
  for index, set in ipairs(data.sets) do if set.id == id then return set, index, data end end
end
local function byName(name)
  local data = storage()
  if not data or not name then return end
  for _, set in ipairs(data.sets) do if set.name == name then return set end end
end
local function changed() bridge.event('EQUIPMENT_SETS_CHANGED') end

-- The argument readers: `ArgSetID` (a number of at least 1, else 0), `ArgInt` (truncated) and
-- `ArgString` (a string or number, cut at a NUL as a C string is).
local function number(v)
  if type(v) == 'number' then return v end
  if type(v) == 'string' then return tonumber(v) end
end
local function trunc(n) if n < 0 then return math.ceil(n) end return math.floor(n) end
local function setIDArg(v)
  local n = number(v)
  if not n or n ~= n or n < 1 then return 0 end
  return math.floor(n)
end
local function intArg(v)
  local n = number(v)
  if not n or n ~= n then return 0 end
  return trunc(n)
end
local function stringArg(v)
  if type(v) ~= 'string' and type(v) ~= 'number' then return end
  local s = tostring(v)
  local nul = string.find(s, '\0', 1, true)
  if nul then s = string.sub(s, 1, nul - 1) end
  return s
end
local function usage(text) error(text, 0) end

-- `Data::ScrubName`, 4.3.4's `ScrubString(name, dest, 32, ...)`: drops `|`, refuses a line
-- break (a real CR or LF, or `\n` / `|n` written out), malformed UTF-8 and a 32nd character.
local function validUtf8(s)
  local i, n = 1, string.len(s)
  while i <= n do
    local b, extra = string.byte(s, i), 0
    if b < 128 then extra = 0
    elseif b >= 192 and b < 224 then extra = 1
    elseif b >= 224 and b < 240 then extra = 2
    elseif b >= 240 and b < 248 then extra = 3
    else return false end
    for k = 1, extra do
      local c = string.byte(s, i + k)
      if not c or c < 128 or c >= 192 then return false end
    end
    i = i + 1 + extra
  end
  return true
end
local function nameArg(v)
  local src = stringArg(v)
  if not src then return '' end
  local out, n = {}, string.len(src)
  for i = 1, n do
    local c, nx = string.sub(src, i, i), string.sub(src, i + 1, i + 1)
    if c == '\r' or c == '\n' or ((c == '\\' or c == '|') and nx == 'n') then
      usage('Invalid string for setName')
    end
    if c ~= '|' then out[#out + 1] = c end
  end
  local name, chars = table.concat(out), 0
  for i = 1, string.len(name) do
    local b = string.byte(name, i)
    if (b < 128 or b >= 192) then
      chars = chars + 1
      if chars == 32 then usage('Invalid string for setName') end
    end
  end
  if not validUtf8(src) then usage('Invalid string for setName') end
  return name
end

-- `Data::PopulateFromEquipped`: the worn GUIDs, with each item's ID beside it.
local function rows() return bridge.snapshot() end
local function worn(snapshot)
  local result = {}
  for _, item in ipairs(snapshot) do
    if item.bag == EQUIPPED then result[item.slot] = item end
  end
  return result
end
local function capture(set)
  local now = worn(rows())
  set.items, set.details = {}, {}
  for slot = 1, SLOTS do
    if ignored[slot] then set.items[slot] = false
    elseif now[slot] then
      set.items[slot] = now[slot].guid
      set.details[slot] = { id = now[slot].itemID }
    end
  end
end

-- `Locations::FindGUID`: where a set's item can be equipped from now, as a packed location; a
-- bank position counts only with `bank`. 0 when it is nowhere.
local function index(snapshot)
  local result = {}
  for _, item in ipairs(snapshot) do result[item.guid] = item end
  return result
end
local function isBank(item) return item.bag == -1 or item.bag >= 5 and item.bag <= 10 end
local function find(found, guid, bank)
  local item = guid and found[guid]
  if not item or (isBank(item) and not bank) then return 0, nil end
  return item.location, item
end
-- `Locations::GetStatus`.
local function status(set, found, bank)
  local st = { total = 0, equipped = 0, carried = 0, missing = 0, ignored = 0, missingSlots = {} }
  for slot = 1, SLOTS do
    local guid = set.items[slot]
    if guid == false then st.ignored = st.ignored + 1
    elseif guid then
      local loc, item = find(found, guid, bank)
      if loc == 0 then
        st.missing = st.missing + 1
        st.missingSlots[st.missing] = slot
      elseif item.bag == EQUIPPED then st.equipped = st.equipped + 1
      else st.carried = st.carried + 1 end
    end
  end
  st.total = st.equipped + st.carried + st.missing
  return st
end
-- `Locations::IsEquipped`: every slot not ignored wears what the set saved, an empty one too.
local function isEquipped(set, snapshot)
  local now = worn(snapshot)
  for slot = 1, SLOTS do
    local guid = set.items[slot]
    if guid ~= false and guid ~= (now[slot] and now[slot].guid) then return false end
  end
  return true
end

-- `Data::SetsContainingItem`: the names of the sets that saved the very item in a bag slot (by
-- GUID, so a second copy does not count), in set order, one hit per set.
function bridge.setsHolding(bag, slot)
  local names, data = {}, storage()
  if not data then return names end
  local guid
  for _, item in ipairs(rows()) do
    if item.bag == bag and item.slot == slot then guid = item.guid break end
  end
  if not guid then return names end
  for _, set in ipairs(data.sets) do
    for i = 1, SLOTS do
      if set.items[i] == guid then names[#names + 1] = set.name break end
    end
  end
  return names
end

-- `Tooltip::AfterItemBuild`'s `Text::SetList` for the item a tooltip setter drew: a bag slot, or
-- the player's own inventory slot (worn, or the main bank's). Nil for none.
-- Deviation: the DLL reads the GUID every item builder stores, so an item in the trade window, the
-- mail or the auction slot names its sets too; here only the bag and inventory setters do.
function bridge.setListFor(verb, a, b)
  local bag, slot
  if verb == 'SetBagItem' then
    bag, slot = tonumber(a), tonumber(b)
  elseif verb == 'SetInventoryItem' and type(a) == 'string' and UnitIsUnit(a, 'player') then
    local id = tonumber(b)
    if id and id >= 1 and id <= SLOTS then bag, slot = EQUIPPED, id
    elseif id and id >= 40 and id <= 63 then bag, slot = -1, id - 39 end
  end
  if not bag or not slot then return end
  local names = bridge.setsHolding(bag, slot)
  if table.getn(names) == 0 then return end
  local delimiter = PLAYER_LIST_DELIMITER
  return table.concat(names, type(delimiter) == 'string' and delimiter or ', ')
end

local pending
function api.CanUseEquipmentSets() return not pending end
function api.GetNumEquipmentSets()
  local data = storage()
  return data and #data.sets or 0
end
function api.GetEquipmentSetIDs()
  local result, data = {}, storage()
  if data then for _, set in ipairs(data.sets) do result[#result + 1] = set.id end end
  return result
end
function api.GetEquipmentSetID(name)
  local set = byName(stringArg(name))
  if set then return set.id end
end
function api.GetEquipmentSetInfo(id)
  local set = get(setIDArg(id))
  if not set then return end
  local snapshot = rows()
  local st = status(set, index(snapshot), bridge.bank_open())
  return set.name, set.icon, set.id, isEquipped(set, snapshot), st.total, st.equipped,
    st.carried, st.missing, st.ignored
end
function api.GetIgnoredSlots(id)
  local set = get(setIDArg(id))
  if not set then return end
  local result = {}
  for slot = 1, SLOTS do if set.items[slot] == false then result[#result + 1] = slot end end
  return result
end
-- 0 empty, 1 ignored, the item's ID (the live item's, else the one saved), or -1.
function api.GetItemIDs(id)
  local set = get(setIDArg(id))
  if not set then return end
  local result, found = {}, index(rows())
  for slot = 1, SLOTS do
    local guid = set.items[slot]
    if guid == false then result[slot] = 1
    elseif not guid then result[slot] = 0
    else
      local item = found[guid]
      local detail = set.details and set.details[slot]
      result[slot] = item and item.itemID or detail and detail.id or -1
    end
  end
  return result
end
-- 0 empty, 1 ignored, the packed location, or -1 missing; the bank only while it is open.
function api.GetItemLocations(id)
  local set = get(setIDArg(id))
  if not set then return end
  local result, found, bank = {}, index(rows()), bridge.bank_open()
  for slot = 1, SLOTS do
    local guid = set.items[slot]
    if guid == false then result[slot] = 1
    elseif not guid then result[slot] = 0
    else
      local loc = find(found, guid, bank)
      result[slot] = loc ~= 0 and loc or -1
    end
  end
  return result
end
function api.CreateEquipmentSet(name, icon)
  local raw = stringArg(name)
  if not raw or raw == '' then usage('Usage: C_EquipmentSet.CreateEquipmentSet(name [, icon])') end
  name = nameArg(name)
  local data = storage()
  if not data or name == '' or byName(name) then return end
  -- `Data::NextAvailableID`: one past the highest ID in use.
  local id = 0
  for _, set in ipairs(data.sets) do if set.id > id then id = set.id end end
  icon = stringArg(icon)
  local set = { id = id + 1, name = name,
    icon = (icon and icon ~= '') and icon or 'INV_Misc_QuestionMark' }
  capture(set)
  data.sets[#data.sets + 1] = set
  changed()
  return set.id
end
function api.SaveEquipmentSet(id, icon)
  id = setIDArg(id)
  if id == 0 then usage('Usage: C_EquipmentSet.SaveEquipmentSet(setID [, icon])') end
  local set = get(id)
  if not set then return end
  icon = stringArg(icon)
  if icon and icon ~= '' then set.icon = icon end
  capture(set)
  changed()
end
function api.ModifyEquipmentSet(id, newName)
  id = setIDArg(id)
  local raw = stringArg(newName)
  if id == 0 or not raw or raw == '' then
    usage('Usage: C_EquipmentSet.ModifyEquipmentSet(setID, newName)')
  end
  newName = nameArg(newName)
  local set = get(id)
  if not set or newName == '' then return end
  local clash = byName(newName)
  if clash and clash.id ~= id then return end
  set.name = newName
  changed()
end
function api.DeleteEquipmentSet(id)
  id = setIDArg(id)
  if id == 0 then usage('Usage: C_EquipmentSet.DeleteEquipmentSet(setID)') end
  local set, at, data = get(id)
  if not set then return end
  table.remove(data.sets, at)
  changed()
end
function api.IgnoreSlotForSave(slot)
  slot = intArg(slot)
  if slot < 1 or slot > SLOTS then return end
  storage()
  ignored[slot] = true
  changed()
end
function api.UnignoreSlotForSave(slot)
  slot = intArg(slot)
  if slot < 1 or slot > SLOTS then return end
  storage()
  ignored[slot] = nil
  changed()
end
function api.IsSlotIgnoredForSave(slot)
  slot = intArg(slot)
  storage()
  return slot >= 1 and slot <= SLOTS and ignored[slot] == true
end
function api.ClearIgnoredSlotsForSave()
  storage()
  ignored = {}
  changed()
end
-- `Locations::ContainsLockedItems`: an item of the set, found anywhere, mid-transaction.
local function containsLocked(set, found)
  for slot = 1, SLOTS do
    local loc, item = find(found, set.items[slot], true)
    if loc ~= 0 and item.locked then return true end
  end
  return false
end
function api.EquipmentSetContainsLockedItems(id)
  local set = get(setIDArg(id))
  if not set then return end
  return containsLocked(set, index(rows()))
end

-- `Text::UIError`: the global string (its first `%s` the set's name), else the fallback.
local function uiError(key, fallback, name)
  local text = rawget(_G, key)
  if type(text) ~= 'string' then text = fallback end
  if name then
    local at = string.find(text, '%s', 1, true)
    if at then text = string.sub(text, 1, at - 1) .. name .. string.sub(text, at + 2) end
  end
  bridge.event('UI_ERROR_MESSAGE', text)
end

-- `Pending`: the swap in flight. It ends when every slot it cares about wears what it wants,
-- when the server refuses one of its moves, or when the paperdoll sits unchanged for 3 seconds.
local watch = CreateFrame('Frame')
local function wornGuids()
  local now, result = worn(rows()), {}
  for slot = 1, SLOTS do result[slot] = now[slot] and now[slot].guid or '' end
  return result
end
local function finish(success)
  local req = pending
  pending = nil
  watch:SetScript('OnUpdate', nil)
  if success then bridge.event('EQUIPMENT_SWAP_FINISHED', 1, req.id)
  else bridge.event('EQUIPMENT_SWAP_FINISHED', nil, req.id) end
  if req.bagsFull then
    uiError('ERR_EQUIPMENT_MANAGER_BAGS_FULL', 'Equipment swap failed. Inventory is full.')
  end
  bridge.event('ACTIONBAR_UPDATE_USABLE')
end
local function tick()
  local req = pending
  if not req then return end
  for _, guid in ipairs(bridge.refused()) do
    if req.moved[guid] then req.refused = true end
  end
  if req.refused then return finish(false) end
  local now, done, moved = wornGuids(), true, false
  for slot = 1, SLOTS do
    moved = moved or now[slot] ~= req.last[slot]
    done = done and (not req.cares[slot] or now[slot] == req.want[slot])
  end
  if done then return finish(not req.bagsFull) end
  if moved then
    req.last, req.deadline = now, GetTime() + 3
  elseif GetTime() >= req.deadline then
    finish(false)
  end
end
local function begin(req)
  bridge.refused()
  req.last, req.deadline = wornGuids(), GetTime() + 3
  pending = req
  watch:SetScript('OnUpdate', tick)
  bridge.event('EQUIPMENT_SWAP_PENDING', req.id)
  bridge.event('ACTIONBAR_UPDATE_USABLE')
end

-- The normal bags' empty slots, in order: a quiver or soul bag cannot hold gear.
local function freeSlots(snapshot)
  local taken, result = {}, {}
  for _, item in ipairs(snapshot) do taken[item.bag .. ':' .. item.slot] = true end
  for bag = 0, 4 do
    local family = 0
    if bag > 0 then
      local link = GetInventoryItemLink('player', ContainerIDToInventoryID(bag))
      local _, _, id = link and string.find(link, 'item:(%d+)')
      family = id and C_Item.GetItemFamily(tonumber(id)) or 0
    end
    if family == 0 then
      for slot = 1, GetContainerNumSlots(bag) or 0 do
        if not taken[bag .. ':' .. slot] then result[#result + 1] = { bag, slot } end
      end
    end
  end
  return result
end

-- 4.3.4's `UseEquipmentSet` over 1.12's per-item moves, every move decided against the state
-- before anything is sent: worn items move first, then bag and bank items, then the slots the
-- set wants empty come off into free bag space. In combat only the weapon slots swap.
function api.UseEquipmentSet(id)
  id = setIDArg(id)
  local set = get(id)
  if not set then return false end
  if pending or CursorHasItem() then
    uiError('ERR_CLIENT_LOCKED_OUT', "You can't do that right now.")
    return false
  end
  local name, want = set.name, {}
  for slot = 1, SLOTS do want[slot] = set.items[slot] end
  local req = { id = id, want = {}, cares = {}, moved = {} }
  local function noteMoved(guid) if guid and guid ~= '' then req.moved[guid] = true end end
  local snapshot = rows()
  local found, doll = index(snapshot), {}
  for slot, item in pairs(worn(snapshot)) do doll[slot] = item.guid end
  local combat, bank = UnitAffectingCombat('player'), bridge.bank_open()
  local combatWarned, missingWarned, source = false, false, {}
  for slot = 1, SLOTS do
    local guid = want[slot]
    if guid ~= false then
      if combat and (slot < 16 or slot > 18) then
        if not combatWarned and guid ~= doll[slot] then
          uiError('ERR_EQUIPMENT_MANAGER_COMBAT_SWAP_S',
            'Some items from set %s cannot be swapped because you are in combat.', name)
          combatWarned = true
        end
      else
        local skip = false
        if guid then
          local loc, item = find(found, guid, bank)
          if loc == 0 then
            if not missingWarned then
              uiError('ERR_EQUIPMENT_MANAGER_MISSING_ITEM_S',
                'One or more items from set %s were missing and could not be equipped.', name)
              missingWarned = true
            end
            skip = true
          end
          source[slot] = item
        end
        if not skip then
          req.want[slot], req.cares[slot] = guid or '', true
        end
      end
    end
  end
  local free, nextFree = freeSlots(snapshot), 1
  local function dollSlot(guid)
    for slot = 1, SLOTS do if doll[slot] == guid then return slot end end
    return 0
  end
  -- Worn to worn.
  for slot = 1, SLOTS do
    local guid, from = want[slot], source[slot]
    if req.cares[slot] and guid and from and from.bag == EQUIPPED then
      local at = dollSlot(guid)
      if at ~= 0 and at ~= slot then
        local displaced = doll[slot]
        if bridge.move(EQUIPPED, at, EQUIPPED, slot) then
          doll[slot], doll[at] = guid, displaced
          noteMoved(guid); noteMoved(displaced)
        else req.cares[slot] = false end
      end
    end
  end
  -- Bag or bank to worn; the worn item lands where the incoming one was.
  for slot = 1, SLOTS do
    local guid, from = want[slot], source[slot]
    if req.cares[slot] and guid and from and from.bag ~= EQUIPPED then
      local displaced = doll[slot]
      if bridge.move(from.bag, from.slot, EQUIPPED, slot) then
        doll[slot] = guid
        noteMoved(guid); noteMoved(displaced)
      else req.cares[slot] = false end
    end
  end
  -- Off into the bags, last, so an item displaced into such a slot comes off too.
  for slot = 1, SLOTS do
    local occupant = doll[slot]
    if req.cares[slot] and want[slot] == nil and occupant then
      local to = free[nextFree]
      if not to then
        req.bagsFull, req.cares[slot] = true, false
      else
        nextFree = nextFree + 1
        if bridge.move(EQUIPPED, slot, to[1], to[2]) then
          doll[slot] = nil
          noteMoved(occupant)
        else req.cares[slot] = false end
      end
    end
  end
  begin(req)
  return true
end

-- Used by the action buttons (`equipmentset/Action.cpp`): unusable while a swap is in flight,
-- or while an item of the set, or one it would replace, is mid-transaction.
function bridge.setUsable(id)
  if pending then return false end
  local set = get(id)
  if not set then return false end
  local snapshot = rows()
  if containsLocked(set, index(snapshot)) then return false end
  local now = worn(snapshot)
  for slot = 1, SLOTS do
    if set.items[slot] ~= false and now[slot] and now[slot].locked then return false end
  end
  return true
end

-- `GameTooltip:SetEquipmentSet(name)`: the counts, each missing item by name (the ID saved with
-- the set, named from the item cache), the rest counted; then OnTooltipSetEquipmentSet, then
-- the tooltip shows itself.
local function line(key, fallback, value)
  local pattern = rawget(_G, key)
  if type(pattern) ~= 'string' then pattern = fallback end
  local ok, text = pcall(string.format, pattern, value)
  return ok and text or pattern
end
function bridge.tooltips:SetEquipmentSet(name)
  if type(self) ~= 'table' or type(name) ~= 'string' then
    usage('Usage: GameTooltip:SetEquipmentSet("setName")')
  end
  local set = byName(name)
  if not set then return end
  local st = status(set, index(rows()), bridge.bank_open())
  self:ClearLines()
  self:AddLine(set.name, 1, 1, 1)
  self:AddLine(line('ITEMS_VARIABLE_QUANTITY', '%d items', st.total), 1, 1, 1)
  if st.equipped > 0 then self:AddLine(line('ITEMS_EQUIPPED', '%d equipped', st.equipped), 0, 1, 0) end
  if st.carried > 0 then
    self:AddLine(line('ITEMS_IN_INVENTORY', '%d in inventory', st.carried), 1, 1, 1)
  end
  if st.ignored > 0 then
    self:AddLine(line('ITEM_SLOTS_IGNORED', '%d slots ignored', st.ignored), .5, .5, .5)
  end
  local unnamed = 0
  for _, slot in ipairs(st.missingSlots) do
    local detail = set.details and set.details[slot]
    local label = detail and detail.id and C_Item.GetItemNameByID(detail.id)
    if label and label ~= '' then
      self:AddLine(line('ITEM_MISSING', 'Missing: %s', label), 1, 0, 0)
    else unnamed = unnamed + 1 end
  end
  if unnamed > 0 then
    self:AddLine(line('CLASSICAPI_EQUIPMENTSET_MISSING', '%d missing', unnamed), 1, 0, 0)
  end
  bridge.fire_equipment_set(self)
  self:Show()
end

-- The inventory types each paperdoll slot takes (`kSlotMaskByInvType`): two-handers and the
-- literal hand types stay in their hand, relics equip in the ranged slot.
local accepts = {
  [1] = { INVTYPE_HEAD = true }, [2] = { INVTYPE_NECK = true }, [3] = { INVTYPE_SHOULDER = true },
  [4] = { INVTYPE_BODY = true }, [5] = { INVTYPE_CHEST = true, INVTYPE_ROBE = true },
  [6] = { INVTYPE_WAIST = true }, [7] = { INVTYPE_LEGS = true }, [8] = { INVTYPE_FEET = true },
  [9] = { INVTYPE_WRIST = true }, [10] = { INVTYPE_HAND = true },
  [11] = { INVTYPE_FINGER = true }, [12] = { INVTYPE_FINGER = true },
  [13] = { INVTYPE_TRINKET = true }, [14] = { INVTYPE_TRINKET = true },
  [15] = { INVTYPE_CLOAK = true },
  [16] = { INVTYPE_WEAPON = true, INVTYPE_2HWEAPON = true, INVTYPE_WEAPONMAINHAND = true },
  [17] = { INVTYPE_WEAPON = true, INVTYPE_SHIELD = true, INVTYPE_WEAPONOFFHAND = true,
    INVTYPE_HOLDABLE = true },
  [18] = { INVTYPE_RANGED = true, INVTYPE_THROWN = true, INVTYPE_RANGEDRIGHT = true,
    INVTYPE_RELIC = true },
  [19] = { INVTYPE_TABARD = true },
}
-- `PlayerHasProficiency`: the class's subclass mask from SMSG_SET_PROFICIENCY; a class past
-- 16, one no packet named, or an empty mask lets the item through.
local function proficient(class, subclass)
  if not class or not subclass or class > 16 then return true end
  local mask = bridge.proficiency(class)
  if not mask or mask == 0 then return true end
  return bit.band(mask, bit.lshift(1, subclass)) ~= 0
end
function GetInventoryItemsForSlot(slot, result)
  if number(slot) == nil or type(result) ~= 'table' then
    usage('Usage: GetInventoryItemsForSlot(slot, returnTable [, transmog])')
  end
  local types = accepts[trunc(number(slot))]
  if not types then return result end
  local hits = {}
  for _, item in ipairs(rows()) do
    if item.bag == EQUIPPED or item.bag >= 0 and item.bag <= 4 then
      local _, _, _, token, _, class, subclass = C_Item.GetItemInfoInstant(item.itemID)
      if token and types[token] and proficient(class, subclass) then
        hits[#hits + 1] = item
      end
    end
  end
  for _, item in ipairs(hits) do
    local link
    if item.bag == EQUIPPED then link = GetInventoryItemLink('player', item.slot)
    else link = GetContainerItemLink(item.bag, item.slot) end
    if link then result[item.location] = link end
  end
  return result
end
