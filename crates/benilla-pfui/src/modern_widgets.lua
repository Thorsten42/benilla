-- Widget methods a ClassicAPI client adds to 1.12's, which its Lua addon and pfUI call. A flag
-- this engine does not draw (clipping, alpha gradients, masks) is kept, so its getter answers.
-- Follows ClassicAPI's files named at each method (`frame/Modern.cpp` and the rest of `frame/`,
-- `texture/`, `fontstring/Metrics.cpp`, `statusbar/`, `slider/`, `model/Camera.cpp`).
local tables, tileEngine, textEngine, mouseHalves, shapeEngine, host = ...
-- Each table takes a method only where it has none: a native one stays.
local function adding(target)
  return setmetatable({}, {
    __index = target,
    __newindex = function(_, name, func)
      if target[name] == nil then rawset(target, name, func) end
    end,
  })
end
local frame, button = adding(tables.frame), adding(tables.button)
local editbox, slider = adding(tables.editbox), adding(tables.slider)
local statusbar, texture = adding(tables.statusbar), adding(tables.texture)
local fontstring, model = adding(tables.fontstring), adding(tables.model)
local regions = {frame, texture, fontstring, adding(tables.title), adding(tables.region)}

-- ClassicAPI calls a frame's __index, which the reference has as a function and this client as
-- the method table, so a table at the end of a chain answers a call. The rest get it from
-- frame_meta_for, whose links replace any metatable set here.
local callable = {__call = function(methods, _, key) return methods[key] end}
for _, name in ipairs({"frame", "texture", "fontstring", "title", "region"}) do
  setmetatable(tables[name], callable)
end

local state = setmetatable({}, {__mode = "k"})
local function flags(object)
  local own = state[object]
  if not own then own = {}; state[object] = own end
  return own
end
local function setter(name)
  return function(self, value) flags(self)[name] = value end
end
local function getter(name, default)
  return function(self)
    local value = flags(self)[name]
    if value == nil then return default end
    return value
  end
end

-- Regions: the rect, one point by name, and the cursor over it.
-- `GetRect()` (`frame/Modern.cpp`): left and bottom from the edge getters, the unscaled extents;
-- nothing for a region with no resolved rect.
local function rect(self)
  local left = self:GetLeft()
  if left == nil then return end
  return left, self:GetBottom(), self:GetUnscaledWidth(), self:GetUnscaledHeight()
end
local function points(self)
  local list = {}
  for i = 1, self:GetNumPoints() do
    local point, relative, relativePoint, x, y = self:GetPoint(i)
    list[i] = {point, relative, relativePoint, x, y}
  end
  return list
end
local region = {}
region.GetRect = rect
-- `GetScaledRect()`: the rect times the effective scale, nothing without one.
function region:GetScaledRect()
  local left, bottom, width, height = rect(self)
  if left == nil then return end
  local scale = self:GetEffectiveScale()
  return left * scale, bottom * scale, width * scale, height * scale
end
-- Per-point anchors (`frame/Points.cpp`). A point name is one of the nine, in any case, else the
-- method's usage error with the region's name.
local POINTS = {
  TOPLEFT = true, TOP = true, TOPRIGHT = true, LEFT = true, CENTER = true, RIGHT = true,
  BOTTOMLEFT = true, BOTTOM = true, BOTTOMRIGHT = true,
}
local function displayName(self) return self:GetName() or '<unnamed>' end
local function pointArg(self, name, usage)
  name = type(name) == 'number' and tostring(name) or name
  local point = type(name) == 'string' and string.upper(name)
  if not (point and POINTS[point]) then
    error(string.format(usage, displayName(self)), 0)
  end
  return point
end
-- `IsRectValid()`: true exactly when GetLeft answers a number.
function region:IsRectValid() return self:GetLeft() ~= nil end
-- `GetPointByName(point)`: GetPoint's returns for that anchor, nothing when it has none.
function region:GetPointByName(name)
  local point = pointArg(self, name, 'Usage: %s:GetPointByName("point")')
  for _, p in ipairs(points(self)) do
    if p[1] == point then return p[1], p[2], p[3], p[4], p[5] end
  end
end
-- `ClearPoint(point)`: drops that anchor, the others kept.
function region:ClearPoint(name)
  local point = pointArg(self, name, 'Usage: %s:ClearPoint("point")')
  local kept, found = {}, false
  for _, p in ipairs(points(self)) do
    if p[1] == point then found = true else tinsert(kept, p) end
  end
  if not found then return end
  self:ClearAllPoints()
  for _, p in ipairs(kept) do self:SetPoint(p[1], p[2], p[3], p[4], p[5]) end
end
-- `AdjustPointsOffset(x, y)`: every anchor re-set with its offset moved; `ClearPointsOffset()`:
-- every offset 0.
function region:AdjustPointsOffset(dx, dy)
  if tonumber(dx) == nil or tonumber(dy) == nil then
    error(string.format('Usage: %s:AdjustPointsOffset(x, y)', displayName(self)), 0)
  end
  dx, dy = tonumber(dx), tonumber(dy)
  for _, p in ipairs(points(self)) do
    self:SetPoint(p[1], p[2], p[3], (p[4] or 0) + dx, (p[5] or 0) + dy)
  end
end
function region:ClearPointsOffset()
  for _, p in ipairs(points(self)) do self:SetPoint(p[1], p[2], p[3], 0, 0) end
end
-- `SetToDefaults()` (`frame/Defaults.cpp`): a frame, texture or font string back in the state its
-- class constructs it in, each value through the object's own method where its type has it.
-- Deviation: scripts and attributes stay. ClassicAPI empties every script slot, and the menu
-- template's XML `OnUpdate` must outlive the reset a pool gives a new frame here (logged for
-- brues); a font string keeps its font (no engine call unlinks it).
local function call(self, name, ...)
  local method = self[name]
  if type(method) == 'function' then method(self, unpack(arg, 1, arg.n)) end
end
local function ask(self, name)
  local method = self[name]
  return type(method) == 'function' and method(self) and true or false
end
local function resetRegion(self)
  call(self, 'ClearAllPoints')
  call(self, 'SetWidth', 0)
  call(self, 'SetHeight', 0)
  call(self, 'SetAlpha', 1)
  call(self, 'SetPassThroughButtons')
  call(self, 'Show')
end
local function clearButtonTexture(self, getter, highlight)
  local get = self[getter]
  local texture = type(get) == 'function' and get(self)
  if type(texture) ~= 'table' then return end
  call(texture, 'SetTexture', nil)
  if highlight then
    call(texture, 'SetDrawLayer', 'HIGHLIGHT')
    call(texture, 'SetBlendMode', 'ADD')
  end
end
local function resetFrame(self)
  resetRegion(self)
  local parent = self:GetParent()
  call(self, 'SetScale', 1)
  call(self, 'SetFrameStrata', 'MEDIUM')
  call(self, 'SetUsingParentLevel', false)
  call(self, 'SetFrameLevel', parent and parent:GetFrameLevel() + 1 or 0)
  call(self, 'EnableMouse', false)
  call(self, 'SetPropagateMouseMotion', false)
  call(self, 'SetPropagateMouseClicks', false)
  call(self, 'SetPropagateKeyboardInput', false)
  if ask(self, 'IsMovable') or ask(self, 'IsResizable') then call(self, 'SetUserPlaced', false) end
  call(self, 'SetMovable', false)
  call(self, 'SetResizable', false)
  call(self, 'SetClampedToScreen', false)
  call(self, 'SetClampRectInsets', 0, 0, 0, 0)
  call(self, 'SetHitRectInsets', 0, 0, 0, 0)
  call(self, 'SetMinResize', 0, 0)
  call(self, 'SetMaxResize', 0, 0)
  call(self, 'SetToplevel', false)
  call(self, 'SetClipsChildren', false)
  call(self, 'ClearAlphaGradient')
  call(self, 'SetHyperlinksEnabled', false)
  call(self, 'SetDontSavePosition', false)
  call(self, 'SetID', 0)
  for _, layer in ipairs({ 'BACKGROUND', 'BORDER', 'ARTWORK', 'OVERLAY' }) do
    call(self, 'EnableDrawLayer', layer)
  end
  call(self, 'DisableDrawLayer', 'HIGHLIGHT')
  if self:IsObjectType('StatusBar') then
    call(self, 'SetOrientation', 'HORIZONTAL')
    call(self, 'SetFillStyle', 'STANDARD')
    call(self, 'SetReverseFill', false)
    call(self, 'SetMinMaxValues', 0, 1)
    call(self, 'SetValue', 0)
    call(self, 'SetStatusBarColor', 1, 1, 1, 1)
    call(self, 'SetStatusBarDesaturation', 0)
    call(self, 'SetRotatesTexture', false)
  elseif self:IsObjectType('ScrollFrame') then
    call(self, 'SetHorizontalScroll', 0)
    call(self, 'SetVerticalScroll', 0)
  elseif self:IsObjectType('EditBox') then
    call(self, 'SetText', '')
    call(self, 'SetTextColor', 1, 1, 1, 1)
    call(self, 'SetShadowColor', 0, 0, 0, 1)
    call(self, 'SetShadowOffset', 0, 0)
    call(self, 'SetSpacing', 0)
    call(self, 'SetJustifyH', 'LEFT')
    call(self, 'SetJustifyV', 'MIDDLE')
    call(self, 'SetIndentedWordWrap', false)
    call(self, 'SetAutoFocus', true)
    call(self, 'SetMultiLine', false)
    call(self, 'SetNumeric', false)
    call(self, 'SetPassword', false)
    call(self, 'SetBlinkSpeed', 0.5)
    call(self, 'SetTextInsets', 0, 0, 0, 0)
    call(self, 'SetMaxBytes', 0)
    call(self, 'SetMaxLetters', 0)
    call(self, 'Enable')
    call(self, 'ClearFocus')
  end
  if not self:IsObjectType('Button') then return end
  local label = self.GetFontString and self:GetFontString()
  -- The text goes through the font string itself, which refuses a string with no font: with
  -- no font it holds no text.
  if label then pcall(label.SetText, label, nil) end
  call(self, 'SetNormalFontObject', nil)
  call(self, 'SetHighlightFontObject', nil)
  call(self, 'SetDisabledFontObject', nil)
  call(self, 'Enable')
  call(self, 'UnlockHighlight')
  call(self, 'SetButtonState', 'NORMAL')
  call(self, 'SetMotionScriptsWhileDisabled', false)
  call(self, 'SetPushedTextOffset', 0, 0)
  call(self, 'RegisterForClicks', 'LeftButtonUp')
  call(self, 'RegisterForMouse', 'AnyUp', 'AnyDown')
  clearButtonTexture(self, 'GetNormalTexture', false)
  clearButtonTexture(self, 'GetPushedTexture', false)
  clearButtonTexture(self, 'GetDisabledTexture', false)
  clearButtonTexture(self, 'GetHighlightTexture', true)
  call(self, 'SetChecked', false)
end
local function resetTexture(self)
  resetRegion(self)
  call(self, 'SetTexture', nil)
  call(self, 'ClearTextureSlice')
  call(self, 'SetTexCoord', 0, 1, 0, 1)
  call(self, 'SetVertexColor', 1, 1, 1, 1)
  call(self, 'SetBlendMode', 'BLEND')
  call(self, 'SetDesaturation', 0)
  call(self, 'SetRotation', 0, 0.5, 0.5)
  call(self, 'SetHorizTile', false)
  call(self, 'SetVertTile', false)
  call(self, 'SetDrawLayer', 'BACKGROUND')
end
local function resetFontString(self)
  pcall(self.SetText, self, nil)
  resetRegion(self)
  call(self, 'SetTextColor', 1, 1, 1, 1)
  call(self, 'SetShadowColor', 0, 0, 0, 1)
  call(self, 'SetShadowOffset', 0, 0)
  call(self, 'SetJustifyH', 'CENTER')
  call(self, 'SetJustifyV', 'MIDDLE')
  call(self, 'SetSpacing', 0)
  call(self, 'SetWordWrap', true)
  call(self, 'SetNonSpaceWrap', false)
  call(self, 'SetIndentedWordWrap', false)
  call(self, 'SetMaxLines', 0)
  call(self, 'SetRotation', 0)
  call(self, 'SetDrawLayer', 'BACKGROUND')
  call(self, 'ClearAlphaGradient')
end
function region:SetToDefaults()
  if self:IsObjectType('Frame') then
    resetFrame(self)
  elseif self:IsObjectType('Texture') then
    resetTexture(self)
  elseif self:IsObjectType('FontString') then
    resetFontString(self)
  end
  state[self] = nil
end
-- Parent keys (`frame/ParentKey.cpp`): the string key the parent's table holds the region under,
-- found by a raw walk of that table, an upper-case key over a lower-case one.
local function startsUpper(key) return string.find(key, '^[A-Z]') ~= nil end
local function findKey(self)
  local parent = self:GetParent()
  if type(parent) ~= 'table' then return nil end
  local found
  local key, value = next(parent)
  while key ~= nil do
    if type(key) == 'string' and value == self and (not found or (startsUpper(key) and not startsUpper(found))) then
      found = key
    end
    key, value = next(parent, key)
  end
  return found
end
local function clearKeys(self)
  local parent = self:GetParent()
  if type(parent) ~= 'table' then return end
  local key = findKey(self)
  while key do
    parent[key] = nil
    key = findKey(self)
  end
end
function region:GetParentKey() return findKey(self) end
-- `SetParentKey(parentKey [, clearOtherKeys])`: parent[parentKey] = self (its __newindex runs);
-- an empty key or no parent writes nothing.
function region:SetParentKey(key, clearOthers)
  if type(key) ~= 'string' and type(key) ~= 'number' then
    error('Usage: self:SetParentKey(parentKey [, clearOtherKeys])', 0)
  end
  key = tostring(key)
  if clearOthers then clearKeys(self) end
  local parent = self:GetParent()
  if key == '' or parent == nil then return end
  parent[key] = self
end
function region:ClearParentKey() clearKeys(self) end
-- `GetDebugName([preferParentKey])` (`frame/DebugName.cpp`): the global name (unless
-- `preferParentKey` and a parent), else the parent's debug name and the key, or the table's
-- address in lower-case hex; "Parent, Name" for a named region with no key; the address alone
-- with no parent; "" under a parent whose name is "".
local function address(object) return (string.gsub(tostring(object), '^%a+: 0?x?', '')) end
function region:GetDebugName(preferKey)
  preferKey = preferKey and true or false
  local name, parent = self:GetName(), self:GetParent()
  if name and (not preferKey or parent == nil) then return name end
  local key = findKey(self)
  local hasKey = key ~= nil
  if not hasKey then key = string.lower(address(self)) end
  if parent == nil then return key end
  local parentName = parent.GetDebugName and parent:GetDebugName(preferKey) or address(parent)
  if parentName == '' then return '' end
  if not hasKey and name then return parentName .. ', ' .. name end
  return parentName .. '.' .. key
end
-- `IsMouseOver([top, bottom, left, right])`: the cursor strictly inside the rect, each edge moved by
-- its offset (a non-number is 0); false with no rect. The cursor is divided by the effective
-- scale, as the edges are.
function region:IsMouseOver(top, bottom, left, right)
  local x0, x1, y1, y0 = self:GetLeft(), self:GetRight(), self:GetTop(), self:GetBottom()
  local scale = self:GetEffectiveScale()
  if not (x0 and x1 and y1 and y0) or scale == 0 then return false end
  local x, y = GetCursorPosition()
  x, y = x / scale, y / scale
  x0, x1 = x0 + (tonumber(left) or 0), x1 + (tonumber(right) or 0)
  y0, y1 = y0 + (tonumber(bottom) or 0), y1 + (tonumber(top) or 0)
  return x > x0 and x < x1 and y > y0 and y < y1
end
for _, methods in ipairs(regions) do
  for name, func in pairs(region) do methods[name] = func end
end
-- `texture:GetScale()` / `GetEffectiveScale()` and the font string pair: a region carries no
-- scale of its own, so 1, and its layout scale is its frame's effective scale. IsMouseOver and
-- GetScaledRect read it.
for _, methods in ipairs({texture, fontstring}) do
  function methods:GetScale()
    if type(self) ~= 'table' then return end
    return 1
  end
  function methods:GetEffectiveScale()
    if type(self) ~= 'table' then return end
    local parent = self:GetParent()
    return parent and parent.GetEffectiveScale and parent:GetEffectiveScale() or 1
  end
end

-- Frames.
-- The engine's loose flag reader (`0x6F1C10`, ClassicAPI's `ToFlag`): no argument is `default`,
-- nil false, a boolean itself, a number nonzero once truncated, a string by its first character
-- (0, f, n false; 1-9, t, y true, in any case) or the words off/disabled and on/enabled in any
-- case; anything else `default`.
local FIRST = {['0'] = false, f = false, n = false, t = true, y = true}
local WORDS = {off = false, disabled = false, on = true, enabled = true}
local function looseFlag(count, value, default)
  if count < 1 then return default end
  local kind = type(value)
  if kind == 'nil' then return false end
  if kind == 'boolean' then return value end
  if kind == 'number' then return value ~= value or value >= 1 or value <= -1 end
  if kind ~= 'string' then return default end
  local first = string.lower(string.sub(value, 1, 1))
  if first >= '1' and first <= '9' then return true end
  if FIRST[first] ~= nil then return FIRST[first] end
  local word = WORDS[string.lower(value)]
  if word ~= nil then return word end
  return default
end
local function flagSetter(name, default)
  return function(self, ...) flags(self)[name] = looseFlag(arg.n, arg[1], default) end
end
local function boolGetter(name)
  return function(self) return flags(self)[name] and true or false end
end
-- A setter whose value is required: none or nil raises its usage error.
local function required(usage, count, value)
  if count < 1 or value == nil then error(usage, 0) end
end
-- Wraps a native method in every widget table that has its own copy.
local WIDGET_TABLES = {"frame", "button", "checkbutton", "tooltip", "editbox", "slider",
  "statusbar", "model", "dressupmodel", "scrollingmessageframe"}
local function wrapNative(name, make)
  for _, key in ipairs(WIDGET_TABLES) do
    local methods = tables[key]
    local native = methods and rawget(methods, name)
    if type(native) == "function" then rawset(methods, name, make(native)) end
  end
end

-- `SetClampRectInsets(left, right, top, bottom)` (`frame/ClampRectInsets.cpp`): four numbers, all
-- zero clears them; `GetClampRectInsets()` answers them, zeros when unset. A clamped frame's
-- screen clamp keeps its rect grown by them on screen (the host's layout).
function frame:SetClampRectInsets(left, right, top, bottom)
  left, right, top, bottom = tonumber(left), tonumber(right), tonumber(top), tonumber(bottom)
  if not (left and right and top and bottom) then
    error('Usage: frame:SetClampRectInsets(left, right, top, bottom)', 0)
  end
  if left == 0 and right == 0 and top == 0 and bottom == 0 then
    flags(self).clampInsets = nil
  else
    flags(self).clampInsets = {left, right, top, bottom}
  end
  host.clamp_insets(self, left, right, top, bottom)
end
function frame:GetClampRectInsets()
  local insets = flags(self).clampInsets or {0, 0, 0, 0}
  return insets[1], insets[2], insets[3], insets[4]
end
-- `SetClipsChildren(clips)` (`frame/ClipChildren.cpp`): a value is required, read as a Lua
-- boolean. A clipping frame's regions and every frame under it draw and take the mouse only
-- inside its hit rect, intersected with each clipping ancestor's (the engine's clip).
function frame:SetClipsChildren(...)
  required('Usage: self:SetClipsChildren(clipsChildren)', arg.n, arg[1])
  flags(self).clips = arg[1] and true or false
  host.clips_children(self, flags(self).clips)
end
frame.DoesClipChildren = boolGetter("clips")
-- `SetResizeBounds(minWidth, minHeight [, maxWidth, maxHeight])`: SetMinResize, and SetMaxResize
-- when both maxima are numbers.
function frame:SetResizeBounds(minWidth, minHeight, maxWidth, maxHeight)
  if tonumber(minWidth) == nil or tonumber(minHeight) == nil then
    error('Usage: frame:SetResizeBounds(minWidth, minHeight [, maxWidth, maxHeight])', 0)
  end
  self:SetMinResize(tonumber(minWidth), tonumber(minHeight))
  if tonumber(maxWidth) ~= nil and tonumber(maxHeight) ~= nil then
    self:SetMaxResize(tonumber(maxWidth), tonumber(maxHeight))
  end
end
-- `GetBoundsRect()` (`frame/BoundsRect.cpp`, 4.3.4's walk): the smallest rect holding the frame,
-- its shown regions and, through its shown children, theirs, a scroll frame's scroll child left
-- out; in the frame's own units, nothing when the rect is empty. The walk starts from
-- {FLT_MAX, FLT_MAX, 0, 0} in screen units.
local FLT_MAX = 3.4028234663852886e38
local function grow(object, scale, box)
  local left, right = object:GetLeft(), object:GetRight()
  local top, bottom = object:GetTop(), object:GetBottom()
  if not (left and right and top and bottom) then return end
  left, right, top, bottom = left * scale, right * scale, top * scale, bottom * scale
  if left < box[1] then box[1] = left end
  if right > box[3] then box[3] = right end
  if bottom < box[2] then box[2] = bottom end
  if top > box[4] then box[4] = top end
end
local function addBounds(self, box)
  local scale = self:GetEffectiveScale()
  grow(self, scale, box)
  for _, region in ipairs({self:GetRegions()}) do
    if region:IsShown() then grow(region, scale, box) end
  end
  local scrollChild = self:IsObjectType('ScrollFrame') and self:GetScrollChild()
  for _, child in ipairs({self:GetChildren()}) do
    if child ~= scrollChild and child:IsShown() then addBounds(child, box) end
  end
end
function frame:GetBoundsRect()
  local box = {FLT_MAX, FLT_MAX, 0, 0}
  addBounds(self, box)
  if not (box[4] > box[2] and box[3] > box[1]) then return end
  local scale = self:GetEffectiveScale()
  return box[1] / scale, box[2] / scale, (box[3] - box[1]) / scale, (box[4] - box[2]) / scale
end
-- `GetEffectiveAlpha()`: the byte the frame draws with, own alpha times the parent's drawn byte,
-- truncated at each level, over 255.
function frame:GetEffectiveAlpha()
  local function drawn(at)
    local own = math.floor(at:GetAlpha() * 255)
    local parent = at:GetParent()
    if not parent then return own end
    return math.floor(own * drawn(parent) / 255)
  end
  return drawn(self) / 255
end
-- `SetAlphaGradient(index, gradient)` (`frame/AlphaGradient.cpp`): an index in int range and a
-- table with finite `x` and `y`; indices 0 and 1 store their vector, any other only marks the
-- frame. `ClearAlphaGradient()` drops it, `HasAlphaGradient()` answers whether one is set. Index
-- 0's x and y fade in from the left and top edges, index 1's from the right and bottom, in the
-- frame's own units; it draws while the frame clips its children or is a scroll child.
local GRADIENT_USAGE = 'Usage: self:SetAlphaGradient(index, gradient)'
local function component(value)
  value = tonumber(value)
  if value and value == value and value >= -FLT_MAX and value <= FLT_MAX then return value end
end
function frame:SetAlphaGradient(...)
  required(GRADIENT_USAGE, arg.n, arg[1])
  local index = tonumber(arg[1])
  if not (index and index >= -2147483648 and index <= 2147483647) then
    error('outside of expected range -2147483648 to 2147483647 - ' .. GRADIENT_USAGE, 0)
  end
  local gradient = arg[2]
  local x = type(gradient) == 'table' and component(gradient.x)
  local y = type(gradient) == 'table' and component(gradient.y)
  if not (x and y) then error(GRADIENT_USAGE, 0) end
  local own = flags(self)
  own.gradient = own.gradient or {}
  index = index < 0 and math.ceil(index) or math.floor(index)
  if index == 0 or index == 1 then own.gradient[index] = {x = x, y = y} end
  local g0, g1 = own.gradient[0] or {x = 0, y = 0}, own.gradient[1] or {x = 0, y = 0}
  host.alpha_fade(self, g0.x, g0.y, g1.x, g1.y)
end
function frame:ClearAlphaGradient()
  flags(self).gradient = nil
  host.alpha_fade(self, nil, 0, 0, 0)
end
function frame:HasAlphaGradient() return flags(self).gradient ~= nil end
-- Textures' desaturation amount (`texture/Desaturation.cpp`): clamped to 0..1, NaN 0, kept in
-- 255ths with any amount above 0 at least one; the engine's flag is on for any level.
-- Deviation: the engine's desaturation is on or off, so a partial amount draws fully grey (D8).
local function desaturate(self, amount)
  if amount ~= amount or amount < 0 then amount = 0 elseif amount > 1 then amount = 1 end
  local level = math.floor(amount * 255 + 0.5)
  if level == 0 and amount > 0 then level = 1 end
  self:SetDesaturated(level > 0)
  flags(self).desaturation = level
end
-- `DesaturateHierarchy(desaturation [, excludeRoot])` (`frame/DesaturateHierarchy.cpp`): the
-- amount on every texture of the frame (unless `excludeRoot`) and of every frame under it. The
-- amount is a finite number in float range.
local DESATURATE_USAGE = 'Usage: self:DesaturateHierarchy(desaturation [, excludeRoot])'
local function desaturateTree(self, amount, regions)
  if regions then
    for _, region in ipairs({self:GetRegions()}) do
      if region:IsObjectType('Texture') then desaturate(region, amount) end
    end
  end
  for _, child in ipairs({self:GetChildren()}) do desaturateTree(child, amount, true) end
end
function frame:DesaturateHierarchy(...)
  required(DESATURATE_USAGE, arg.n, arg[1])
  local amount = tonumber(arg[1])
  if amount and amount ~= amount or amount == 1 / 0 or amount == -1 / 0 then
    error('must be a finite number - ' .. DESATURATE_USAGE, 0)
  end
  if not amount or amount < -FLT_MAX or amount > FLT_MAX then
    error(string.format('outside of expected range %e to %e - ', -FLT_MAX, FLT_MAX) .. DESATURATE_USAGE, 0)
  end
  desaturateTree(self, amount, not arg[2])
end
-- Click and motion as two halves of 1.12's one mouse bit (`frame/MouseInput.cpp`): the bit is on
-- while either half is; `EnableMouse` sets both; `IsMouseEnabled` is nil while one half is off. A
-- frame with clicks off lets every press through to the frame under it (`pfui_host::mouse_pass`);
-- one with motion off is passed over by the hover walk (`pfui_host::motion_focus`).
local function mouseBit(self, native) return native(self) and true or false end
local isMouseEnabled = tables.frame.IsMouseEnabled
local function clickEnabled(self)
  return mouseBit(self, isMouseEnabled) and not flags(self).clickOff
end
local function motionEnabled(self)
  return mouseBit(self, isMouseEnabled) and not flags(self).motionOff
end
local function halves(self, click, motion)
  local on = click or motion
  if on ~= mouseBit(self, isMouseEnabled) then self:EnableMouse(on) end
  local own = flags(self)
  own.clickOff = on and not click or nil
  own.motionOff = on and not motion or nil
  mouseHalves.setClickOff(self, own.clickOff and true or false)
  mouseHalves.setMotionOff(self, own.motionOff and true or false)
end
wrapNative('EnableMouse', function(native)
  return function(self, ...)
    local own = flags(self)
    if own.clickOff then mouseHalves.setClickOff(self, false) end
    if own.motionOff then mouseHalves.setMotionOff(self, false) end
    own.clickOff, own.motionOff = nil, nil
    return native(self, unpack(arg, 1, arg.n))
  end
end)
wrapNative('IsMouseEnabled', function(native)
  return function(self, ...)
    local own = flags(self)
    if own.clickOff or own.motionOff then return nil end
    return native(self, unpack(arg, 1, arg.n))
  end
end)
function frame:SetMouseClickEnabled(...)
  halves(self, looseFlag(arg.n, arg[1], false), motionEnabled(self))
end
function frame:SetMouseMotionEnabled(...)
  halves(self, clickEnabled(self), looseFlag(arg.n, arg[1], false))
end
frame.EnableMouseMotion = frame.SetMouseMotionEnabled
function frame:IsMouseClickEnabled() return clickEnabled(self) end
function frame:IsMouseMotionEnabled() return motionEnabled(self) end
-- `SetPropagateMouseMotion(propagate)` / `SetPropagateMouseClicks(propagate)`
-- (`frame/MotionFocus.cpp`, `frame/MouseInput.cpp`): a value is required, read loosely. A frame
-- that propagates motion takes the frames under the cursor below it into the hover
-- (`pfui_host::motion_focus`; `IsMouseMotionFocus` is the engine's).
-- Deviation: kept, not applied: a press goes to the top frame alone, whatever it propagates (D7).
function frame:SetPropagateMouseMotion(...)
  required('Usage: self:SetPropagateMouseMotion(propagate)', arg.n, arg[1])
  flags(self).propagateMotion = looseFlag(arg.n, arg[1], false)
  mouseHalves.setPropagatesMotion(self, flags(self).propagateMotion and true or false)
end
frame.CanPropagateMouseMotion = boolGetter("propagateMotion")
function frame:SetPropagateMouseClicks(...)
  required('Usage: self:SetPropagateMouseClicks(propagate)', arg.n, arg[1])
  flags(self).propagateClicks = looseFlag(arg.n, arg[1], false)
end
frame.CanPropagateMouseClicks = boolGetter("propagateClicks")
-- `SetPropagateKeyboardInput([propagate])` (`frame/KeyboardPropagation.cpp`): no argument clears
-- it. The frame's key and char scripts run and the key walk goes on below it
-- (`pfui_host::input_flags`).
function frame:SetPropagateKeyboardInput(...)
  local on = looseFlag(arg.n, arg[1], false)
  flags(self).propagateKeys = on
  host.propagates_keys(self, on and true or false)
end
frame.GetPropagateKeyboardInput = boolGetter("propagateKeys")
-- `SetDontSavePosition([dontSave])` (`frame/DontSavePosition.cpp`): no argument sets it; the
-- getter answers 1 or nil. The layout-cache writer skips a frame that has it (the host's).
function frame:SetDontSavePosition(...)
  local on = looseFlag(arg.n, arg[1], true)
  flags(self).dontSave = on
  host.dont_save_position(self, on and true or false)
end
function frame:GetDontSavePosition() if flags(self).dontSave then return 1 end end

-- Buttons.
-- `SetEnabled(enabled)` (`frame/SetEnabled.cpp`): Enable or Disable by the value's truth.
function button:SetEnabled(on)
  if on then self:Enable() else self:Disable() end
end
-- `RegisterForMouse([button1, ...])` (`frame/MouseRegistration.cpp`): names a button's presses
-- and releases ("LeftButtonDown", "Button3Up", "AnyUp", any case); each call replaces the last and
-- no argument registers nothing. Any other argument raises the usage error. A press or release
-- not registered skips the button's slot (`pfui_host::input_flags`).
function button:RegisterForMouse(...)
  for i = 1, arg.n do
    if type(arg[i]) ~= 'string' or not host.mouse_name_mask(arg[i]) then
      error('Usage: self:RegisterForMouse([button1, ...])', 0)
    end
  end
  host.register_for_mouse(self, unpack(arg, 1, arg.n))
end
-- `RegisterForClicks("AnyUp" | "AnyDown" | ...)` (`frame/ClickMask.cpp`): each of the two names
-- stands for the five buttons' releases or presses, which 1.12's method knows one by one and
-- without which the button is left with no click at all. As there, the list ends at the first
-- argument that is neither a string nor a number.
-- Deviation: a collective name counts whatever follows it, because the DLL puts its five names
-- behind every argument, so a nil in between keeps them from 1.12's method.
local registerForClicks = tables.button.RegisterForClicks
local CLICK_BUTTONS = { 'LeftButton', 'MiddleButton', 'RightButton', 'Button4', 'Button5' }
local COLLECTIVE = { anyup = 'Up', anydown = 'Down' }
function tables.button:RegisterForClicks(...)
  local names, n = {}, 0
  for i = 1, arg.n do
    local name = arg[i]
    if type(name) ~= 'string' and type(name) ~= 'number' then break end
    local half = COLLECTIVE[string.lower(name)]
    if half then
      for _, side in ipairs(CLICK_BUTTONS) do n = n + 1; names[n] = side .. half end
    else
      n = n + 1; names[n] = name
    end
  end
  return registerForClicks(self, unpack(names, 1, n))
end
-- `SetMotionScriptsWhileDisabled([enabled])` (`frame/MotionScriptsWhileDisabled.cpp`): no
-- argument clears it. A disabled button runs its bare OnEnter and OnLeave
-- (`pfui_host::input_flags`).
function button:SetMotionScriptsWhileDisabled(...)
  local on = looseFlag(arg.n, arg[1], false)
  flags(self).motionWhileDisabled = on
  host.motion_while_disabled(self, on and true or false)
end
button.GetMotionScriptsWhileDisabled = boolGetter("motionWhileDisabled")
button.SetNormalFontObject = button.SetTextFontObject
button.GetNormalFontObject = button.GetTextFontObject

-- ClassicAPI's atlas state textures (frame/StateAtlas.cpp): Button's normal, pushed, disabled and
-- highlight setters and CheckButton's checked ones take an atlas name as retail does. The
-- engine's setter loads the atlas's file, laying the texture over the button and setting its
-- blend mode as for any path, then that texture takes the atlas. Any other argument goes to the
-- engine's setter unchanged. `Set{Normal,Pushed,Disabled,Highlight}Atlas(atlas [, blendMode])`
-- take the same path with the atlas required; a name no atlas has changes nothing.
local function atlasNamed(name)
  return type(name) == "string" and C_Texture and C_Texture.GetAtlasInfo(name)
end
local function stateAtlas(methods, setName, getName, atlasName)
  local set, get = methods[setName], methods[getName]
  if not set or not get then return end
  local function apply(self, info, extra)
    set(self, info.filename, extra)
    local made = get(self)
    if type(made) == "table" and made.SetAtlas then made:SetAtlas(info.elementName) end
  end
  rawset(methods, setName, function(self, asset, extra, ...)
    local info = atlasNamed(asset)
    if not info then return set(self, asset, extra, unpack(arg, 1, arg.n)) end
    apply(self, info, extra)
  end)
  if atlasName then
    local usage = "Usage: self:" .. atlasName .. "(atlas" .. (setName == "SetHighlightTexture"
      and " [, blendMode])" or ")")
    rawset(methods, atlasName, function(self, name, blendMode)
      if type(name) ~= "string" and type(name) ~= "number" then error(usage, 0) end
      local info = atlasNamed(tostring(name))
      if info then apply(self, info, blendMode) end
    end)
  end
end
stateAtlas(tables.button, "SetNormalTexture", "GetNormalTexture", "SetNormalAtlas")
stateAtlas(tables.button, "SetPushedTexture", "GetPushedTexture", "SetPushedAtlas")
stateAtlas(tables.button, "SetDisabledTexture", "GetDisabledTexture", "SetDisabledAtlas")
stateAtlas(tables.button, "SetHighlightTexture", "GetHighlightTexture", "SetHighlightAtlas")
stateAtlas(tables.checkbutton, "SetCheckedTexture", "GetCheckedTexture")
stateAtlas(tables.checkbutton, "SetDisabledCheckedTexture", "GetDisabledCheckedTexture")

-- Edit boxes and sliders (`editbox/Enable.cpp`, `slider/Enable.cpp`): enabled is a flag; a
-- disable first drops an edit box's focus, and a disabled slider takes a press as a plain frame.
for _, methods in ipairs({editbox, slider}) do
  function methods:Enable()
    flags(self).disabled = false
    if self.SetStepsPerPage then host.slider_disabled(self, false) end
  end
  function methods:Disable()
    flags(self).disabled = true
    if self.ClearFocus then self:ClearFocus() end
    if self.SetStepsPerPage then host.slider_disabled(self, true) end
  end
  function methods:IsEnabled() return not flags(self).disabled end
  function methods:SetEnabled(on) if on then self:Enable() else self:Disable() end end
end
-- ClassicAPI's `editBox:HasText()`: whether the box holds any text.
function editbox:HasText() return (self:GetText() or "") ~= "" end
-- ClassicAPI's `slider:SetObeyStepOnDrag(obey)` / `GetObeyStepOnDrag()` (slider/Value.cpp): true
-- from creation; a nil or missing value is a usage error. False lets a drag land between steps.
function slider:SetObeyStepOnDrag(obey)
  if obey == nil then
    error("Usage: " .. (self:GetName() or self:GetObjectType()) .. ":SetObeyStepOnDrag(obeyStepOnDrag)", 0)
  end
  flags(self).obeyStepOnDrag = obey and true or false
  host.slider_obey_step(self, obey and true or false)
end
function slider:GetObeyStepOnDrag()
  local obey = flags(self).obeyStepOnDrag
  if obey == nil then return true end
  return obey
end

-- Font strings (`fontstring/Metrics.cpp`).
-- `GetUnboundedStringWidth()`: the unwrapped width, which `GetStringWidth` answers here.
fontstring.GetUnboundedStringWidth = fontstring.GetStringWidth
-- `GetStringHeight()`: the text's laid-out height, wrapped in its width and cut at its line cap.
function fontstring:GetStringHeight() return textEngine.stringHeight(self) end
-- `IsTruncated()`: whether the drawn text was cut short: the line cap or no-wrap cut rows off, or
-- the laid-out text is taller than the string.
-- Deviation: read from the measure, not from the drawn string; a row cut by `nonspacewrap` being
-- off reads false (D7).
function fontstring:IsTruncated()
  if textEngine.numLines(self) < textEngine.uncappedLines(self) then return true end
  local height = self:GetHeight()
  return height ~= nil and height > 0 and textEngine.stringHeight(self) > height + 0.5
end
-- `SetMaxLines(maxLines)`: the string's own line cap, which the XML `maxLines` sets and the
-- ellipsis fit reads; a non-number or one not above 0 is none, any other truncated.
function fontstring:SetMaxLines(n)
  n = tonumber(n)
  textEngine.setMaxLines(self, n and n > 0 and math.floor(math.min(n, 4294967295)) or 0)
end
function fontstring:GetMaxLines() return textEngine.maxLines(self) end
-- `GetNumLines()`: 0 for no text, else the laid-out rows, cut at the line cap.
function fontstring:GetNumLines() return textEngine.numLines(self) end
-- `GetWrappedWidth()`: the widest laid-out row, less the whitespace a wrap consumed.
function fontstring:GetWrappedWidth() return textEngine.wrappedWidth(self) end
-- `GetLineHeight()`: the height the text is drawn at, the spacing not included.
function fontstring:GetLineHeight() return textEngine.lineHeight(self) end
-- `GetFieldSize()`: the bytes of text the string holds, its XML `bytes` less the terminator's, or
-- infinity when it names none.
function fontstring:GetFieldSize() return textEngine.fieldSize(self) end
-- `SetWordWrap([wrap])` / `CanWordWrap()` (`fontstring/WordWrap.cpp`): none is on, nil off; the
-- getter answers 1 or nil. Off, the text is cut to its first line (`pfui_host::text_metrics`).
function fontstring:SetWordWrap(...)
  textEngine.setWordWrap(self, looseFlag(arg.n, arg[1], true) and true or false)
end
function fontstring:CanWordWrap()
  if textEngine.canWordWrap(self) then return 1 end
end
-- `SetTextToFit([text])`: SetText, then the width set to the unbounded width.
function fontstring:SetTextToFit(...)
  self:SetText(unpack(arg, 1, arg.n))
  self:SetWidth(self:GetStringWidth())
end

-- Status bars (`statusbar/Fill.cpp`, `statusbar/BarTexture.cpp`): the modes go to the engine,
-- which lays the fill out from them (`pfui_host::bar_fill`).
local function barMode(self)
  local own = flags(self)
  host.bar_fill(self, own.reverseFill and true or false, own.rotatesTexture and true or false,
    own.fillStyle or 0)
end
-- `SetReverseFill([reverse])` / `SetRotatesTexture([rotates])`: flags read loosely, no argument
-- clearing them.
function statusbar:SetReverseFill(...)
  flags(self).reverseFill = looseFlag(arg.n, arg[1], false)
  barMode(self)
end
statusbar.GetReverseFill = boolGetter("reverseFill")
function statusbar:SetRotatesTexture(...)
  flags(self).rotatesTexture = looseFlag(arg.n, arg[1], false)
  barMode(self)
end
statusbar.GetRotatesTexture = boolGetter("rotatesTexture")
-- `SetFillStyle(fillStyle)`: an integer from 0 to 3 or one of retail's names in any case;
-- `GetFillStyle()` answers the number, 0 (Standard) by default.
local FILL_STYLES = {STANDARD = 0, STANDARD_NO_RANGE_FILL = 1, CENTER = 2, REVERSE = 3}
function statusbar:SetFillStyle(style)
  local value
  if type(style) == 'number' then
    if style >= 0 and style <= 3 and style == math.floor(style) then value = style end
  elseif type(style) == 'string' then
    value = FILL_STYLES[string.upper(style)]
  end
  if not value then error(string.format('Usage: %s:SetFillStyle(fillStyle)', displayName(self)), 0) end
  flags(self).fillStyle = value
  barMode(self)
end
function statusbar:GetFillStyle() return flags(self).fillStyle or 0 end
-- `SetColorFill(r, g, b [, a])`: the bar texture filled with a solid colour through the
-- texture's own `SetTexture(r, g, b, a)`; a bar with none gets one in ARTWORK over the whole bar.
function statusbar:SetColorFill(r, g, b, a)
  if tonumber(r) == nil or tonumber(g) == nil or tonumber(b) == nil then
    error(string.format('Usage: %s:SetColorFill(r, g, b [, a])', displayName(self)), 0)
  end
  local bar = self:GetStatusBarTexture()
  if not bar then
    bar = self:CreateTexture(nil, 'ARTWORK')
    bar:SetAllPoints(self)
    self:SetStatusBarTexture(bar)
  end
  bar:SetTexture(r, g, b, a)
end
-- The bar texture's desaturation; a bar with none answers 0 and false.
function statusbar:SetStatusBarDesaturated(on)
  local bar = self:GetStatusBarTexture()
  if bar then desaturate(bar, on and 1 or 0) end
end
function statusbar:SetStatusBarDesaturation(amount)
  if tonumber(amount) == nil then
    error(string.format('Usage: %s:SetStatusBarDesaturation(desaturation)', displayName(self)), 0)
  end
  local bar = self:GetStatusBarTexture()
  if bar then desaturate(bar, tonumber(amount)) end
end
function statusbar:GetStatusBarDesaturation()
  local bar = self:GetStatusBarTexture()
  return bar and bar:GetDesaturation() or 0
end
function statusbar:IsStatusBarDesaturated() return self:GetStatusBarDesaturation() > 0 end

-- `GameTooltip:SetItemByID(itemID)` (`item/Tooltip.cpp`): the item's hyperlink tooltip, the record
-- asked for first when it is not cached (its landing signals GET_ITEM_INFO_RECEIVED); an ID that
-- truncates to 0 or less shows nothing.
local tooltip = adding(tables.tooltip)
function tooltip:SetItemByID(itemID)
  if type(self) ~= "table" or tonumber(itemID) == nil then
    error("Usage: GameTooltip:SetItemByID(itemID)", 0)
  end
  itemID = tonumber(itemID)
  itemID = itemID < 0 and math.ceil(itemID) or math.floor(itemID)
  if itemID <= 0 then return end
  if C_Item and C_Item.GetItemInventoryTypeByID then C_Item.GetItemInventoryTypeByID(itemID) end
  return self:SetHyperlink("item:" .. itemID .. ":0:0:0:0:0:0:0")
end
-- `GameTooltip:AddTexture(texture)` (`tooltip/AddTexture.cpp`): 1.12's own texture routine
-- (`0x5303d0`), which nothing in the client calls. It takes the next of the template's
-- `<name>Texture1..3` and, for the last line N: anchors line N's TOPLEFT to line N-1's BOTTOMLEFT
-- at the texture's width and the template's gap, the texture's RIGHT to line N's LEFT, and line
-- N+1, when the tooltip has one, back to line N at minus the width; then sets the file and shows
-- the texture. Each anchor replaces the line's, so a texture on a line with one, or on the line
-- under one, is refused, as are the first line and a fourth texture. Answers whether it placed
-- one. The clear (`tooltipTextureClear`, run by the engine's tooltip clear) hides them and anchors
-- each textured line and the one under it back at the gap (`tooltip/Clear.cpp`).
local LINE_GAP = -2
local tipTextures = setmetatable({}, {__mode = "k"})
local function tipLine(self, n)
  local name = self:GetName()
  return name and _G[name .. "TextLeft" .. n]
end
function tooltip:AddTexture(path)
  if type(path) ~= "string" then error('Usage: GameTooltip:AddTexture("texture")', 0) end
  local placed = tipTextures[self] or {}
  tipTextures[self] = placed
  local count = table.getn(placed)
  local n = self:NumLines()
  if n < 2 or count >= 3 then return false end
  for _, at in ipairs(placed) do
    if at == n or at + 1 == n then return false end
  end
  local name = self:GetName()
  local tex = name and _G[name .. "Texture" .. (count + 1)]
  local line, above = tipLine(self, n), tipLine(self, n - 1)
  if type(tex) ~= "table" or not line or not above then return false end
  local width = tex:GetWidth()
  line:SetPoint("TOPLEFT", above, "BOTTOMLEFT", width, LINE_GAP)
  tex:ClearAllPoints()
  tex:SetPoint("RIGHT", line, "LEFT")
  local below = tipLine(self, n + 1)
  if below then below:SetPoint("TOPLEFT", line, "BOTTOMLEFT", -width, LINE_GAP) end
  tex:SetTexture(path)
  tex:Show()
  table.insert(placed, n)
  host.tooltip_texture(self, line, tex)
  return true
end
-- The pair after a tooltip's last one, called by the engine's line writer as a line is about to
-- take that last pair (`tooltip/LinePool.cpp`): named and anchored as the template's, each in the
-- font object of the text over it, hidden until a line is written.
tables.tooltipLineGrowth = function(self, name, above, aboveRight, n)
  local left = self:CreateFontString(name .. "TextLeft" .. n, "ARTWORK")
  left:SetFontObject(above:GetFontObject())
  left:SetPoint("TOPLEFT", above, "BOTTOMLEFT", 0, LINE_GAP)
  left:Hide()
  local right = self:CreateFontString(name .. "TextRight" .. n, "ARTWORK")
  right:SetFontObject(aboveRight:GetFontObject())
  right:SetPoint("RIGHT", left, "LEFT", 40, 0)
  right:Hide()
  self:AddFontStrings(left, right)
end
tables.tooltipTextureClear = function(self)
  local placed = tipTextures[self]
  if not placed or table.getn(placed) == 0 then return end
  tipTextures[self] = nil
  local name = self:GetName()
  for i, n in ipairs(placed) do
    local tex = name and _G[name .. "Texture" .. i]
    if type(tex) == "table" then tex:Hide() end
    local line, above, below = tipLine(self, n), tipLine(self, n - 1), tipLine(self, n + 1)
    if line and above then line:SetPoint("TOPLEFT", above, "BOTTOMLEFT", 0, LINE_GAP) end
    if line and below then below:SetPoint("TOPLEFT", line, "BOTTOMLEFT", 0, LINE_GAP) end
  end
end
-- `GameTooltip:SetInventoryItemByID(itemID)`: the worn instance of the item (its enchant and
-- suffix), the lowest of slots 1-19 that holds it, through `SetInventoryItem("player", slot)`;
-- nothing when it is not worn.
function tooltip:SetInventoryItemByID(itemID)
  if type(self) ~= "table" or tonumber(itemID) == nil then
    error("Usage: GameTooltip:SetInventoryItemByID(itemID)", 0)
  end
  itemID = tonumber(itemID)
  itemID = itemID < 0 and math.ceil(itemID) or math.floor(itemID)
  if itemID <= 0 then return end
  for slot = 1, 19 do
    local link = GetInventoryItemLink("player", slot)
    local _, _, id = link and string.find(link, "item:(%d+)")
    if tonumber(id) == itemID then return self:SetInventoryItem("player", slot) end
  end
end
-- `GameTooltip:SetItemByGUID(itemGUID)`: the item object's own link (enchant and suffix) as a
-- hyperlink tooltip; nothing for a GUID that names no item.
-- Deviation: the GUID resolves as `C_Item`'s locations do, among the worn items and the bags (the
-- bank's while the banker is open); the DLL finds any item object the client has loaded.
function tooltip:SetItemByGUID(itemGUID)
  if type(self) ~= "table" or type(itemGUID) ~= "string" then
    error("Usage: GameTooltip:SetItemByGUID(itemGUID)", 0)
  end
  local ok, link = pcall(C_Item.GetItemLink, itemGUID)
  local _, _, payload = ok and link and string.find(link, "|H(item:[^|]+)|h")
  if not payload then return end
  return self:SetHyperlink(payload)
end

-- Textures.
-- `SetDesaturation(amount)` (`texture/Desaturation.cpp`): a number (not a numeric string);
-- `GetDesaturation()` answers the level in 255ths, 1 for the engine's own flag, 0 with none. The
-- engine's `SetDesaturated` sets the flag alone, so it drops a kept level. `IsDesaturated()`
-- answers true or false, for any amount above 0, where the engine's answers 1 or nil.
function texture:SetDesaturation(amount)
  if type(amount) ~= 'number' then error('Usage: self:SetDesaturation(desaturation)', 0) end
  desaturate(self, amount)
end
function texture:GetDesaturation()
  if not self:IsDesaturated() then return 0 end
  return (flags(self).desaturation or 255) / 255
end
do
  local native = tables.texture.SetDesaturated
  if native then
    rawset(tables.texture, 'SetDesaturated', function(self, ...)
      flags(self).desaturation = nil
      return native(self, unpack(arg, 1, arg.n))
    end)
  end
  local isDesaturated = tables.texture.IsDesaturated
  if isDesaturated then
    rawset(tables.texture, 'IsDesaturated', function(self) return isDesaturated(self) and true or false end)
  end
end
-- `SetMask(file)` (`texture/Mask.cpp`): a string or number path.
-- Deviation: kept, not drawn: the texture draws unmasked (D8).
function texture:SetMask(file)
  if type(file) ~= 'string' and type(file) ~= 'number' then error('Usage: self:SetMask(file)', 0) end
  flags(self).mask = tostring(file)
end
-- Tiling repeats the image at its own size, one image pixel to one unit of the texture's size:
-- its file loads repeating, and the tiled axis's coordinates are the repeat count, taken when the
-- axis starts to tile and once a frame as the size changes (`pfui_host::tiling`).
local tiled = setmetatable({}, {__mode = "k"})
local function span(low, high, size)
  if low and high then return high - low end
  return size
end
-- `tileEngine.atlasRepeat(texture)` is `engine.lua`'s, which keeps the atlases.
local function countTiles(self)
  local w = span(self:GetLeft(), self:GetRight(), self:GetWidth())
  local h = span(self:GetBottom(), self:GetTop(), self:GetHeight())
  if w and h then tileEngine.count(self, w, h, tileEngine.atlasRepeat(self)) end
end
local function setTile(self, axis, tiling)
  local own = flags(self)
  own[axis] = tiling and true or false
  local across, down = own.horizTile or false, own.vertTile or false
  tileEngine.tile(self, across, down, tileEngine.atlasRepeat(self))
  if across or down then tiled[self] = true; countTiles(self) else tiled[self] = nil end
end
-- `SetHorizTile([tiling])` / `SetVertTile([tiling])` (`texture/Tile.cpp`): the flag read loosely,
-- no argument clearing it.
function texture:SetHorizTile(...) setTile(self, "horizTile", looseFlag(arg.n, arg[1], false)) end
texture.GetHorizTile = boolGetter("horizTile")
function texture:SetVertTile(...) setTile(self, "vertTile", looseFlag(arg.n, arg[1], false)) end
texture.GetVertTile = boolGetter("vertTile")
-- Retail's pixel-snapping switches (ClassicAPI `texture/Snapping.cpp`): 1.12 draws every texture
-- where its rect falls, so what they turn off is already off. Accepted and ignored, no getter.
function texture:SetSnapToPixelGrid() end
function texture:SetTexelSnappingBias() end
local function tilePass()
  for tex in pairs(tiled) do
    if tex:IsVisible() then countTiles(tex) end
  end
end
-- Mask textures (`texture/Mask.cpp`): `CreateMaskTexture([name, drawLayer, templateName,
-- subLevel])` makes a texture that answers "MaskTexture" as its type and never draws; a texture
-- takes at most three, each once, in order.
-- Deviation: a mask is hidden so it never draws (ClassicAPI's stays shown), it keeps the four mask
-- methods, and a masked texture draws unmasked (D8).
local MAX_MASKS = 3
local isMask = setmetatable({}, {__mode = "k"})
local function maskArg(value)
  return type(value) == "table" and isMask[value] and value or nil
end
function texture:AddMaskTexture(mask)
  mask = maskArg(mask)
  if not mask then error('Usage: self:AddMaskTexture(mask)', 0) end
  local own = flags(self)
  own.masks = own.masks or {}
  if table.getn(own.masks) >= MAX_MASKS then
    local name = self:GetName()
    error((name and name .. ':' or '') .. 'AddMaskTexture(): Texture already has the maximum ' ..
      'number of mask textures (3)\nNo Lua Taint', 0)
  end
  for _, held in ipairs(own.masks) do
    if held == mask then return end
  end
  tinsert(own.masks, mask)
end
function texture:RemoveMaskTexture(mask)
  mask = maskArg(mask)
  if not mask then error('Usage: self:RemoveMaskTexture(mask)', 0) end
  local list = flags(self).masks or {}
  for i = table.getn(list), 1, -1 do
    if list[i] == mask then table.remove(list, i) end
  end
end
function texture:GetNumMaskTextures() return table.getn(flags(self).masks or {}) end
-- `GetMaskTexture(index)`: an index from 0 to 2^32 - 1, lowered by one and truncated.
local MASK_USAGE = 'Usage: local mask = self:GetMaskTexture(index)'
function texture:GetMaskTexture(...)
  required(MASK_USAGE, arg.n, arg[1])
  local index = tonumber(arg[1]) or -1
  if not (index >= 0 and index <= 4294967295) then
    error('outside of expected range 0 to 4294967295 - ' .. MASK_USAGE, 0)
  end
  local i = index - 1
  i = i < 0 and math.ceil(i) or math.floor(i)
  if i < 0 then return nil end
  return (flags(self).masks or {})[i + 1]
end
function frame:CreateMaskTexture(name, layer, template, subLevel)
  if subLevel ~= nil then
    local level = tonumber(subLevel) or 0
    level = level < 0 and math.ceil(level) or math.floor(level)
    if level < -8 or level > 7 then error('Sublevel must be between -8 and 7', 0) end
  end
  local mask = self:CreateTexture(name, layer, template)
  isMask[mask] = true
  mask:Hide()
  return mask
end
do
  local getType, isType = tables.texture.GetObjectType, tables.texture.IsObjectType
  if getType and isType then
    rawset(tables.texture, 'GetObjectType', function(self, ...)
      if isMask[self] then return 'MaskTexture' end
      return getType(self, unpack(arg, 1, arg.n))
    end)
    rawset(tables.texture, 'IsObjectType', function(self, kind, ...)
      if isMask[self] and type(kind) == 'string' and string.lower(kind) == 'masktexture' then
        return 1
      end
      return isType(self, kind, unpack(arg, 1, arg.n))
    end)
  end
end

-- The argument error a method raises (`luaL_argerror` on a method call counts from the first
-- argument after self).
local function argFail(slot, method, usage, detail)
  if detail then usage = detail .. ' - ' .. usage end
  error('bad argument #' .. (slot - 1) .. ' to `' .. method .. "' (" .. usage .. ')', 0)
end
local function trunc(n) if n < 0 then return math.ceil(n) end return math.floor(n) end

-- Corner transforms (`texture/Transform.cpp`): `SetRotation(radians [, cx, cy])` turns a
-- texture's drawn corners counter-clockwise about a pivot across and up its rect (the pivot set
-- before, from the centre, unless both are given); `SetVertexOffset(vertexIndex, x, y)` then
-- moves one corner in the texture's own units, +y up. A font string turns its glyphs, its
-- measure and anchors upright. A rotation, offsets and pivot that move nothing are dropped.
local VERTEX_SLOTS = { [1] = 1, [2] = 0, [3] = 3, [4] = 2 }
local function rotate(self, usage, angle, cx, cy)
  angle = tonumber(angle)
  if not angle then error(usage, 0) end
  cx, cy = tonumber(cx), tonumber(cy)
  if cx and cy then shapeEngine.setRotation(self, angle, cx, cy)
  else shapeEngine.setRotation(self, angle) end
end
function texture:SetRotation(angle, cx, cy)
  rotate(self, 'Usage: texture:SetRotation(angle [, cx, cy])', angle, cx, cy)
end
function fontstring:SetRotation(angle, cx, cy)
  rotate(self, 'Usage: fontstring:SetRotation(angle [, cx, cy])', angle, cx, cy)
end
function texture:GetRotation() return shapeEngine.rotation(self) end
fontstring.GetRotation = texture.GetRotation
local function vertexSlot(index)
  index = tonumber(index)
  return index and VERTEX_SLOTS[trunc(index)]
end
function texture:SetVertexOffset(index, x, y)
  local slot = vertexSlot(index)
  if not slot then error('Usage: texture:SetVertexOffset(vertexIndex, offsetX, offsetY)', 0) end
  shapeEngine.setVertexOffset(self, slot, tonumber(x) or 0, tonumber(y) or 0)
end
function texture:GetVertexOffset(index)
  local slot = vertexSlot(index)
  if not slot then error('Usage: texture:GetVertexOffset(vertexIndex)', 0) end
  return shapeEngine.vertexOffset(self, slot)
end
function texture:GetCorners() return shapeEngine.corners(self) end
function fontstring:GetGlyphVerts() return shapeEngine.glyphBox(self) end

-- Lines (`texture/Line.cpp`): `CreateLine([name, drawLayer, templateName, subLevel])` makes a
-- texture that answers "Line" as its type and draws the quad around the segment from its start
-- to its end, its thickness wide (4 when made). The endpoints are the line's own anchors,
-- TOPLEFT at the start and BOTTOMRIGHT at the end, so whatever an endpoint names moves the line.
-- A line made without a template has no endpoints and draws nothing until both are set; one
-- made from a template starts at its parent's TOPLEFT and ends at its BOTTOMRIGHT.
-- Deviation: a line keeps the four mask methods, a template's `<StartAnchor>`/`<EndAnchor>`,
-- `thickness` and XML `<Line>` are not read, because no installed addon draws a line from XML.
local isLine = setmetatable({}, {__mode = "k"})
local DRAW_LAYERS = { BACKGROUND = true, BORDER = true, ARTWORK = true, OVERLAY = true,
  HIGHLIGHT = true }
local LINE_USAGE = 'Usage: local line = self:CreateLine([name, drawLayer, templateName, subLevel])'
local ENDPOINT_ARGS = 'Arguments: ("relativePoint" [, region or nil] [, offsetX, offsetY])'
local POINTS = { TOPLEFT = true, TOP = true, TOPRIGHT = true, LEFT = true, CENTER = true,
  RIGHT = true, BOTTOMLEFT = true, BOTTOM = true, BOTTOMRIGHT = true }
local function isString(v) return type(v) == 'string' or type(v) == 'number' end
local function lineError(self, method, message)
  local name = self:GetName()
  error((name and name .. ':' or '') .. method .. '(): ' .. message, 0)
end
-- An endpoint error names its method as 3.80.2's does, "SetStartPoint()" into a format that adds
-- "()" again, so the parentheses appear twice.
local function setEndpoint(self, start, n, relPoint, relative, a, b, c)
  local method = start and 'SetStartPoint()' or 'SetEndPoint()'
  if n < 1 or not isString(relPoint) then lineError(self, method, ENDPOINT_ARGS) end
  relPoint = string.upper(tostring(relPoint))
  if not POINTS[relPoint] then lineError(self, method, 'Unknown region point') end
  local x, y = a, b
  if type(relative) == 'string' then
    local name = relative
    relative = getglobal(name)
    if type(relative) ~= 'table' then
      lineError(self, method, "Couldn't find region named '" .. name .. "'")
    end
  elseif type(relative) == 'table' then
    if type(relative[0]) ~= 'userdata' then
      lineError(self, method, "Attempt to find 'this' in non-framescript object")
    end
    if not (relative.IsObjectType and (relative:IsObjectType('Frame')
        or relative:IsObjectType('Texture') or relative:IsObjectType('FontString'))) then
      lineError(self, method, 'Wrong object type for function')
    end
  elseif relative == nil and n >= 2 then
    -- nil: the screen, as the engine's SetPoint takes it.
  else
    -- A number, a boolean or nothing: the parent, the offsets from the second argument.
    relative, x, y = self:GetParent(), relative, a
  end
  if relative == self then lineError(self, method, 'Trying to anchor to itself') end
  x, y = tonumber(x), tonumber(y)
  if not (x and y) then x, y = 0, 0 end
  self:SetPoint(start and 'TOPLEFT' or 'BOTTOMRIGHT', relative, relPoint, x, y)
end
local function getEndpoint(self, start)
  local want = start and 'TOPLEFT' or 'BOTTOMRIGHT'
  for i = 1, self:GetNumPoints() do
    local point, relative, relPoint, x, y = self:GetPoint(i)
    if point == want then return relPoint, relative, x, y end
  end
end
local lineMethods = {
  SetStartPoint = function(self, ...) setEndpoint(self, true, arg.n, unpack(arg, 1, arg.n)) end,
  SetEndPoint = function(self, ...) setEndpoint(self, false, arg.n, unpack(arg, 1, arg.n)) end,
  GetStartPoint = function(self) return getEndpoint(self, true) end,
  GetEndPoint = function(self) return getEndpoint(self, false) end,
  SetThickness = function(self, value)
    value = tonumber(value)
    if not value then argFail(2, 'SetThickness', 'Usage: self:SetThickness(thickness)') end
    shapeEngine.setThickness(self, value, false)
  end,
  GetThickness = function(self) return shapeEngine.thickness(self, false) end,
  SetHitRectThickness = function(self, value)
    value = tonumber(value)
    if not value then
      argFail(2, 'SetHitRectThickness', 'Usage: self:SetHitRectThickness(thickness)')
    end
    shapeEngine.setThickness(self, value, true)
  end,
  GetHitRectThickness = function(self) return shapeEngine.thickness(self, true) end,
  -- The rectangle around the segment, the thickness plus the hit thickness wide; its offset
  -- arguments do not apply.
  IsMouseOver = function(self)
    local x, y = GetCursorPosition()
    return shapeEngine.lineOver(self, x, y)
  end,
}
function frame:CreateLine(...)
  local name, layer, template, subLevel = arg[1], arg[2], arg[3], arg[4]
  if name ~= nil and not isString(name) then argFail(2, 'CreateLine', LINE_USAGE) end
  if layer ~= nil and not (type(layer) == 'string' and DRAW_LAYERS[string.upper(layer)]) then
    argFail(3, 'CreateLine', LINE_USAGE)
  end
  if template ~= nil and not isString(template) then argFail(4, 'CreateLine', LINE_USAGE) end
  if subLevel ~= nil then
    local level = tonumber(subLevel)
    if not level then argFail(5, 'CreateLine', LINE_USAGE) end
    if not (level >= -128 and level <= 127) then
      argFail(5, 'CreateLine', LINE_USAGE, 'outside of expected range -128 to 127')
    end
    level = trunc(level)
    if level < -8 or level > 7 then
      local own = self:GetName()
      error((own and own .. ':' or '') .. 'CreateLine(): Sublevel must be between -8 and 7' ..
        '\nNo Lua Taint', 0)
    end
  end
  local line = self:CreateTexture(name, layer, template, subLevel)
  isLine[line] = true
  for key, fn in pairs(lineMethods) do line[key] = fn end
  shapeEngine.makeLine(line)
  if template == nil then line:ClearAllPoints() end
  return line
end
do
  local getType, isType = tables.texture.GetObjectType, tables.texture.IsObjectType
  if getType and isType then
    rawset(tables.texture, 'GetObjectType', function(self, ...)
      if isLine[self] then return 'Line' end
      return getType(self, unpack(arg, 1, arg.n))
    end)
    rawset(tables.texture, 'IsObjectType', function(self, kind, ...)
      if isLine[self] and type(kind) == 'string' and string.lower(kind) == 'line' then return 1 end
      return isType(self, kind, unpack(arg, 1, arg.n))
    end)
  end
end

-- Nine-slice (`texture/Slice.cpp`): `SetTextureSliceMargins(left, top, right, bottom)` in image
-- pixels from the coordinates' edges, each a number from 0 to 2^32 - 1, truncated, and
-- `SetTextureSliceMode(mode)`, the number cast to a byte, at most 1 (Tiled). Either makes the
-- texture's slice block, which the getters read (nothing without one) and `ClearTextureSlice`
-- frees. An axis drawn no larger than its image is not cut; margins of 0 draw it whole.
local MARGINS_USAGE = 'Usage: self:SetTextureSliceMargins(left, top, right, bottom)'
local MODE_USAGE = 'Usage: self:SetTextureSliceMode(sliceMode)'
function texture:SetTextureSliceMargins(...)
  local margins = {}
  for i = 1, 4 do
    local v = tonumber(arg[i]) or -1
    if not (v >= 0 and v <= 4294967295) then argFail(1 + i, 'SetTextureSliceMargins', MARGINS_USAGE) end
    margins[i] = math.floor(v)
  end
  shapeEngine.setSlice(self, margins[1], margins[2], margins[3], margins[4])
end
function texture:GetTextureSliceMargins()
  local l, t, r, b = shapeEngine.slice(self)
  if l then return l, t, r, b end
end
function texture:SetTextureSliceMode(value)
  local v = tonumber(value)
  if not v then argFail(2, 'SetTextureSliceMode', MODE_USAGE) end
  local whole = (v > -2147483649 and v < 2147483648) and trunc(v) or -2147483648
  local mode = math.mod(whole, 256)
  if mode < 0 then mode = mode + 256 end
  if mode > 1 then argFail(2, 'SetTextureSliceMode', MODE_USAGE) end
  shapeEngine.setSliceMode(self, mode)
end
function texture:GetTextureSliceMode()
  local _, _, _, _, mode = shapeEngine.slice(self)
  return mode
end
function texture:ClearTextureSlice() shapeEngine.clearSlice(self) end

-- `SetSpriteSheetCell(cell, numRows, numColumns [, cellWidth, cellHeight])`
-- (`texture/SpriteSheet.cpp`): the coordinates of one cell of an even grid, counted from 1 left
-- to right, then down; a cell outside the grid or an empty grid changes nothing. The cell size
-- arguments are ignored.
function texture:SetSpriteSheetCell(cell, rows, columns)
  cell, rows, columns = tonumber(cell), tonumber(rows), tonumber(columns)
  if not (cell and rows and columns) then
    error('Usage: texture:SetSpriteSheetCell(cell, numRows, numColumns)', 0)
  end
  cell, rows, columns = trunc(cell), trunc(rows), trunc(columns)
  if rows <= 0 or columns <= 0 or cell < 1 or cell > rows * columns then return end
  local index = cell - 1
  local width, height = 1 / columns, 1 / rows
  local left = math.mod(index, columns) * width
  local top = math.floor(index / columns) * height
  self:SetTexCoord(left, left + width, top, top + height)
end

-- `IsDesaturateSupported()` (`texture/Desaturation.cpp`): 1, the renderer greys any texture.
function IsDesaturateSupported() return 1 end

-- `SetPoint("point")`: the parent's same point, no offset.
for _, methods in ipairs({tables.frame, tables.texture, tables.fontstring}) do
  local setPoint = methods.SetPoint
  methods.SetPoint = function(self, ...)
    if select("#", ...) == 1 and type((...)) == "string" then
      local point = ...
      return setPoint(self, point, self:GetParent(), point, 0, 0)
    end
    return setPoint(self, ...)
  end
end

-- OnEnable and OnDisable (`frame/EnableScripts.cpp`): script slots on every frame. A button runs
-- one when Enable or Disable changes its state; an edit box and a slider on every call.
local stateScripts = setmetatable({}, {__mode = "k"})
local stateSlots = {onenable = "OnEnable", ondisable = "OnDisable"}
local function stateSlot(self, kind)
  if type(kind) ~= "string" then return nil end
  kind = string.lower(kind)
  -- ClassicAPI's DressUpModel script (model/DressUp.cpp), below.
  if kind == "ondressmodel" then return self.GetItemTransmogInfo ~= nil and "OnDressModel" end
  -- ClassicAPI's EditBox script (editbox/ArrowPressed.cpp): the engine runs it through
  -- `arrowPressed` below (`pfui_host::editbox_arrows`).
  if kind == "onarrowpressed" then return self.SetAltArrowKeyMode ~= nil and "OnArrowPressed" end
  -- ClassicAPI's Cooldown script (frame/Cooldown.cpp): run by cooldown.lua when a sweep ends.
  if kind == "oncooldowndone" then return self.SetCooldownFromExpirationTime ~= nil and "OnCooldownDone" end
  return self.IsObjectType ~= nil and self:IsObjectType("Frame") and stateSlots[kind]
end
local base = tables.frame
local setScript, getScript, hasScript = base.SetScript, base.GetScript, base.HasScript
base.SetScript = function(self, kind, handler)
  local slot = stateSlot(self, kind)
  if not slot then return setScript(self, kind, handler) end
  stateScripts[self] = stateScripts[self] or {}
  stateScripts[self][slot] = handler
end
base.GetScript = function(self, kind)
  local slot = stateSlot(self, kind)
  if not slot then return getScript(self, kind) end
  return (stateScripts[self] or {})[slot]
end
base.HasScript = function(self, kind)
  if stateSlot(self, kind) then return 1 end
  return hasScript(self, kind)
end
local function fireState(self, slot)
  local handler = (stateScripts[self] or {})[slot]
  if not handler then return end
  local before = this
  this = self
  handler(self)
  this = before
end
for key, methods in pairs({button = tables.button, editbox = tables.editbox, slider = tables.slider}) do
  local enable, disable, isEnabled = methods.Enable, methods.Disable, methods.IsEnabled
  local always = key ~= "button"
  if enable and disable and isEnabled then
    methods.Enable = function(self)
      local was = isEnabled(self)
      enable(self)
      if always or not was then fireState(self, "OnEnable") end
    end
    methods.Disable = function(self)
      local was = isEnabled(self)
      disable(self)
      if always or was then fireState(self, "OnDisable") end
    end
  end
end

-- The arrow key the focused box took, for its OnArrowPressed(self, key).
local function arrowPressed(self, key)
  local handler = (stateScripts[self] or {}).OnArrowPressed
  if not handler then return end
  local before, beforeArg = this, arg1
  this, arg1 = self, key
  handler(self, key)
  this, arg1 = before, beforeArg
end

-- ClassicAPI's DressUpModel methods (model/DressUp.cpp) over the dressing room: what the pane
-- wears in an inventory slot (the item ID as the appearance), auto-dress, sheathing, the
-- TryOn result and the quiet try-on of an ItemTransmogInfo, and the OnDressModel script.
-- A pane wears its unit's visible items when it is dressed (the helm and cloak only while shown),
-- then each item tried on in its slot; Undress and UndressSlot take them off.
-- An item tried on before its record is cached takes its slot when the record lands
-- (GET_ITEM_INFO_RECEIVED), with its own OnDressModel, as the engine's try-on callback does.
-- GetItemTransmogInfo reads what the shown pane wears from the dressing room, the engine's lane
-- choice included; the slots kept here from the verbs stand in with no room to ask.
-- OnDressModel runs once per slot step, after the verb: a build with auto-dress two per armor
-- slot it fills and one per hand, Undress the 12 component slots and each hand that held an
-- item, UndressSlot one, an armor try-on two, a held one each detach (the room's lanes before
-- and after the call) and its install, a sheathing change both hands and each held item again.
-- Deviation: a try-on whose record lands later runs OnDressModel once, not once per step; the
-- room lands it in the host, after which the lanes it changed are no longer known.
-- Deviation: TryOn's hand and enchant arguments are not applied: the room picks the lane by the
-- worker's own rule (0x5048e8) and draws no enchant glow on a try-on; a recipe is not swapped
-- for the item it makes; an item that names nothing shows ERR_NOT_EQUIPPABLE in UIErrorsFrame
-- directly, with no UI_ERROR_MESSAGE.
do
  local dressup = adding(tables.dressupmodel)
  local worn = setmetatable({}, {__mode = "k"})
  local paneUnit = setmetatable({}, {__mode = "k"})
  local pending = setmetatable({}, {__mode = "k"})
  local manual = setmetatable({}, {__mode = "k"})
  local sheath = setmetatable({}, {__mode = "k"})
  local VISIBLE = { 1, 3, 4, 5, 6, 7, 8, 9, 10, 15, 16, 17, 18, 19 }
  local ARMOR = { [1] = true, [3] = true, [4] = true, [5] = true, [6] = true, [7] = true, [8] = true,
    [9] = true, [10] = true, [15] = true, [19] = true }
  local COMPONENT_SLOTS = 12
  local SLOT_OF = {
    INVTYPE_HEAD = 1, INVTYPE_NECK = 2, INVTYPE_SHOULDER = 3, INVTYPE_BODY = 4, INVTYPE_CHEST = 5,
    INVTYPE_ROBE = 5, INVTYPE_WAIST = 6, INVTYPE_LEGS = 7, INVTYPE_FEET = 8, INVTYPE_WRIST = 9,
    INVTYPE_HAND = 10, INVTYPE_FINGER = 11, INVTYPE_TRINKET = 13, INVTYPE_CLOAK = 15,
    INVTYPE_WEAPON = 16, INVTYPE_2HWEAPON = 16, INVTYPE_WEAPONMAINHAND = 16, INVTYPE_SHIELD = 17,
    INVTYPE_WEAPONOFFHAND = 17, INVTYPE_HOLDABLE = 17, INVTYPE_RANGED = 18, INVTYPE_RANGEDRIGHT = 18,
    INVTYPE_THROWN = 18, INVTYPE_RELIC = 18, INVTYPE_TABARD = 19,
  }
  -- Outfit::ArmOf: the armor arm (a component slot), the held arm, else nothing to show.
  local HELD = { INVTYPE_WEAPON = true, INVTYPE_2HWEAPON = true, INVTYPE_WEAPONMAINHAND = true,
    INVTYPE_SHIELD = true, INVTYPE_WEAPONOFFHAND = true, INVTYPE_HOLDABLE = true,
    INVTYPE_RANGED = true, INVTYPE_RANGEDRIGHT = true, INVTYPE_THROWN = true }
  local SUCCESS, NOT_EQUIPPABLE, DATA_PENDING = 0, 2, 3

  local function dressFromUnit(self)
    pending[self] = nil
    local slots, unit = {}, paneUnit[self] or "player"
    for _, slot in ipairs(VISIBLE) do
      local id = GetInventoryItemID and GetInventoryItemID(unit, slot)
      if (slot == 1 and ShowingHelm and not ShowingHelm()) or (slot == 15 and ShowingCloak and not ShowingCloak()) then
        id = nil
      end
      slots[slot] = id
    end
    worn[self] = slots
  end
  local function itemOf(item)
    if type(item) == "number" then return math.floor(item) end
    if type(item) ~= "string" then return nil end
    local _, _, id = string.find(item, "item:(%d+)")
    if id then return tonumber(id) end
    if tonumber(item) then return math.floor(tonumber(item)) end
    local _, link = GetItemInfo(item)
    if link then
      _, _, id = string.find(link, "item:(%d+)")
      return tonumber(id)
    end
  end
  local function slotsOf(self)
    if not worn[self] then dressFromUnit(self) end
    return worn[self]
  end
  -- What the pane wears by slot: the room's answer, else the slots kept here.
  local function wearing(self)
    local room = host.dressup_worn()
    if room then return room end
    local out, slots = {}, slotsOf(self)
    for slot = 1, 19 do out[slot] = slots[slot] or 0 end
    return out
  end
  local function steps(self, n)
    for _ = 1, n do fireState(self, "OnDressModel") end
  end
  -- A build's steps with auto-dress: two per armor slot it fills, one per hand.
  local function buildSteps(self)
    local has = host.pane_model(self)
    if not has then return 0 end
    local n, now = 0, wearing(self)
    for slot = 1, 19 do
      if (now[slot] or 0) ~= 0 then
        if ARMOR[slot] then n = n + 2 elseif slot == 16 or slot == 17 then n = n + 1 end
      end
    end
    return n
  end
  -- TryOn's result (the worker's gates, TryOnResult): an uncached record is pending, an armor
  -- piece needs a character model, a held one any model.
  local function result(self, id)
    local name, _, _, _, _, _, _, equipLoc = GetItemInfo(id)
    if not name then return DATA_PENDING end
    local has, _, armor = host.pane_model(self)
    if not has then return NOT_EQUIPPABLE end
    local slot = SLOT_OF[equipLoc or ""]
    if HELD[equipLoc or ""] then return SUCCESS end
    if slot and ARMOR[slot] then return armor and SUCCESS or NOT_EQUIPPABLE end
    return NOT_EQUIPPABLE
  end
  -- Puts item `id` in its slot; false while its record is not cached.
  local function wear(self, id)
    local name, _, _, _, _, _, _, equipLoc = GetItemInfo(id)
    if not name then return false end
    local slot = SLOT_OF[equipLoc or ""]
    if not slot then return true end
    local slots = slotsOf(self)
    slots[slot] = id
    if equipLoc == "INVTYPE_2HWEAPON" then slots[17] = nil end
    return true
  end

  local nativeDress, nativeUndress = tables.dressupmodel.Dress, tables.dressupmodel.Undress
  local nativeUndressSlot, nativeTryOn = tables.dressupmodel.UndressSlot, tables.dressupmodel.TryOn
  for _, name in ipairs({ "SetUnit", "RefreshUnit" }) do
    -- PlayerModel's own verbs, which a DressUpModel reaches by the chain.
    local native = tables.dressupmodel[name] or (tables.playermodel or {})[name]
    if native then
      rawset(tables.dressupmodel, name, function(self, unit, a2, a3)
        if name == "SetUnit" and type(unit) == "string" then paneUnit[self] = unit end
        local r1 = native(self, unit, a2, a3)
        if manual[self] then
          -- Auto-dress off: the build is undressed at once, with no slot steps.
          if nativeUndress then nativeUndress(self) end
          worn[self], pending[self] = {}, nil
          return r1
        end
        dressFromUnit(self)
        steps(self, buildSteps(self))
        return r1
      end)
    end
  end
  if nativeDress then
    rawset(tables.dressupmodel, "Dress", function(self)
      local r1 = nativeDress(self)
      dressFromUnit(self)
      steps(self, buildSteps(self))
      return r1
    end)
  end
  if nativeUndress then
    rawset(tables.dressupmodel, "Undress", function(self)
      local has = host.pane_model(self)
      local before = wearing(self)
      local r1 = nativeUndress(self)
      worn[self], pending[self] = {}, nil
      if has then
        local n = COMPONENT_SLOTS
        if (before[16] or 0) ~= 0 then n = n + 1 end
        if (before[17] or 0) ~= 0 then n = n + 1 end
        steps(self, n)
      end
      return r1
    end)
  end
  if nativeUndressSlot then
    rawset(tables.dressupmodel, "UndressSlot", function(self, slot)
      local has, _, armor = host.pane_model(self)
      local r1 = nativeUndressSlot(self, slot)
      slot = tonumber(slot) and math.floor(tonumber(slot))
      if slot ~= slot then slot = nil end
      if slot then slotsOf(self)[slot] = nil end
      if has and armor and (slot == 16 or slot == 17 or ARMOR[slot]) then steps(self, 1) end
      return r1
    end)
  end
  -- The worker on item `id`, then its steps; the result is read before any OnDressModel runs.
  local function tryOn(self, id, quiet)
    local name, _, _, _, _, _, _, equipLoc = GetItemInfo(id)
    if quiet and name and not SLOT_OF[equipLoc or ""] then
      return NOT_EQUIPPABLE -- a quiet try-on skips the worker's ERR_NOT_EQUIPPABLE
    end
    local before = wearing(self)
    nativeTryOn(self, id)
    local res = result(self, id)
    if not wear(self, id) then
      pending[self] = pending[self] or {}
      table.insert(pending[self], id)
    end
    local n = 0
    if res == SUCCESS and HELD[equipLoc or ""] then
      local now = wearing(self)
      n = 1
      for _, lane in ipairs({ 16, 17 }) do
        if (before[lane] or 0) ~= 0 and (now[lane] or 0) ~= before[lane] then n = n + 1 end
      end
    elseif res == SUCCESS then
      n = 2
    end
    steps(self, n)
    return res
  end
  if nativeTryOn then
    rawset(tables.dressupmodel, "TryOn", function(self, item)
      local id = itemOf(item)
      if not id or id <= 0 then
        nativeTryOn(self, 0)
        if UIErrorsFrame and ERR_NOT_EQUIPPABLE then UIErrorsFrame:AddMessage(ERR_NOT_EQUIPPABLE, 1.0, 0.1, 0.1, 1.0) end
        return NOT_EQUIPPABLE
      end
      return tryOn(self, id, false)
    end)
  end
  local landing = CreateFrame("Frame")
  landing:RegisterEvent("GET_ITEM_INFO_RECEIVED")
  landing:SetScript("OnEvent", function()
    local id = tonumber(arg1)
    for pane, waiting in pairs(pending) do
      for i = table.getn(waiting), 1, -1 do
        if waiting[i] == id and wear(pane, id) then
          table.remove(waiting, i)
          steps(pane, 1)
        end
      end
    end
  end)

  local function info(id, enchant)
    id = id or Constants.Transmog.NoTransmogID
    if ItemTransmogInfoMixin and CreateAndInitFromMixin then
      return CreateAndInitFromMixin(ItemTransmogInfoMixin, id, 0, enchant or 0)
    end
    return { appearanceID = id, secondaryAppearanceID = 0, illusionID = enchant or 0 }
  end
  local function wornIn(self, slot)
    local id = wearing(self)[slot]
    if id == 0 then id = nil end
    return id
  end
  function dressup:GetItemTransmogInfo(slot)
    slot = tonumber(slot)
    if not slot then error("Usage: self:GetItemTransmogInfo(inventorySlot)", 0) end
    return info(wornIn(self, math.floor(slot)))
  end
  function dressup:GetItemTransmogInfoList()
    local list = {}
    for slot = 1, 19 do list[slot] = info(wornIn(self, slot)) end
    return list
  end
  function dressup:SetItemTransmogInfo(transmog)
    if type(transmog) ~= "table" then
      error("Usage: local result = self:SetItemTransmogInfo(itemTransmogInfo [, inventorySlot, ignoreChildItems])", 0)
    end
    local id = tonumber(transmog.appearanceID) or 0
    if id <= 0 then return NOT_EQUIPPABLE end
    return tryOn(self, math.floor(id), true)
  end
  function dressup:SetAutoDress(enabled)
    manual[self] = not enabled or nil
  end
  function dressup:GetAutoDress()
    return not manual[self]
  end
  -- SetSheathed: on a change, both hands are cleared and each held item hung again.
  function dressup:SetSheathed(sheathed, hide)
    sheathed, hide = sheathed and true or false, hide and true or false
    local old = sheath[self] or {}
    local has = host.pane_model(self)
    local n = 0
    if has and (sheathed ~= (old.sheathed or false) or hide ~= (old.hide or false)) then
      local now = wearing(self)
      n = 2
      if (now[16] or 0) ~= 0 then n = n + 1 end
      if (now[17] or 0) ~= 0 then n = n + 1 end
    end
    sheath[self] = { sheathed = sheathed, hide = hide }
    host.dressup_sheathe(sheathed, hide)
    steps(self, n)
  end
  function dressup:GetSheathed()
    return (sheath[self] or {}).sheathed or false
  end
end

-- A ScrollingMessageFrame's scroll offset (`scrollingmessageframe/Scroll.cpp`): lines away from
-- the newest message, 0 to one less than the messages it holds. `GetScrollOffset` is the engine's
-- GetCurrentScroll; `SetScrollOffset` moves there with the engine's own ScrollToOffset, which is
-- 1.12's `SetScrollFromBottom` (`0x788700`); `ScrollByAmount` steps ScrollUp or ScrollDown, which
-- stop once the oldest message shows, and an amount that takes no step re-arms the fade in place.
local smf = tables.scrollingmessageframe
local function scrollTarget(self, name, value)
  if tonumber(value) == nil then
    error(string.format('Usage: %s:%s', displayName(self), name), 0)
  end
  value = tonumber(value)
  local max = self:GetMaxScrollRange()
  if value >= 0 then
    if value < max then return math.floor(value) end
    return max
  end
  return 0
end
function smf:GetScrollOffset() return self:GetCurrentScroll() end
function smf:GetMaxScrollRange() return math.max(0, self:GetNumMessages() - 1) end
function smf:ScrollByAmount(amount)
  if tonumber(amount) == nil then scrollTarget(self, 'ScrollByAmount(amount)', amount) end
  local offset = self:GetCurrentScroll()
  local steps = scrollTarget(self, 'ScrollByAmount(amount)', offset + tonumber(amount)) - offset
  if steps == 0 then self:SetScrollFromBottom(offset) end
  while steps > 0 and not self:AtTop() do
    self:ScrollUp()
    steps = steps - 1
  end
  while steps < 0 and not self:AtBottom() do
    self:ScrollDown()
    steps = steps + 1
  end
end
function smf:SetScrollOffset(offset)
  offset = scrollTarget(self, 'SetScrollOffset(offset)', offset)
  if offset ~= self:GetCurrentScroll() then self:SetScrollFromBottom(offset) end
end

-- The protected-frame queries (`frame/Protection.cpp`): 1.12 has no protected frames and no taint,
-- so each answers what 4.3.4's does for an unprotected frame in untainted code: IsProtected nil,
-- nil; CanChangeProtectedState and CanChangeAttribute 1; AllowAttributeChanges nothing.
for _, methods in ipairs(regions) do
  methods.IsProtected = function(self) return nil, nil end
  methods.CanChangeProtectedState = function(self) return 1 end
end
function frame:CanChangeAttribute() return 1 end
function frame:AllowAttributeChanges() end

-- `GetFontHeight()` and `SetFontHeight(height)` on font strings and fonts
-- (`fontstring/FontHeight.cpp`): the height GetFont answers second, and SetFont with the current
-- file and flags; a non-number is the usage error, a string with no font "Font not set".
local function fontHeightPair(methods)
  if not methods then return end
  methods = adding(methods)
  function methods:GetFontHeight()
    local _, height = self:GetFont()
    return height
  end
  function methods:SetFontHeight(height)
    if tonumber(height) == nil then
      error('Usage: ' .. displayName(self) .. ':SetFontHeight(height)', 0)
    end
    local file, _, fontFlags = self:GetFont()
    if type(file) ~= 'string' then
      error(displayName(self) .. ':SetFontHeight(): Font not set', 0)
    end
    self:SetFont(file, tonumber(height), fontFlags)
  end
end
fontHeightPair(tables.fontstring)
fontHeightPair(tables.font)

-- `GetAlphaGradient()` and `ClearAlphaGradient()` on font strings (`fontstring/AlphaGradient.cpp`):
-- the stored start and length as 16-bit values, -1 and 0 until one is set; the clear drops the
-- fade and draws the text again.
function fontstring:GetAlphaGradient() return textEngine.alphaGradient(self) end
function fontstring:ClearAlphaGradient() textEngine.clearAlphaGradient(self) end

-- `SetIndentedWordWrap([indent])` / `GetIndentedWordWrap()` (`fontstring/IndentedWordWrap.cpp`)
-- on font strings and on the font of fonts, edit boxes and message frames: the engine's loose
-- flag, none meaning on; the getter answers 1 or nil. A SimpleHTML keeps one per text type, named
-- by an optional "h1", "h2", "h3" or "p" first ("p" otherwise); its flag is read from the same
-- first argument, as the DLL reads both there.
-- Deviation: kept, not applied: wrapped lines start at the left edge (D7).
local HTML_TYPES = {h1 = true, h2 = true, h3 = true, p = true}
local function indentKey(html, kind)
  if not html then return 'indented' end
  kind = type(kind) == 'string' and string.lower(kind)
  return 'indented_' .. (HTML_TYPES[kind] and kind or 'p')
end
local function indentedPair(methods, html)
  if not methods then return end
  methods = adding(methods)
  function methods:SetIndentedWordWrap(...)
    flags(self)[indentKey(html, arg[1])] = looseFlag(arg.n, arg[1], true)
  end
  function methods:GetIndentedWordWrap(kind)
    if flags(self)[indentKey(html, kind)] then return 1 end
    return nil
  end
end
indentedPair(tables.fontstring)
indentedPair(tables.font)
indentedPair(tables.editbox)
indentedPair(tables.messageframe)
indentedPair(tables.scrollingmessageframe)
indentedPair(tables.simplehtml, true)

return tilePass, arrowPressed
