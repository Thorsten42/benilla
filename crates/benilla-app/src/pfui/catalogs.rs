//! The layer's data catalogs (creatures, spells, profession links, the world map, the flight
//! network, icons),
//! read from the install off the main thread as the client starts, so the world entry's UI load
//! does not wait on them: read there, they held its frame for about seven seconds, long enough
//! for the desktop to ask whether the client still responds.

use std::sync::{Mutex, OnceLock};
use std::thread::JoinHandle;

/// The locale-keyed catalogs one VM installs.
#[derive(Clone)]
pub(super) struct Catalogs {
    pub(super) creatures: Result<benilla_pfui::creature::Catalog, String>,
    pub(super) spells: Result<benilla_pfui::spell::Catalog, String>,
    pub(super) trade_links: Result<benilla_pfui::trade_link::Catalog, String>,
    pub(super) map_names: Result<benilla_pfui::maps::Names, String>,
    pub(super) spell_lines: Result<benilla_pfui::spell::lines::Catalog, String>,
    pub(super) item_types: Result<benilla_pfui::item_types::Catalog, String>,
    pub(super) taxi: Result<benilla_pfui::taxi::Catalog, String>,
}

/// The read started by [`warm`]: still running, or its catalogs, kept for every later VM.
enum Warm {
    Reading(JoinHandle<Catalogs>),
    Read(Box<Catalogs>),
}

/// [`warm`]'s read, with the locale it read for.
static WARM: Mutex<Option<(String, Warm)>> = Mutex::new(None);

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
        map_names: benilla_pfui::maps::Names::read(&reader, locale)
            .map_err(|e| format!("pfUI map names: {e}")),
        spell_lines: benilla_pfui::spell::lines::Catalog::read(&reader, locale)
            .map_err(|e| format!("pfUI skill lines and talents: {e}")),
        item_types: benilla_pfui::item_types::Catalog::read(&reader, locale)
            .map_err(|e| format!("pfUI item classes: {e}")),
        taxi: benilla_pfui::taxi::Catalog::read(&reader, locale)
            .map_err(|e| format!("pfUI flight network: {e}")),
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
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                Some((locale, Warm::Reading(handle)));
        }
    }
}

/// The catalogs for `locale`: a copy of the warmed read's, waiting for it to finish, when it read
/// that locale, otherwise read here. The warmed read stays for the next VM (a second world entry,
/// a `ReloadUI`).
pub(super) fn take(locale: &str) -> Catalogs {
    let mut warm = WARM
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(catalogs) = warmed(&mut warm, locale) {
        return catalogs;
    }
    drop(warm);
    read(locale)
}

/// [`take`]'s warmed half: joins a read still running and keeps its catalogs in `warm`; `None`
/// when nothing was warmed, the read failed, or it read another locale.
fn warmed(warm: &mut Option<(String, Warm)>, locale: &str) -> Option<Catalogs> {
    let (read_for, state) = warm.take()?;
    let catalogs = match state {
        Warm::Reading(handle) => Box::new(handle.join().ok()?),
        Warm::Read(catalogs) => catalogs,
    };
    let copy = (read_for == locale).then(|| (*catalogs).clone());
    *warm = Some((read_for, Warm::Read(catalogs)));
    copy
}

/// The world-map catalog, read once per process; it reads the art its readers ask for at the
/// call.
pub(super) fn maps() -> &'static Result<benilla_pfui::maps::Catalog, String> {
    static MAPS: OnceLock<Result<benilla_pfui::maps::Catalog, String>> = OnceLock::new();
    MAPS.get_or_init(|| {
        benilla_pfui::maps::Catalog::read(&reader)
            .map(|catalog| catalog.with_files(benilla_pfui::maps::Files::new(reader)))
            .map_err(|e| e.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn failed(text: &str) -> Catalogs {
        Catalogs {
            creatures: Err(text.into()),
            spells: Err(text.into()),
            trade_links: Err(text.into()),
            map_names: Err(text.into()),
            spell_lines: Err(text.into()),
            item_types: Err(text.into()),
            taxi: Err(text.into()),
        }
    }

    /// The warmed read serves every VM of its locale, not only the first, and no other locale.
    #[test]
    fn the_warmed_read_serves_every_later_vm() {
        let handle = std::thread::spawn(|| failed("read once"));
        let mut warm = Some(("enUS".to_owned(), Warm::Reading(handle)));
        for _ in 0..2 {
            let catalogs = warmed(&mut warm, "enUS").expect("the warmed read");
            assert_eq!(catalogs.spells.unwrap_err(), "read once");
        }
        assert!(warmed(&mut warm, "deDE").is_none(), "another locale");
        assert!(warmed(&mut warm, "enUS").is_some(), "and it is still kept");
        assert!(warmed(&mut None, "enUS").is_none(), "nothing warmed");
    }
}
