-- A ClassicAPI `Cooldown` frame here is 1.12's indicator model (CooldownFrameTemplate), stepped
-- from its OnUpdateModel. The swipe is four quarter textures over the frame (see `drawSwipe`) and
-- the model plays only the end's flash. Reverse darkens what has passed instead of what is left,
-- a cleared draw-bling flag hides the frame at the end instead of the flash, a cleared draw-swipe
-- flag keeps the timing and draws no swipe, and a pause holds it. Colors and textures are kept for
-- their getters. The timing, the setters and OnCooldownDone follow ClassicAPI's `frame/Cooldown.cpp`:
-- a duration of 0 ends a running sweep at once (with the flash, without OnCooldownDone), a start
-- of 0 starts nothing, a modRate not above 0 is 1, a pause holds the clock and a resume picks up
-- where it stopped, a frame shown again after its end hides without a flash.
-- Follows ClassicAPI's `frame/Cooldown.cpp`.
BenillaCooldownMixin = {}
local M = BenillaCooldownMixin

-- The countdown numbers a ClassicAPI client writes over the sweep unless the frame hides them, while
-- the cooldown outlasts its minimum: retail's text for the time left on the frame's clock (scaled by
-- modRate), whole units rounded up, tenths below the milliseconds threshold and m:ss below the
-- abbreviation threshold, which counts from one minute to one hour. No CVar gates them: retail's
-- countdown reads none, only its action-button Lua reads `countdownForCooldowns`.
local mod = math.mod or math.fmod
local function ceilDiv(n, d) return math.floor(n / d) + (mod(n, d) ~= 0 and 1 or 0) end
local function countdownText(ms, abbrevThreshold, millisecondsThreshold)
  if ms / 1000 < millisecondsThreshold then
    local tenths = ceilDiv(ms, 100)
    return math.floor(tenths / 10) .. "." .. mod(tenths, 10)
  end
  local s = ceilDiv(ms, 1000)
  if s >= 86400 then return ceilDiv(s, 86400) .. "d" end
  if s >= 3600 then return ceilDiv(s, 3600) .. "h" end
  if s >= 60 and s >= math.min(abbrevThreshold, 3600) then return ceilDiv(s, 60) .. "m" end
  if s >= 60 then return string.format("%d:%02d", math.floor(s / 60), mod(s, 60)) end
  return tostring(s)
end
-- The numbers for `ms` left, none for nil; the font string is made the first time it shows any.
local function countdown(self, ms)
  local text = ""
  local rate = self.benillaTimes and self.benillaTimes[3] or 1
  if ms then ms = math.floor(ms / rate + 0.5) end
  if ms and ms > 0 and not self:GetHideCountdownNumbers()
    and math.floor(self.duration * 1000 / rate + 0.5) > self:GetMinimumCountdownDuration() then
    local formatter = self.benillaCountdownFormatter
    if formatter then
      -- A formatter replaces the rules: it gets the seconds left, unrounded; an error shows none.
      local ok, formatted = pcall(formatter.FormatNumber, formatter, ms / 1000)
      text = ok and formatted or ""
    else
      text = countdownText(ms, self:GetCountdownAbbrevThreshold(),
        self:GetCountdownMillisecondsThreshold())
    end
  end
  if text == (self.benillaCountdownText or "") then return end
  self.benillaCountdownText = text
  self:GetCountdownFontString():SetText(text)
end

-- The flash fills the frame at any size, as a ClassicAPI client's does. 1.12's indicator model is
-- 36 units square at model scale 1, drawn up and right from the frame's bottom-left corner, so it
-- is scaled to the frame's larger side; the pane clips what overhangs the shorter one.
local function fit(self)
  local side = math.max(self:GetWidth() or 0, self:GetHeight() or 0)
  if side > 0 and side ~= self.benillaFitSide then
    self.benillaFitSide = side
    self:SetModelScale(side / 36)
  end
end

-- The swipe as a ClassicAPI client draws it (its frame/Cooldown.cpp, 4.3.4's fan): over the whole
-- frame, the dark part covers what is left of the cooldown, or with Reverse what has passed,
-- clockwise from twelve o'clock. The indicator model only clears clockwise, so it is held clear
-- and four quarter textures draw the swipe: each the model's own mask (`cooldown.blp`, a 60 %
-- black veil whose first texel column is clear), its coordinates turned so the clear edge lies
-- along the hand, as the model turns them.
local SWIPE_TEXTURE = "Interface\\Cooldown\\cooldown"
-- The quarters clockwise from twelve: the corner each is seated in, and its corners (UL, LL, UR,
-- LR) about the frame's centre in half-frame units, x right and y up.
local QUARTERS = {
  { "TOPRIGHT", "BOTTOMLEFT", { 0, 1, 0, 0, 1, 1, 1, 0 } },
  { "BOTTOMRIGHT", "TOPLEFT", { 0, 0, 0, -1, 1, 0, 1, -1 } },
  { "BOTTOMLEFT", "TOPRIGHT", { -1, 0, -1, -1, 0, 0, 0, -1 } },
  { "TOPLEFT", "BOTTOMRIGHT", { -1, 1, -1, 0, 0, 1, 0, 0 } },
}
-- The mask's u per half-frame across the hand: steep, so the clear column is a hairline and the
-- clamp holds each side.
local EDGE = 64
-- The model's time that leaves every quarter clear: each has turned its full quarter by then.
local CLEAR_MS = 999

local function quarterTexture(self, q)
  local swipe = self.benillaSwipe
  if not swipe then
    swipe = {}
    self.benillaSwipe = swipe
  end
  local tex = swipe[q]
  if not tex then
    tex = self:CreateTexture(nil, "ARTWORK")
    tex:SetTexture(SWIPE_TEXTURE)
    tex:SetPoint(QUARTERS[q][1], self, QUARTERS[q][1])
    tex:SetPoint(QUARTERS[q][2], self, "CENTER")
    swipe[q] = tex
  end
  return tex
end

local function hideSwipe(self)
  local swipe = self.benillaSwipe
  if not swipe then return end
  for q = 1, 4 do
    if swipe[q] then swipe[q]:Hide() end
  end
end

-- The dark span `[from, to]`, in turns clockwise from twelve, over quarter `q`.
local function drawQuarter(self, q, from, to)
  local a, b = (q - 1) * .25, q * .25
  local lo, hi = math.max(from, a), math.min(to, b)
  if hi <= lo then
    if self.benillaSwipe and self.benillaSwipe[q] then self.benillaSwipe[q]:Hide() end
    return
  end
  local tex = quarterTexture(self, q)
  tex:Show()
  if lo <= a and hi >= b then
    tex:SetTexCoord(.5, .5, .5, .5, .5, .5, .5, .5)
    return
  end
  -- One hand crosses the quarter: dark behind it (the span starts at the quarter's edge) or
  -- ahead of it. `sin(hand − angle)` of a corner is positive behind the hand.
  local hand, side
  if lo <= a then hand, side = hi, 1 else hand, side = lo, -1 end
  local s, c = math.sin(hand * 2 * math.pi), math.cos(hand * 2 * math.pi)
  local p = QUARTERS[q][3]
  local function u(i) return EDGE * side * (s * p[i + 1] - c * p[i]) end
  tex:SetTexCoord(u(1), .5, u(3), .5, u(5), .5, u(7), .5)
end

local function drawSwipe(self, finished)
  if not self:GetDrawSwipe() then
    hideSwipe(self)
    return
  end
  local from, to = finished, 1
  if self:GetReverse() then from, to = 0, finished end
  for q = 1, 4 do drawQuarter(self, q, from, to) end
end

-- The sweep's step, in place of the template's OnUpdateModel; the model plays the end's flash.
local function cooldownDone(self)
  local handler = self:GetScript("OnCooldownDone")
  if not handler then return end
  local before = this
  this = self
  handler(self)
  this = before
end

-- The end of the sweep: the flash, or a hide without the bling.
local function endSweep(self)
  countdown(self, nil)
  hideSwipe(self)
  self.benillaDone = true
  if not self:GetDrawBling() then
    self:Hide()
    return
  end
  self.stopping = 1
  self:SetSequence(1)
  self:SetSequenceTime(1, 0)
end

local function step()
  local self = this
  fit(self)
  if self.benillaPaused then return end
  if self.benillaDone and self.stopping == 0 then
    -- Shown again after its end or a Clear, or a zero-length timer: no flash, no OnCooldownDone.
    self:Hide()
    return
  end
  if self.stopping == 0 then
    local elapsed = GetTime() - self.start
    local finished = elapsed / self.duration
    if finished < 1 then
      countdown(self, math.floor((self.duration - elapsed) * 1000))
      self:SetSequenceTime(0, CLEAR_MS)
      drawSwipe(self, math.max(finished, 0))
      return
    end
    endSweep(self)
    -- Last: the handler may start another cooldown on this frame.
    cooldownDone(self)
  else
    self:AdvanceTime()
  end
end

local function display(self) return self:GetName() or "<unnamed>" end
-- A flag setter reads its argument loosely, as the engine's flag reader: none or nil is true.
local function flag(name, default)
  M["Set" .. name] = function(self, value)
    if value == nil then value = true end
    self["benilla" .. name] = value ~= false and value ~= 0
  end
  M["Get" .. name] = function(self)
    local value = self["benilla" .. name]
    if value == nil then return default end
    return value
  end
end
local function number(name, default, usage, ms)
  M["Set" .. name] = function(self, value)
    local n = tonumber(value)
    if not n then error("Usage: " .. display(self) .. ":Set" .. name .. "(" .. usage .. ")", 0) end
    if ms then n = n > 0 and math.min(math.floor(n), 4294967295) or 0 end
    self["benilla" .. name] = n
  end
  M["Get" .. name] = function(self)
    local value = self["benilla" .. name]
    if value == nil then return default end
    return value
  end
end
flag("Reverse", false)
flag("DrawEdge", false)
flag("DrawSwipe", true)
flag("DrawBling", true)
flag("HideCountdownNumbers", false)
number("CountdownAbbrevThreshold", 120, "seconds")
number("CountdownMillisecondsThreshold", 0, "seconds")
number("MinimumCountdownDuration", 2000, "milliseconds", true)
-- The frame keeps the formatter itself, so a later change to its breakpoints changes the text.
function M:SetCountdownFormatter(formatter)
  if formatter ~= nil and (type(formatter) ~= "table" or type(formatter.FormatNumber) ~= "function") then
    error("Usage: " .. (self:GetName() or "<unnamed>") .. ":SetCountdownFormatter([formatter])", 0)
  end
  self.benillaCountdownFormatter = formatter
end
function M:GetCountdownFormatter() return self.benillaCountdownFormatter end
-- A ClassicAPI client has the type itself, and its CooldownFrame_SetTimer hands a frame that is one
-- to SetCooldown; for every other type the frame stays the Model it is built as.
function M:IsObjectType(kind)
  if kind == "Cooldown" then return true end
  return getmetatable(self).__index.IsObjectType(self, kind)
end
-- `SetRotation(radians)` / `GetRotation()`: where the sweep starts, clockwise from the top, 0 until
-- set. `SetEdgeScale(scale)` / `GetEdgeScale()`: the edge texture's size against the frame, kept as
-- its inverse with the scale held to 0.001 or more; until it or `SetUseCircularEdge` is called the
-- getter follows the frame's effective scale. `SetUseCircularEdge([use])`: the same factor, edge
-- scale 1 when the engine's loose flag reads true, the square root of 2 otherwise.
-- Deviation: kept, not applied: the swipe's four quarter textures always start at the top, as a
-- quarter cannot draw a span that begins inside it, and no edge is drawn.
function M:SetRotation(radians)
  if not tonumber(radians) then error("Usage: " .. display(self) .. ":SetRotation(radians)", 0) end
  self.benillaRotation = tonumber(radians)
end
function M:GetRotation() return self.benillaRotation or 0 end
function M:SetEdgeScale(scale)
  if not tonumber(scale) then error("Usage: " .. display(self) .. ":SetEdgeScale(scale)", 0) end
  self.benillaEdgeTexScale = 1 / math.max(tonumber(scale), 0.001)
end
function M:GetEdgeScale()
  local stored = self.benillaEdgeTexScale
  if not stored or stored == 0 then stored = self:GetEffectiveScale() end
  return 1 / math.max(stored, 0.001)
end
local FIRST = {['0'] = false, f = false, n = false, t = true, y = true}
local WORDS = {off = false, disabled = false, on = true, enabled = true}
-- The engine's loose flag reader (`0x6F1C10`) with none meaning false.
local function looseFlag(value)
  local kind = type(value)
  if kind == "boolean" then return value end
  if kind == "number" then return value ~= value or value >= 1 or value <= -1 end
  if kind ~= "string" then return false end
  local first = string.lower(string.sub(value, 1, 1))
  if first >= "1" and first <= "9" then return true end
  if FIRST[first] ~= nil then return FIRST[first] end
  return WORDS[string.lower(value)] == true
end
function M:SetUseCircularEdge(use)
  self.benillaEdgeTexScale = looseFlag(use) and 1 or 0.70710677
end
function M:SetSwipeColor() end
function M:SetEdgeColor() end
function M:SetSwipeTexture() end
function M:SetEdgeTexture() end
function M:SetBlingTexture() end

local function running(self)
  return self.benillaTimes ~= nil and not self.benillaDone and self.stopping == 0 and self.duration > 0
end
local function setCooldown(self, start, duration, modRate)
  if duration == 0 and running(self) then
    endSweep(self)
    return
  end
  if start == 0 then return end
  if not modRate or modRate ~= modRate or modRate < 2.3841858e-07 then modRate = 1 end
  self.benillaTimes = {start, duration, modRate}
  self.start, self.duration, self.stopping, self.benillaDone = start, duration, 0, duration == 0
  if self.benillaPaused then self.benillaPausedAt = GetTime() end
  if not self.benillaStepping then
    self.benillaStepping = true
    self:SetScript("OnUpdateModel", step)
  end
  self:SetSequence(0)
  self:Show()
end
-- Seconds as the DLL's whole ms (truncated), back in seconds.
local function ms(seconds) return math.floor(seconds * 1000) / 1000 end
function M:SetCooldown(start, duration, modRate)
  if not tonumber(start) or not tonumber(duration) then
    error("Usage: " .. display(self) .. ":SetCooldown(start, duration[, modRate])", 0)
  end
  setCooldown(self, ms(tonumber(start)), ms(tonumber(duration)), tonumber(modRate))
end
function M:SetCooldownDuration(duration, modRate)
  if not tonumber(duration) then
    error("Usage: " .. display(self) .. ":SetCooldownDuration(duration[, modRate])", 0)
  end
  setCooldown(self, ms(GetTime()), ms(tonumber(duration)), tonumber(modRate))
end
function M:SetCooldownFromExpirationTime(expiration, duration, modRate)
  if not tonumber(expiration) or not tonumber(duration) then
    error("Usage: " .. display(self) .. ":SetCooldownFromExpirationTime(expirationTime, duration[, modRate])", 0)
  end
  setCooldown(self, ms(tonumber(expiration) - tonumber(duration)), ms(tonumber(duration)), tonumber(modRate))
end
-- Ends the cooldown without the bling or OnCooldownDone.
function M:Clear()
  self.benillaTimes = nil
  self.benillaDone = true
  countdown(self, nil)
  hideSwipe(self)
  self:Hide()
end
function M:GetCooldownTimes()
  local times = self.benillaTimes
  if not times then return 0, 0 end
  return times[1] * 1000, times[2] * 1000
end
function M:GetCooldownDuration()
  local _, duration = self:GetCooldownTimes()
  return duration
end
function M:GetCooldownDisplayDuration()
  local times = self.benillaTimes
  return times and times[2] * 1000 / times[3] or 0
end
-- The clock stops at the pause; a resume moves the start past the paused span.
function M:SetPaused(paused)
  if paused == nil then paused = true end
  paused = paused ~= false and paused ~= 0
  if paused == (self.benillaPaused == true) then return end
  if paused then
    self.benillaPausedAt = GetTime()
  elseif self.benillaPausedAt and self.start then
    local span = GetTime() - self.benillaPausedAt
    self.start = self.start + span
    if self.benillaTimes then self.benillaTimes[1] = self.start end
  end
  self.benillaPaused = paused
end
function M:IsPaused() return self.benillaPaused == true end
function M:Pause() self:SetPaused(true) end
function M:Resume() self:SetPaused(false) end
function M:GetCountdownFontString()
  if not self.benillaCountdown then
    self.benillaCountdown = self:CreateFontString(nil, "OVERLAY")
    self.benillaCountdown:SetFont("Fonts\\FRIZQT__.TTF", 16, "OUTLINE")
    self.benillaCountdown:SetPoint("CENTER", self, "CENTER", 0, -1)
  end
  return self.benillaCountdown
end
