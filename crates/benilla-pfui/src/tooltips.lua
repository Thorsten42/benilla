-- `GameTooltip:GetOwner()` and `SetAnchorType(type [, x [, y]])`. The owner is the last
-- SetOwner's frame while it still owns the tooltip (a hide drops it in the engine). SetAnchorType
-- is the second half of SetOwner, in the host: the offsets stored, the type only with an owner
-- (an unknown name is ANCHOR_LEFT), then the engine's anchor apply.
-- Follows ClassicAPI's `tooltip/Owner.cpp` and `tooltip/Layout.cpp`.
local methods, bridge = ...
local owners = setmetatable({}, { __mode = 'k' })
local setOwner = methods.SetOwner
function methods:SetOwner(owner, ...)
  owners[self] = owner
  return setOwner(self, owner, ...)
end
function methods:GetOwner()
  if type(self) ~= 'table' then error('Usage: GameTooltip:GetOwner()', 0) end
  local owner = owners[self]
  -- A SetOwner the engine refused left its argument here: only a frame can own the tooltip.
  if type(owner) == 'table' and self:IsOwned(owner) then return owner end
  return nil
end
methods.SetAnchorType = bridge.set_anchor_type
