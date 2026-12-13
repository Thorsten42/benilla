-- ClassicAPI globals pfUI calls directly. Each reads the engine's own state or stock queries.
-- Follows ClassicAPI's files named at each function (`api/Version.cpp`, `input/Modifier.cpp`,
-- `item/scrape/*ID.cpp`, `spell/Tracking.cpp`, `expansion/Level.cpp`, `classes/Color.cpp` and
-- the rest).
local bridge = ...

-- pfUI's load gate requires ClassicAPI 1.15.10 (X*10000 + Y*100 + Z) and otherwise raises a
-- dialog at every login that says pfUI is disabled and takes the keyboard focus. This is the
-- version whose pfUI-used surface the extension implements, not the DLL's complete API: the
-- second table says so for an addon that needs to tell the two apart.
CLASSIC_API_VERSION = 11510
BenillaClassicAPICompatibility = {
  implementation = 'Benilla', apiVersion = '1.15.10', emulated = true, fullClassicAPI = false,
}

-- The expansion levels (`expansion/Constants.cpp`, `expansion/Level.cpp`): the retail enum's
-- values, this client's level 0 and its highest player level 60.
local EXPANSIONS = {
  "CLASSIC", "BURNING_CRUSADE", "WRATH_OF_THE_LICH_KING", "CATACLYSM", "MISTS_OF_PANDARIA",
  "WARLORDS_OF_DRAENOR", "LEGION", "BATTLE_FOR_AZEROTH", "SHADOWLANDS", "DRAGONFLIGHT",
  "WAR_WITHIN", "MIDNIGHT",
}
for i, name in ipairs(EXPANSIONS) do setglobal("LE_EXPANSION_" .. name, i - 1) end
LE_EXPANSION_LEVEL_CURRENT = 0
function GetExpansionLevel() return 0 end
GetAccountExpansionLevel = GetExpansionLevel
function GetClassicExpansionLevel() return 0 end
function GetMaxPlayerLevel() return 60 end
local function expansionArg(level, usage)
  if tonumber(level) == nil then error(usage, 0) end
  local n = tonumber(level)
  if n >= 0 then return math.floor(n) end
  return -math.floor(-n)
end
function ClassicExpansionAtLeast(level)
  return 0 >= expansionArg(level, "Usage: ClassicExpansionAtLeast(expansionLevel)")
end
function ClassicExpansionAtMost(level)
  return 0 <= expansionArg(level, "Usage: ClassicExpansionAtMost(expansionLevel)")
end

-- `C_ClassColor.GetClassColor(className)` (`classes/Color.cpp`): the class's entry of
-- `RAID_CLASS_COLORS` as FrameXML keeps it (its metamethods answer too); nil for a name that is
-- no string or with no such table.
C_ClassColor = C_ClassColor or {}
function C_ClassColor.GetClassColor(className)
  if type(className) ~= "string" then return nil end
  local colors = getglobal("RAID_CLASS_COLORS")
  if type(colors) ~= "table" then return nil end
  return colors[className]
end

-- `IsModifierKeyDown()` (`input/Modifier.cpp`): 1 while any shift, control or alt key is down,
-- else nil.
function IsModifierKeyDown()
  if IsShiftKeyDown() or IsControlKeyDown() or IsAltKeyDown() then return 1 end
  return nil
end

-- `strtrim(str [, chars])` (`baselib/StringLib.cpp`): the characters of `chars`, a literal set
-- that ends at its first NUL (whitespace when it is no string), cut from both ends. `strtrim`
-- is `string.trim` itself, one function under two names.
function string.trim(text, chars)
  if type(text) ~= 'string' and type(text) ~= 'number' then
    error('Usage: strtrim(str [, chars])', 0)
  end
  text = tostring(text)
  if type(chars) == 'string' or type(chars) == 'number' then
    chars = tostring(chars)
    local nul = chars:find('\0', 1, true)
    if nul then chars = chars:sub(1, nul - 1) end
  else
    chars = ' \t\n\v\f\r'
  end
  local trim = {}
  for i = 1, #chars do trim[chars:byte(i)] = true end
  local first, last = 1, #text
  while first <= last and trim[text:byte(first)] do first = first + 1 end
  while last >= first and trim[text:byte(last)] do last = last - 1 end
  return text:sub(first, last)
end
strtrim = string.trim

-- The ID companions (`item/scrape/*ID.cpp`) check their arguments as ClassicAPI does (`n` a
-- number, `s` a string; a number truncated toward zero), then return the item ID of the row the
-- stock link getter reads, read off the row itself, so it answers while the item's template is in
-- flight; no values for a row with no item.
local function truncate(n)
  n = tonumber(n)
  if n >= 0 then return math.floor(n) end
  return -math.floor(-n)
end
local function companion(name, source, usage, shape, accept)
  _G[name] = function(a, b)
    local args = { a, b }
    for i = 1, #shape do
      local kind, value = shape:sub(i, i), args[i]
      local ok = kind == 'n' and tonumber(value) ~= nil or
        kind == 's' and (type(value) == 'string' or type(value) == 'number')
      if not ok then error(usage, 0) end
      if kind == 'n' then args[i] = truncate(value) else args[i] = tostring(value) end
    end
    if accept then
      local ok, first = accept(args[1], args[2])
      if not ok then return end
      args[1] = first or args[1]
    end
    local id = bridge.row_item_id(source, args[1], args[2])
    if id then return id end
  end
end
-- The 1-based row the DLL indexes with; 0 and below name no row.
local function row(index) return index >= 1 end
companion('GetLootRollItemID', 'GetLootRollItemLink', 'Usage: GetLootRollItemID(rollID)', 'n')
companion('GetLootSlotItemID', 'GetLootSlotLink', 'Usage: GetLootSlotItemID(slot)', 'n')
companion('GetMerchantItemID', 'GetMerchantItemLink', 'Usage: GetMerchantItemID(index)', 'n', row)
companion('GetQuestItemID', 'GetQuestItemLink', 'Usage: GetQuestItemID("reward"|"choice", index)',
  'sn', function(kind, index) return kind ~= '' and index >= 1 end)
companion('GetQuestLogItemID', 'GetQuestLogItemLink',
  'Usage: GetQuestLogItemID("reward"|"choice", index)', 'sn', function(kind, index)
    kind = string.lower(kind)
    return (kind == 'reward' or kind == 'choice') and index >= 1
  end)
companion('GetTradeSkillItemID', 'GetTradeSkillItemLink', 'Usage: GetTradeSkillItemID(index)', 'n')
companion('GetTradeSkillReagentItemID', 'GetTradeSkillReagentItemLink',
  'Usage: GetTradeSkillReagentItemID(index, reagentIndex)', 'nn')
companion('GetCraftReagentItemID', 'GetCraftReagentItemLink',
  'Usage: GetCraftReagentItemID(craftIndex, reagentIndex)', 'nn')
companion('GetAuctionItemID', 'GetAuctionItemLink',
  'Usage: GetAuctionItemID("list"|"owner"|"bidder", index)', 'sn', function(list, index)
    list = string.lower(list)
    return (list == 'list' or list == 'owner' or list == 'bidder') and index >= 1, list
  end)
companion('GetTradePlayerItemID', 'GetTradePlayerItemLink', 'Usage: GetTradePlayerItemID(slot)', 'n', row)
companion('GetTradeTargetItemID', 'GetTradeTargetItemLink', 'Usage: GetTradeTargetItemID(slot)', 'n', row)

-- `GetMacroSpell(macroSlot)` (`macro/Spell.cpp`): the spell the macro's cache names, as name,
-- rank ("" for none) and ID; nothing for no cast or one that did not resolve. ClassicAPI's
-- `macro/ShowTooltip.cpp` writes that cache for every macro: the `#show`/`#showtooltip`
-- argument, else the first action line.
-- Deviation: ShowTooltip's evaluation is D4; until it is built the first `#show` argument, else
-- the first `/cast`, `/castsequence` step or `CastSpellByName` line, is resolved here through
-- the books alone, and an item or a conditional resolves to nothing.
local function shown(body)
  local first
  for line in string.gmatch(body, '[^\r\n]+') do
    line = strtrim(line)
    local directive, argument = line:match('^#(%a+)%s*(.*)$')
    if directive then
      directive = directive:lower()
      if (directive == 'showtooltip' or directive == 'show') and argument ~= '' then
        return argument
      end
    elseif not first then
      local command, rest = line:match('^/(%a+)%s+(.+)$')
      command = command and command:lower()
      if command == 'cast' then
        first = rest
      elseif command == 'castsequence' then
        rest = rest:gsub('^reset=%S+%s*', '')
        first = rest:match('^([^,]+)')
      else
        first = line:match('CastSpellByName%(%s*"([^"]+)"') or
          line:match("CastSpellByName%(%s*'([^']+)'")
      end
    end
  end
  return first
end
function GetMacroSpell(slot)
  if tonumber(slot) == nil then error('Usage: GetMacroSpell(macroSlot)', 0) end
  slot = truncate(slot)
  if slot < 1 or slot > 36 then return end
  local _, _, body = GetMacroInfo(slot)
  if type(body) ~= 'string' then return end
  local wanted = shown(body)
  if not wanted then return end
  local name, rank, _, _, _, _, _, _, _, id = GetSpellInfo(strtrim(wanted))
  if name then return name, rank or '', id end
end

-- Tracking (`spell/Tracking.cpp`): the player's book entries, in slot order, any of whose three
-- effects applies a tracking aura: SPELL_AURA_TRACK_CREATURES (44), TRACK_RESOURCES (45) or
-- TRACK_STEALTHED (151).
local TRACKING = { [44] = true, [45] = true, [151] = true }
local function trackers()
  local result = {}
  local slot = 1
  while GetSpellName(slot, 'spell') do
    local name, _, _, _, _, _, _, _, _, id = GetSpellInfo(slot, 'spell')
    for _, effect in ipairs(id and C_Spell.GetSpellEffectInfo(id) or {}) do
      if TRACKING[effect.auraName] then
        result[#result + 1] = { slot = slot, name = name, id = id }
        break
      end
    end
    slot = slot + 1
  end
  return result
end
function GetNumTrackingTypes() return #trackers() end
-- name, texture, active (1 or nil), "spell", spellID; the tracker in effect shows its
-- `ActiveIconID` icon when it has one.
function GetTrackingInfo(index)
  if tonumber(index) == nil then error('Usage: GetTrackingInfo(index)', 0) end
  index = truncate(index)
  if index < 1 then return end
  local tracker = trackers()[index]
  if not tracker then return end
  local inEffect, icon = bridge.tracking()
  local active = inEffect == tracker.id
  local texture = GetSpellTexture(tracker.slot, 'spell')
  if active and icon then texture = icon end
  return tracker.name or '', texture, active and 1 or nil, 'spell', tracker.id
end
-- Casts the tracker at `index` as `CastSpell(slot, "spell")` does; with no number, cancels the
-- tracking aura in effect (`CancelTrackingBuff`).
function SetTracking(index)
  if tonumber(index) == nil then
    CancelTrackingBuff()
    return
  end
  index = truncate(index)
  if index < 1 then return end
  local tracker = trackers()[index]
  if tracker then CastSpell(tracker.slot, 'spell') end
end

-- Packed item locations, as C_EquipmentSet.GetItemLocations publishes them.
ITEM_INVENTORY_LOCATION_PLAYER = 1048576 -- 0x00100000
ITEM_INVENTORY_LOCATION_BAGS = 2097152 -- 0x00200000
ITEM_INVENTORY_LOCATION_BANK = 4194304 -- 0x00400000
function EquipmentManager_UnpackLocation(location)
  if type(location) ~= 'number' or location < 0 then return false, false, false, 0 end
  local flags = math.floor(location / 1048576)
  local player, bags, bank = flags % 2 == 1, math.floor(flags / 2) % 2 == 1, math.floor(flags / 4) % 2 == 1
  local rest = location % 1048576
  if not bags then return player, bank, false, rest % 256 end
  local bag = math.floor(rest / 256) % 256
  if bank then bag = bag + 4 end
  return player, bank, true, rest % 256, bag
end
function EquipmentManager_GetLocationData(location)
  local player, bank, bags, slot, bag = EquipmentManager_UnpackLocation(location)
  return { isPlayer = player, isBank = bank, isBags = bags, slot = slot, bag = bag }
end

-- `gxResolution` as the reference means it, the size the game draws at: the host stores only the
-- windowed size there, and pfUI computes one device pixel from this string.
local stockGetCVar = GetCVar
function GetCVar(name)
  if type(name) == 'string' and string.lower(name) == 'gxresolution' then
    local pixels = bridge.windowPixels()
    if pixels then return pixels end
  end
  -- An unknown name answers nothing, as under the ClassicAPI DLL, where 1.12 raises.
  local results = {pcall(stockGetCVar, name)}
  if results[1] then return results[2] end
  if type(name) == 'string' and string.find(tostring(results[2]), "Couldn't find CVar named", 1, true) then
    return
  end
  error(results[2], 0)
end

-- Addon memory: what the heap grew by while each addon loaded (gcinfo's kilobytes), an addon
-- loaded inside another's load counted with that one. A ClassicAPI client counts every
-- allocation an addon's code makes; most of what an addon keeps, it builds as it loads.
local loadingAt, loadDepth, addonMemory = 0, 0, {}
function bridge.memoryBefore()
  if loadDepth == 0 then loadingAt = gcinfo() end
  loadDepth = loadDepth + 1
end
function bridge.afterAddon(name)
  loadDepth = math.max(0, loadDepth - 1)
  if loadDepth == 0 and name then
    addonMemory[name] = (addonMemory[name] or 0) + math.max(0, gcinfo() - loadingAt)
  end
end
-- Deviation: ClassicAPI tags every object with the addon whose code made it
-- (`addons/MemoryUsage.cpp`, `Gc::Tag`) and `UpdateAddOnMemoryUsage` recounts them; this VM has
-- no allocation tags, so the count is the heap growth over each addon's load and never changes.
function UpdateAddOnMemoryUsage() end
-- `GetAddOnMemoryUsage(index or "name")`: an index outside the list raises, an unknown name
-- reads 0.
function GetAddOnMemoryUsage(addon)
  if tonumber(addon) ~= nil then
    local index = truncate(addon)
    local count = GetNumAddOns()
    if index < 1 or index > count then
      error(string.format('AddOn index must be in the range of 1 to %d', count), 0)
    end
    addon = GetAddOnInfo(index)
  elseif type(addon) ~= 'string' then
    error('Usage: GetAddOnMemoryUsage(index or "name")', 0)
  end
  for name, kilobytes in pairs(addonMemory) do
    if string.lower(name) == string.lower(addon) then return kilobytes end
  end
  return 0
end

-- Run before each addon loads: the stock colour tables exist by then, and FrameXML assigns them
-- as plain tables after this extension installs.
function bridge.beforeAddon()
  bridge.memoryBefore()
  for name, value in pairs(_G) do
    if type(name) == 'string' and type(value) == 'table' and name:find('_FONT_COLOR$') and
      type(value.r) == 'number' and value.GetRGB == nil then
      if value.a == nil then value.a = 1 end
      Mixin(value, ColorMixin)
    end
  end
  if WHITE_FONT_COLOR == nil then WHITE_FONT_COLOR = CreateColor(1, 1, 1) end
end

-- Inline texture markup as later clients spell it. The client draws it once the extension is
-- enabled (benilla-app's pfui/inline_texture.rs); a stock 1.12 client draws the bytes.
function CreateSimpleTextureMarkup(file, width, height)
  return string.format('|T%s:%d:%d|t', file, height or width, width)
end

-- Money strings (`currency/CoinText.cpp`). Each coin's format is the GlobalString of its name,
-- which ClassicAPI's addon defines in its locale files, else the DLL's own copy of it. The
-- texture formats crop one cell of the stock money sheet (four cells across).
local MAX_COPPER = 4294967295
local COIN_FORMATS = {
  GOLD_AMOUNT = '%d Gold',
  SILVER_AMOUNT = '%d Silver',
  COPPER_AMOUNT = '%d Copper',
  GOLD_AMOUNT_TEXTURE = '%d|TInterface\\MoneyFrame\\UI-MoneyIcons:%d:%d:2:0:4:1:0:1:0:1|t',
  SILVER_AMOUNT_TEXTURE = '%d|TInterface\\MoneyFrame\\UI-MoneyIcons:%d:%d:2:0:4:1:1:2:0:1|t',
  COPPER_AMOUNT_TEXTURE = '%d|TInterface\\MoneyFrame\\UI-MoneyIcons:%d:%d:2:0:4:1:2:3:0:1|t',
}
local function coinFormat(name)
  local text = rawget(_G, name)
  if type(text) == 'string' or type(text) == 'number' then return tostring(text) end
  return COIN_FORMATS[name]
end
-- `GetCoinText(amount [, separator])`: the non-zero coins, gold first, joined by the separator
-- (", "); "" for 0.
function GetCoinText(amount, separator)
  amount = tonumber(amount)
  if amount == nil then error('Usage: GetCoinText(amount [,separator])', 0) end
  if amount <= 0 then
    amount = 0
  elseif amount >= MAX_COPPER then
    amount = MAX_COPPER
  else
    amount = math.floor(amount)
  end
  if type(separator) == 'number' then separator = tostring(separator) end
  if type(separator) ~= 'string' then separator = ', ' end
  local parts = {}
  for _, coin in ipairs({
    { 'GOLD_AMOUNT', math.floor(amount / 10000) },
    { 'SILVER_AMOUNT', math.floor(math.mod(amount, 10000) / 100) },
    { 'COPPER_AMOUNT', math.mod(amount, 100) },
  }) do
    if coin[2] ~= 0 then parts[#parts + 1] = string.format(coinFormat(coin[1]), coin[2]) end
  end
  return table.concat(parts, separator)
end
-- `GetCoinTextureString(amount [, fontHeight])`: the amount rounded, the non-zero coins with
-- their icons, one space apart, "0" copper for 0; the icon height defaults to 14.
function GetCoinTextureString(amount, fontHeight)
  amount = tonumber(amount)
  if amount == nil then error('Usage: GetCoinTextureString(amount [, fontHeight])', 0) end
  amount = amount < 0 and 0 or math.min(math.floor(amount + 0.5), MAX_COPPER)
  local height = 14
  if tonumber(fontHeight) ~= nil then height = truncate(fontHeight) end
  local function denomination(name, count)
    return string.format(coinFormat(name), count, height, height)
  end
  if amount == 0 then return denomination('COPPER_AMOUNT_TEXTURE', 0) end
  local parts = {}
  local gold = math.floor(amount / 10000)
  local silver = math.floor(math.mod(amount, 10000) / 100)
  local copper = math.mod(amount, 100)
  if gold > 0 then parts[#parts + 1] = denomination('GOLD_AMOUNT_TEXTURE', gold) end
  if silver > 0 then parts[#parts + 1] = denomination('SILVER_AMOUNT_TEXTURE', silver) end
  if copper > 0 then parts[#parts + 1] = denomination('COPPER_AMOUNT_TEXTURE', copper) end
  return table.concat(parts, ' ')
end
C_CurrencyInfo = C_CurrencyInfo or {}
C_CurrencyInfo.GetCoinText = GetCoinText
C_CurrencyInfo.GetCoinTextureString = GetCoinTextureString

-- The client's game menu carries two rungs of its own that pfUI has never heard of. When pfUI's
-- game-menu skin has run (it creates `GameMenuButtonPFUI`), they take the same skin, once.
local menu = CreateFrame('Frame')
menu:RegisterEvent('PLAYER_ENTERING_WORLD')
menu:SetScript('OnEvent', function()
  menu:UnregisterEvent('PLAYER_ENTERING_WORLD')
  if not (pfUI and pfUI.api and pfUI.api.SkinButton and GameMenuButtonPFUI) then return end
  for _, name in ipairs({ 'BenillaGameMenuButtonEditMode', 'BenillaGameMenuButtonSupport' }) do
    if _G[name] then pfUI.api.SkinButton(_G[name]) end
  end
  -- The client stacks its rungs flush, where the stock menu leaves one unit between two. pfUI's
  -- backdrops reach one unit past each button, so flush neighbours cover each other's border
  -- and a highlighted rung loses an edge. Put the stock gap back.
  local opened = 0
  for _, rung in ipairs({ GameMenuFrame:GetChildren() }) do
    if rung:IsShown() and rung:GetObjectType() == 'Button' and rung:GetNumPoints() == 1 then
      local point, to, toPoint, x, y = rung:GetPoint(1)
      if point == 'TOP' and toPoint == 'BOTTOM' and y == 0 and to and to ~= GameMenuFrame then
        rung:SetPoint(point, to, toPoint, x, -1)
        opened = opened + 1
      end
    end
  end
  GameMenuFrame:SetHeight(GameMenuFrame:GetHeight() + opened)
  -- The client shrinks its own menu at every show. A skinned menu belongs to pfUI's layout,
  -- which draws at UIParent's scale as on the original client, where its one-pixel borders
  -- land on whole pixels.
  local shown = GameMenuFrame:GetScript('OnShow')
  GameMenuFrame:SetScript('OnShow', function()
    if shown then shown() end
    this:SetScale(1)
  end)
end)

-- ClassicAPI's `GetShapeshiftForm([requireForm])` (unit/ShapeshiftForm.cpp): the stance bar's
-- highest index whose form reads active, else the bar's count plus one for a form no bar spell
-- shows, else 0; with `requireForm`, 0 while no shapeshift form is up (a stance that grants
-- none).
function GetShapeshiftForm(requireForm)
  -- The engine's loose flag: nil, false and 0 are false.
  requireForm = requireForm ~= nil and requireForm ~= false and requireForm ~= 0
  local form = GetShapeshiftFormID()
  if requireForm and form == 0 then return 0 end
  local count = GetNumShapeshiftForms()
  for index = count, 1, -1 do
    local _, _, active = GetShapeshiftFormInfo(index)
    if active then return index end
  end
  if form > 0 then return count + 1 end
  return 0
end

-- ClassicAPI's `IsEquippedItemType(type)` (item/Equipment.cpp): 1 when an unbroken equipped item
-- (slots 1-19) matches, else nil. The type is matched without regard to case against an equip
-- location key ("INVTYPE_SHIELD") or its name ("Off Hand"), which compares inventory types, else
-- against the item's class name or either of its subclass names in ItemSubClass.dbc, the short
-- display name ("Sword") or the long one ("One-Handed Swords").
local INVTYPES = {
  "INVTYPE_HEAD", "INVTYPE_NECK", "INVTYPE_SHOULDER", "INVTYPE_BODY", "INVTYPE_CHEST",
  "INVTYPE_WAIST", "INVTYPE_LEGS", "INVTYPE_FEET", "INVTYPE_WRIST", "INVTYPE_HAND",
  "INVTYPE_FINGER", "INVTYPE_TRINKET", "INVTYPE_WEAPON", "INVTYPE_SHIELD", "INVTYPE_RANGED",
  "INVTYPE_CLOAK", "INVTYPE_2HWEAPON", "INVTYPE_BAG", "INVTYPE_TABARD", "INVTYPE_ROBE",
  "INVTYPE_WEAPONMAINHAND", "INVTYPE_WEAPONOFFHAND", "INVTYPE_HOLDABLE", "INVTYPE_AMMO",
  "INVTYPE_THROWN", "INVTYPE_RANGEDRIGHT", "INVTYPE_QUIVER", "INVTYPE_RELIC",
}
function IsEquippedItemType(kind)
  if (type(kind) ~= "string" and type(kind) ~= "number") or kind == "" then
    error('Usage: IsEquippedItemType("type")', 0)
  end
  kind = string.lower(tostring(kind))
  local invtype = 0
  for index, key in ipairs(INVTYPES) do
    local name = getglobal(key)
    if kind == string.lower(key) or (type(name) == "string" and kind == string.lower(name)) then
      invtype = index
      break
    end
  end
  for slot = 1, 19 do
    local link = GetInventoryItemLink("player", slot)
    local id = link and not GetInventoryItemBroken("player", slot)
      and C_Item.GetItemIDForItemInfo(link)
    if id then
      if invtype > 0 then
        if C_Item.GetItemInventoryTypeByID(id) == invtype then return 1 end
      else
        local _, _, _, _, _, class = C_Item.GetItemInfo(id)
        local short, long = bridge.sub_class_names(id)
        if (class and string.lower(class) == kind) or (short and string.lower(short) == kind)
          or (long and string.lower(long) == kind) then
          return 1
        end
      end
    end
  end
  return nil
end

