//! ClassicAPI's curve objects (`curve/Curve.cpp`): how the points are kept and read back, what a
//! curve answers, and the errors its generated readers raise.

use benilla_ui::script::UiScript;

fn extended() -> UiScript {
    let script = UiScript::new().unwrap();
    super::install(&script).unwrap();
    script
        .run("Vector2DMixin = { GetXY = function(self) return self.x, self.y end }")
        .unwrap();
    script
}

/// The error of `code`, with `c` a curve of the points (0, 0) and (10, 1), and `k` a curve of
/// colours.
fn error(script: &UiScript, code: &str) -> String {
    script
        .eval::<String>(&format!(
            "local c, k = C_CurveUtil.CreateCurve(), C_CurveUtil.CreateColorCurve()
             c:AddPoint(0, 0) c:AddPoint(10, 1)
             local ok, e = pcall(function() {code} end)
             return ok and 'no error' or e"
        ))
        .unwrap()
}

#[test]
fn points_keep_their_order_and_read_back_as_copies() {
    let script = extended();
    script
        .run(
            r#"
      local function list(curve)
        local out = {}
        for i, p in ipairs(curve:GetPoints()) do out[i] = p.x .. '=' .. p.y end
        return table.concat(out, ' ')
      end
      local c = C_CurveUtil.CreateCurve()
      c:AddPoint('5', 1) c:AddPoint(0, 2) c:AddPoint(5, 3)
      -- A new point goes before the ones of its x.
      assert(list(c) == '0=2 5=3 5=1', list(c))
      -- A list keeps the order it gave to equal ones.
      c:SetPoints({ { x = 2, y = 1 }, { x = 1, y = 2 }, { x = 2, y = 3 }, { x = 1, y = 4 }, nil, { x = 0, y = 5 } })
      assert(list(c) == '1=2 1=4 2=1 2=3', list(c))
      local x, y = c:GetPoint(2):GetXY()
      assert(x == 1 and y == 4)
      c:GetPoint(2).y = 9
      assert(c:GetPoint(2).y == 4)
      -- An index is cut to a whole number once 1 is off it, and wraps below 0.
      assert(c:GetPoint(1.9).y == 2 and c:GetPoint('2').y == 4 and c:GetPoint(0.5).y == 2)
      assert(c:GetPoint(0) == nil and c:GetPoint(5) == nil)
      c:RemovePoint(1)
      assert(c:GetPointCount() == 3 and c:GetPoint(1).y == 4)

      local copy = c:Copy()
      copy.note = 'mine'
      copy:AddPoint(7, 7)
      assert(copy:GetPointCount() == 4 and c:GetPointCount() == 3)
      copy:ClearPoints()
      assert(c:GetPointCount() == 3 and copy:GetPointCount() == 0 and c.note == nil)
      assert(string.find(tostring(copy), '^LuaCurveObject: '))
      copy:SetType(Enum.LuaCurveType.Cubic)
      copy:SetToDefaults()
      assert(copy:GetType() == Enum.LuaCurveType.Linear and copy.note == 'mine')
      assert(copy:HasSecretValues() == false)
      -- A type is a number's truncated low byte.
      copy:SetType(-0.5) assert(copy:GetType() == 0)
      copy:SetType('257.9') assert(copy:GetType() == 1)
      -- Numbers are kept in single precision.
      c:SetPoints({ { x = 0, y = 0.1 } })
      assert(c:Evaluate(3) ~= 0.1 and math.abs(c:Evaluate(3) - 0.1) < 1e-8)
    "#,
        )
        .unwrap();
}

#[test]
fn a_colour_curve_answers_colours_of_eight_bits() {
    let script = extended();
    script
        .run(
            r#"
      local k = C_CurveUtil.CreateColorCurve()
      assert(k:EvaluateUnpacked(1) == 0)
      k:AddPoint(0, CreateColor(0, 0, 0, 0))
      k:AddPoint(1, { r = 1, g = 0.5, b = 2, a = '1' })
      local r, g, b, a = k:EvaluateUnpacked(1)
      assert(r == 1 and math.abs(g - 128 / 255) < 1e-7 and b == 1 and a == 1)
      local half = k:Evaluate(0.5)
      assert(math.abs(half.r - 128 / 255) < 1e-7 and type(half.GetRGB) == 'function')
      local p = k:GetPoint(2)
      assert(p.x == 1 and p.y.r == 1 and p.GetXY == nil)
      assert(string.find(tostring(k:Copy()), '^LuaColorCurveObject: '))

      local red, blue = CreateColor(1, 0, 0, 1), CreateColor(0, 0, 1, 1)
      assert(C_CurveUtil.EvaluateColorFromBoolean(true, red, blue).r == 1)
      assert(C_CurveUtil.EvaluateColorFromBoolean(false, red, blue).b == 1)
      -- The condition is any value: 0 is one.
      assert(C_CurveUtil.EvaluateColorFromBoolean(0, red, blue).r == 1)
      assert(C_CurveUtil.EvaluateColorValueFromBoolean(true, 7, 0) == 1)
      assert(C_CurveUtil.EvaluateColorValueFromBoolean(false, 7, 0 / 0) == 0)
      assert(C_CurveUtil.EvaluateGameCurve('12', 3) == 0)
    "#,
        )
        .unwrap();
}

#[test]
fn a_curve_refuses_as_the_generated_readers_do() {
    let script = extended();
    for (code, want) in [
        (
            "c:Evaluate()",
            "bad argument #2 to '?' (Usage: local y = self:Evaluate(x))",
        ),
        (
            "c:Evaluate('x')",
            "bad argument #2 to '?' (must be a finite number - Usage: local y = self:Evaluate(x))",
        ),
        (
            "c:Evaluate(1e300)",
            "bad argument #2 to '?' (outside of expected range -3.402823e+38 to 3.402823e+38 - \
             Usage: local y = self:Evaluate(x))",
        ),
        (
            "c.Evaluate(k, 1)",
            "bad argument #1 to '?' (Usage: local y = self:Evaluate(x))",
        ),
        (
            "c.GetType()",
            "bad argument #1 to '?' (Usage: local curveType = self:GetType())",
        ),
        // The base's methods take either class.
        ("c.GetType(k)", "no error"),
        (
            "c:SetType(4)",
            "bad argument #2 to '?' (Usage: self:SetType(type))",
        ),
        (
            "c:AddPoint(1)",
            "bad argument #2 to '?' (Usage: self:AddPoint(point))",
        ),
        (
            "c:SetPoints()",
            "bad argument #2 to '?' (Usage: self:SetPoints(point))",
        ),
        (
            "c:SetPoints({ { x = 1 } })",
            "bad argument #3 to '?' (Usage: self:SetPoints(point))",
        ),
        (
            "c:GetPoint()",
            "bad argument #2 to '?' (outside of expected range 0 to 4294967295 - Usage: local \
             point = self:GetPoint(index))",
        ),
        (
            "c:RemovePoint(3)",
            "LuaCurveObject:RemovePoint(): attempted to remove an invalid curve point (index 2 \
             out of range)\nNo Lua Taint",
        ),
        (
            "k:RemovePoint(0)",
            "LuaColorCurveObject:RemovePoint(): attempted to remove an invalid curve point \
             (index 4294967295 out of range)\nNo Lua Taint",
        ),
        (
            "k:AddPoint(1, {})",
            "bad argument #3 to '?' (Usage: self:AddPoint(point))",
        ),
        (
            "k:SetPoints({ { x = 'a' } })",
            "bad argument #4 to '?' (Current Field: [x], must be a finite number - Usage: \
             self:SetPoints(point))",
        ),
        (
            "k:SetPoints({ { x = 1, y = { r = 1 } } })",
            "bad argument #4 to '?' (Current Field: [y], Usage: self:SetPoints(point))",
        ),
        (
            "for i = 1, 300 do c:AddPoint(i, i) end",
            "LuaCurveObject:AddPoint(): attempted to assign too many points to a curve (expected \
             no more than 256 points)\nNo Lua Taint",
        ),
        (
            "c.Evaluate = 1",
            "Attempted to assign to read-only key Evaluate",
        ),
        (
            "Vector2DMixin = nil c:GetPoint(1)",
            "unable to find mixin or metatable (Vector2DMixin)",
        ),
    ] {
        assert_eq!(error(&script, code), want, "{code}");
    }
    // The three functions name themselves and their caller's line.
    let named = error(
        &script,
        "C_CurveUtil.EvaluateColorValueFromBoolean(true, '1', 0)",
    );
    let (line, text) = named.split_once(": ").unwrap();
    assert!(line.contains(':'), "{named}");
    assert_eq!(
        text,
        "bad argument #2 to 'EvaluateColorValueFromBoolean' (Usage: local value = \
         C_CurveUtil.EvaluateColorValueFromBoolean(boolean, valueIfTrue, valueIfFalse))"
    );
}
