//! Textures' wrap modes, tiling and grey, and the colours XML names (ClassicAPI's
//! `texture/Wrap.cpp`, `texture/Tile.cpp`, `texture/Desaturation.cpp`, `xml/Color.cpp`).

use benilla_ui::script::{QuadContent, UiScript};

/// Every file but those named "Nope" is in the install, and every image is 32 by 16.
fn probed(mut script: UiScript) -> UiScript {
    script.keep_calls();
    script.set_screen_size(1024.0, 768.0);
    script.set_texture_probe(Box::new(|path| !path.contains("Nope")));
    script.set_texture_size_probe(Box::new(|_| Some((32, 16))));
    script
}

fn extended() -> UiScript {
    let script = UiScript::new().unwrap();
    super::install(&script).unwrap();
    probed(script)
}

/// A 64 by 32 texture `t` that fills its frame `f`.
const FRAME: &str = r#"
    f = CreateFrame("Frame", "Wrapped")
    f:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
    f:SetWidth(64) f:SetHeight(32)
    t = f:CreateTexture(nil, "ARTWORK")
    t:SetAllPoints(f)
"#;

/// Whether the image `path` draws repeating, and its coordinates' edges: left, right, top, bottom,
/// to a thousandth (a rect's length went through the layout's units).
fn drawn(script: &UiScript, path: &str) -> (bool, [f32; 4]) {
    script
        .extract()
        .into_iter()
        .find_map(|quad| match quad.content {
            QuadContent::Texture {
                path: Some(p),
                wrap,
                tex_coords,
                ..
            } if p == path => {
                let edges = tex_coords.map_or([0.0, 1.0, 0.0, 1.0], |c| c.edges());
                Some((wrap, edges.map(|v| (v * 1000.0).round() / 1000.0)))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("{path} is not drawn"))
}

#[test]
fn set_texture_takes_a_wrap_mode_and_clamps_again_without_one() {
    let script = extended();
    script.run(FRAME).unwrap();
    for (call, repeats) in [
        (r#"assert(t:SetTexture("A", "repeat") == 1)"#, true),
        // The file it shows, asked for again without a mode.
        (r#"assert(t:SetTexture("A") == 1)"#, false),
        (r#"t:SetTexture("A", nil, true)"#, true),
        (r#"t:SetTexture("A", "MIRROR", "CLAMPTOBLACK")"#, false),
        // A file that does not load leaves the old image, which takes the mode.
        (r#"assert(t:SetTexture("Nope", "REPEAT") == nil)"#, true),
    ] {
        script.run(call).unwrap();
        assert_eq!(drawn(&script, "A").0, repeats, "{call}");
    }
}

/// The same file under another wrap keeps the grey, as 1.12 keeps it for the file already shown;
/// another file clears it.
#[test]
fn a_change_of_wrap_keeps_the_grey() {
    let script = extended();
    script.run(FRAME).unwrap();
    script
        .run(
            r#"
      t:SetTexture("A")
      assert(t:IsDesaturated() == false)
      t:SetDesaturated(1)
      t:SetTexture("A", true)
      assert(t:IsDesaturated() == true)
      t:SetTexture("B", true)
      assert(t:IsDesaturated() == false)
    "#,
        )
        .unwrap();
    assert!(drawn(&script, "B").0);
}

/// A mode outlives the engine's own loads: a button's texture keeps it over `SetNormalTexture`.
#[test]
fn a_wrap_mode_holds_through_the_engines_own_loads() {
    let script = extended();
    script
        .run(
            r#"
      local b = CreateFrame("Button", "WrappedButton")
      b:SetPoint("BOTTOMLEFT", nil, "BOTTOMLEFT", 100, 100)
      b:SetWidth(64) b:SetHeight(32)
      b:SetNormalTexture("A")
      b:GetNormalTexture():SetTexture("A", "REPEAT")
      b:SetNormalTexture("B")
    "#,
        )
        .unwrap();
    assert!(drawn(&script, "B").0);
}

/// 1.12's own `SetTexture` reads no mode.
#[test]
fn a_stock_vm_reads_no_wrap_mode() {
    let script = probed(UiScript::new().unwrap());
    script.run(FRAME).unwrap();
    script
        .run(r#"t:SetTexture("A") t:SetTexture("A", "REPEAT", "REPEAT")"#)
        .unwrap();
    assert!(!drawn(&script, "A").0);
}

/// A line's image repeats along its length and across its thickness (`TileSize`).
#[test]
fn a_tiled_line_counts_its_length_and_its_thickness() {
    let mut script = extended();
    script.run(FRAME).unwrap();
    script
        .run(
            r#"
      l = f:CreateLine(nil, "ARTWORK")
      l:SetTexture("A")
      l:SetStartPoint("BOTTOMLEFT", f)
      l:SetEndPoint("BOTTOMRIGHT", f)
      l:SetThickness(8)
      l:SetHorizTile(true)
      l:SetVertTile(true)
    "#,
        )
        .unwrap();
    script.tick(0.01);
    script
        .run(
            r#"
      local c = { l:GetTexCoord() }
      for i, v in ipairs(c) do c[i] = math.floor(v * 1000 + 0.5) / 1000 end
      local corners = table.concat(c, " ")
      assert(corners == "0 0 0 0.5 2 0 2 0.5", corners)
    "#,
        )
        .unwrap();
}

/// A tiled axis counts at once, and every corner that is not 0 takes the count, so a mirrored
/// image stays mirrored and a turned one turned.
#[test]
fn a_tiled_axis_counts_every_corner_that_is_not_zero() {
    let mut script = extended();
    script.run(FRAME).unwrap();
    script
        .run(
            r#"
      function corners()
        local c = { t:GetTexCoord() }
        for i, v in ipairs(c) do c[i] = math.floor(v * 1000 + 0.5) / 1000 end
        return table.concat(c, " ")
      end
      t:SetTexture("A")
      t:SetHorizTile(true)
      assert(corners() == "0 0 0 1 2 0 2 1", corners())
      t:SetTexCoord(1, 0, 0, 1)
    "#,
        )
        .unwrap();
    assert!(drawn(&script, "A").0);
    script.tick(0.01);
    script
        .run(r#"assert(corners() == "2 0 2 1 0 0 0 1", corners()) t:SetTexCoord(0, 1, 1, 1, 0, 0, 1, 0)"#)
        .unwrap();
    script.tick(0.01);
    script
        .run(
            r#"
      assert(corners() == "0 1 2 1 0 0 2 0", corners())
      -- An axis that stops tiling reads whole again, and the image clamps.
      t:SetHorizTile(false)
      assert(corners() == "0 1 1 1 0 0 1 0", corners())
      -- Coordinates that size the rect are not counted.
      t:SetTexCoordModifiesRect(true)
      t:SetTexCoord(0, 0.5, 0, 1)
      t:SetVertTile(true)
    "#,
        )
        .unwrap();
    script.tick(0.01);
    script
        .run(r#"assert(corners() == "0 0 0 1 0.5 0 0.5 1", corners())"#)
        .unwrap();
}

/// An atlas repeats at its own size on an axis it fills its file on, and stays on its rect on the
/// other; the caller's coordinates read back as set. The tile flags outlive the atlas.
#[test]
fn a_tiled_atlas_repeats_at_its_own_size() {
    let mut script = extended();
    script.run(FRAME).unwrap();
    script
        .run(
            r#"
      C_Texture.RegisterAtlas("bar", "Sheet", 16, 8, 0, 1, 0, 0.5, true)
      t:SetAtlas("bar")
      assert(t:GetHorizTile() and not t:GetVertTile())
      t:SetVertTile(true)
    "#,
        )
        .unwrap();
    script.tick(0.01);
    assert_eq!(drawn(&script, "Sheet"), (true, [0.0, 4.0, 0.0, 0.5]));
    script
        .run(
            r#"
      assert(table.concat({ t:GetTexCoord() }, " ") == "0 0 0 1 1 0 1 1")
      t:SetVertTile(false)
      t:SetTexture("A")
    "#,
        )
        .unwrap();
    script.tick(0.01);
    assert_eq!(drawn(&script, "A"), (true, [0.0, 2.0, 0.0, 1.0]));
}

#[test]
fn xml_reads_the_wrap_the_tiles_and_the_grey() {
    let mut script = extended();
    let doc = benilla_ui::framexml::parse(
        r#"<Ui>
          <Texture name="GreyTemplate" virtual="true" desaturated="true" hWrapMode="REPEAT"/>
          <Frame name="WrapXml">
            <Size><AbsDimension x="64" y="32"/></Size>
            <Anchors><Anchor point="CENTER"/></Anchors>
            <Layers><Layer level="ARTWORK">
              <Texture name="WMode" file="Mode" setAllPoints="true" vWrapMode="repeat"/>
              <Texture name="WClamp" file="Clamp" setAllPoints="true" hWrapMode="Mirror"/>
              <Texture name="WOdd" file="Odd" setAllPoints="true" hWrapMode="spiral"/>
              <Texture name="WTile" file="Tile" setAllPoints="true" horizTile="true"/>
              <Texture name="WCut" file="Cut" setAllPoints="true" vertTile="true">
                <TexCoords left="0" right="1" top="0" bottom="0.5"/>
              </Texture>
              <Texture name="WGrey" file="Grey" setAllPoints="true" inherits="GreyTemplate"/>
              <Texture name="WPlain" file="Plain" setAllPoints="true" inherits="GreyTemplate" desaturated=""/>
            </Layer></Layers>
          </Frame>
        </Ui>"#,
    )
    .expect("parses");
    let report = benilla_ui::loader::load(&script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "load: {:?}", report.errors);
    script.tick(0.01);
    assert!(drawn(&script, "Mode").0);
    assert!(!drawn(&script, "Clamp").0);
    assert!(!drawn(&script, "Odd").0);
    assert_eq!(drawn(&script, "Tile"), (true, [0.0, 2.0, 0.0, 1.0]));
    assert_eq!(drawn(&script, "Cut"), (true, [0.0, 1.0, 0.0, 2.0]));
    assert!(drawn(&script, "Grey").0);
    script
        .run(
            "assert(WGrey:IsDesaturated() == true and WPlain:IsDesaturated() == false)
             assert(WTile:GetHorizTile() and WCut:GetVertTile() and not WCut:GetHorizTile())",
        )
        .unwrap();
    let warned = script.take_warnings().join("\n");
    assert!(
        warned.contains("Unknown wrap mode spiral in element Texture"),
        "{warned}"
    );
    assert!(
        warned.contains("Texture WCut: Invalid TexCoords value (vertTile is on)"),
        "{warned}"
    );
}

/// `<Color color="NAME">` is the global table's colour, any case, with its alpha unless the
/// element sets one; an unknown name keeps the element's own.
#[test]
fn xml_names_a_colour_of_the_global_table() {
    let script = extended();
    let doc = benilla_ui::framexml::parse(
        r#"<Ui>
          <Frame name="NamedColors">
            <Backdrop bgFile="Bg" edgeFile="Edge">
              <Color color="red_font_color" a="0.5"/>
              <BorderColor color="GREEN_FONT_COLOR"/>
            </Backdrop>
            <Layers><Layer level="ARTWORK">
              <FontString name="NamedText"><Color color="NORMAL_FONT_COLOR"/></FontString>
              <FontString name="OddText"><Color color="NO_SUCH_COLOR" r="1" g="0" b="1"/></FontString>
            </Layer></Layers>
          </Frame>
        </Ui>"#,
    )
    .expect("parses");
    let report = benilla_ui::loader::load(&script, &doc, &|_| None);
    assert!(report.errors.is_empty(), "load: {:?}", report.errors);
    script
        .run(
            r#"
      local function bytes(...)
        local out = {}
        for i = 1, arg.n do out[i] = math.floor(arg[i] * 255 + 0.5) end
        return table.concat(out, " ")
      end
      assert(bytes(NamedText:GetTextColor()) == "255 210 0 255", bytes(NamedText:GetTextColor()))
      assert(bytes(OddText:GetTextColor()) == "255 0 255 255", bytes(OddText:GetTextColor()))
      assert(bytes(NamedColors:GetBackdropColor()) == "255 32 32 128", bytes(NamedColors:GetBackdropColor()))
      assert(bytes(NamedColors:GetBackdropBorderColor()) == "25 255 25 255", bytes(NamedColors:GetBackdropBorderColor()))
    "#,
        )
        .unwrap();
}
