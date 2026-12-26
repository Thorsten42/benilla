-- ClassicAPI's soft-target icons (`target/SoftTargetIcon.cpp`): `SoftTargetIconEnemy` over the
-- soft enemy, `SoftTargetIconFriend` over the soft friend, `SoftTargetIconInteract` over the soft
-- interact object (defaults 0, 0, 1). The image is the cursor the mouse would show over the
-- object, its Unable form out of reach; the plain pointer only with `SoftTargetLowPriorityIcons`.
-- One object gets one icon whatever roles it holds, in the order enemy, friend, interact.
--
-- The host places each role once a frame (`soft_targets::set_icon_places`): on a unit with a
-- nameplate, the plate's seat point, the icon `SoftTargetNameplateSize` (19, 0 for none) layout
-- units square at scale 1; on anything else the world point above the name (none on a living unit
-- holding a raid marker, whose place that is), `SoftTargetWorldtextSize` render pixels square,
-- scaled by `SoftTargetWorldtextNearScale` at `NearDist` down to 1 at `FarDist` when NearScale is
-- above 1, popping in from half size. The icon's bottom centre sits on the point, anchored to the
-- world frame's BOTTOMLEFT. The pass runs where the DLL's frame tick does, after the frame's walk.
-- Follows ClassicAPI's `target/SoftTargetIcon.cpp`.
local place = ...

local ROLES = 3
local SHOW = { "SoftTargetIconEnemy", "SoftTargetIconFriend", "SoftTargetIconInteract" }

local icons, parent, last = {}, nil, nil

local function cvar(name)
  return tonumber(GetCVar(name)) or 0
end

-- 3.80.2's smoothing step: toward `target` by (1 - e^(-rate dt)) of the gap, at least
-- minRate dt and at most maxRate dt, landing once the gap is within minRate dt.
local function approach(cur, target, minRate, maxRate, rate, dt)
  local minStep = minRate * dt
  local gap = target - cur
  local sign = gap > 0 and 1 or (gap < 0 and -1 or 0)
  if not (minStep < sign * gap) then return target end
  local step = (1 - math.exp(-(rate * dt))) * sign * gap
  if step < minStep then
    step = minStep
  elseif step > maxRate * dt then
    step = maxRate * dt
  end
  return step * sign + cur
end

local function setShown(icon, shown)
  if not icon.tex or icon.shown == shown then return end
  icon.shown = shown
  if shown then icon.tex:Show() else icon.tex:Hide() end
end

local function hide(icon)
  icon.pop = 0
  setShown(icon, false)
end

-- The world icon's size in render pixels at `distance` yards from the camera.
local function worldPixels(distance)
  local size = cvar("SoftTargetWorldtextSize")
  local nearScale = cvar("SoftTargetWorldtextNearScale")
  local nearDist = cvar("SoftTargetWorldtextNearDist")
  local farDist = cvar("SoftTargetWorldtextFarDist")
  if not (1 < nearScale and nearDist < farDist) then return size end
  local t = distance < nearDist and nearDist or (distance > farDist and farDist or distance)
  return (t - nearDist) / (farDist - nearDist) * (size - size * nearScale) + size * nearScale
end

local function show(icon, role, guid, dt)
  if guid ~= icon.guid then
    icon.guid = guid
    icon.pop = 0
  end
  if not guid then return hide(icon) end
  local _, x, y, plate, distance, pixels = place(role)
  if not x then return hide(icon) end
  if not icon.tex then
    icon.tex = parent:CreateTexture(nil, "ARTWORK")
    icon.shown = true
  end
  -- The gamepad's interact icon for the unit it names, else the cursor's image.
  if not SetUnitCursorTexture(icon.tex, guid, nil, nil, true) then return hide(icon) end
  local height = parent:GetHeight()
  local size
  if plate then
    icon.pop = 0
    local px = cvar("SoftTargetNameplateSize")
    if px <= 0 then return setShown(icon, false) end
    -- Layout units at scale 1: the screen is 768 of them high.
    size = px * height / 768
  else
    if math.abs(icon.pop - 1) >= 4.76837158203125e-07 then
      icon.pop = approach(math.max(icon.pop, 0.5), 1, 1, 1000, 35, dt)
    end
    if pixels <= 0 then return hide(icon) end
    size = worldPixels(distance) * icon.pop * height / pixels
  end
  if size ~= icon.size then
    icon.tex:SetWidth(size)
    icon.tex:SetHeight(size)
    icon.size = size
  end
  icon.tex:ClearAllPoints()
  icon.tex:SetPoint("BOTTOM", parent, "BOTTOMLEFT", x * parent:GetWidth(), y * height)
  setShown(icon, true)
end

return function()
  local world = WorldFrame
  if world ~= parent then
    parent = world
    icons = {}
  end
  local now = GetTime()
  local dt = last and now - last or 0
  last = now
  if not parent then return end
  local guids = {}
  for role = 1, ROLES do
    icons[role] = icons[role] or { pop = 0 }
    if cvar(SHOW[role]) ~= 0 then guids[role] = (place(role)) end
  end
  -- One icon per object, in the plate's order: enemy, friend, interact.
  for i = 2, ROLES do
    for j = 1, i - 1 do
      if guids[i] and guids[i] == guids[j] then guids[i] = nil end
    end
  end
  for role = 1, ROLES do
    show(icons[role], role, guids[role], dt)
  end
end
