-- ClassicAPI's soft-target tooltip (`target/SoftTargetTooltip.cpp`), run once a frame:
--
-- - only while nothing is hovered; a hovered object makes the pass forget what it showed. A
--   mouseover that names the shown object and that the world frame did not publish counts as none
--   (an addon took it from this tooltip);
-- - the first of the soft interact object, the selection, the soft enemy and the soft friend whose
--   CVar (`SoftTargetTooltipInteract`, `Locked`, `Enemy`, `Friend`, all 0) is on and which is set
--   is the one;
-- - a new one gets its tooltip as the mouseover would show it: `OnTooltipSetDefaultAnchor`, or for
--   a floating game object UIParent at the cursor, then the unit or game object builder. A unit is
--   bound to the token `GameTooltip:GetUnit` gives for it (`target`, else `softenemy`,
--   `softfriend`, `softinteract`), and its name takes `GameTooltip_UnitColor` of that token;
-- - `SoftTargetTooltipDurationMs` (2000, 0 keeps it) after that, `GameTooltip:FadeOut()`;
-- - with none, a shown one is hidden by `GameTooltip:Hide()`.
-- The fade and the hide touch the tooltip only while it still shows the object this pass set. They
-- and the name's colour are addon-reachable Lua, so each runs as a protected call of its own: an
-- error in one reaches the script error handler and the pass goes on.
-- Follows ClassicAPI's `target/SoftTargetTooltip.cpp`.
local host, runner = ...

local CVARS = {
  "SoftTargetTooltipInteract",
  "SoftTargetTooltipLocked",
  "SoftTargetTooltipEnemy",
  "SoftTargetTooltipFriend",
}

local shown, fading, shownAt = nil, false, 0

local function cvar(name)
  return tonumber(GetCVar(name)) or 0
end

local function forget()
  shown, fading = nil, false
end

local function call(method)
  local tooltip = GameTooltip
  local f = tooltip and tooltip[method]
  if type(f) == "function" then runner.call(nil, f, tooltip) end
end

local function colorName(token)
  local line = GameTooltipTextLeft1
  if type(line) ~= "table" or type(GameTooltip_UnitColor) ~= "function" then return end
  line:SetTextColor(GameTooltip_UnitColor(token))
end

return function()
  if not GameTooltip or host.hovered(shown) then
    forget()
    return
  end
  local a, b, c, d = host.sources()
  local sources = { a, b, c, d }
  local now = GetTime() * 1000
  for i = 1, 4 do
    local guid = sources[i]
    if guid and cvar(CVARS[i]) ~= 0 then
      if guid ~= shown then
        shown, shownAt, fading = guid, now, true
        local token = host.show(guid)
        if token then runner.call(nil, colorName, token) end
        return
      end
      local duration = cvar("SoftTargetTooltipDurationMs")
      if not fading or duration <= 0 or now < shownAt + duration then return end
      fading = false
      if host.ours(shown) then call("FadeOut") end
      return
    end
  end
  if shown and host.ours(shown) then call("Hide") end
  forget()
end
