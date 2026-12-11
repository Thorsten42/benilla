-- `C_MerchantFrame.SellAllJunkItems`: the poor items of bags 0 to 4, sold one a frame from the
-- last found back to the first, for the vendor open at the call; a vendor change or close drops
-- the rest, and a new call replaces the queue.
-- Follows ClassicAPI's `merchant/Frame.cpp`.
local bridge = ...
local frame = CreateFrame('Frame')
local queue, context = {}, nil
local function stop()
  queue, context = {}, nil
  frame:SetScript('OnUpdate', nil)
end
frame:RegisterEvent('MERCHANT_SHOW')
frame:RegisterEvent('MERCHANT_CLOSED')
frame:SetScript('OnEvent', stop)
local function update()
  if context ~= bridge.context() then stop(); return end
  local guid = table.remove(queue)
  if guid then bridge.sell(guid) end
  if #queue == 0 then stop() end
end
function C_MerchantFrame.SellAllJunkItems()
  queue, context = bridge.snapshot(), bridge.context()
  if not context or #queue == 0 then stop(); return end
  frame:SetScript('OnUpdate', update)
end
