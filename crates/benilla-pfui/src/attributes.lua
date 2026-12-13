-- Frame attributes: a case-free name -> value store per frame, `OnAttributeChanged`, and the
-- unit-button click a `type*` attribute wires. SetAttribute fires OnAttributeChanged as
-- (self, name, value) with this/arg1/arg2, with no recursion guard, a handler's error reported
-- and not raised; SetAttributeNoHandler and ClearAttribute fire nothing. A string `unit` makes the
-- frame hoverable for the mouseover the host reads. A string `type*` attribute (an optional
-- alt-/ctrl-/shift- prefix, "type", an optional button digit 1-5) installs the click handler on
-- the frame's OnClick, chaining the handler it replaces; a later SetScript replaces it in turn
-- and the next `type*` set wires it again. A click resolves one verb from the modified
-- attributes and owns the click when the verb acts; otherwise the chained handler runs.
-- Follows ClassicAPI's `frame/Attributes.cpp`.
local native, invoke, actions = ...
local error = error
local attributes = setmetatable({}, { __mode = 'k' })
local handlers = setmetatable({}, { __mode = 'k' })
-- Our click closures, so a re-wire never wraps its own.
local ours = setmetatable({}, { __mode = 'k' })
local getScript, setScript, hasScript = native.GetScript, native.SetScript, native.HasScript
local methods = {}
local function store(frame)
  attributes[frame] = attributes[frame] or {}
  return attributes[frame]
end
local function isString(v) return type(v) == 'string' or type(v) == 'number' end
local function frameName(frame)
  return (type(frame) == 'table' and frame.GetName and frame:GetName()) or '<unnamed>'
end
-- An optional prefix of alt-/ctrl-/shift-, then "type", then nothing or one digit 1 to 5.
local function isTypeAttribute(name)
  local rest, advanced = name, true
  while advanced do
    advanced = false
    for _, p in ipairs({ 'alt-', 'ctrl-', 'shift-' }) do
      if string.sub(rest, 1, string.len(p)) == p then rest, advanced = string.sub(rest, string.len(p) + 1), true end
    end
  end
  return rest == 'type' or string.find(rest, '^type[1-5]$') ~= nil
end

local function wireClick(frame)
  local current = getScript(frame, 'OnClick')
  if current and ours[current] then return end
  local function onClick(self, button, ...)
    if not methods.click(frame, button) and current then current(self, button, unpack(arg, 1, arg.n)) end
  end
  ours[onClick] = true
  pcall(setScript, frame, 'OnClick', onClick)
end

-- (self, name, value): the value must be present; SetAttribute("x", nil) clears.
local function set(self, fire, usage, name, value, count)
  if not isString(name) or count < 2 then error(string.format(usage, frameName(self)), 0) end
  local key = string.lower(tostring(name))
  store(self)[key] = value
  if key == 'unit' then
    if type(value) == 'string' then pcall(self.EnableMouse, self, true) end
  elseif type(value) == 'string' and isTypeAttribute(key) then
    wireClick(self)
  end
  local callback = fire and handlers[self]
  if callback then pcall(invoke, self, callback, key, value) end
end
function methods:SetAttribute(...)
  set(self, true, 'Usage: %s:SetAttribute("name", value)', arg[1], arg[2], arg.n)
end
function methods:SetAttributeNoHandler(...)
  set(self, false, 'Usage: %s:SetAttributeNoHandler("name", value)', arg[1], arg[2], arg.n)
end
-- True when the attribute was set; fires no OnAttributeChanged.
function methods:ClearAttribute(name)
  if not isString(name) then error(string.format('Usage: %s:ClearAttribute("name")', frameName(self)), 0) end
  local own = store(self)
  local key = string.lower(tostring(name))
  local existed = own[key] ~= nil
  own[key] = nil
  return existed
end
-- With exactly three arguments and a string name: prefix..name..suffix, "*"..name..suffix,
-- prefix..name.."*", "*"..name.."*", then name; a nil prefix or suffix is empty.
function methods:GetAttribute(...)
  local own = store(self)
  if arg.n == 3 and isString(arg[2]) then
    local prefix = isString(arg[1]) and string.lower(tostring(arg[1])) or ''
    local name = string.lower(tostring(arg[2]))
    local suffix = isString(arg[3]) and string.lower(tostring(arg[3])) or ''
    for _, key in ipairs({ prefix .. name .. suffix, '*' .. name .. suffix,
      prefix .. name .. '*', '*' .. name .. '*', name }) do
      if own[key] ~= nil then return own[key] end
    end
    return nil
  end
  if not isString(arg[1]) then error(string.format('Usage: %s:GetAttribute("name")', frameName(self)), 0) end
  return own[string.lower(tostring(arg[1]))]
end
function methods:SetScript(kind, callback)
  if type(kind) == 'string' and string.lower(kind) == 'onattributechanged' then
    if callback ~= nil and type(callback) ~= 'function' then error('script must be a function or nil', 0) end
    handlers[self] = callback
    return
  end
  return setScript(self, kind, callback)
end
function methods:GetScript(kind)
  if type(kind) == 'string' and string.lower(kind) == 'onattributechanged' then return handlers[self] end
  return getScript(self, kind)
end
function methods:HasScript(kind)
  if type(kind) == 'string' and string.lower(kind) == 'onattributechanged' then return 1 end
  return hasScript(self, kind)
end
-- Defined by the ClassicAPI addon, which replaces this one at its load.
local dropdown
function ClassicAPI_ToggleUnitMenu(unit)
  if not UnitExists(unit) then return end
  if not dropdown then
    dropdown = CreateFrame('Frame', 'BenillaPfuiUnitDropDown', UIParent, 'UIDropDownMenuTemplate')
  end
  local which = UnitIsUnit(unit, 'player') and 'SELF' or UnitIsUnit(unit, 'pet') and 'PET'
    or UnitIsPlayer(unit) and (UnitInParty(unit) and 'PARTY' or 'PLAYER') or 'RAID_TARGET_ICON'
  local name = which == 'RAID_TARGET_ICON' and RAID_TARGET_ICON or UnitName(unit)
  dropdown.unit = unit
  dropdown.name = name
  UIDropDownMenu_Initialize(dropdown, function()
    UnitPopup_ShowMenu(dropdown, which, unit, name)
  end, 'MENU')
  ToggleDropDownMenu(1, nil, dropdown, 'cursor', 0, 0)
end

local suffixes = { rightbutton = '2', middlebutton = '3', button4 = '4', button5 = '5' }
-- The C integer a value reads as (strtol for a string), or nil.
local function toInt(v)
  if type(v) == 'number' then
    if v >= 0 then return math.floor(v) end
    return math.ceil(v)
  end
  if type(v) == 'string' then
    local _, _, digits = string.find(v, '^%s*([+-]?%d+)')
    return digits and tonumber(digits) or nil
  end
end
local function isCursor(unit) return type(unit) == 'string' and string.lower(unit) == 'cursor' end
-- One verb per click; true when it owned the click.
function methods.click(frame, button)
  local suffix = suffixes[string.lower(tostring(button or ''))] or '1'
  local prefix = (IsAltKeyDown() and 'alt-' or '') .. (IsControlKeyDown() and 'ctrl-' or '')
    .. (IsShiftKeyDown() and 'shift-' or '')
  local own = store(frame)
  -- prefix..name..suffix, then name..suffix, then name.
  local function raw(name)
    for _, key in ipairs({ prefix .. name .. suffix, name .. suffix, name }) do
      if own[key] ~= nil then return own[key] end
    end
  end
  local function text(name)
    for _, key in ipairs({ prefix .. name .. suffix, name .. suffix, name }) do
      if isString(own[key]) then return tostring(own[key]) end
    end
  end
  local function int(name)
    for _, key in ipairs({ prefix .. name .. suffix, name .. suffix, name }) do
      local n = toInt(own[key])
      if n then return n end
    end
  end
  local verb = text('type')
  if verb == nil then return false end
  local unit = text('unit')
  verb = string.lower(verb)
  if verb == 'target' then
    if not unit then return false end
    if string.lower(unit) == 'none' then ClearTarget()
    elseif SpellIsTargeting() then SpellTargetUnit(unit)
    elseif CursorHasItem() then DropItemOnUnit(unit)
    else TargetUnit(unit) end
  elseif verb == 'assist' then
    if not unit then return false end
    AssistUnit(unit)
  elseif verb == 'focus' then
    if not unit then return false end
    if string.lower(unit) == 'none' then ClearFocus() else FocusUnit(unit) end
  elseif verb == 'spell' then
    local spell = int('spell') or text('spell')
    if spell == nil then return false end
    -- An ID casts that exact rank, at the unit or on the current target; a name with no unit
    -- goes through the global CastSpellByName.
    if isCursor(unit) then C_Spell.CastAtCursor(spell)
    elseif unit or type(spell) == 'number' then actions.spell(spell, unit)
    else CastSpellByName(spell) end
  elseif verb == 'item' then
    local item = text('item')
    if item ~= nil then
      local _, _, bag, slot = string.find(item, '^%s*([+-]?%d+)%s+([+-]?%d+)[ \t]*$')
      if bag then UseContainerItem(tonumber(bag), tonumber(slot))
      elseif isCursor(unit) then C_Item.UseAtCursor(item)
      else actions.item(item, unit) end
    else
      local bag, slot = int('bag'), int('slot')
      if not (bag and slot) then return false end
      UseContainerItem(bag, slot)
    end
  elseif verb == 'macro' then
    local body = text('macrotext')
    if body ~= nil then actions.macro(body, false, unit, button)
    else
      local saved = text('macro')
      if saved == nil then return false end
      return actions.macro(saved, true, unit, button) and true or false
    end
  elseif verb == 'stop' or verb == 'stopcasting' then SpellStopCasting()
  elseif verb == 'action' then
    local slot = int('action')
    if not slot then return false end
    UseAction(slot)
  elseif verb == 'pet' then
    local index = int('action')
    if not index then return false end
    CastPetAction(index)
  elseif verb == 'click' then
    local delegate = raw('clickbutton')
    if type(delegate) ~= 'table' or type(delegate.Click) ~= 'function' then return false end
    delegate:Click(button)
  elseif verb == 'menu' or verb == 'togglemenu' then
    if SpellIsTargeting() then SpellStopTargeting(); return true end
    if not unit then return false end
    ClassicAPI_ToggleUnitMenu(unit)
  else
    -- A custom action: a function stored as a raw field of the frame named by the verb.
    local custom = rawget(frame, verb)
    if type(custom) ~= 'function' then return false end
    custom(frame, unit, button)
  end
  return true
end
-- The unit a hovered frame with attributes stands for: FrameXML's
-- `SecureButton_GetModifiedUnit(frame)` under the error handler, so `unitsuffix` and modified
-- `unit` attributes count.
function methods.hoveredUnit()
  local frame = GetMouseFocus()
  if not (frame and attributes[frame]) then return nil end
  local resolve = SecureButton_GetModifiedUnit
  if type(resolve) ~= 'function' then return nil end
  local ok, unit = xpcall(function() return resolve(frame) end, geterrorhandler())
  if ok and type(unit) == 'string' and unit ~= '' then return unit end
end
return methods
