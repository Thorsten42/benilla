//! The layer's data catalogs (creatures, spells, profession links, world-map overlays, icons),
//! read from the install off the main thread as the client starts, so the world entry's UI load
//! does not wait on them: read there, they held its frame for about seven seconds, long enough
//! for the desktop to ask whether the client still responds.

use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;

/// The locale-keyed catalogs one VM installs.
pub(super) struct Catalogs {
    pub(super) creatures: Result<benilla_pfui::creature::Catalog, String>,
    pub(super) spells: Result<benilla_pfui::spell::Catalog, String>,
    pub(super) trade_links: Result<benilla_pfui::trade_link::Catalog, String>,
}

/// The read started by [`warm`], with the locale it read for.
static WARM: Mutex<Option<(String, JoinHandle<Catalogs>)>> = Mutex::new(None);

fn reader(path: &str) -> Option<Vec<u8>> {
    crate::ui_script::pfui_read(path)
}

/// Reads every catalog for `locale` on this thread, the shared ones ([`maps`], the icons) once.
fn read(locale: &str) -> Catalogs {
    let catalogs = Catalogs {
        creatures: benilla_pfui::creature::Catalog::read(&reader, locale)
            .map_err(|e| format!("pfUI creature metadata: {e}")),
        spells: benilla_pfui::spell::Catalog::read(&reader, locale)
            .map_err(|e| format!("pfUI spell metadata: {e}")),
        trade_links: benilla_pfui::trade_link::Catalog::read(&reader).map_err(|e| e.to_string()),
    };
    let _ = maps();
    let _ = super::icons::catalog();
    catalogs
}

/// Starts reading the catalogs for the install's locale on a background thread. Not in tests,
/// whose file overlay belongs to the test's own thread, nor on wasm, which has no threads.
pub(super) fn warm() {
    #[cfg(not(any(test, target_arch = "wasm32")))]
    {
        let locale = crate::ui_script::client_locale().name().to_owned();
        let for_thread = locale.clone();
        let spawned = std::thread::Builder::new()
            .name("pfui-catalogs".into())
            .spawn(move || read(&for_thread));
        if let Ok(handle) = spawned {
            *WARM
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((locale, handle));
        }
    }
}

/// The catalogs for `locale`: the warmed read's, waiting for it to finish, when it read that
/// locale, otherwise read here.
pub(super) fn take(locale: &str) -> Catalogs {
    let warmed = WARM
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some((read_for, handle)) = warmed {
        if let Ok(catalogs) = handle.join() {
            if read_for == locale {
                return catalogs;
            }
        }
    }
    read(locale)
}

/// The world-map overlay catalog, read once per process.
pub(super) fn maps() -> &'static Result<benilla_pfui::maps::Catalog, String> {
    static MAPS: OnceLock<Result<benilla_pfui::maps::Catalog, String>> = OnceLock::new();
    MAPS.get_or_init(|| benilla_pfui::maps::Catalog::read(&reader).map_err(|e| e.to_string()))
}
