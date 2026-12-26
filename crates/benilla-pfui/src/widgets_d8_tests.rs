//! FINAL.md D8's texture surface, each family as ClassicAPI's file answers it: corner transforms
//! (`texture/Transform.cpp`), lines (`texture/Line.cpp`), nine-slice (`texture/Slice.cpp`), sprite
//! sheet cells, desaturation support and flip books (`animation/Anim.cpp`).

use benilla_ui::script::{QuadContent, ShapePiece, UiScript};

fn extended() -> UiScript {
    let mut script = UiScript::new().unwrap();
    script.keep_calls();
    super::install(&script).unwrap();
    script.set_screen_size(1024.0, 768.0);
    script
}

/// The shape of the texture drawn with its lower-left corner at `(left, bottom)` of the screen.
fn shape_at(script: &mut UiScript, left: f32, bottom: f32) -> Option<Vec<ShapePiece>> {
    script.resolve();
    script
        .extract()
        .into_iter()
        .find(|q| {
            matches!(q.content, QuadContent::Texture { .. })
                && q.rect.is_some_and(|r| {
                    (r.left.min(r.right) - left).abs() < 0.01
                        && (r.bottom.min(r.top) - bottom).abs() < 0.01
                })
        })
        .and_then(|q| match q.content {
            QuadContent::Texture { shape, .. } => shape,
            _ => None,
        })
}

fn close(got: [[f32; 2]; 4], want: [[f32; 2]; 4]) -> bool {
    got.iter()
        .flatten()
        .zip(want.iter().flatten())
        .all(|(a, b)| (a - b).abs() < 0.01)
}

#[test]
fn a_texture_turns_about_its_pivot_and_moves_its_corners() {
    let mut script = extended();
    script
        .run(
            r#"
        Box = CreateFrame("Frame", "Box")
        Box:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        Box:SetWidth(100); Box:SetHeight(50)
        Tex = Box:CreateTexture(nil, "ARTWORK")
        Tex:SetAllPoints(Box)
        Tex:SetTexture(1, 1, 1)
        assert(Tex:GetRotation() == 0)
        local ok, err = pcall(Tex.SetRotation, Tex)
        assert(not ok and string.find(err, "Usage: texture:SetRotation%(angle %[, cx, cy%]%)"), err)
    "#,
        )
        .unwrap();
    assert!(
        shape_at(&mut script, 100.0, 100.0).is_none(),
        "an upright texture draws its rect"
    );
    // A half turn about the lower-left corner: the rect lands below and left of it.
    script.run("Tex:SetRotation(math.pi, 0, 0)").unwrap();
    let pieces = shape_at(&mut script, 100.0, 100.0).expect("turned");
    assert_eq!(pieces.len(), 1);
    assert!(
        close(
            pieces[0].corners,
            [[100.0, 50.0], [0.0, 50.0], [0.0, 100.0], [100.0, 100.0]]
        ),
        "{:?}",
        pieces[0].corners
    );
    // The pivot stays for a later call without one; a zero angle drops it with the record.
    script
        .run(
            r#"
        assert(math.abs(Tex:GetRotation() - math.pi) < 1e-6)
        Tex:SetRotation(0)
        Tex:SetVertexOffset(UPPER_LEFT_VERTEX or 1, 5, 10)
        local x, y = Tex:GetVertexOffset(1)
        assert(x == 5 and y == 10, x)
        assert(select('#', Tex:GetVertexOffset(4)) == 2)
        local ok, err = pcall(Tex.SetVertexOffset, Tex, 5, 1, 1)
        assert(not ok and string.find(err, "vertexIndex"), err)
    "#,
        )
        .unwrap();
    let pieces = shape_at(&mut script, 100.0, 100.0).expect("offset");
    assert!(
        close(
            pieces[0].corners,
            [
                [105.0, 160.0],
                [200.0, 150.0],
                [200.0, 100.0],
                [100.0, 100.0]
            ]
        ),
        "{:?}",
        pieces[0].corners
    );
    script
        .run(
            r#"
        local c = { Tex:GetCorners() }
        assert(table.getn(c) == 12)
        -- TL (slot 2) moved; the rect stays bottom 100, left 100, top 150, right 200.
        assert(math.abs(c[3] - 105) < 0.01 and math.abs(c[4] - 160) < 0.01, c[3])
        assert(math.abs(c[9] - 100) < 0.01 and math.abs(c[12] - 200) < 0.01, c[9])
        Tex:SetVertexOffset(1, 0, 0)
    "#,
        )
        .unwrap();
    assert!(
        shape_at(&mut script, 100.0, 100.0).is_none(),
        "nothing moves: the rect again"
    );
}

#[test]
fn a_font_string_turns_its_glyphs_and_reads_its_rotation() {
    let mut script = extended();
    script
        .run(
            r#"
        Box = CreateFrame("Frame", "Box")
        Box:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        Box:SetWidth(100); Box:SetHeight(20)
        Label = Box:CreateFontString(nil, "ARTWORK")
        Label:SetFont("Fonts\\FRIZQT__.TTF", 12)
        Label:SetAllPoints(Box)
        Label:SetText("turned")
        Label:SetRotation(0.5)
        assert(math.abs(Label:GetRotation() - 0.5) < 1e-6)
        assert(select('#', Label:GetGlyphVerts()) == 12)
    "#,
        )
        .unwrap();
    script.resolve();
    let rotation = script.extract().into_iter().find_map(|q| match q.content {
        QuadContent::Text { rotation, .. } => rotation,
        _ => None,
    });
    assert_eq!(rotation, Some([0.5, 0.5, 0.5]));
}

#[test]
fn a_line_draws_between_its_endpoints_and_answers_as_a_line() {
    let mut script = extended();
    script
        .run(
            r#"
        Box = CreateFrame("Frame", "Box")
        Box:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        Box:SetWidth(100); Box:SetHeight(100)
        Ln = Box:CreateLine(nil, "ARTWORK")
        assert(Ln:GetObjectType() == "Line" and Ln:IsObjectType("Line") and Ln:IsObjectType("Texture"))
        assert(Ln:GetThickness() == 4 and Ln:GetHitRectThickness() == 0)
        assert(Ln:GetStartPoint() == nil, "no endpoints until set")
        local plain = Box:CreateTexture()
        assert(plain.SetStartPoint == nil, "a plain texture has no line methods")
        Ln:SetColorTexture(1, 1, 1)
        Ln:SetStartPoint("BOTTOMLEFT", Box)
        Ln:SetEndPoint("BOTTOMRIGHT", Box, 0, 0)
        Ln:SetThickness(10)
        local point, relative, x, y = Ln:GetEndPoint()
        assert(point == "BOTTOMRIGHT" and relative == Box and x == 0 and y == 0, point)
        local ok, err = pcall(Ln.SetStartPoint, Ln, "NOWHERE")
        assert(not ok and string.find(err, "SetStartPoint%(%)%(%): Unknown region point"), err)
        ok, err = pcall(Ln.SetStartPoint, Ln, "TOP", Ln)
        assert(not ok and string.find(err, "Trying to anchor to itself"), err)
        ok, err = pcall(Box.CreateLine, Box, nil, "ARTWORK", nil, 9)
        assert(not ok and string.find(err, "Sublevel must be between %-8 and 7"), err)
    "#,
        )
        .unwrap();
    // The segment (100, 100) -> (200, 100), 10 wide: 5 up and 5 down, u from the start.
    let pieces = shape_at(&mut script, 100.0, 100.0).expect("a line draws its quad");
    assert!(
        close(
            pieces[0].corners,
            [[100.0, 105.0], [200.0, 105.0], [200.0, 95.0], [100.0, 95.0]]
        ),
        "{:?}",
        pieces[0].corners
    );
    script.mouse_move(150.0, 103.0);
    script
        .run(
            r#"
        assert(Ln:IsMouseOver() == true)
        Ln:SetThickness(2)
        assert(Ln:IsMouseOver() == false)
        Ln:SetHitRectThickness(6)
        assert(Ln:IsMouseOver() == true)
    "#,
        )
        .unwrap();
}

#[test]
fn slice_margins_and_mode_cut_a_texture_into_pieces() {
    let mut script = extended();
    script.set_texture_size_probe(Box::new(|_| Some((32, 32))));
    script
        .run(
            r#"
        Box = CreateFrame("Frame", "Box")
        Box:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        Box:SetWidth(64); Box:SetHeight(64)
        Tex = Box:CreateTexture(nil, "ARTWORK")
        Tex:SetAllPoints(Box)
        Tex:SetTexture("Interface\\Buttons\\WHITE8X8")
        assert(Tex:GetTextureSliceMargins() == nil and Tex:GetTextureSliceMode() == nil)
        Tex:SetTextureSliceMode(Enum.UITextureSliceMode.Tiled)
        local l, t, r, b = Tex:GetTextureSliceMargins()
        assert(l == 0 and t == 0 and r == 0 and b == 0, "a mode alone makes the block")
        Tex:SetTextureSliceMode(256)
        assert(Tex:GetTextureSliceMode() == 0, "the mode is cast to a byte")
        local ok, err = pcall(Tex.SetTextureSliceMode, Tex, 2)
        assert(not ok and string.find(err, "SetTextureSliceMode%(sliceMode%)"), err)
        ok, err = pcall(Tex.SetTextureSliceMargins, Tex, 1, 2, -1, 4)
        assert(not ok and string.find(err, "bad argument #3"), err)
        Tex:SetTextureSliceMargins(8.9, 8, 8, 8)
        assert(Tex:GetTextureSliceMargins() == 8)
    "#,
        )
        .unwrap();
    // 64 drawn over a 32-pixel image with 8-pixel margins: three by three, stretched.
    let pieces = shape_at(&mut script, 100.0, 100.0).expect("sliced");
    assert_eq!(pieces.len(), 9);
    let corner = &pieces[0];
    assert!(
        close(
            corner.corners,
            [
                [100.0, 164.0],
                [108.0, 164.0],
                [108.0, 156.0],
                [100.0, 156.0]
            ]
        ),
        "the top-left corner keeps 8 units: {:?}",
        corner.corners
    );
    assert!(close(
        corner.uv,
        [[0.0, 0.0], [0.25, 0.0], [0.25, 0.25], [0.0, 0.25]]
    ));
    assert!(corner.is_upright());
    // Tiled, the 16-pixel middle repeats three times along each axis.
    script.run("Tex:SetTextureSliceMode(1)").unwrap();
    assert_eq!(
        shape_at(&mut script, 100.0, 100.0).expect("tiled").len(),
        25
    );
    script.run("Tex:ClearTextureSlice()").unwrap();
    assert!(shape_at(&mut script, 100.0, 100.0).is_none());
    script
        .run("assert(Tex:GetTextureSliceMargins() == nil)")
        .unwrap();
}

/// A radial bar draws the filled wedge as triangles from the texture's centre, nothing at 0 %, and
/// is not sliced; an animation's percentage leaves a texture that is no bar whole.
#[test]
fn a_radial_bar_draws_the_wedge_its_values_fill() {
    let mut script = extended();
    script.set_texture_size_probe(Box::new(|_| Some((32, 32))));
    script
        .run(
            r#"
        Box = CreateFrame("Frame", "Box")
        Box:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        Box:SetWidth(64); Box:SetHeight(64)
        Tex = Box:CreateTexture(nil, "ARTWORK")
        Tex:SetAllPoints(Box)
        Tex:SetTexture("Interface\\Buttons\\WHITE8X8")
        assert(Tex:GetRadialProgressBarPercent() == 1)
        assert(Tex:GetRadialProgressBarStartOffset() == 0 and Tex:GetRadialProgressBarEndOffset() == 0)
        assert(Tex:GetRadialProgressBarReverse() == false and Tex:GetRadialProgressBarFeather() == 0)

        local ok, err = pcall(Tex.SetRadialProgressBarPercent, Tex)
        assert(not ok and string.find(err, "Usage: self:SetRadialProgressBarPercent%(percent%)"), err)
        ok, err = pcall(Tex.SetRadialProgressBarStartOffset, Tex, 1e39)
        assert(not ok and string.find(err, "outside of expected range .* %- Usage"), err)
        ok, err = pcall(Tex.SetRadialProgressBarFeather, Tex, 0 / 0)
        assert(not ok and string.find(err, "must be a finite number"), err)
        ok, err = pcall(Tex.SetRadialProgressBarReverse, Tex)
        assert(not ok and string.find(err, "SetRadialProgressBarReverse%(reverse%)"), err)

        local group = Tex:CreateAnimationGroup()
        Fill = group:CreateAnimation("RadialProgress")
        assert(Fill:GetFromPercent() == 0 and Fill:GetToPercent() == 0)
        Fill:SetFromPercent(0.25); Fill:SetToPercent(0.75)
        Fill:SetDuration(1)
        group:Play()
    "#,
        )
        .unwrap();
    script.tick(0.5);
    script.tick(0.0);
    script
        .run(
            r#"
        local shown = Tex:GetRadialProgressBarPercent()
        assert(math.abs(shown - 0.5) < 1e-6, shown)
    "#,
        )
        .unwrap();
    assert!(shape_at(&mut script, 100.0, 100.0).is_none(), "no bar yet");
    script
        .run("Tex:SetTextureSliceMargins(8, 8, 8, 8); Tex:SetRadialProgressBarReverse(false)")
        .unwrap();
    // Half a turn clockwise from the bottom: the left half, in three triangles.
    let pieces = shape_at(&mut script, 100.0, 100.0).expect("a bar");
    assert_eq!(pieces.len(), 3);
    assert!(
        close(
            pieces[0].corners,
            [
                [132.0, 132.0],
                [132.0, 100.0],
                [100.0, 100.0],
                [100.0, 100.0]
            ]
        ),
        "{:?}",
        pieces[0].corners
    );
    assert!(close(
        pieces[0].uv,
        [[0.5, 0.5], [0.5, 1.0], [0.0, 1.0], [0.0, 1.0]]
    ));
    script.run("Tex:SetRadialProgressBarPercent(-1)").unwrap();
    assert_eq!(shape_at(&mut script, 100.0, 100.0), Some(vec![]));
    script
        .run(
            r#"
        Tex:ClearRadialProgressBar()
        assert(Tex:GetRadialProgressBarPercent() == 1)
    "#,
        )
        .unwrap();
    assert_eq!(
        shape_at(&mut script, 100.0, 100.0).map(|p| p.len()),
        Some(9),
        "sliced again"
    );
}

#[test]
fn sprite_sheet_cells_desaturation_and_flip_books_answer_as_the_dll() {
    let mut script = extended();
    script
        .run(
            r#"
        assert(IsDesaturateSupported() == 1)
        Box = CreateFrame("Frame", "Box")
        Tex = Box:CreateTexture()
        Tex:SetTexture(1, 1, 1)
        Tex:SetSpriteSheetCell(6, 4, 4)
        local ulx, uly, llx, lly, urx = Tex:GetTexCoord()
        assert(ulx == 0.25 and uly == 0.25 and lly == 0.5 and urx == 0.5, ulx)
        Tex:SetSpriteSheetCell(17, 4, 4)
        ulx = Tex:GetTexCoord()
        assert(ulx == 0.25, "a cell outside the grid changes nothing")

        local group = Box:CreateAnimationGroup()
        local flip = group:CreateAnimation("FlipBook")
        flip:SetTarget(Tex)
        assert(flip:GetFlipBookRows() == 0 and flip:GetFlipBookFrames() == 0)
        flip:SetFlipBookRows(2.7)
        flip:SetFlipBookColumns(4)
        flip:SetFlipBookFrames(6)
        assert(flip:GetFlipBookRows() == 2)
        local ok, err = pcall(flip.SetFlipBookFrameWidth, flip, -1)
        assert(not ok and string.find(err, "outside of expected range 0 to 4294967295"), err)
        flip:SetDuration(1)
        group:Play()
    "#,
        )
        .unwrap();
    // Halfway: frame 3 of 6, the fourth cell of the first row.
    script.tick(0.5);
    script.tick(0.0);
    script
        .run(
            r#"
        local ulx, uly, llx, lly, urx = Tex:GetTexCoord()
        assert(math.abs(ulx - 0.75) < 1e-6 and uly == 0 and math.abs(lly - 0.5) < 1e-6, ulx)
    "#,
        )
        .unwrap();
}

#[test]
fn an_alpha_gradient_fades_what_a_clipping_frame_draws() {
    let mut script = extended();
    script
        .run(
            r#"
        Box = CreateFrame("Frame", "Box")
        Box:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
        Box:SetWidth(100); Box:SetHeight(50)
        Box:SetScale(2)
        Tex = Box:CreateTexture(nil, "ARTWORK")
        Tex:SetAllPoints(Box)
        Tex:SetTexture(1, 1, 1)
        Box:SetAlphaGradient(0, {x = 10, y = 0})
        Box:SetAlphaGradient(1, {x = 0, y = 5})
        assert(Box:HasAlphaGradient())
    "#,
        )
        .unwrap();
    let fade_of = |script: &mut UiScript| {
        script.resolve();
        script
            .extract()
            .into_iter()
            .find(|q| matches!(q.content, QuadContent::Texture { .. }))
            .expect("the texture draws")
            .fade
    };
    // Not a render node yet: the gradient waits for the clip.
    assert_eq!(fade_of(&mut script), None);
    script.run("Box:SetClipsChildren(true)").unwrap();
    let fade = fade_of(&mut script).expect("faded");
    // Lengths in the root's units: the frame's own times its scale.
    assert_eq!(fade.lengths, [20.0, 0.0, 0.0, 10.0]);
    assert!((fade.rect.right - fade.rect.left - 200.0).abs() < 0.01);
    script.run("Box:ClearAlphaGradient()").unwrap();
    assert_eq!(fade_of(&mut script), None);
}
