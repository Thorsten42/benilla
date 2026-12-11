//! Seed icon choosers before addon OnLoads; providers snapshot their catalog at construction.

use std::sync::OnceLock;

pub(super) fn prepare(script: &benilla_ui::script::UiScript) -> Result<(), String> {
    catalog().as_ref().map_err(Clone::clone)?.feed(script.lua());
    Ok(())
}

/// The install's icon catalog, read once per process ([`super::catalogs`] reads it early).
pub(super) fn catalog() -> &'static Result<benilla_pfui::icons::Catalog, String> {
    static CATALOG: OnceLock<Result<benilla_pfui::icons::Catalog, String>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        let data = benilla_formats::wow_data().ok_or("no data for pfUI icon catalog")?;
        let chain = benilla_formats::open_chain(&data).map_err(|e| e.to_string())?;
        // The loader's archive walk: every listed name under the icon folder.
        let catalog = benilla_pfui::icons::Catalog::from_paths(
            chain.enumerate_archive_files("Interface\\Icons\\"),
        );
        // Its two disk walks: `Data\Interface\Icons\` and the install's `Interface\Icons\`,
        // files only.
        #[cfg(not(target_arch = "wasm32"))]
        let catalog = {
            let folders = [Some(data.clone()), data.parent().map(Into::into)];
            let entries = folders
                .into_iter()
                .flatten()
                .filter_map(|root: std::path::PathBuf| {
                    std::fs::read_dir(root.join("Interface/Icons")).ok()
                })
                .flatten()
                .flatten();
            catalog.with_loose_paths(entries.filter_map(|entry| {
                entry.file_type().ok().filter(|kind| kind.is_file())?;
                Some(entry.file_name().to_string_lossy().into_owned())
            }))
        };
        Ok(catalog)
    })
}
