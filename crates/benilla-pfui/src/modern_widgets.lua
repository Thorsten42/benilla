-- Widget methods a ClassicAPI client adds to 1.12's, which its Lua addon and pfUI call. A flag
-- this engine does not draw (clipping, alpha gradients, masks) is kept, so its getter answers.
local tables, tileEngine = ...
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
local function rect(self)
  local left, bottom = self:GetLeft(), self:GetBottom()
  if not left or not bottom then return nil end
  return left, bottom, self:GetWidth(), self:GetHeight()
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
function region:GetScaledRect()
  local left, bottom, width, height = rect(self)
  if not left then return nil end
  local scale = self:GetEffectiveScale()
  return left * scale, bottom * scale, width * scale, height * scale
end
function region:IsRectValid() return self:GetLeft() ~= nil end
function region:GetPointByName(name)
  for _, p in ipairs(points(self)) do
    if p[1] == name then return p[1], p[2], p[3], p[4], p[5] end
  end
end
function region:ClearPoint(name)
  local kept = {}
  for _, p in ipairs(points(self)) do
    if p[1] ~= name then tinsert(kept, p) end
  end
  self:ClearAllPoints()
  for _, p in ipairs(kept) do self:SetPoint(p[1], p[2], p[3], p[4], p[5]) end
end
function region:AdjustPointsOffset(dx, dy)
  local list = points(self)
  self:ClearAllPoints()
  for _, p in ipairs(list) do self:SetPoint(p[1], p[2], p[3], (p[4] or 0) + dx, (p[5] or 0) + dy) end
end
function region:ClearPointsOffset()
  local list = points(self)
  self:ClearAllPoints()
  for _, p in ipairs(list) do self:SetPoint(p[1], p[2], p[3], 0, 0) end
end
-- What a pool resets on a frame it reuses. Scripts stay: a pool also resets a new frame, and the
-- menu template's OnUpdate must outlive that.
function region:SetToDefaults()
  self:ClearAllPoints()
  self:SetWidth(0)
  self:SetHeight(0)
  self:SetAlpha(1)
  if self.SetScale then self:SetScale(1) end
  if self.EnableMouse then
    self:EnableMouse(false)
    self:EnableMouseWheel(false)
    self:EnableKeyboard(false)
    self:SetFrameStrata("MEDIUM")
  end
  if self.SetButtonState then
    self:Enable()
    self:UnlockHighlight()
    self:SetButtonState("NORMAL")
  end
  if self.SetTexCoord then
    self:SetTexCoord(0, 1, 0, 1)
    self:SetVertexColor(1, 1, 1, 1)
  end
  state[self] = nil
end
function region:GetDebugName()
  return self:GetName() or tostring(self)
end
function region:IsMouseOver(top, bottom, left, right)
  local x0, y0, width, height = rect(self)
  if not x0 then return false end
  local scale = self:GetEffectiveScale()
  local x, y = GetCursorPosition()
  x, y = x / scale, y / scale
  return x >= x0 + (left or 0) and x <= x0 + width + (right or 0)
    and y >= y0 + (bottom or 0) and y <= y0 + height + (top or 0)
end
for _, methods in ipairs(regions) do
  for name, func in pairs(region) do methods[name] = func end
end

-- Frames.
function frame:SetClampRectInsets(left, right, top, bottom)
  flags(self).clampInsets = {left or 0, right or 0, top or 0, bottom or 0}
end
function frame:GetClampRectInsets()
  local insets = flags(self).clampInsets or {0, 0, 0, 0}
  return insets[1], insets[2], insets[3], insets[4]
end
frame.SetClipsChildren = setter("clips")
frame.DoesClipChildren = getter("clips", false)
function frame:SetResizeBounds(minWidth, minHeight, maxWidth, maxHeight)
  self:SetMinResize(minWidth or 0, minHeight or 0)
  if maxWidth then self:SetMaxResize(maxWidth, maxHeight or maxWidth) end
end
frame.GetBoundsRect = rect
function frame:GetEffectiveAlpha()
  local alpha, at = 1, self
  while at do
    alpha = alpha * at:GetAlpha()
    at = at:GetParent()
  end
  return alpha
end
function frame:SetAlphaGradient() end
function frame:ClearAlphaGradient() end
function frame:HasAlphaGradient() return false end
function frame:DesaturateHierarchy(amount)
  for _, region in ipairs({self:GetRegions()}) do
    if region.SetDesaturated then region:SetDesaturated(amount and amount > 0) end
  end
end
-- Click and motion enable one mouse flag in 1.12: either keeps it on.
local function mouse(self, which, on)
  local own = flags(self)
  own[which] = on and true or false
  local click = own.click
  local motion = own.motion
  if click == nil then click = self:IsMouseEnabled() and true or false end
  if motion == nil then motion = click end
  self:EnableMouse(click or motion)
end
function frame:SetMouseClickEnabled(on) mouse(self, "click", on) end
function frame:SetMouseMotionEnabled(on) mouse(self, "motion", on) end
function frame:IsMouseClickEnabled() return self:IsMouseEnabled() and true or false end
function frame:IsMouseMotionEnabled() return self:IsMouseEnabled() and true or false end
function frame:IsMouseMotionFocus() return GetMouseFocus() == self end
frame.SetPropagateMouseMotion = setter("propagateMotion")
frame.GetPropagateMouseMotion = getter("propagateMotion", false)
frame.SetPropagateMouseClicks = setter("propagateClicks")
frame.GetPropagateMouseClicks = getter("propagateClicks", false)
frame.SetPropagateKeyboardInput = setter("propagateKeys")
frame.GetPropagateKeyboardInput = getter("propagateKeys", false)
frame.SetDontSavePosition = setter("dontSave")
frame.GetDontSavePosition = getter("dontSave", false)

-- Buttons.
function button:SetEnabled(on)
  if on then self:Enable() else self:Disable() end
end
button.RegisterForMouse = setter("mouseButtons")
button.SetMotionScriptsWhileDisabled = setter("motionWhileDisabled")
button.GetMotionScriptsWhileDisabled = getter("motionWhileDisabled", false)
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
      if type(name) ~= "string" and type(name) ~= "number" then error(usage, 2) end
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

-- Edit boxes and sliders: enabled is a flag; a disabled edit box drops its focus.
for _, methods in ipairs({editbox, slider}) do
  function methods:Enable() flags(self).disabled = false end
  function methods:Disable()
    flags(self).disabled = true
    if self.ClearFocus then self:ClearFocus() end
  end
  function methods:IsEnabled() return not flags(self).disabled end
  function methods:SetEnabled(on) if on then self:Enable() else self:Disable() end end
end
function editbox:ClearHighlightText() self:HighlightText(0, 0) end
-- ClassicAPI's `editBox:HasText()`: whether the box holds any text.
function editbox:HasText() return (self:GetText() or "") ~= "" end
-- ClassicAPI's `slider:SetObeyStepOnDrag(obey)` / `GetObeyStepOnDrag()` (slider/Value.cpp): true
-- from creation; a nil or missing value is a usage error.
-- Deviation: kept, not applied: this engine's drag always rounds to the value step, the `true`
-- behaviour, so a slider set to false still steps.
function slider:SetObeyStepOnDrag(obey)
  if obey == nil then
    error("Usage: " .. (self:GetName() or self:GetObjectType()) .. ":SetObeyStepOnDrag(obeyStepOnDrag)", 2)
  end
  flags(self).obeyStepOnDrag = obey and true or false
end
function slider:GetObeyStepOnDrag()
  local obey = flags(self).obeyStepOnDrag
  if obey == nil then return true end
  return obey
end

-- Font strings.
fontstring.GetUnboundedStringWidth = fontstring.GetStringWidth
function fontstring:GetStringHeight() return self:GetHeight() end
function fontstring:IsTruncated()
  local width = self:GetWidth()
  return width ~= nil and width > 0 and self:GetStringWidth() > width + 0.5
end
fontstring.SetMaxLines = setter("maxLines")
fontstring.GetMaxLines = getter("maxLines", 0)
function fontstring:SetTextToFit(text)
  self:SetText(text)
  self:SetWidth(self:GetStringWidth())
end

-- Status bars.
statusbar.SetReverseFill = setter("reverseFill")
statusbar.GetReverseFill = getter("reverseFill", false)
statusbar.SetFillStyle = setter("fillStyle")
statusbar.GetFillStyle = getter("fillStyle", "STANDARD")
statusbar.SetRotatesTexture = setter("rotatesTexture")
statusbar.GetRotatesTexture = getter("rotatesTexture", false)
function statusbar:SetColorFill(r, g, b, a) self:SetStatusBarColor(r, g, b, a) end
-- The bar's background: a texture under the fill, tinted, made at the first call.
function statusbar:SetStatusBarBackgroundColor(r, g, b, a)
  local own = flags(self)
  if not own.background then
    own.background = self:CreateTexture(nil, "BACKGROUND")
    own.background:SetAllPoints(self)
  end
  own.background:SetTexture(r or 0, g or 0, b or 0, a or 1)
end

-- Models: the portrait camera's zoom (0 the whole model, 1 the face), kept for its getter; this
-- engine's camera does not follow it.
model.SetPortraitZoom = setter("portraitZoom")
model.GetPortraitZoom = getter("portraitZoom", 0)
-- ClassicAPI's `SetKeepModelOnHide(keep)` / `GetKeepModelOnHide()` (model/KeepOnHide.cpp), off
-- by default.
-- Deviation: kept, not applied: a hidden pane drops its booth and builds it again when shown
-- (portrait/panes.rs), the `false` behaviour, so a kept model is rebuilt too.
model.SetKeepModelOnHide = setter("keepModelOnHide")
model.GetKeepModelOnHide = getter("keepModelOnHide", false)

-- ClassicAPI's `GameTooltip:SetItemByID(itemID)` (item/Tooltip.cpp): the item's hyperlink tooltip;
-- an id of 0 or less shows nothing.
local tooltip = adding(tables.tooltip)
function tooltip:SetItemByID(itemID)
  if type(self) ~= "table" or tonumber(itemID) == nil then
    error("Usage: GameTooltip:SetItemByID(itemID)", 2)
  end
  itemID = math.floor(tonumber(itemID))
  if itemID <= 0 then return end
  return self:SetHyperlink("item:" .. itemID .. ":0:0:0")
end

-- Textures: desaturation as 1.12's flag, masks kept and not drawn.
function texture:SetDesaturation(amount)
  self:SetDesaturated(amount ~= nil and amount > 0)
  flags(self).desaturation = amount or 0
end
texture.GetDesaturation = getter("desaturation", 0)
texture.SetMask = setter("mask")
-- Tiling repeats the image at its own size, one image pixel to one unit of the texture's size:
-- its file loads repeating, and the per-frame pass below sets the tiled axis's coordinates to the
-- repeat count as the size changes. Turning an axis off sets its coordinates back to 0 and 1.
local tiled = setmetatable({}, {__mode = "k"})
local function coords(self)
  local ulx, uly, llx, lly, urx, ury = self:GetTexCoord()
  return ulx or 0, urx or 1, uly or 0, lly or 1
end
local function setTile(self, axis, tiling)
  local own = flags(self)
  local was = own[axis]
  own[axis] = tiling and true or false
  if own.horizTile or own.vertTile then tiled[self] = true else tiled[self] = nil end
  if was and not own[axis] then
    local left, right, top, bottom = coords(self)
    if axis == "horizTile" then left, right = 0, 1 else top, bottom = 0, 1 end
    self:SetTexCoord(left, right, top, bottom)
  end
end
function texture:SetHorizTile(tiling) setTile(self, "horizTile", tiling) end
texture.GetHorizTile = getter("horizTile", false)
function texture:SetVertTile(tiling) setTile(self, "vertTile", tiling) end
texture.GetVertTile = getter("vertTile", false)
-- Retail's pixel-snapping switches (ClassicAPI `texture/Snapping.cpp`): 1.12 draws every texture
-- where its rect falls, so what they turn off is already off. Accepted and ignored, no getter.
function texture:SetSnapToPixelGrid() end
function texture:SetTexelSnappingBias() end
local function span(low, high, size)
  if low and high then return high - low end
  return size
end
local function tilePass()
  for tex in pairs(tiled) do
    -- A texture that shows an atlas does not tile.
    if tex:IsVisible() and not (tex.GetAtlas and tex:GetAtlas()) then
      local iw, ih = tileEngine.prepare(tex)
      if iw then
        local own = flags(tex)
        local left, right, top, bottom = coords(tex)
        local nl, nr, nt, nb = left, right, top, bottom
        if own.horizTile then
          local w = span(tex:GetLeft(), tex:GetRight(), tex:GetWidth())
          if w and w > 0 then nl, nr = 0, w / iw end
        end
        if own.vertTile then
          local h = span(tex:GetBottom(), tex:GetTop(), tex:GetHeight())
          if h and h > 0 then nt, nb = 0, h / ih end
        end
        if nl ~= left or nr ~= right or nt ~= top or nb ~= bottom then
          tex:SetTexCoord(nl, nr, nt, nb)
        end
      end
    end
  end
end
function texture:AddMaskTexture(mask)
  local own = flags(self)
  own.masks = own.masks or {}
  tinsert(own.masks, mask)
end
function texture:RemoveMaskTexture(mask)
  local list = flags(self).masks or {}
  for i = table.getn(list), 1, -1 do
    if list[i] == mask then table.remove(list, i) end
  end
end
function texture:GetNumMaskTextures() return table.getn(flags(self).masks or {}) end
function texture:GetMaskTexture(index) return (flags(self).masks or {})[index] end
function frame:CreateMaskTexture(name, layer)
  local mask = self:CreateTexture(name, layer or "ARTWORK")
  mask:Hide()
  return mask
end

-- `SetPoint("point")`: the parent's same point, no offset.
for _, methods in ipairs({tables.frame, tables.texture, tables.fontstring}) do
  local setPoint = methods.SetPoint
  methods.SetPoint = function(self, ...)
    if select("#", ...) == 1 then
      local point = ...
      return setPoint(self, point, self:GetParent(), point, 0, 0)
    end
    return setPoint(self, ...)
  end
end

-- OnEnable and OnDisable: script slots on a widget that can be enabled, run when Enable or
-- Disable changes its state.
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
  return self.Enable ~= nil and stateSlots[kind]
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
for _, methods in ipairs({tables.button, tables.editbox, tables.slider}) do
  local enable, disable, isEnabled = methods.Enable, methods.Disable, methods.IsEnabled
  if enable and disable and isEnabled then
    methods.Enable = function(self)
      local was = isEnabled(self)
      enable(self)
      if not was then fireState(self, "OnEnable") end
    end
    methods.Disable = function(self)
      local was = isEnabled(self)
      disable(self)
      if was then fireState(self, "OnDisable") end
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

-- ClassicAPI's ItemTransmogInfo methods and OnDressModel script on a DressUpModel
-- (model/DressUp.cpp): what the pane wears in an inventory slot, the item ID as the appearance,
-- and a script run after the verbs that change it. A pane wears its unit's visible items when it
-- is dressed (the helm and cloak only while shown), then each item tried on in its slot; Undress
-- and UndressSlot take them off.
-- An item tried on before its record is cached takes its slot when the record lands
-- (GET_ITEM_INFO_RECEIVED), with its own OnDressModel, as the engine's try-on callback does.
-- Deviation: the slots are kept here from the verbs, not read from the room: a one-hand weapon is
-- always worn in the main hand (the engine's lane choice is not followed), and OnDressModel runs
-- once per verb, not once per slot step.
local dressup = adding(tables.dressupmodel)
local worn = setmetatable({}, {__mode = "k"})
local paneUnit = setmetatable({}, {__mode = "k"})
local pending = setmetatable({}, {__mode = "k"})
local VISIBLE = { 1, 3, 4, 5, 6, 7, 8, 9, 10, 15, 16, 17, 18, 19 }
local SLOT_OF = {
  INVTYPE_HEAD = 1, INVTYPE_NECK = 2, INVTYPE_SHOULDER = 3, INVTYPE_BODY = 4, INVTYPE_CHEST = 5,
  INVTYPE_ROBE = 5, INVTYPE_WAIST = 6, INVTYPE_LEGS = 7, INVTYPE_FEET = 8, INVTYPE_WRIST = 9,
  INVTYPE_HAND = 10, INVTYPE_FINGER = 11, INVTYPE_TRINKET = 13, INVTYPE_CLOAK = 15,
  INVTYPE_WEAPON = 16, INVTYPE_2HWEAPON = 16, INVTYPE_WEAPONMAINHAND = 16, INVTYPE_SHIELD = 17,
  INVTYPE_WEAPONOFFHAND = 17, INVTYPE_HOLDABLE = 17, INVTYPE_RANGED = 18, INVTYPE_RANGEDRIGHT = 18,
  INVTYPE_THROWN = 18, INVTYPE_RELIC = 18, INVTYPE_TABARD = 19,
}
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
  if type(item) == "number" then return item end
  if type(item) ~= "string" then return nil end
  local _, _, id = string.find(item, "item:(%d+)")
  if id then return tonumber(id) end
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
local function dressed(self)
  fireState(self, "OnDressModel")
end
local function verb(name, apply)
  local native = tables.dressupmodel[name]
  if not native then return end
  rawset(tables.dressupmodel, name, function(self, a1, a2, a3)
    local r1, r2 = native(self, a1, a2, a3)
    apply(self, a1)
    dressed(self)
    return r1, r2
  end)
end
for _, name in ipairs({ "SetUnit", "RefreshUnit" }) do
  local native = tables.dressupmodel[name]
  if native then
    rawset(tables.dressupmodel, name, function(self, unit, a2, a3)
      if name == "SetUnit" and type(unit) == "string" then paneUnit[self] = unit end
      local r1 = native(self, unit, a2, a3)
      dressFromUnit(self)
      dressed(self)
      return r1
    end)
  end
end
verb("Dress", dressFromUnit)
verb("Undress", function(self) worn[self], pending[self] = {}, nil end)
verb("UndressSlot", function(self, slot)
  slot = tonumber(slot)
  if slot then slotsOf(self)[math.floor(slot)] = nil end
end)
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
verb("TryOn", function(self, item)
  local id = itemOf(item)
  if id and not wear(self, id) then
    pending[self] = pending[self] or {}
    table.insert(pending[self], id)
  end
end)
local landing = CreateFrame("Frame")
landing:RegisterEvent("GET_ITEM_INFO_RECEIVED")
landing:SetScript("OnEvent", function()
  local id = tonumber(arg1)
  for pane, waiting in pairs(pending) do
    for i = table.getn(waiting), 1, -1 do
      if waiting[i] == id and wear(pane, id) then
        table.remove(waiting, i)
        dressed(pane)
      end
    end
  end
end)
function dressup:GetItemTransmogInfo(slot)
  slot = tonumber(slot)
  if not slot then error("Usage: self:GetItemTransmogInfo(inventorySlot)", 2) end
  local id = slotsOf(self)[math.floor(slot)] or Constants.Transmog.NoTransmogID
  if ItemTransmogInfoMixin and CreateAndInitFromMixin then
    return CreateAndInitFromMixin(ItemTransmogInfoMixin, id)
  end
  return { appearanceID = id, secondaryAppearanceID = 0, illusionID = 0 }
end

-- A ScrollingMessageFrame's scroll offset: lines away from the newest message, at most one less
-- than the messages it holds. Scrolling stops once the oldest message shows, as ScrollUp does.
local smf = tables.scrollingmessageframe
local function scrollAmount(name, value)
  if type(value) ~= "number" then error("Usage: " .. name .. "(number)", 3) end
  return math.floor(value)
end
function smf:GetScrollOffset() return self:GetCurrentScroll() end
function smf:GetMaxScrollRange() return math.max(0, self:GetNumMessages() - 1) end
function smf:ScrollByAmount(amount)
  amount = scrollAmount("ScrollByAmount", amount)
  if amount > 0 then
    for _ = 1, amount do
      if self:AtTop() then break end
      self:ScrollUp()
    end
  elseif amount < 0 then
    for _ = 1, -amount do
      if self:AtBottom() then break end
      self:ScrollDown()
    end
  end
end
function smf:SetScrollOffset(offset)
  offset = math.max(0, math.min(scrollAmount("SetScrollOffset", offset), self:GetMaxScrollRange()))
  self:ScrollToBottom()
  self:ScrollByAmount(offset)
end

return tilePass, arrowPressed
