-- ClassicAPI's macro display (macro/ShowTooltip.cpp and its readers): what a macro shows, its
-- `#showtooltip [conditions] value` or `#show`, else its first action line (3.3.5's rule for every
-- macro), evaluated through `SecureCmdOptionParse` and resolved to a spell, an item or an
-- equipment set; the spell is written into the macro's cached spell, which the action bar's
-- cooldown, usable, range, current and auto-repeat state already follow, and the macro's slots
-- are repainted when the answer moves. The readers below answer from the resolution: the icon of
-- a question-mark macro, an item's count, cooldown and consumable state, the tooltip, the range
-- against the clause's unit, `GetMacroSpell`, `GetMacroItem`, `C_Macro.GetMacroIcon`. Addons
-- with their own parser publish through `C_Macro.SetMacroDisplay`, `SetMacroSpell` and
-- `SetMacroItem`. Conditional macros are evaluated again the frame a modifier, the mouseover, the
-- target or the combat flag changes and every 200 ms, static ones every second; everything
-- stands down while SuperCleveRoidMacros owns macro display.
-- Follows ClassicAPI's `macro/ShowTooltip.cpp`, `macro/IconPath.cpp`, `macro/Spell.cpp`,
-- `macro/Item.cpp`, `macro/Display.cpp`, `macro/ByName.cpp`, `action/ItemState.cpp`,
-- `action/Range.cpp`, `action/Info.cpp`, `action/SlotItem.cpp` and `tooltip/SetAction.cpp`.
local bridge, tooltipMethods = ...

local MAX_MACROS = 36
local MAX_OPTION_LINES = 8
local OPTIONS_MAX = 255
local CONDITIONAL_INTERVAL = 0.2
local STATIC_INTERVAL = 1
local YIELD_INTERVAL = 1
local QUESTION_MARK = "inv_misc_questionmark"

local stock = {}
for _, name in ipairs({ "GetMacroInfo", "GetActionTexture", "GetActionCooldown", "GetActionCount",
  "IsConsumableAction", "IsActionInRange" }) do
  stock[name] = _G[name]
end

local entries = {}
local rescanPending = true
local yielding, yieldCheckedAt = false, nil
local lastState
local busy, inReaderCatchUp = false, false
local slashNames, slashNamesLoaded = {}, false

local function trim(s)
  s = string.gsub(s, "^[ \t]+", "")
  s = string.gsub(s, "[ \t]+$", "")
  if string.len(s) > OPTIONS_MAX then s = string.sub(s, 1, OPTIONS_MAX) end
  return s
end
local function skipBlanks(s) return (string.gsub(s, "^[ \t]+", "")) end
local function lines(body)
  local out = {}
  for line in string.gfind(body, "[^\r\n]+") do out[table.getn(out) + 1] = line end
  return out
end
local function lowerPrefix(s, prefix)
  return string.lower(string.sub(s, 1, string.len(prefix))) == string.lower(prefix)
end

-- `#showtooltip` / `#show` at the start of the line (blanks skipped), then the end or a blank.
local function parseDirective(line)
  line = skipBlanks(line)
  for _, word in ipairs({ { "#showtooltip", "ShowTooltip" }, { "#show", "Show" } }) do
    local text = word[1]
    if lowerPrefix(line, text) then
      local after = string.sub(line, string.len(text) + 1, string.len(text) + 1)
      if after == "" or after == " " or after == "\t" then
        return word[2], skipBlanks(string.sub(line, string.len(text) + 1))
      end
    end
  end
end

-- The live action command names, each family's `SLASH_<NAME>%d` to the first gap, in 3.3.5's
-- order and with its line types, then 3.80.2's `/equipset`.
local FAMILIES = {
  { "SLASH_CAST%d", "Action" }, { "SLASH_CASTRANDOM%d", "Random" },
  { "SLASH_CASTSEQUENCE%d", "Sequence" }, { "SLASH_USE%d", "Action" },
  { "SLASH_USERANDOM%d", "Random" }, { "SLASH_EQUIP%d", "Equip" },
  { "SLASH_EQUIP_TO_SLOT%d", "EquipSlot" }, { "SLASH_EQUIP_SET%d", "EquipSet" },
}
local function loadSlashNames()
  slashNames = {}
  for _, family in ipairs(FAMILIES) do
    local i = 1
    while table.getn(slashNames) < 32 do
      local name = rawget(_G, string.format(family[1], i))
      if type(name) ~= "string" or name == "" then break end
      slashNames[table.getn(slashNames) + 1] = { name, family[2] }
      i = i + 1
    end
  end
  slashNamesLoaded = true
end
-- The args after an action command: the command's text followed by a space.
local function castCommandArgs(line)
  line = skipBlanks(line)
  for _, entry in ipairs(slashNames) do
    local name = entry[1]
    local len = string.len(name)
    if lowerPrefix(line, name) and string.sub(line, len + 1, len + 1) == " " then
      return skipBlanks(string.sub(line, len + 1)), entry[2]
    end
  end
end
local function skipEquipSlotNumber(value, kind)
  if kind ~= "EquipSlot" then return value end
  return skipBlanks((string.gsub(value, "^%d+", "")))
end

-- 3.3.5's `MACRONODE::Parse`: the option lines, the kind, whether a line is dynamic (a
-- `/castsequence`, a `[`, or a digit past an `/equipslot` number; sticky), and `none`.
local function parseBody(body)
  local parsed = { options = {}, types = {}, conditional = false, none = false }
  local sawShow, sawShowTooltip, dynamic = false, false, false
  for _, line in ipairs(lines(body or "")) do
    if table.getn(parsed.options) >= MAX_OPTION_LINES then break end
    local kind, args = parseDirective(line)
    local lineType
    if kind then
      lineType = "Directive"
      sawShow = true
      if kind == "ShowTooltip" then sawShowTooltip = true end
    else
      args, lineType = castCommandArgs(line)
    end
    if args then
      local value = trim(args)
      if value ~= "" then
        if string.lower(value) == "none" then
          parsed.none = true
          break
        end
        local v = skipEquipSlotNumber(value, lineType)
        if lineType == "Sequence" or string.sub(value, 1, 1) == "[" or string.find(v, "^%d") then
          dynamic = true
        end
        local n = table.getn(parsed.options) + 1
        parsed.options[n], parsed.types[n] = value, lineType
        if lineType == "Directive" or not dynamic then break end
      end
    end
  end
  parsed.conditional = dynamic
  if sawShowTooltip then
    parsed.kind = "ShowTooltip"
  elseif sawShow then
    parsed.kind = "Show"
  elseif table.getn(parsed.options) > 0 then
    parsed.kind = "Implicit"
  end
  return parsed
end
local function sameOptions(e, p)
  if table.getn(e.options) ~= table.getn(p.options) or e.none ~= p.none then return false end
  for i, option in ipairs(p.options) do
    if e.options[i] ~= option or e.types[i] ~= p.types[i] then return false end
  end
  return true
end
local function drives(e)
  return e and e.kind and not e.foreign and (table.getn(e.options) > 0 or e.none)
end
local function body(index)
  local _, _, text = stock.GetMacroInfo(index)
  return text
end

local function rescan()
  if not slashNamesLoaded then loadSlashNames() end
  for i = 1, MAX_MACROS do
    local id = bridge.binding(i)
    local e = entries[i]
    if not id then
      entries[i] = nil
    else
      local text = body(i)
      if e and e.external and (e.id ~= id or (e.untilEdit and text ~= e.body)) then
        e = nil
        entries[i] = nil
      end
      if not (e and e.external) then
        local parsed = parseBody(text)
        if not e or e.id ~= id or e.kind ~= parsed.kind or not sameOptions(e, parsed) then
          e = {
            id = id, needRepaint = true, kind = parsed.kind, conditional = parsed.conditional,
            none = parsed.none, options = parsed.options, types = parsed.types, lastEval = 0,
          }
          entries[i] = e
        end
        e.dirty = drives(e) and true or false
      end
    end
  end
end

-- The first-clause value of an option line: a plain line as is, conditions and alternatives
-- through `SecureCmdOptionParse(options, true)` (value, unit, first foreign condition).
local function resolveOptions(options)
  if not string.find(options, "[%[;]") then return true, trim(options), "" end
  local parse = rawget(_G, "SecureCmdOptionParse")
  if type(parse) ~= "function" then return false, "", "" end
  local ok, value, unit, foreign = pcall(parse, options, true)
  if not ok then return false, "", "" end
  if type(value) ~= "string" then return false, "", "", type(foreign) == "string" end
  return true, trim(value), type(unit) == "string" and trim(unit) or "", type(foreign) == "string"
end

-- `QueryCastSequence`'s step for a `/castsequence` value: the item over the spell.
local function sequenceStep(value)
  local query = rawget(_G, "QueryCastSequence")
  if type(query) ~= "function" then return nil end
  local ok, _, item, spell = pcall(query, value)
  if not ok then return nil end
  local pick = (type(item) == "string" and item ~= "" and item) or (type(spell) == "string" and spell)
  return pick and trim(pick)
end

local function setByName(name)
  for _, id in ipairs(C_EquipmentSet.GetEquipmentSetIDs() or {}) do
    if C_EquipmentSet.GetEquipmentSetInfo(id) == name then return { target = "EquipmentSet", setID = id } end
  end
end
local function spellByID(id)
  if id and id > 0 and GetSpellInfo(id) then return { target = "Spell", spellID = id, isPet = false } end
end
local function itemByID(id)
  if id and id > 0 then return { target = "Item", itemID = id } end
end
-- The engine's name → book resolver behind `Spell::NameResolve`: a leading `!` dropped, a
-- number read as the spell's name.
local function bookSpell(value)
  local name = skipBlanks(value)
  if string.sub(name, 1, 1) == "!" then name = skipBlanks(string.sub(name, 2)) end
  if string.find(name, "^%d+$") then name = GetSpellInfo(tonumber(name)) end
  if not name or name == "" then return nil end
  local id, pet = bridge.book_spell(name)
  if id then return { target = "Spell", spellID = id, isPet = pet } end
end
-- Item forms first, then a carried item by name, then a spell; `explicit` (a directive's own
-- value or a published one) lets a bare spell ID skip the book; `itemOnly` for `/equip`.
local function resolveValue(value, explicit, itemOnly)
  local lower = string.lower(value)
  if string.sub(lower, 1, 9) == "equipset:" then
    if not itemOnly then return setByName(string.sub(value, 10)) end
    return nil
  end
  local _, _, ref = string.find(lower, "^spell:(%d+)%s*$")
  if string.sub(lower, 1, 6) == "spell:" then
    if ref and not itemOnly then return spellByID(tonumber(ref)) end
    if ref then return nil end
  end
  local _, _, bag, slot = string.find(value, "^(%d+)%s+(%d+)$")
  if bag then return itemByID(C_Container.GetContainerItemID(tonumber(bag), tonumber(slot))) end
  local n = string.find(value, "^%d+$") and tonumber(value)
  if n and n >= 1 and n <= 23 then return itemByID(GetInventoryItemID("player", n)) end
  if not n then
    local found, named = bridge.find_item(value)
    if found then return itemByID(found) end
    if named then return itemByID(named) end
  end
  if itemOnly then return nil end
  local spell = bookSpell(value)
  if spell then return spell end
  if explicit and n then return spellByID(n) end
end
local function resolveSpell(value)
  local _, _, ref = string.find(string.lower(value), "^spell:(%d+)%s*$")
  if ref then return spellByID(tonumber(ref)) end
  local spell = bookSpell(value)
  if spell then return spell end
  if string.find(value, "^%d+$") then return spellByID(tonumber(value)) end
end
-- The unit a clause or a publisher names, as its GUID: nil for none or a unit not there.
local function unitGuid(unit)
  if not unit or unit == "" then return nil end
  if UnitExists(unit) then return UnitGUID(unit) end
end

-- The cached spell a resolution wants: the spell, -1 for a value that named nothing, else 0.
local function desired(r, matched)
  if r and r.target == "Spell" then return r.spellID, r.isPet and true or false end
  if not r and matched then return -1, false end
  return 0, false
end
local function applyResolution(index, e, r, matched)
  local id, spell, pet = bridge.binding(index)
  if not id or id ~= e.id then
    entries[index] = nil
    return
  end
  local wantSpell, wantPet = desired(r, matched)
  local changed = (r and r.target) ~= e.target or (r and r.spellID) ~= e.spellID
    or (r and r.isPet or false) ~= (e.isPet or false) or (r and r.itemID) ~= e.itemID
    or (r and r.setID) ~= e.setID or spell ~= wantSpell or pet ~= wantPet
  e.target = r and r.target
  e.spellID, e.isPet = r and r.spellID, r and r.isPet
  e.itemID, e.setID = r and r.itemID, r and r.setID
  e.unit = r and r.unit
  e.matched = matched
  local paint = (changed or e.needRepaint) and not inReaderCatchUp
  if (changed or e.needRepaint) and inReaderCatchUp then e.needRepaint = true end
  if paint then e.needRepaint = false end
  if spell ~= wantSpell or pet ~= wantPet or paint then
    bridge.set_binding(index, wantSpell, wantPet, paint)
  end
end

local function evaluate(index, e, now)
  busy = true
  e.dirty = false
  e.lastEval = now
  local matched, value, unit, lineType = false
  for i, options in ipairs(e.options) do
    local got, foreign
    got, value, unit, foreign = resolveOptions(options)
    lineType = e.types[i]
    if got and value ~= "" then
      if lineType == "Sequence" then
        value = sequenceStep(value)
        got = value ~= nil
      elseif lineType == "Random" then
        value = trim((string.gsub(value, ",.*$", "")))
      elseif lineType == "EquipSlot" then
        value = skipEquipSlotNumber(value, lineType)
      end
    end
    if foreign then
      e.foreign = true
      busy = false
      return
    end
    if got and value and value ~= "" then
      matched = true
      break
    end
  end
  local r
  if matched then
    if lineType == "EquipSet" then
      r = setByName(value)
    else
      r = resolveValue(value, lineType == "Directive", lineType == "Equip" or lineType == "EquipSlot")
    end
    if r then r.unit = unitGuid(unit) end
  end
  applyResolution(index, e, r, matched)
  busy = false
end

-- Published resolutions whose cached spell the engine's own derivation has since overwritten
-- (a create, an edit, the world entry, a spell list change) are written again.
local function maintainExternal()
  for index, e in pairs(entries) do
    if e.external then
      local id, spell, pet = bridge.binding(index)
      if id ~= e.id then
        entries[index] = nil
      else
        local r = e.target and e
        local wantSpell, wantPet = desired(r, e.matched)
        if spell ~= wantSpell or pet ~= wantPet then
          busy = true
          e.target = nil
          applyResolution(index, e, r and { target = r.target, spellID = r.spellID, isPet = r.isPet,
            itemID = r.itemID, setID = r.setID, unit = r.unit }, e.matched)
          busy = false
        end
      end
    end
  end
end
-- A driven macro whose cached spell the engine's derivation overwrote is evaluated again.
local function markDrifted()
  for index, e in pairs(entries) do
    if not e.external and drives(e) and not e.dirty and e.lastEval > 0 then
      local _, spell, pet = bridge.binding(index)
      local wantSpell, wantPet = desired(e.target and e, e.matched)
      if spell ~= wantSpell or pet ~= wantPet then e.dirty = true end
    end
  end
end

-- SuperCleveRoidMacros owns macro display unless it is disabled or drives this module through
-- `C_Macro.SetMacroDisplay` (`CleveRoids.ClassicAPIMacroDisplay`).
local function refreshYield(now)
  if yieldCheckedAt and now - yieldCheckedAt < YIELD_INTERVAL then return end
  yieldCheckedAt = now
  local roids = rawget(_G, "CleveRoids")
  yielding = type(roids) == "table" and not rawget(roids, "disabled")
    and not rawget(roids, "ClassicAPIMacroDisplay")
end
local function ready() return UnitExists("player") end
local function hasPendingWork()
  if rescanPending then return true end
  for _, e in pairs(entries) do
    if e.dirty then return true end
  end
  return false
end
local function catchUp(now)
  if rescanPending then
    if type(rawget(_G, "SecureCmdOptionParse")) ~= "function" then return false end
    rescan()
    rescanPending = false
  end
  for index, e in pairs(entries) do
    if e.dirty and drives(e) then evaluate(index, e, now) end
  end
  return true
end
local function worldState()
  local mods = (IsShiftKeyDown() and 1 or 0) + (IsControlKeyDown() and 2 or 0)
    + (IsAltKeyDown() and 4 or 0)
  return table.concat({ mods, UnitGUID("mouseover") or "", UnitGUID("target") or "",
    UnitAffectingCombat("player") and 1 or 0 }, ":")
end
local function flushRepaints()
  for index, e in pairs(entries) do
    if e.needRepaint then
      e.needRepaint = false
      busy = true
      bridge.repaint(index)
      busy = false
    end
  end
end

local frame = CreateFrame("Frame")
for _, event in ipairs({ "UPDATE_MACROS", "PLAYER_ENTERING_WORLD", "SPELLS_CHANGED",
  "LEARNED_SPELL_IN_TAB", "PET_BAR_UPDATE" }) do
  frame:RegisterEvent(event)
end
frame:SetScript("OnEvent", function()
  if event == "UPDATE_MACROS" or event == "PLAYER_ENTERING_WORLD" then
    rescanPending = true
  else
    -- The engine derives every macro again on a spell list change; ours follow.
    for _, e in pairs(entries) do
      if drives(e) then e.dirty = true end
    end
  end
end)
frame:SetScript("OnUpdate", function()
  if not ready() then return end
  local now = GetTime()
  refreshYield(now)
  maintainExternal()
  if yielding then return end
  if not catchUp(now) then return end
  markDrifted()
  catchUp(now)
  local state = worldState()
  local stateChanged = state ~= lastState
  lastState = state
  for index, e in pairs(entries) do
    if drives(e) then
      local interval = e.conditional and CONDITIONAL_INTERVAL or STATIC_INTERVAL
      if (e.conditional and stateChanged) or now - e.lastEval >= interval then
        evaluate(index, e, now)
      end
    end
  end
  flushRepaints()
end)

-- A reader arriving before the next tick gets the fresh resolution.
local function catchUpIfPending()
  if busy or not hasPendingWork() or not ready() then return end
  local now = GetTime()
  refreshYield(now)
  if yielding then return end
  inReaderCatchUp = true
  catchUp(now)
  inReaderCatchUp = false
end
-- The resolution of macro `index`: kind, target and its fields, the unit's GUID, whether the
-- answer is conditional; nil when the macro shows nothing of ours.
local function lookupEntries(index)
  local e = entries[index]
  if not e then return nil end
  local id = bridge.binding(index)
  if id ~= e.id then return nil end
  if e.external then
    if not e.target then return nil end
    local unit = e.unitToken and UnitExists(e.unitToken) and UnitGUID(e.unitToken) or e.unit
    return { kind = e.kind, target = e.target, spellID = e.spellID, isPet = e.isPet,
      itemID = e.itemID, setID = e.setID, unit = unit, conditional = false }
  end
  if yielding or not e.kind then return nil end
  if e.target then
    return { kind = e.kind, target = e.target, spellID = e.spellID, isPet = e.isPet,
      itemID = e.itemID, setID = e.setID, unit = e.unit, conditional = e.conditional }
  end
  if table.getn(e.options) == 0 and not e.none then
    -- A bare directive: whatever the engine's own derivation resolved.
    local _, spell, pet = bridge.binding(index)
    if not spell or spell <= 0 then return nil end
    return { kind = e.kind, target = "Spell", spellID = spell, isPet = pet, conditional = false }
  end
end
local function lookup(index)
  if not index then return nil end
  catchUpIfPending()
  return lookupEntries(index)
end
local function lookupPassive(index) return index and lookupEntries(index) end
-- The macro in an action slot. A number past the slot's 32 bits (a negative one, NaN, an
-- infinity) names no slot, where the DLL's cast reads one that holds nothing.
local function actionMacro(slot)
  slot = math.floor(slot)
  if slot >= 0 and slot <= 4294967295 then return bridge.action_macro(slot) end
end
local function forSlot(slot)
  slot = tonumber(slot)
  if not slot then return nil end
  local index = actionMacro(slot)
  return lookup(index), index
end

local function hasQuestionMarkIcon(index)
  local _, icon = stock.GetMacroInfo(index)
  if type(icon) ~= "string" then return false end
  local _, _, base = string.find(icon, "([^\\/]*)$")
  return string.lower(base or "") == QUESTION_MARK
end
local function hasShowTooltipDirective(index)
  local text = body(index)
  return text ~= nil and parseBody(text).kind == "ShowTooltip"
end
-- Deviation: a spell shows its base icon; ClassicAPI shows the active icon of a toggle that is
-- up (a stance, an auto-repeat), which the layer cannot read for a spell outside its own slot.
local function resolvedIcon(info)
  if info.target == "Spell" then return C_Spell.GetSpellTexture(info.spellID) end
  if info.target == "Item" then return GetItemIcon(info.itemID) end
  if info.target == "EquipmentSet" then
    local _, path = C_EquipmentSet.GetEquipmentSetInfo(info.setID)
    if not path then return nil end
    local _, _, base = string.find(path, "([^\\/]*)$")
    return "Interface\\Icons\\" .. base
  end
end
-- The macro icon getter: a question-mark macro shows what it resolved to.
local function macroIcon(index, icon)
  if not icon or icon == "" or not hasQuestionMarkIcon(index) then return icon end
  local info = lookupPassive(index)
  return info and resolvedIcon(info) or icon
end

function GetMacroInfo(index)
  local name, icon, text, isLocal = stock.GetMacroInfo(index)
  if name and tonumber(index) then icon = macroIcon(math.floor(tonumber(index)), icon) end
  return name, icon, text, isLocal
end
function GetActionTexture(slot)
  local texture = stock.GetActionTexture(slot)
  local index = tonumber(slot) and bridge.action_macro(math.floor(tonumber(slot)))
  if index and texture then
    catchUpIfPending()
    return macroIcon(index, texture)
  end
  return texture
end
local function itemTarget(slot)
  local info = forSlot(slot)
  if info and info.target == "Item" then return info end
end
function GetActionCooldown(slot)
  local info = itemTarget(slot)
  if not info then return stock.GetActionCooldown(slot) end
  return GetItemCooldown(info.itemID)
end
function GetActionCount(slot)
  local info = itemTarget(slot)
  if not info then return stock.GetActionCount(slot) end
  return C_Item.GetItemCount(info.itemID) or 0
end
-- Ammo, a thrown weapon, or an on-use spell that spends its charges.
local function consumable(itemID)
  local data = C_Item.GetItemDataByID(itemID)
  if not data then return false end
  if data.inventoryType == 24 or data.inventoryType == 25 then return true end
  for _, spell in ipairs(data.spells or {}) do
    if spell.id and spell.id ~= 0 and spell.trigger == 0 and (spell.charges or 0) < 0 then
      return true
    end
  end
  return false
end
function IsConsumableAction(slot)
  local info = itemTarget(slot)
  if not info then return stock.IsConsumableAction(slot) end
  return consumable(info.itemID) and 1 or nil
end
-- A macro aimed at a unit (the matched clause's `@unit`, or a publisher's) is range-checked
-- against that unit instead of the target.
function IsActionInRange(slot, ...)
  local index = tonumber(slot) and bridge.action_macro(math.floor(tonumber(slot)))
  local info = lookupPassive(index)
  if info and info.unit and info.target == "Spell" and not info.isPet then
    local inRange = C_Spell.IsSpellInRange(info.spellID, info.unit)
    if inRange == false then return 0 end
    if inRange == true then return 1 end
  end
  return stock.IsActionInRange(slot, unpack(arg, 1, arg.n))
end

-- `GetMacroSpell(macroSlot)`: the macro's cached spell as name, rank ("" for none) and ID;
-- nothing for none or a value that named nothing.
function GetMacroSpell(slot)
  if tonumber(slot) == nil then error("Usage: GetMacroSpell(macroSlot)", 0) end
  slot = math.floor(tonumber(slot))
  if not (slot >= 1 and slot <= MAX_MACROS) then return end
  local id, spell = bridge.binding(slot)
  if not id or not spell or spell <= 0 then return end
  local name, rank = GetSpellInfo(spell)
  if not name then return end
  return name, rank or "", spell
end
-- `GetMacroItem(macroSlot)`: the item a macro shows, as the carried item's name and link, else
-- the cached record's; nothing for a spell or no directive.
function GetMacroItem(slot)
  if tonumber(slot) == nil then error("Usage: GetMacroItem(macroSlot)", 0) end
  slot = math.floor(tonumber(slot))
  if slot < 1 or slot > MAX_MACROS then return end
  local info = lookup(slot)
  if not info or info.target ~= "Item" then return end
  local kind, a, b = bridge.find_place(info.itemID)
  local link
  if kind == "worn" then
    link = GetInventoryItemLink("player", a)
  elseif kind == "bag" then
    link = GetContainerItemLink(a, b)
  end
  if link then
    local _, _, name = string.find(link, "|h%[(.-)%]|h")
    if name then return name, link end
  end
  local name, plain = GetItemInfo(info.itemID)
  if name and plain then return name, plain end
end
C_Macro = C_Macro or {}
-- `C_Macro.GetMacroIcon(macroSlot)`: the icon the macro's button shows.
function C_Macro.GetMacroIcon(slot)
  if tonumber(slot) == nil then error("Usage: C_Macro.GetMacroIcon(macroSlot)", 0) end
  slot = math.floor(tonumber(slot))
  if slot < 1 or slot > MAX_MACROS then return end
  local _, icon = GetMacroInfo(slot)
  if icon and icon ~= "" then return icon end
end

-- Publishing.
local function publish(index, value, options)
  if index < 1 or index > MAX_MACROS or not ready() then return false end
  local id = bridge.binding(index)
  if not id then return false end
  local e = entries[index]
  if not e or not e.external or e.id ~= id then
    e = { id = id, external = true, options = {}, types = {}, lastEval = 0 }
    entries[index] = e
  end
  local text = body(index)
  e.untilEdit = options.untilEdit
  e.body = options.untilEdit and text or nil
  e.kind = parseBody(text).kind == "ShowTooltip" and "ShowTooltip" or "Show"
  local matched = value ~= nil and value ~= ""
  local r
  if matched then
    if options.accept == "Spell" then
      r = resolveSpell(value)
    else
      r = resolveValue(value, true, options.accept == "Item")
    end
  end
  e.unitToken = options.liveUnit and options.unit or nil
  if r then r.unit = not options.liveUnit and unitGuid(options.unit) or nil end
  busy = true
  applyResolution(index, e, r, matched)
  busy = false
  return e.target ~= nil
end
local function release(index)
  local e = entries[index]
  if not e or not e.external then return end
  entries[index] = nil
  rescanPending = true
  bridge.engine_parse(index)
  if ready() then
    busy = true
    bridge.repaint(index)
    busy = false
  end
end
local function macroSlotArg(value)
  if type(value) == "number" or (type(value) == "string" and tonumber(value)) then
    local n = math.floor(tonumber(value))
    if n >= 1 and n <= MAX_MACROS and GetMacroInfo(n) then return n end
    return nil
  end
  if type(value) == "string" then
    local n = GetMacroIndexByName(value)
    if n and n > 0 then return n end
  end
end
function C_Macro.SetMacroDisplay(slot, ...)
  if tonumber(slot) == nil then error("Usage: C_Macro.SetMacroDisplay(macroSlot, value [, unit])", 0) end
  slot = math.floor(tonumber(slot))
  if arg.n < 1 or arg[1] == nil then
    if slot >= 1 and slot <= MAX_MACROS then release(slot) end
    return false
  end
  local value = arg[1]
  if type(value) == "number" then value = tostring(value) end
  if type(value) ~= "string" then value = nil end
  local options = {}
  if value and value ~= "" and (type(arg[2]) == "string" or type(arg[2]) == "number") then
    options.unit, options.liveUnit = tostring(arg[2]), true
  end
  return publish(slot, value, options)
end
local function setMacroValue(accept, usage, macro, value, target)
  if type(value) ~= "string" and type(value) ~= "number" then error(usage, 0) end
  local slot = macroSlotArg(macro)
  if not slot then return end
  local unit = (type(target) == "string" or type(target) == "number") and tostring(target) or nil
  return publish(slot, tostring(value), { accept = accept, unit = unit, untilEdit = true }) and 1 or nil
end
function SetMacroSpell(macro, value, target)
  return setMacroValue("Spell", "Usage: SetMacroSpell(macro, spell [,target])", macro, value, target)
end
function SetMacroItem(macro, value, target)
  return setMacroValue("Item", "Usage: SetMacroItem(macro, item [,target])", macro, value, target)
end

-- `C_ActionBar.IsMacroActionWithShowTooltip(actionID)`.
C_ActionBar = C_ActionBar or {}
function C_ActionBar.IsMacroActionWithShowTooltip(slot)
  if tonumber(slot) == nil then
    error("Usage: C_ActionBar.IsMacroActionWithShowTooltip(actionID)", 0)
  end
  local index = actionMacro(tonumber(slot))
  return index ~= nil and hasShowTooltipDirective(index)
end

-- The item behind a slot (4.3.4's `CGActionBar::GetItem`): an item action's, else the item a
-- macro shows; records peeked, never asked for.
local function slotItem(slot)
  local kind, id = GetActionInfo(slot)
  if kind == "item" then return id end
  local info = forSlot(slot)
  if info and info.target == "Item" then return info.itemID end
end
local function cachedRecord(id)
  return id and C_Item.IsItemDataCachedByID(id) and C_Item.GetItemDataByID(id)
end
local function stackable(slot)
  local data = cachedRecord(slotItem(slot))
  return data and (data.maxStackSize or 0) > 1 or false
end
-- For the slot reads of `action_reads.lua`.
bridge.slot_item, bridge.stackable = slotItem, stackable
-- The bar's own 120 slots.
function IsStackableAction(slot)
  slot = tonumber(slot)
  if slot == nil then error("Usage: IsStackableAction(slot)", 0) end
  return slot < 121 and stackable(math.floor(slot)) and 1 or nil
end
-- Nothing outside the slots, the layer's own past the bar's 120 included.
function C_ActionBar.IsStackableAction(slot)
  slot = tonumber(slot)
  if slot == nil then error("Usage: C_ActionBar.IsStackableAction(actionID)", 0) end
  if slot >= 1 and slot < 361 then return stackable(math.floor(slot)) end
end
function C_ActionBar.GetItemActionOnEquipSpellID(slot)
  if tonumber(slot) == nil then
    error("Usage: C_ActionBar.GetItemActionOnEquipSpellID(actionID)", 0)
  end
  local data = cachedRecord(slotItem(math.floor(tonumber(slot))))
  if not data then return end
  for _, spell in ipairs(data.spells or {}) do
    if spell.id and spell.id ~= 0 and spell.trigger == 1 then return spell.id end
  end
end

-- `GameTooltip:SetAction(slot)` for a macro with a directive of ours: `#showtooltip` shows the
-- resolved spell, item or set, `#show` the macro's name; the answer is whether the tooltip wants
-- to be set again (a ticking cooldown, or a conditional directive).
do
  local tooltip = tooltipMethods
  local setAction = tooltip and tooltip.SetAction
  if type(tooltip) == "table" and setAction then
    local function refresh(on) return on and 1 or nil end
    rawset(tooltip, "SetAction", function(self, slot, ...)
      if type(self) ~= "table" or tonumber(slot) == nil then
        return setAction(self, slot, unpack(arg, 1, arg.n))
      end
      local info, index = forSlot(slot)
      if not info or (info.kind ~= "Show" and info.kind ~= "ShowTooltip") then
        return setAction(self, slot, unpack(arg, 1, arg.n))
      end
      if info.kind == "Show" then
        local name = GetMacroInfo(index)
        if not name then return setAction(self, slot, unpack(arg, 1, arg.n)) end
        self:SetText(name)
        return nil
      end
      if info.target == "Spell" then
        if not GetSpellInfo(info.spellID) then return setAction(self, slot, unpack(arg, 1, arg.n)) end
        local start, duration, enable = GetActionCooldown(slot)
        self:SetSpellByID(info.spellID)
        local ticking = enable == 1 and start and start > 0 and duration and duration > 0
        return refresh(ticking or info.conditional)
      end
      if info.target == "Item" then
        local kind, a, b = bridge.find_place(info.itemID)
        local more
        if kind == "worn" then
          more = self:SetInventoryItem("player", a)
        elseif kind == "bag" then
          more = self:SetBagItem(a, b)
        else
          more = self:SetHyperlink("item:" .. info.itemID .. ":0:0:0:0:0:0:0")
        end
        if info.conditional then return 1 end
        return more
      end
      if info.target == "EquipmentSet" then
        local name = C_EquipmentSet.GetEquipmentSetInfo(info.setID)
        if not name then return nil end
        self:SetEquipmentSet(name)
        return 1
      end
      return setAction(self, slot, unpack(arg, 1, arg.n))
    end)
  end
end

-- `GetMacroInfo`, `EditMacro`, `PickupMacro` and `DeleteMacro` take a macro's name as well as its
-- index (`macro/ByName.cpp`): a string that is no number becomes the index GetMacroIndexByName
-- finds, 0 for an unknown name, which each of the four treats as any index out of range
-- (GetMacroInfo answers nils, the others do nothing). Everything else stays the function's own.
do
  local indexByName = GetMacroIndexByName
  for _, name in ipairs({ "GetMacroInfo", "EditMacro", "PickupMacro", "DeleteMacro" }) do
    local inner = _G[name]
    _G[name] = function(...)
      local macro = ...
      if type(macro) == "string" and not tonumber(macro) then
        return inner(indexByName(macro), select(2, ...))
      end
      return inner(...)
    end
  end
end
