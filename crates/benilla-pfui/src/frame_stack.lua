-- `GameTooltip:SetFrameStack([showHidden [, showRegions [, highlightIndexChanged]]])`: the tooltip
-- lists every frame under the cursor, grouped by strata from the top, then by level and name;
-- with showRegions each frame's textures and font strings under the cursor follow it; one entry
-- is highlighted ("-->"), its anchors and source listed after the list, and returned. The
-- highlight moves by highlightIndexChanged and stays between calls. 4.3.4's
-- `CGTooltip::SetFrameStack` over this client's frame list, with the current client's arguments.
-- Follows ClassicAPI's `tooltip/FrameStack.cpp`.
local methods, fire = ...

-- 4.3.4's line colours, two of each so neighbouring levels alternate; the tooltip's default text
-- (white) and title (gold) colours.
local MOUSE = { { 1, 0.6, 0.4 }, { 0.867, 0.867, 0.533 } }
local PLAIN = { { 0.4, 0.6, 1 }, { 0.533, 0.867, 0.867 } }
local HIDDEN = { { 0.4, 0.4, 0.4 }, { 0.6, 0.6, 0.6 } }
local REGION = { 0.533, 0.867, 0.867 }
local TEXT = { 1, 1, 1 }
local TITLE = { 1, 210 / 255, 0 }
-- 1.12's strata numbers, BACKGROUND 1 to TOOLTIP 8; 0 is the world frame's.
local STRATA = {
  BACKGROUND = 1, LOW = 2, MEDIUM = 3, HIGH = 4, DIALOG = 5, FULLSCREEN = 6,
  FULLSCREEN_DIALOG = 7, TOOLTIP = 8,
}
local POINTS = {
  "TOPLEFT", "TOP", "TOPRIGHT", "LEFT", "CENTER", "RIGHT", "BOTTOMLEFT", "BOTTOM", "BOTTOMRIGHT",
}

local highlightIndex = 0

-- The global name when `_G[name]` is this object, else "table: <address>", with " (name)" when
-- it has one.
local function displayName(object)
  local name = object:GetName()
  if name and name ~= "" then
    if getglobal(name) == object then return name end
    return tostring(object) .. " (" .. name .. ")"
  end
  return tostring(object)
end

-- Whether the cursor lies in the object's rect, in screen units; false with no rect.
local function underCursor(object, scale, x, y)
  local left, right, top, bottom = object:GetLeft(), object:GetRight(), object:GetTop(),
    object:GetBottom()
  if not (left and right and top and bottom) then return false end
  return x >= left * scale and x <= right * scale and y <= top * scale and y >= bottom * scale
end

local function lower(a) return string.lower(a) end
local function before(a, b)
  if a.strata ~= b.strata then return a.strata > b.strata end
  if a.level ~= b.level then return a.level > b.level end
  return lower(a.name) < lower(b.name)
end

local function addRegions(frame, entry, scale, x, y, showHidden, list)
  local regions = { frame:GetRegions() }
  for _, region in ipairs(regions) do
    local visible = region:IsVisible() and true or false
    if (visible or showHidden) and underCursor(region, scale, x, y) then
      table.insert(list, {
        object = region, name = displayName(region), strata = entry.strata, level = entry.level,
        region = true, visible = visible,
      })
    end
  end
end

local function line(self, text, color)
  self:AddLine(text, color[1], color[2], color[3])
end

-- The highlighted entry's anchors, in slot order, then its source.
local function addDetails(self, object, color)
  local n = 0
  for index = 1, object:GetNumPoints() do
    local point, relative, relativePoint, px, py = object:GetPoint(index)
    if point then
      n = n + 1
      if n == 1 then line(self, "ANCHORS", TEXT) end
      if relative then
        line(self, string.format("   <%d> %s %s %s %.2f %.2f", n, point, displayName(relative),
          relativePoint or point, px or 0, py or 0), color)
      else
        line(self, string.format("   <%d> %s %.2f %.2f", n, point, px or 0, py or 0), color)
      end
    end
  end
  local location = object.GetSourceLocation and object:GetSourceLocation()
  if location then
    line(self, "SOURCE", TEXT)
    line(self, "   " .. location, color)
  end
end

function methods:SetFrameStack(showHidden, showRegions, highlightIndexChanged)
  showHidden = showHidden and true or false
  showRegions = showRegions and true or false
  local delta = tonumber(highlightIndexChanged) or 0
  -- `(int)lua_tonumber`: a number no int holds (NaN and the infinities too) is 0x80000000 on x86,
  -- which also keeps the kept index a number.
  if not (delta >= -2147483648 and delta <= 2147483647) then delta = -2147483648 end
  delta = delta < 0 and math.ceil(delta) or math.floor(delta)
  self:ClearLines()

  local x, y = GetCursorPosition()
  local frames = {}
  local frame = EnumerateFrames()
  while frame do
    local visible = frame:IsVisible() and true or false
    if (visible or showHidden) and underCursor(frame, frame:GetEffectiveScale(), x, y) then
      table.insert(frames, {
        object = frame, name = displayName(frame), strata = STRATA[frame:GetFrameStrata()] or 0,
        level = frame:GetFrameLevel(), mouse = frame:IsMouseEnabled() and true or false,
        visible = visible, scale = frame:GetEffectiveScale(),
      })
    end
    frame = EnumerateFrames(frame)
  end
  table.sort(frames, before)

  local list = {}
  for _, entry in ipairs(frames) do
    table.insert(list, entry)
    if showRegions then addRegions(entry.object, entry, entry.scale, x, y, showHidden, list) end
  end

  local count = table.getn(list)
  local highlightAt
  if count > 0 then
    local i = math.mod(highlightIndex + delta, count)
    if i < 0 then i = i + count end
    highlightIndex = i
    highlightAt = i + 1
  end

  self:AddDoubleLine(DEBUG_FRAMESTACK or "", string.format("(%.2f, %.2f)", x, y), TEXT[1], TEXT[2],
    TEXT[3], TITLE[1], TITLE[2], TITLE[3])
  local toggle, lastStrata, lastLevel = 1, 9, 0
  local highlightColor
  for i, entry in ipairs(list) do
    if not entry.region then
      if entry.strata ~= lastStrata then
        local name = "WORLD"
        for key, number in pairs(STRATA) do
          if number == entry.strata then name = key end
        end
        line(self, name, TEXT)
        lastLevel, lastStrata, toggle = entry.level, entry.strata, 1
      end
      if entry.level ~= lastLevel then
        toggle = 3 - toggle
        lastLevel = entry.level
      end
    end
    local highlighted = i == highlightAt
    local color = (not entry.visible and HIDDEN[toggle]) or (entry.region and REGION)
      or (entry.mouse and MOUSE[toggle]) or PLAIN[toggle]
    line(self, string.format("%s<%d> %s%s", highlighted and "-->" or "   ", entry.level,
      entry.region and "   " or "", entry.name), color)
    if highlighted then highlightColor = color end
  end

  local highlight = highlightAt and list[highlightAt].object
  if highlight then addDetails(self, highlight, highlightColor) end
  fire(self, highlight)
  self:Show()
  if highlight then return highlight end
end
