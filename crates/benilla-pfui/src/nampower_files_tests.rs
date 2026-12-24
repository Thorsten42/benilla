use benilla_ui::script::UiScript;

/// A VM with its files in a fresh folder, removed as it drops.
struct Fixture {
    script: UiScript,
    root: std::path::PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn fixture(name: &str) -> Fixture {
    let root = std::env::temp_dir().join(format!("benilla-np-files-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let script = UiScript::new().unwrap();
    crate::install(&script).unwrap();
    super::set_root(script.lua(), root.clone());
    Fixture { script, root }
}

#[test]
fn a_custom_file_is_written_read_and_added_to() {
    let f = fixture("custom");
    f.script
        .run(
            r#"
            assert(CustomFileExists('Notes.txt') == false)
            assert(ReadCustomFile('Notes.txt') == nil)
            assert(WriteCustomFile('Notes.txt', 'one\n') == nil)
            WriteCustomFile('Notes.txt', 'two\n', 'a')
            assert(ReadCustomFile('Notes.txt') == 'one\ntwo\n')
            assert(CustomFileExists('Notes.txt') == true)
            -- Windows finds a file whatever its case.
            assert(ReadCustomFile('notes.TXT') == 'one\ntwo\n')
            WriteCustomFile('NOTES.txt', 'three')
            assert(ReadCustomFile('Notes.txt') == 'three')
            WriteCustomFile('raw', 'a\nb', 'b')
        "#,
        )
        .unwrap();
    let dir = f.root.join("CustomData");
    assert_eq!(std::fs::read(dir.join("raw")).unwrap(), b"a\nb");
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, ["Notes.txt", "raw"], "no temp file is left");
}

#[test]
fn a_name_outside_the_folder_and_a_wrong_call_raise() {
    let f = fixture("names");
    std::fs::write(f.root.join("secret"), "x").unwrap();
    f.script
        .run(
            r#"
            local function fails(text, f, a, b, c)
              local ok, err
              if c ~= nil then ok, err = pcall(f, a, b, c) else ok, err = pcall(f, a, b) end
              assert(not ok and string.find(err, text, 1, true), tostring(err))
            end
            for _, name in ipairs({ '', '../secret', '..\\secret', 'a:b', 'a?' }) do
              fails('Invalid or empty filename', ReadCustomFile, name)
              fails('Invalid or empty filename', CustomFileExists, name)
              fails('Invalid or empty filename', WriteCustomFile, name, 'x')
              fails('Invalid or empty filename', ImportFile, name)
            end
            fails('must remain inside CustomData', ReadCustomFile, '..')
            fails('must remain inside CustomData', WriteCustomFile, '.', 'x')
            fails('Usage: ReadCustomFile', ReadCustomFile)
            fails('Usage: WriteCustomFile', WriteCustomFile, 'a')
            fails("mode must be 'w', 'b', or 'a'", WriteCustomFile, 'a', 'x', 'r')
            fails("mode must be 'w', 'b', or 'a'", WriteCustomFile, 'a', 'x', 'wb')
            fails('Usage: ExportFile', ExportFile, 'a')
            fails('must end with .lua', ExecuteCustomLuaFile, 'a.txt')
        "#,
        )
        .unwrap();
}

#[test]
fn an_export_comes_back_as_an_import() {
    let f = fixture("imports");
    f.script
        .run(
            r#"
            assert(ImportFile('profile') == nil)
            ExportFile('profile', 'a\nb')
            assert(ImportFile('profile') == 'a\nb')
            StartItemExport()
        "#,
        )
        .unwrap();
    assert_eq!(
        std::fs::read(f.root.join("Imports/profile.txt")).unwrap(),
        b"a\r\nb"
    );
}

#[test]
fn a_custom_lua_file_runs_and_its_error_does_not_reach_the_caller() {
    let f = fixture("lua");
    f.script
        .run(
            r#"
            ExecuteCustomLuaFile('missing.lua')
            WriteCustomFile('good.lua', 'CUSTOM_RAN = 7')
            WriteCustomFile('bad.lua', 'error("custom broke")')
            ExecuteCustomLuaFile('good.lua')
            assert(CUSTOM_RAN == 7)
            ExecuteCustomLuaFile('bad.lua')
        "#,
        )
        .unwrap();
}
