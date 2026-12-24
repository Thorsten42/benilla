//! ClassicAPI's lines (`texture/Line.cpp`) and mask textures (`texture/Mask.cpp`) as types of their
//! own: what each answers, where an end lies, what a mask cuts, and how an XML builds and binds them
//! (`xml/Layers.cpp`). Then the taint line of the errors the later client keeps pending (`Game.cpp`).

use benilla_ui::script::{
    addon_chunk_name, AddOnInfo, AddonSecurity, QuadContent, ShapePiece, TextureMasks, UiScript,
};

/// The image a test's texture shows, which the probe sizes 32 by 32.
const IMAGE: &str = "Probe\\Image";

const HELPERS: &str = r#"
    function near(a, b) return math.abs(a - b) < 0.01 end
    function fails(expected, f, ...)
        local ok, err = pcall(f, unpack(arg, 1, arg.n))
        assert(not ok and err == expected, tostring(err))
    end
    UIParent = CreateFrame("Frame", "UIParent")
    UIParent:SetAllPoints()
    Box = CreateFrame("Frame", "Box", UIParent)
    Box:SetPoint("BOTTOMLEFT", UIParent, "BOTTOMLEFT", 100, 100)
    Box:SetWidth(100)
    Box:SetHeight(100)
"#;

/// A layer's interface with `Box` from (100, 100) to (200, 200) of the screen. Every image loads but
/// one whose name says `Missing`.
fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_screen_size(1024.0, 768.0);
    script.set_texture_probe(Box::new(|name| !name.contains("Missing")));
    script.set_texture_size_probe(Box::new(|_| Some((32, 32))));
    script.run(HELPERS).unwrap();
    script
}

fn load(script: &UiScript, xml: &str) -> Vec<String> {
    let doc = benilla_ui::framexml::parse(xml).expect("parses");
    let report = benilla_ui::loader::load(script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "load: {:?}", report.errors);
    report.warnings
}

/// What the textures showing `image` draw, in draw order.
fn drawn(
    script: &mut UiScript,
    image: &str,
) -> Vec<(Option<Vec<ShapePiece>>, Option<TextureMasks>)> {
    script.resolve();
    let quads = script.extract().into_iter().filter(|q| q.rect.is_some());
    quads
        .filter_map(|q| match q.content {
            QuadContent::Texture {
                path: Some(path),
                shape,
                masks,
                ..
            } if path == image => Some((shape, masks)),
            _ => None,
        })
        .collect()
}

/// The corners of the one line that shows [`IMAGE`], `None` where nothing is drawn.
fn line(script: &mut UiScript) -> Option<[[f32; 2]; 4]> {
    let drawn = drawn(script, IMAGE);
    assert!(drawn.len() <= 1, "{drawn:?}");
    let shape = drawn.into_iter().next()?.0;
    Some(shape.expect("a line draws its segment")[0].corners)
}

/// The corners of the segment from `s` to `e`, `width` wide: its left side from the start to the end,
/// then its right side back.
fn segment(s: [f32; 2], e: [f32; 2], width: f32) -> [[f32; 2]; 4] {
    let (dx, dy) = (e[0] - s[0], e[1] - s[1]);
    let half = width / 2.0 / dx.hypot(dy);
    let (nx, ny) = (-dy * half, dx * half);
    [
        [s[0] + nx, s[1] + ny],
        [e[0] + nx, e[1] + ny],
        [e[0] - nx, e[1] - ny],
        [s[0] - nx, s[1] - ny],
    ]
}

fn close<const N: usize>(got: [[f32; 2]; N], want: [[f32; 2]; N]) -> bool {
    let pairs = got.iter().flatten().zip(want.iter().flatten());
    pairs.fold(true, |all, (a, b)| all && (a - b).abs() < 0.01)
}

#[test]
fn a_line_is_a_texture_of_its_own_type() {
    let script = extended();
    script
        .run(
            r#"
        local plain = Box:CreateTexture()
        local line = Box:CreateLine("TheLine", "OVERLAY")
        assert(TheLine == line and line:GetDrawLayer() == "OVERLAY" and line:GetParent() == Box)
        assert(line:GetObjectType() == "Line")
        assert(line:IsObjectType("line") and line:IsObjectType("TEXTURE"))
        assert(not line:IsObjectType("MaskTexture") and not plain:IsObjectType("Line"))
        for _, method in ipairs({ "AddMaskTexture", "RemoveMaskTexture", "GetNumMaskTextures",
            "GetMaskTexture" }) do
            assert(line[method] == nil and plain[method], method)
        end
        assert(line.SetMask and plain.SetStartPoint == nil and plain.SetThickness == nil)
        assert(line:GetThickness() == 4 and line:GetHitRectThickness() == 0)
        assert(line:GetStartPoint() == nil and line:GetEndPoint() == nil)
        line:SetThickness(9)
        line:SetHitRectThickness(3)
        assert(line:GetThickness() == 9 and line:GetHitRectThickness() == 3)
        fails("bad argument #1 to `SetThickness' (Usage: self:SetThickness(thickness))",
            line.SetThickness, line, "wide")
        fails("BoxNamed:CreateLine(): Sublevel must be between -8 and 7\nNo Lua Taint",
            CreateFrame("Frame", "BoxNamed").CreateLine, BoxNamed, nil, "ARTWORK", nil, 8)
        fails("CreateLine(): Sublevel must be between -8 and 7\nNo Lua Taint",
            CreateFrame("Frame").CreateLine, CreateFrame("Frame"), nil, "ARTWORK", nil, -9)
    "#,
        )
        .unwrap();
}

/// The rect is the upright box around the two ends, whichever is where, and the image's own size
/// counts for nothing.
#[test]
fn a_line_runs_from_its_start_to_its_end_either_way_round() {
    let mut script = extended();
    script
        .run(
            r#"
        Ln = Box:CreateLine("BoxLine")
        Ln:SetTexture("Probe\\Image")
        function span(sx, sy, ex, ey)
            Ln:SetStartPoint("BOTTOMLEFT", Box, sx - 100, sy - 100)
            Ln:SetEndPoint("BOTTOMLEFT", Box, ex - 100, ey - 100)
            assert(near(Ln:GetLeft(), math.min(sx, ex)) and near(Ln:GetRight(), math.max(sx, ex)))
            assert(near(Ln:GetBottom(), math.min(sy, ey)) and near(Ln:GetTop(), math.max(sy, ey)))
            local wide, high = math.abs(ex - sx), math.abs(ey - sy)
            assert(near(Ln:GetWidth(), wide) and near(Ln:GetHeight(), high), Ln:GetWidth())
            local x, y, w, h = Ln:GetRect()
            assert(near(x, math.min(sx, ex)) and near(y, math.min(sy, ey)))
            assert(near(w, wide) and near(h, high))
        end
    "#,
        )
        .unwrap();
    for (start, end) in [
        ([110.0, 120.0], [190.0, 160.0]),
        ([190.0, 120.0], [110.0, 160.0]),
        ([110.0, 160.0], [190.0, 120.0]),
        ([190.0, 160.0], [110.0, 120.0]),
        ([150.0, 120.0], [150.0, 180.0]),
        ([190.0, 130.0], [110.0, 130.0]),
    ] {
        let [[sx, sy], [ex, ey]] = [start, end];
        script
            .run(&format!("span({sx}, {sy}, {ex}, {ey})"))
            .unwrap();
        let corners = line(&mut script).expect("a line with both ends draws");
        assert!(
            close(corners, segment(start, end, 4.0)),
            "{start:?} to {end:?}: {corners:?}"
        );
    }
}

#[test]
fn a_line_draws_only_while_both_its_ends_have_a_place() {
    let mut script = extended();
    script
        .run(
            r#"
        Ln = Box:CreateLine("BoxLine")
        Ln:SetTexture("Probe\\Image")
        Lost = CreateFrame("Frame")
    "#,
        )
        .unwrap();
    for (change, shows) in [
        ("", false),
        ("Ln:SetStartPoint('LEFT')", false),
        ("Ln:SetEndPoint('RIGHT')", true),
        (
            "Ln:ClearAllPoints() assert(Ln:GetStartPoint() == nil and Ln:GetLeft() == nil)",
            false,
        ),
        ("Ln:SetEndPoint('RIGHT')", false),
        ("Ln:SetStartPoint('LEFT')", true),
        ("Ln:SetEndPoint('CENTER', Lost)", false),
        ("Ln:SetEndPoint('RIGHT')", true),
        ("Ln:Hide()", false),
        ("Ln:Show()", true),
    ] {
        script.run(change).unwrap();
        assert_eq!(line(&mut script).is_some(), shows, "after {change:?}");
    }
}

#[test]
fn a_lines_end_sits_on_a_named_region_the_screen_or_its_frame() {
    let script = extended();
    script
        .run(
            r#"
        local line = Box:CreateLine("BoxLine")
        local other = Box:CreateTexture("BoxOther")
        other:SetPoint("CENTER", Box)
        local function at(getter, point, to, x, y)
            local gotPoint, gotTo, gotX, gotY = line[getter](line)
            assert(gotPoint == point and gotTo == to, tostring(gotPoint))
            assert(near(gotX, x) and near(gotY, y), gotX)
        end
        line:SetStartPoint("TOP", "$parentOther", 3, 4)
        at("GetStartPoint", "TOP", other, 3, 4)
        line:SetStartPoint("BOTTOM", other, 5, 6)
        at("GetStartPoint", "BOTTOM", other, 5, 6)
        line:SetEndPoint("LEFT", nil, 7, 8)
        at("GetEndPoint", "LEFT", nil, 7, 8)
        line:SetEndPoint("RIGHT", 9, 10)
        at("GetEndPoint", "RIGHT", Box, 9, 10)
        line:SetEndPoint("CENTER")
        at("GetEndPoint", "CENTER", Box, 0, 0)
        line:SetEndPoint("TOP", Box, 11)
        at("GetEndPoint", "TOP", Box, 0, 0)

        local start, stop = "BoxLine:SetStartPoint()(): ", "BoxLine:SetEndPoint()(): "
        fails(start .. 'Arguments: ("relativePoint" [, region or nil] [, offsetX, offsetY])',
            line.SetStartPoint, line)
        fails(stop .. "Unknown region point", line.SetEndPoint, line, "NOWHERE")
        fails(start .. "Couldn't find region named 'BoxNothing'",
            line.SetStartPoint, line, "TOP", "$parentNothing")
        fails(stop .. "Attempt to find 'this' in non-framescript object",
            line.SetEndPoint, line, "TOP", {})
        fails(start .. "Wrong object type for function",
            line.SetStartPoint, line, "TOP", CreateFont("LineFont"))
        fails(stop .. "Trying to anchor to itself", line.SetEndPoint, line, "TOP", line)
        local follower = Box:CreateTexture("BoxFollower")
        follower:SetPoint("TOP", line)
        fails(start .. "BoxFollower is dependent on this",
            line.SetStartPoint, line, "TOP", follower)
        at("GetStartPoint", "BOTTOM", other, 5, 6)
        at("GetEndPoint", "TOP", Box, 0, 0)
    "#,
        )
        .unwrap();
}

/// `CreateLine`'s template: each inherited node's line part, then the ends still without a place go
/// to the frame's corners.
#[test]
fn a_line_made_of_a_template_takes_its_ends_and_its_thickness() {
    let mut script = extended();
    load(
        &script,
        r#"<Ui>
          <Texture name="BaseLine" virtual="true" thickness="6" file="Probe\Image">
            <StartAnchor point="LEFT" x="10" y="5"/>
          </Texture>
          <Texture name="LineTemplate" virtual="true" inherits="BaseLine" thickness="8"/>
        </Ui>"#,
    );
    script
        .run(
            r#"
        Ln = Box:CreateLine("Made", "ARTWORK", "LineTemplate")
        assert(Ln:GetObjectType() == "Line" and Ln:GetThickness() == 8)
        local point, to, x, y = Ln:GetStartPoint()
        assert(point == "LEFT" and to == Box and near(x, 10) and near(y, 5))
        point, to, x, y = Ln:GetEndPoint()
        assert(point == "BOTTOMRIGHT" and to == Box and x == 0 and y == 0)
        local plain = Box:CreateLine()
        assert(plain:GetStartPoint() == nil and plain:GetEndPoint() == nil)
    "#,
        )
        .unwrap();
    let corners = line(&mut script).expect("the template's image between the two");
    let want = segment([110.0, 155.0], [200.0, 100.0], 8.0);
    assert!(close(corners, want), "{corners:?}");
}

#[test]
fn an_xml_line_takes_its_anchors_and_says_which_it_could_not() {
    let script = extended();
    let warnings = load(
        &script,
        r##"<Ui>
          <Texture name="XmlLine" virtual="true" thickness="6">
            <EndAnchor relativePoint="TOP"/>
          </Texture>
          <Frame name="Holder" parent="UIParent">
            <Size><AbsDimension x="50" y="50"/></Size>
            <Anchors><Anchor point="CENTER"/></Anchors>
            <Layers><Layer level="OVERLAY">
              <Texture name="$parentMark" parentKey="Mark"><Anchors><Anchor point="CENTER"/></Anchors></Texture>
              <Line name="$parentA" parentKey="A" inherits="XmlLine">
                <StartAnchor relativeKey="$parent.Mark" relativePoint="LEFT">
                  <Offset><AbsDimension x="2" y="3"/></Offset>
                </StartAnchor>
              </Line>
              <Line name="$parentB" thickness="2.5">
                <StartAnchor relativeTo="$parentMark" point="RIGHT" x="-4"/>
                <EndAnchor point="NOWHERE"/>
              </Line>
              <Line name="$parentC"/>
              <Line name="$parentD">
                <StartAnchor relativeTo="$parentMark" relativeKey="$parent.Mark"/>
                <EndAnchor relativeTo="$parentNothing" point="LEFT"/>
              </Line>
              <Line name="$parentE">
                <StartAnchor relativeKey="$parent.Nothing"/>
                <EndAnchor relativeTo="$parentE" point="LEFT"/>
              </Line>
            </Layer></Layers>
          </Frame>
        </Ui>"##,
    );
    let said = |what: &str| warnings.iter().any(|w| w.contains(what));
    for what in [
        "HolderD: has relativeTo AND relativeKey (bad dog, no biscuit!)",
        "HolderD: Couldn't find relative frame: $parentNothing",
        "HolderE: Couldn't find relative key: $parent.Nothing",
        "HolderE: anchored to itself: $parentE",
    ] {
        assert!(said(what), "{what:?} in {warnings:#?}");
    }
    assert_eq!(warnings.len(), 4, "{warnings:#?}");
    script
        .run(
            r#"
        local function at(line, getter, point, to, x, y)
            local gotPoint, gotTo, gotX, gotY = line[getter](line)
            assert(gotPoint == point and gotTo == to, line:GetName() .. " " .. tostring(gotPoint))
            assert(near(gotX, x) and near(gotY, y), line:GetName() .. " " .. gotX)
        end
        assert(Holder.A == HolderA and HolderA:GetObjectType() == "Line")
        assert(HolderA:GetThickness() == 6 and HolderB:GetThickness() == 2.5)
        assert(HolderA:GetDrawLayer() == "OVERLAY" and HolderC:GetThickness() == 4)
        at(HolderA, "GetStartPoint", "LEFT", HolderMark, 2, 3)
        at(HolderA, "GetEndPoint", "TOP", Holder, 0, 0)
        at(HolderB, "GetStartPoint", "RIGHT", HolderMark, -4, 0)
        for _, line in ipairs({ HolderC, HolderD, HolderE }) do
            at(line, "GetStartPoint", "TOPLEFT", Holder, 0, 0)
            at(line, "GetEndPoint", "BOTTOMRIGHT", Holder, 0, 0)
        end
        at(HolderB, "GetEndPoint", "BOTTOMRIGHT", Holder, 0, 0)
    "#,
        )
        .unwrap();
}

#[test]
fn a_mask_texture_is_shown_and_never_drawn() {
    let mut script = extended();
    script
        .run(
            r#"
        local plain = Box:CreateTexture()
        Mask = Box:CreateMaskTexture("TheMask", "OVERLAY")
        assert(TheMask == Mask and Mask:GetDrawLayer() == "OVERLAY")
        assert(Mask:GetObjectType() == "MaskTexture")
        assert(Mask:IsObjectType("masktexture") and Mask:IsObjectType("Texture"))
        assert(not Mask:IsObjectType("Line") and not plain:IsObjectType("MaskTexture"))
        for _, method in ipairs({ "AddMaskTexture", "RemoveMaskTexture", "GetNumMaskTextures",
            "GetMaskTexture" }) do
            assert(Mask[method] == nil, method)
        end
        Mask:SetAllPoints(Box)
        Mask:SetTexture("Probe\\Image")
        assert(Mask:IsShown() and Mask:IsVisible())
        fails("Sublevel must be between -8 and 7", Box.CreateMaskTexture, Box, nil, "ARTWORK", nil, 8)
        assert(Box:CreateMaskTexture(nil, "ARTWORK", nil, 7.9))
    "#,
        )
        .unwrap();
    assert!(drawn(&mut script, IMAGE).is_empty());
}

/// `SetMask` lays its file over the corners the texture draws to.
#[test]
fn a_file_mask_follows_the_textures_drawn_corners() {
    let mut script = extended();
    script
        .run(
            r#"
        Tex = Box:CreateTexture()
        Tex:SetAllPoints(Box)
        Tex:SetTexture("Probe\\Image")
        fails("Usage: self:SetMask(file)", Tex.SetMask, Tex)
        fails("Usage: self:SetMask(file)", Tex.SetMask, Tex, {})
        Tex:SetMask("Probe\\Round")
    "#,
        )
        .unwrap();
    let mask = |script: &mut UiScript| drawn(script, IMAGE).pop().expect("the texture").1;
    let masks = mask(&mut script).expect("a mask");
    assert!(masks.file && masks.pieces.len() == 1);
    assert_eq!(masks.pieces[0].path.as_deref(), Some("Probe\\Round"));
    let square = [[100.0, 100.0], [200.0, 100.0], [100.0, 200.0]];
    assert!(close(masks.pieces[0].corners, square), "{masks:?}");
    // A quarter turn to the left takes the bottom left corner to the bottom right.
    script.run("Tex:SetRotation(math.rad(90))").unwrap();
    let masks = mask(&mut script).expect("a mask");
    let turned = [[200.0, 100.0], [200.0, 200.0], [100.0, 100.0]];
    assert!(close(masks.pieces[0].corners, turned), "{masks:?}");
    for (change, masked) in [
        ("Tex:SetMask('')", false),
        ("Tex:SetMask('Probe\\\\Round')", true),
        ("Tex:SetMask('Probe\\\\Missing')", false),
        ("Tex:SetMask(5)", true),
    ] {
        script.run(change).unwrap();
        assert_eq!(mask(&mut script).is_some(), masked, "after {change}");
    }
}

/// A mask texture cuts where it lies itself, shown or not, turned as it is. One without an image or
/// a place leaves the texture whole.
#[test]
fn an_attached_mask_cuts_where_it_lies() {
    let mut script = extended();
    script
        .run(
            r#"
        Tex = Box:CreateTexture()
        Tex:SetAllPoints(Box)
        Tex:SetTexture("Probe\\Image")
        Mask = Box:CreateMaskTexture()
        Mask:SetPoint("BOTTOMLEFT", Box, "BOTTOMLEFT", 20, 30)
        Mask:SetWidth(40)
        Mask:SetHeight(20)
        Mask:SetTexture("Probe\\Round")
        Tex:AddMaskTexture(Mask)
        Tex:AddMaskTexture(Mask)
        assert(Tex:GetNumMaskTextures() == 1 and Tex:GetMaskTexture(1) == Mask)
        assert(Tex:GetMaskTexture(0) == nil and Tex:GetMaskTexture(2) == nil)
        fails("Usage: self:AddMaskTexture(mask)", Tex.AddMaskTexture, Tex, Tex)
        fails("Usage: self:RemoveMaskTexture(mask)", Tex.RemoveMaskTexture, Tex)
    "#,
        )
        .unwrap();
    let mask = |script: &mut UiScript| drawn(script, IMAGE).pop().expect("the texture").1;
    let lies = [[120.0, 130.0], [160.0, 130.0], [120.0, 150.0]];
    let masks = mask(&mut script).expect("a mask");
    assert!(!masks.file && masks.pieces.len() == 1);
    assert_eq!(masks.pieces[0].path.as_deref(), Some("Probe\\Round"));
    assert!(close(masks.pieces[0].corners, lies), "{masks:?}");
    script
        .run("Mask:Hide(); Mask:SetPoint('BOTTOMLEFT', Box, 'BOTTOMLEFT', 21, 30)")
        .unwrap();
    let masks = mask(&mut script).expect("a hidden mask still cuts");
    let moved = [[121.0, 130.0], [161.0, 130.0], [121.0, 150.0]];
    assert!(close(masks.pieces[0].corners, moved), "{masks:?}");
    script
        .run("Mask:Show(); Mask:SetRotation(math.rad(180))")
        .unwrap();
    let masks = mask(&mut script).expect("a mask");
    let turned = [[161.0, 150.0], [121.0, 150.0], [161.0, 130.0]];
    assert!(close(masks.pieces[0].corners, turned), "{masks:?}");
    // One made on a frame that was hidden from the start cuts as well.
    script
        .run(
            r#"
        Away = CreateFrame("Frame")
        Away:Hide()
        Off = Away:CreateMaskTexture()
        Off:SetAllPoints(Box)
        Off:SetTexture("Probe\\Round")
        Tex:RemoveMaskTexture(Mask)
        Tex:AddMaskTexture(Off)
    "#,
        )
        .unwrap();
    let masks = mask(&mut script).expect("a hidden frame's mask cuts");
    let whole = [[100.0, 100.0], [200.0, 100.0], [100.0, 200.0]];
    assert!(close(masks.pieces[0].corners, whole), "{masks:?}");
    script
        .run("Tex:RemoveMaskTexture(Off) Tex:AddMaskTexture(Mask)")
        .unwrap();
    script
        .run("Tex:SetMask('Probe\\\\Square'); Mask:SetTexture(1, 0.5, 0, 0.5)")
        .unwrap();
    let masks = mask(&mut script).expect("both masks");
    assert!(masks.file && masks.pieces.len() == 2, "{masks:?}");
    assert_eq!(masks.pieces[0].path.as_deref(), Some("Probe\\Square"));
    let color = masks.pieces[1].color.expect("a solid colour cuts too");
    assert!(masks.pieces[1].path.is_none() && (color[1] - 0.5).abs() < 0.01);
    for (change, masked) in [
        (
            "Bare = Box:CreateMaskTexture(); Bare:SetAllPoints(Box); Tex:AddMaskTexture(Bare)",
            false,
        ),
        ("Bare:SetTexture('Probe\\\\Round')", true),
        // A texture's cleared points cost it its place at the next change.
        ("Bare:ClearAllPoints()", true),
        ("Bare:SetWidth(10)", false),
        ("Tex:RemoveMaskTexture(Bare)", true),
        ("Tex:RemoveMaskTexture(Mask); Tex:SetMask('')", false),
    ] {
        script.run(change).unwrap();
        assert_eq!(mask(&mut script).is_some(), masked, "after {change}");
    }
}

#[test]
fn an_xml_mask_binds_the_textures_it_names() {
    let mut script = extended();
    let warnings = load(
        &script,
        r##"<Ui>
          <Texture name="MaskTemplate" virtual="true" file="Probe\Round" setAllPoints="true">
            <MaskedTextures><MaskedTexture childKey="Face"/></MaskedTextures>
          </Texture>
          <Frame name="Badge" parent="UIParent">
            <Size><AbsDimension x="50" y="50"/></Size>
            <Anchors><Anchor point="CENTER"/></Anchors>
            <Layers>
              <Layer level="BACKGROUND">
                <MaskTexture name="$parentCut" parentKey="Cut" inherits="MaskTemplate">
                  <MaskedTextures>
                    <MaskedTexture target="$parentLater"/>
                    <MaskedTexture childKey="Nothing"/>
                    <MaskedTexture target="$parentNothing"/>
                    <MaskedTexture target="Badge"/>
                    <Texture/>
                  </MaskedTextures>
                </MaskTexture>
              </Layer>
              <Layer level="ARTWORK">
                <Texture parentKey="Face" file="Probe\Image" setAllPoints="true"/>
                <Texture name="$parentLater" file="Probe\Later" setAllPoints="true"/>
                <Texture parentKey="Free" file="Probe\Free" setAllPoints="true"/>
              </Layer>
            </Layers>
          </Frame>
        </Ui>"##,
    );
    for what in [
        "Texture BadgeCut: Can't find child texture to be masked Nothing",
        "Texture BadgeCut: Can't find texture to be masked $parentNothing",
        "Texture BadgeCut: Can't find texture to be masked Badge",
        "Unknown child node in MaskedTextures element: Texture",
    ] {
        assert!(warnings.iter().any(|w| w.contains(what)), "{warnings:#?}");
    }
    assert_eq!(warnings.len(), 4, "{warnings:#?}");
    script
        .run(
            r#"
        assert(Badge.Cut == BadgeCut and BadgeCut:GetObjectType() == "MaskTexture")
        assert(Badge.Face:GetMaskTexture(1) == BadgeCut and BadgeLater:GetNumMaskTextures() == 1)
        assert(Badge.Free:GetNumMaskTextures() == 0)
    "#,
        )
        .unwrap();
    for (image, masked) in [
        (IMAGE, true),
        ("Probe\\Later", true),
        ("Probe\\Free", false),
    ] {
        let drawn = drawn(&mut script, image);
        assert_eq!(drawn.len(), 1, "{image}");
        assert_eq!(drawn[0].1.is_some(), masked, "{image}");
    }
}

/// A texture takes three masks; the fourth raises from a script and warns from an XML.
#[test]
fn a_texture_takes_three_masks() {
    let script = extended();
    let warnings = load(
        &script,
        r#"<Ui><Frame name="Four" parent="UIParent"><Layers><Layer level="ARTWORK">
          <Texture name="$parentFace" parentKey="Face"/>
          <MaskTexture parentKey="M1"><MaskedTextures><MaskedTexture childKey="Face"/></MaskedTextures></MaskTexture>
          <MaskTexture parentKey="M2"><MaskedTextures><MaskedTexture childKey="Face"/></MaskedTextures></MaskTexture>
          <MaskTexture parentKey="M3"><MaskedTextures><MaskedTexture childKey="Face"/></MaskedTextures></MaskTexture>
          <MaskTexture><MaskedTextures><MaskedTexture childKey="Face"/></MaskedTextures></MaskTexture>
        </Layer></Layers></Frame></Ui>"#,
    );
    let full =
        "FourFace:AddMaskTexture(): Texture already has the maximum number of mask textures (3)";
    assert_eq!(warnings.len(), 1, "{warnings:#?}");
    assert!(warnings[0].contains(full), "{warnings:#?}");
    script
        .run(
            r#"
        assert(FourFace:GetNumMaskTextures() == 3)
        for i = 1, 3 do assert(FourFace:GetMaskTexture(i) == Four["M" .. i], i) end
        fails("FourFace:AddMaskTexture(): Texture already has the maximum number of mask textures"
            .. " (3)\nNo Lua Taint", FourFace.AddMaskTexture, FourFace, FourFace:GetMaskTexture(1))
    "#,
        )
        .unwrap();
}

/// The error of code an addon runs names the addon; the whole text stops at the 199 characters the
/// client's buffer holds.
#[test]
fn a_pending_error_names_the_addon_that_ran_into_it() {
    let mut script = extended();
    script.register_addons(
        vec![AddOnInfo {
            name: "Walker".into(),
            interface: 11200,
            chain: true,
            security: AddonSecurity::Insecure,
            enabled: true,
            files: vec!["Walker.lua".into()],
            ..Default::default()
        }],
        None,
        None,
        None,
    );
    let source = br#"
        function Walker_Mix() local ok, err = pcall(Mixin) return err end
        function Walker_Line(frame) local ok, err = pcall(frame.CreateLine, frame, nil, nil, nil, 9)
            return err end
    "#;
    script
        .run_chunk_named(source, &addon_chunk_name("Walker", "Walker.lua"))
        .unwrap();
    let mixed: String = script.eval("return Walker_Mix()").unwrap();
    assert_eq!(
        mixed,
        "Usage: local outObject = Mixin(object, ...)\nLua Taint: Walker"
    );
    let own: String = script
        .eval("local ok, err = pcall(Mixin) return err")
        .unwrap();
    assert_eq!(
        own,
        "Usage: local outObject = Mixin(object, ...)\nNo Lua Taint"
    );
    let line: String = script.eval("return Walker_Line(Box)").unwrap();
    assert_eq!(
        line,
        "Box:CreateLine(): Sublevel must be between -8 and 7\nLua Taint: Walker"
    );
    script
        .run("Long = CreateFrame('Frame', string.rep('n', 180))")
        .unwrap();
    let cut: String = script.eval("return Walker_Line(Long)").unwrap();
    assert_eq!(cut.len(), 199);
    assert!(cut.ends_with(":CreateLine(): Subl"), "{cut}");
}
