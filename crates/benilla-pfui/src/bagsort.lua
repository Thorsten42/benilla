-- ClassicAPI's bag sort (`C_Container.SortBags`, `SortBankBags` and their three settings): partial
-- stacks combine first, then the items take their order from the first slot (Hearthstone; gear by
-- the slot it goes into; consumables; reagents; trade goods; quest items; everything else in epic,
-- rare, uncommon and plain blocks) and junk fills from the last slot backward. Within a block: the
-- gear slot, item class, subclass, gear quality best first, name (letter case aside), fuller stacks,
-- more charges, item id. A specialty bag takes the items it accepts first, never junk. An item
-- still loading or locked stays put. Follows ClassicAPI's `container/SortBags.cpp`.
--
-- The sort works in rounds: it plans from the bags as they are, sends the moves that touch
-- distinct slots in one frame, each relocated item locked (a split's or partial merge's stacks
-- waited on by their counts), and plans again once every answer is in or the server went quiet
-- for 3 s, when the stragglers' locks are released.
local engine = ...

local HEARTHSTONE = 6948
local ROUND_LIMIT, STUCK_LIMIT, TIME_LIMIT = 400, 4, 120

-- sortBagsRightToLeft, backpackAutosortDisabled and bankAutosortDisabled are ClassicAPI's CVars
-- (classicapi_cvars.lua), at 0.
local function flag(name) return GetCVar(name) == "1" end
local function setFlag(name, on) SetCVar(name, on and "1" or "0") end
function C_Container.GetSortBagsRightToLeft() return flag("sortBagsRightToLeft") end
function C_Container.SetSortBagsRightToLeft(on) setFlag("sortBagsRightToLeft", on) end
function C_Container.GetBackpackAutosortDisabled() return flag("backpackAutosortDisabled") end
function C_Container.SetBackpackAutosortDisabled(on) setFlag("backpackAutosortDisabled", on) end
function C_Container.GetBankAutosortDisabled() return flag("bankAutosortDisabled") end
function C_Container.SetBankAutosortDisabled(on) setFlag("bankAutosortDisabled", on) end

-- Gear's slot key (`kSlotOrder`, Item.dbc's inventory types in Baganator's order): weapons by
-- hand, ranged and ammo, relics, armor head to foot, jewelry, shirt, tabard, bags; unknown last.
local SLOT_ORDER = {}
for i, loc in ipairs({
  "INVTYPE_2HWEAPON", "INVTYPE_WEAPON", "INVTYPE_WEAPONMAINHAND", "INVTYPE_SHIELD", "INVTYPE_HOLDABLE",
  "INVTYPE_RANGEDRIGHT", "INVTYPE_WEAPONOFFHAND", "INVTYPE_RANGED", "INVTYPE_THROWN", "INVTYPE_AMMO",
  "INVTYPE_QUIVER", "INVTYPE_RELIC", "INVTYPE_HEAD", "INVTYPE_SHOULDER", "INVTYPE_CLOAK", "INVTYPE_CHEST",
  "INVTYPE_ROBE", "INVTYPE_WRIST", "INVTYPE_HAND", "INVTYPE_WAIST", "INVTYPE_LEGS", "INVTYPE_FEET",
  "INVTYPE_NECK", "INVTYPE_FINGER", "INVTYPE_TRINKET", "INVTYPE_BODY", "INVTYPE_TABARD", "INVTYPE_BAG", "",
}) do SLOT_ORDER[loc] = i end
local SLOT_UNKNOWN = 30
-- Blocks: Hearthstone 1, gear 2 (weapon 2, armor 4), consumable 3 (0), reagent 4 (5), trade goods 5
-- (7), quest 6 (12), the rest by quality: epic and above 7, rare 8, uncommon 9, plain 10; junk 11.
local CLASS_GROUP = { [2] = 2, [4] = 2, [0] = 3, [5] = 4, [7] = 5, [12] = 6 }
local GEAR, JUNK = 2, 11

local function itemID(link)
  local _, _, id = string.find(link or "", "item:(%d+)")
  return tonumber(id)
end

-- The bag's family bits: 0 for the backpack, the bank and a plain bag.
local function bagFamily(bag)
  if bag <= 0 then return 0 end
  local id = itemID(GetInventoryItemLink("player", ContainerIDToInventoryID(bag)))
  return id and C_Item.GetItemFamily(id) or 0
end

local function accepts(family, item)
  if family == 0 then return true end
  local bits, mask = item.family or 0, family
  local bit = 1
  while bit <= mask do
    if math.mod(math.floor(mask / bit), 2) == 1 and math.mod(math.floor(bits / bit), 2) == 1 then
      return true
    end
    bit = bit * 2
  end
  return false
end

local function read(bags)
  local slots, items = {}, {}
  for _, bag in ipairs(bags) do
    local family = bagFamily(bag)
    for slot = 1, GetContainerNumSlots(bag) do
      local entry = { bag = bag, slot = slot, family = family }
      local id = C_Container.GetContainerItemID(bag, slot)
      if id then
        local _, count, locked = GetContainerItemInfo(bag, slot)
        -- The link tells apart two items of one id (a random suffix); the id stands in without.
        local link = GetContainerItemLink(bag, slot) or ("item:" .. id)
        local name, _, quality, _, _, _, _, maxStack, equipLoc, _, _, class, subclass =
          C_Item.GetItemInfo(id)
        local item = { link = link, id = id, count = count or 1,
          charges = math.abs(C_Container.GetContainerItemCharges(bag, slot) or 0) }
        if name and not locked then
          item.name, item.quality, item.max = name, quality or 1, math.max(maxStack or 1, 1)
          item.equipLoc, item.class, item.subclass = equipLoc or "", class or 15, subclass or 0
          item.family = C_Item.GetItemFamily(id) or 0
        else
          item.fixed = true
        end
        entry.item = item
        table.insert(items, entry)
      end
      table.insert(slots, entry)
    end
  end
  return slots, items
end

local function group(item)
  if item.id == HEARTHSTONE then return 1 end
  if item.quality == 0 then return JUNK end
  local class = CLASS_GROUP[item.class]
  if class then return class end
  if item.quality >= 4 then return 7 end
  if item.quality == 3 then return 8 end
  if item.quality == 2 then return 9 end
  return 10
end

-- `Precedes`.
local function before(a, b)
  local ga, gb = group(a), group(b)
  if ga ~= gb then return ga < gb end
  if ga == GEAR then
    local sa, sb = SLOT_ORDER[a.equipLoc] or SLOT_UNKNOWN, SLOT_ORDER[b.equipLoc] or SLOT_UNKNOWN
    if sa ~= sb then return sa < sb end
  end
  if a.class ~= b.class then return a.class < b.class end
  if a.subclass ~= b.subclass then return a.subclass < b.subclass end
  if ga == GEAR and a.quality ~= b.quality then return a.quality > b.quality end
  local na, nb = string.lower(a.name), string.lower(b.name)
  if na ~= nb then return na < nb end
  if a.count ~= b.count then return a.count > b.count end
  if a.charges ~= b.charges then return a.charges > b.charges end
  return a.id < b.id
end

local function same(a, b)
  if a == nil or b == nil then return a == b end
  return a.link == b.link and a.count == b.count
end

-- One round's moves: stack merges if any, else the swaps that bring items to their places.
local function plan(bags, rightToLeft)
  local slots, items = read(bags)
  local moves, used = {}, {}
  local function key(e) return e.bag .. ":" .. e.slot end
  local function take(a, b)
    if used[key(a)] or used[key(b)] then return false end
    used[key(a)], used[key(b)] = true, true
    return true
  end

  -- Combine partial stacks: the last partial stack of an item into the first. A swap of two
  -- stacks of one item merges them, or fills the first and keeps the rest (Player::SwapItem).
  local partials, order = {}, {}
  for _, e in ipairs(items) do
    local item = e.item
    if not item.fixed and item.max > 1 and item.count < item.max then
      if not partials[item.link] then partials[item.link] = {}; table.insert(order, item.link) end
      table.insert(partials[item.link], e)
    end
  end
  for _, link in ipairs(order) do
    local list = partials[link]
    local n = table.getn(list)
    if n > 1 and take(list[n], list[1]) then
      table.insert(moves, { from = list[n], to = list[1] })
    end
  end
  if table.getn(moves) > 0 then return moves end

  -- Places: the slots no fixed item holds, specialty bags apart, in fill order.
  local general, special = {}, {}
  for i = 1, table.getn(slots) do
    local e = slots[rightToLeft and (table.getn(slots) + 1 - i) or i]
    if not (e.item and e.item.fixed) then
      table.insert(e.family ~= 0 and special or general, e)
    end
  end
  local sorted = {}
  for _, e in ipairs(items) do
    if not e.item.fixed then table.insert(sorted, e.item) end
  end
  table.sort(sorted, before)
  local want, placed = {}, {}
  for _, e in ipairs(special) do
    for i, item in ipairs(sorted) do
      if not placed[i] and group(item) ~= JUNK and accepts(e.family, item) then
        want[key(e)], placed[i] = item, true
        break
      end
    end
  end
  local first, last = 1, table.getn(general)
  for i, item in ipairs(sorted) do
    if not placed[i] then
      if group(item) == JUNK then
        want[key(general[last])], last = item, last - 1
      else
        want[key(general[first])], first = item, first + 1
      end
    end
  end

  -- Swaps: each place whose item differs takes a matching item from a slot not yet in place.
  local places = {}
  for _, e in ipairs(special) do table.insert(places, e) end
  for _, e in ipairs(general) do table.insert(places, e) end
  for _, target in ipairs(places) do
    local wanted = want[key(target)]
    if wanted and not same(wanted, target.item) and not used[key(target)] then
      for _, source in ipairs(places) do
        if source ~= target and not used[key(source)] and same(source.item, wanted)
            and not same(source.item, want[key(source)])
            and (target.item == nil or accepts(source.family, target.item)) then
          if take(source, target) then table.insert(moves, { from = source, to = target }) end
          break
        end
      end
    end
  end
  return moves
end

local function signature(bags)
  local parts = {}
  for _, bag in ipairs(bags) do
    for slot = 1, GetContainerNumSlots(bag) do
      local _, count = GetContainerItemInfo(bag, slot)
      table.insert(parts, (C_Container.GetContainerItemID(bag, slot) or "-") .. ":" .. (count or ""))
    end
  end
  return table.concat(parts, ";")
end

local driver = CreateFrame("Frame")
local job

local function finish()
  job = nil
  driver:Hide()
end

driver:Hide()
driver:SetScript("OnUpdate", function()
  if not job then return finish() end
  if engine.busy() then return end
  if job.bank and not engine.bank_open() then return finish() end
  if GetTime() - job.started > TIME_LIMIT or job.rounds >= ROUND_LIMIT then return finish() end
  local now = signature(job.bags)
  if now == job.last then
    job.stuck = job.stuck + 1
    if job.stuck >= STUCK_LIMIT then return finish() end
  else
    job.stuck = 0
  end
  job.last = now
  local moves = plan(job.bags, flag("sortBagsRightToLeft"))
  if table.getn(moves) == 0 then return finish() end
  job.rounds = job.rounds + 1
  engine.sort_round(function()
    for _, m in ipairs(moves) do
      C_Container.SwapItems(m.from.bag, m.from.slot, m.to.bag, m.to.slot)
    end
  end)
end)

local function start(bags, bank)
  if job then return end
  job = { bags = bags, bank = bank, started = GetTime(), rounds = 0, stuck = 0 }
  driver:Show()
end

-- A bag whose slot has DisableAutoSort (Enum.BagSlotFlags 0x1, container/SlotFlags.cpp) is left
-- out, as the backpack and the main bank are with their settings.
local function autosortDisabled(bag)
  local name = bag <= 4 and ("bagSlotFlags" .. bag) or ("bankBagSlotFlags" .. (bag - 4))
  return math.mod(math.floor(tonumber(GetCVar(name)) or 0), 2) == 1
end

local function startKept(bags, bank)
  if table.getn(bags) > 0 then start(bags, bank) end
end

function C_Container.SortBags()
  local bags = {}
  if not flag("backpackAutosortDisabled") then table.insert(bags, 0) end
  for bag = 1, 4 do
    if not autosortDisabled(bag) then table.insert(bags, bag) end
  end
  startKept(bags, false)
end

function C_Container.SortBankBags()
  if not engine.bank_open() then return end
  local bags = {}
  if not flag("bankAutosortDisabled") then table.insert(bags, -1) end
  for bag = 5, 10 do
    if not autosortDisabled(bag) then table.insert(bags, bag) end
  end
  startKept(bags, true)
end

-- ClassicAPI's `SetBagPortraitTexture` and `C_Container.SetBagPortraitTexture`
-- (container/Portrait.cpp): the engine's own `SetBagPortaitTexture`, under the corrected name.
SetBagPortraitTexture = SetBagPortaitTexture
C_Container.SetBagPortraitTexture = SetBagPortaitTexture
