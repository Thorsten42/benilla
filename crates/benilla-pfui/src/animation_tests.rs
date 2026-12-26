//! `animation/Group.cpp` and `animation/Region.cpp`: a group's order lists, several groups on one
//! region, and what a fade leaves alone.

use benilla_ui::script::UiScript;

fn extended() -> UiScript {
    let script = UiScript::new().unwrap();
    super::install(&script).unwrap();
    script
}

/// Animations a script makes and then orders play together, at the longest one's duration, and a
/// list left empty goes with its order.
#[test]
fn animations_ordered_after_they_are_made_share_their_order() {
    let script = extended();
    script
        .run(
            r#"
        frame = CreateFrame("Frame")
        group = frame:CreateAnimationGroup()
        started = {}
        for i = 1, 3 do
          local i, anim = i, group:CreateAnimation("Animation")
          anim:SetOrder(1); anim:SetDuration(i)
          anim:SetScript("OnPlay", function() table.insert(started, i) end)
        end
        assert(group:GetDuration() == 3, group:GetDuration())
        group:Play()
        assert(table.concat(started, " ") == "1 2 3", table.concat(started, " "))
        -- The range is clamped as it is written.
        local first, second = group:GetAnimations()
        first:SetOrder(200); assert(first:GetOrder() == 99 and group:GetDuration() == 4)
        first:SetOrder(1); assert(group:GetDuration() == 3)
    "#,
        )
        .unwrap();
}

/// Moving the only animation of the order a group is playing can leave no order there: the group
/// stops, and with it every order's animations that had played.
#[test]
fn a_group_whose_current_order_went_stops_every_order() {
    let mut script = extended();
    script
        .run(
            r#"
        frame = CreateFrame("Frame")
        group = frame:CreateAnimationGroup()
        group:SetIgnoreFramerateThrottle(true)
        stops = {}
        local function add(name, order)
          local anim = group:CreateAnimation("Animation")
          anim:SetDuration(1); anim:SetOrder(order)
          anim:SetScript("OnStop", function() table.insert(stops, name) end)
          return anim
        end
        add("first", 1); last = add("last", 2)
        group:SetScript("OnStop", function() table.insert(stops, "group") end)
        group:Play()
    "#,
        )
        .unwrap();
    script.tick(1.5);
    script
        .run(
            r#"
        assert(group:IsPlaying() and last:IsPlaying())
        last:SetOrder(1)
        assert(not group:IsPlaying())
        assert(table.concat(stops, " ") == "first group", table.concat(stops, " "))
        assert(group:GetDuration() == 1)
    "#,
        )
        .unwrap();
}

/// A frame's fade is the frame's own alpha: the vertex colour a script gives a texture under it
/// meanwhile stays, and stays after the fade.
#[test]
fn a_frames_fade_leaves_its_textures_vertex_alpha_alone() {
    let mut script = extended();
    script
        .run(
            r#"
        frame = CreateFrame("Frame"); tex = frame:CreateTexture()
        tex:SetVertexColor(1, 1, 1, 0)
        group = frame:CreateAnimationGroup()
        group:SetIgnoreFramerateThrottle(true)
        local fade = group:CreateAnimation("Alpha")
        fade:SetFromAlpha(1); fade:SetToAlpha(0); fade:SetDuration(1)
        group:Play()
        tex:SetVertexColor(1, 1, 1, 1)
    "#,
        )
        .unwrap();
    script.tick(0.5);
    script
        .run(
            r#"
        local _, _, _, a = tex:GetVertexColor()
        assert(a > 0.999, a)
        assert(math.abs(frame:GetAlpha() - 0.5) < 0.01, frame:GetAlpha())
    "#,
        )
        .unwrap();
    script.tick(0.6);
    script
        .run(
            r#"
        local _, _, _, a = tex:GetVertexColor()
        assert(a > 0.999 and frame:GetAlpha() == 1 and not group:IsPlaying())
    "#,
        )
        .unwrap();
}

/// Two groups on one frame apply together: the one that updates last does not put back what the
/// first applied, and the shared state goes back when each kind's last group ends.
#[test]
fn groups_on_one_region_apply_together() {
    let mut script = extended();
    script
        .run(
            r#"
        frame = CreateFrame("Frame", nil, UIParent)
        frame:SetWidth(10); frame:SetHeight(10); frame:SetPoint("CENTER", UIParent, "CENTER", 0, 0)
        tex = frame:CreateTexture(); tex:SetAllPoints()
        left = tex:GetLeft()
        fades = frame:CreateAnimationGroup(); moves = frame:CreateAnimationGroup()
        again = frame:CreateAnimationGroup()
        for _, group in ipairs({ fades, moves, again }) do group:SetIgnoreFramerateThrottle(true) end
        local fade = fades:CreateAnimation("Alpha"); fade:SetChange(-0.5); fade:SetDuration(1)
        local move = moves:CreateAnimation("Translation"); move:SetOffset(20, 0); move:SetDuration(2)
        local more = again:CreateAnimation("Translation"); more:SetOffset(0, 8); more:SetDuration(2)
        fades:Play(); moves:Play(); again:Play()
        bottom = tex:GetBottom()
    "#,
        )
        .unwrap();
    script.tick(0.5);
    script
        .run(
            r#"
        assert(math.abs(frame:GetAlpha() - 0.75) < 0.01, frame:GetAlpha())
        assert(math.abs(tex:GetLeft() - (left + 5)) < 0.01, tex:GetLeft() - left)
        assert(math.abs(tex:GetBottom() - (bottom + 2)) < 0.01, tex:GetBottom() - bottom)
    "#,
        )
        .unwrap();
    script.tick(0.5);
    script
        .run(
            r#"
        -- Nothing builds up from walk to walk; the fade is over, the moves go on.
        assert(not fades:IsPlaying() and frame:GetAlpha() == 1, frame:GetAlpha())
        assert(math.abs(tex:GetLeft() - (left + 10)) < 0.01, tex:GetLeft() - left)
        moves:Stop(); again:Stop()
        assert(math.abs(tex:GetLeft() - left) < 0.01 and math.abs(tex:GetBottom() - bottom) < 0.01)
    "#,
        )
        .unwrap();
}

/// An alpha animation in its start delay writes nothing: the one before it holds the region.
#[test]
fn a_waiting_alpha_leaves_the_region_to_the_animations_before_it() {
    let mut script = extended();
    script
        .run(
            r#"
        frame = CreateFrame("Frame")
        group = frame:CreateAnimationGroup()
        group:SetIgnoreFramerateThrottle(true)
        local hold = group:CreateAnimation("Alpha"); hold:SetToAlpha(0); hold:SetDuration(2)
        local fade = group:CreateAnimation("Alpha")
        fade:SetFromAlpha(1); fade:SetToAlpha(0.2); fade:SetStartDelay(1); fade:SetDuration(1)
        group:Play()
        assert(frame:GetAlpha() == 0, frame:GetAlpha())
    "#,
        )
        .unwrap();
    script.tick(0.5);
    script
        .run("assert(frame:GetAlpha() == 0, frame:GetAlpha())")
        .unwrap();
    script.tick(1.0);
    script
        .run("assert(math.abs(frame:GetAlpha() - 0.6) < 0.01, frame:GetAlpha())")
        .unwrap();
}

/// Started in reverse, the orders after the current one hold their start.
#[test]
fn a_reversed_group_holds_the_later_orders_at_their_start() {
    let mut script = extended();
    script
        .run(
            r#"
        frame = CreateFrame("Frame")
        group = frame:CreateAnimationGroup()
        group:SetIgnoreFramerateThrottle(true)
        local first = group:CreateAnimation("Alpha")
        first:SetOrder(1); first:SetFromAlpha(1); first:SetToAlpha(0.5); first:SetDuration(1)
        first:SetStartDelay(1)
        local second = group:CreateAnimation("Alpha")
        second:SetOrder(2); second:SetFromAlpha(0.5); second:SetToAlpha(0); second:SetDuration(1)
        group:Play(true)
        assert(frame:GetAlpha() == 0, frame:GetAlpha())
    "#,
        )
        .unwrap();
    // The second order is through (0.5 at its start); the first, reversed, is half way to 1.
    script.tick(1.5);
    script
        .run("assert(math.abs(frame:GetAlpha() - 0.75) < 0.01, frame:GetAlpha())")
        .unwrap();
}
