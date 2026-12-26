-- `region:SetToDefaults()`: a frame, texture or font string back in the state its class constructs
-- it in, not the one a template or its creation gave it. A title region has nothing to reset. Its
-- parent stays, and its events, keyboard and wheel input, children and the fields on its table.
-- Each value goes through the method of the object's type (`engine.method`), so a field on the
-- object is never called for it; what no method expresses is the engine's (`pfui_host::defaults`).
-- Follows ClassicAPI's `frame/Defaults.cpp`.
local engine, clearAttributes = ...
local method, clearScripts = engine.method, engine.clearScripts
local clearText, clearFont = engine.clearText, engine.clearFont
local type, ipairs, unpack = type, ipairs, unpack

local function call(self, name, ...)
  local own = method(self, name)
  if own then return own(self, unpack(arg, 1, arg.n)) end
end
-- One argument for every row of `{ method, value }`.
local function each(self, rows)
  for _, row in ipairs(rows) do call(self, row[1], row[2]) end
end
local function black(self)
  call(self, 'SetShadowColor', 0, 0, 0, 1)
  call(self, 'SetShadowOffset', 0, 0)
end

local function resetRegion(self)
  call(self, 'ClearAllPoints')
  each(self, {
    { 'SetWidth', 0 }, { 'SetHeight', 0 }, { 'SetAlpha', 1 }, { 'SetIgnoreParentAlpha', false },
  })
  call(self, 'SetPassThroughButtons')
  call(self, 'Show')
end

local function resetStatusBar(self)
  each(self, { { 'SetOrientation', 'HORIZONTAL' }, { 'SetFillStyle', 'STANDARD' }, { 'SetReverseFill', false } })
  call(self, 'SetMinMaxValues', 0, 1)
  call(self, 'SetValue', 0)
  call(self, 'SetStatusBarColor', 1, 1, 1, 1)
  each(self, { { 'SetStatusBarDesaturation', 0 }, { 'SetRotatesTexture', false } })
end

local function resetScrollFrame(self)
  each(self, { { 'SetHorizontalScroll', 0 }, { 'SetVerticalScroll', 0 } })
end

-- The focus it takes as it shows comes back on with the rest.
local function resetEditBox(self)
  call(self, 'SetText', '')
  call(self, 'SetTextColor', 1, 1, 1, 1)
  black(self)
  each(self, {
    { 'SetSpacing', 0 }, { 'SetJustifyH', 'LEFT' }, { 'SetJustifyV', 'MIDDLE' },
    { 'SetIndentedWordWrap', false }, { 'SetAutoFocus', true }, { 'SetMultiLine', false },
    { 'SetNumeric', false }, { 'SetPassword', false }, { 'SetBlinkSpeed', 0.5 },
  })
  call(self, 'SetTextInsets', 0, 0, 0, 0)
  each(self, { { 'SetMaxBytes', 0 }, { 'SetMaxLetters', 0 } })
  call(self, 'Enable')
  call(self, 'ClearFocus')
end

-- A state texture stays the button's, without its image.
local function clearTexture(self, getter)
  local texture = call(self, getter)
  if type(texture) ~= 'table' then return end
  call(texture, 'SetTexture', nil)
  return texture
end

-- The label stays too, empty.
local function resetButton(self)
  local label = call(self, 'GetFontString')
  if label then clearText(label) end
  each(self, { { 'SetNormalFontObject' }, { 'SetHighlightFontObject' }, { 'SetDisabledFontObject' } })
  call(self, 'Enable')
  each(self, { { 'SetButtonState', 'NORMAL' }, { 'SetMotionScriptsWhileDisabled', false } })
  call(self, 'SetPushedTextOffset', 0, 0)
  call(self, 'RegisterForClicks', 'LeftButtonUp')
  call(self, 'RegisterForMouse', 'AnyUp', 'AnyDown')
  clearTexture(self, 'GetNormalTexture')
  clearTexture(self, 'GetPushedTexture')
  clearTexture(self, 'GetDisabledTexture')
  local highlight = clearTexture(self, 'GetHighlightTexture')
  if highlight then
    call(highlight, 'SetDrawLayer', 'HIGHLIGHT')
    call(highlight, 'SetBlendMode', 'ADD')
  end
  call(self, 'SetChecked', false)
end

local function resetFrame(self)
  clearScripts(self)
  clearAttributes(self)
  resetRegion(self)
  local parent = call(self, 'GetParent')
  each(self, { { 'SetScale', 1 }, { 'SetFrameStrata', 'MEDIUM' }, { 'SetUsingParentLevel', false } })
  call(self, 'SetFrameLevel', parent and call(parent, 'GetFrameLevel') + 1 or 0)
  each(self, {
    { 'EnableMouse', false }, { 'SetPropagateMouseMotion', false },
    { 'SetPropagateMouseClicks', false }, { 'SetPropagateKeyboardInput', false },
  })
  if call(self, 'IsMovable') or call(self, 'IsResizable') then call(self, 'SetUserPlaced', false) end
  each(self, { { 'SetMovable', false }, { 'SetResizable', false }, { 'SetClampedToScreen', false } })
  call(self, 'SetClampRectInsets', 0, 0, 0, 0)
  call(self, 'SetHitRectInsets', 0, 0, 0, 0)
  call(self, 'SetMinResize', 0, 0)
  call(self, 'SetMaxResize', 0, 0)
  each(self, { { 'SetToplevel', false }, { 'SetClipsChildren', false } })
  call(self, 'ClearAlphaGradient')
  each(self, {
    { 'SetHyperlinksEnabled', false }, { 'SetDontSavePosition', false }, { 'SetID', 0 },
    { 'EnableDrawLayer', 'BACKGROUND' }, { 'EnableDrawLayer', 'BORDER' },
    { 'EnableDrawLayer', 'ARTWORK' }, { 'EnableDrawLayer', 'OVERLAY' },
    { 'UnlockHighlight' }, { 'DisableDrawLayer', 'HIGHLIGHT' },
  })
  if call(self, 'IsObjectType', 'StatusBar') then
    resetStatusBar(self)
  elseif call(self, 'IsObjectType', 'ScrollFrame') then
    resetScrollFrame(self)
  elseif call(self, 'IsObjectType', 'EditBox') then
    resetEditBox(self)
  elseif call(self, 'IsObjectType', 'Button') then
    resetButton(self)
  end
end

local function resetTexture(self)
  resetRegion(self)
  call(self, 'SetTexture', nil)
  call(self, 'ClearTextureSlice')
  call(self, 'SetTexCoord', 0, 1, 0, 1)
  call(self, 'SetVertexColor', 1, 1, 1, 1)
  each(self, { { 'SetBlendMode', 'BLEND' }, { 'SetDesaturation', 0 } })
  call(self, 'SetRotation', 0, 0.5, 0.5)
  each(self, { { 'SetHorizTile', false }, { 'SetVertTile', false }, { 'SetDrawLayer', 'BACKGROUND' } })
end

local function resetFontString(self)
  clearText(self)
  resetRegion(self)
  call(self, 'SetTextColor', 1, 1, 1, 1)
  black(self)
  each(self, {
    { 'SetJustifyH', 'CENTER' }, { 'SetJustifyV', 'MIDDLE' }, { 'SetSpacing', 0 },
    { 'SetWordWrap', true }, { 'SetNonSpaceWrap', false }, { 'SetIndentedWordWrap', false },
    { 'SetMaxLines', 0 }, { 'SetRotation', 0 }, { 'SetDrawLayer', 'BACKGROUND' },
  })
  call(self, 'ClearAlphaGradient')
  clearFont(self)
end

return function(self)
  if call(self, 'IsObjectType', 'Frame') then
    resetFrame(self)
  elseif call(self, 'IsObjectType', 'Texture') then
    resetTexture(self)
  elseif call(self, 'IsObjectType', 'FontString') then
    resetFontString(self)
  end
end
