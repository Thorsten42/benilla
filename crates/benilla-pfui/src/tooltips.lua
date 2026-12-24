-- `GameTooltip:GetOwner()` and `SetAnchorType(type [, x [, y]])`. The owner is the last
-- SetOwner's frame while it still owns the tooltip (a hide drops it in the engine). SetAnchorType
-- is the second half of SetOwner, in the host: the offsets stored, the type only with an owner
-- (an unknown name is ANCHOR_LEFT), then the engine's anchor apply.
-- Follows ClassicAPI's `tooltip/Owner.cpp` and `tooltip/Layout.cpp`.
local methods, bridge = ...
local owners = setmetatable({}, { __mode = 'k' })
local setOwner = methods.SetOwner
-- The two anchors 1.12 lacks put the tooltip above or below its owner: the engine's SetOwner with
-- ANCHOR_NONE hides it and takes the owner, then the anchor is set as SetAnchorType sets one.
local ADDED = { ANCHOR_TOP = true, ANCHOR_BOTTOM = true }
function methods:SetOwner(owner, anchor, x, y, ...)
  owners[self] = owner
  if type(anchor) == 'string' and ADDED[string.upper(anchor)] then
    setOwner(self, owner, 'ANCHOR_NONE', x, y)
    return bridge.set_anchor_type(self, anchor, x, y)
  end
  return setOwner(self, owner, anchor, x, y, unpack(arg, 1, arg.n))
end
function methods:GetOwner()
  if type(self) ~= 'table' then error('Usage: GameTooltip:GetOwner()', 0) end
  local owner = owners[self]
  -- A SetOwner the engine refused left its argument here: only a frame can own the tooltip.
  if type(owner) == 'table' and self:IsOwned(owner) then return owner end
  return nil
end
methods.SetAnchorType = bridge.set_anchor_type
