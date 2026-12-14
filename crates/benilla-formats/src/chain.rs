//! The vanilla patch chain: a priority-ordered set of MPQ archives, read through `benilla-mpq`. A
//! read resolves a name to the highest-priority archive holding it, so a patch wins; base archives
//! carry no `(listfile)`, so resolution is by name hash.

use std::collections::HashSet;
use std::path::Path;

use anyhow::{anyhow, bail, Context, Result};
use benilla_mpq::Archive;

use crate::{Locale, VANILLA_BASE_ORDER};

/// One entry from a chain listing: an internal path and its uncompressed size.
pub struct ChainEntry {
    pub name: String,
    pub size: u64,
}

/// A priority-ordered patch chain of MPQ archives (`Send + Sync`; reads are `&self` and lock-free).
pub struct Chain {
    /// Ascending priority: later archives win.
    archives: Vec<Archive>,
    /// The locale the chain's `Wow.ini` names, read once at open as start-up reads it once.
    locale: Locale,
    /// The index of the archive whose client tables [`Chain::resolve`] passes over
    /// ([`passes_over_tables`]); `None` with the lettered patches in.
    tables_passed_over: Option<usize>,
}

/// `patch-?.MPQ` as the reference's `FindFirstFileW` glob matches it (template `0x82edbc`, wrapper
/// `0x42ad10`): `?` is exactly one character, any case, so `patch-10.MPQ` never mounts.
fn is_patch_glob_match(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let Some(mid) = lower
        .strip_prefix("patch-")
        .and_then(|rest| rest.strip_suffix(".mpq"))
    else {
        return false;
    };
    mid.chars().count() == 1
}

/// The reference's mount order over a `Data` listing, ascending priority (`0x403740`): the ten
/// [`VANILLA_BASE_ORDER`] archives, `patch.MPQ`, every `patch-?.MPQ` by case-folded name (the
/// reference sorts descending with `strnicmp` and walks backwards), then `speech2.MPQ`. Names
/// match case-insensitively and come back as found on disk.
///
/// A base archive missing from the listing is an error naming it, as the reference's open loop
/// (`0x4038b5`-`0x403912`, the table `0x82e12c`, `model` first) ends the process on the first base
/// archive that does not open (`0x4038ef` → `0x64d0e0`, Error #134); `speech2.MPQ` and the patches
/// are optional.
fn mount_order(dir_names: &[String]) -> Result<Vec<String>> {
    mount_order_with(dir_names, letter_patches())
}

/// tortoise deviation: whether the lettered patch archives (`patch-A.mpq` to `patch-Z.mpq`) mount.
/// The reference and a server's own client number their patches; a letter is the convention
/// player-installed art packs use to sort above them, so this one switch takes an install back to
/// the server's own look. Process-wide and read by every [`Chain::open`], so set it before the
/// first one.
///
/// Two letters stay when the switch is off ([`KEPT_LETTERS`]), as the original client's HD Switch
/// protects them: `patch-R` (the server's own tables with the local feature rows) whole, and
/// `patch-Z` (the local features' models, textures and login screen) without its client tables
/// ([`Chain::resolve`]), which are merged with the art packs' rows and so follow them; R's serve.
static LETTER_PATCHES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// The lettered archives that mount with the switch off.
const KEPT_LETTERS: &[u8] = b"rz";

/// The kept archive whose client tables are passed over with the switch off.
const KEPT_WITHOUT_TABLES: u8 = b'z';

/// Mount (`true`, the default) or skip the lettered patch archives in every later [`Chain::open`].
pub fn set_letter_patches(mount: bool) {
    LETTER_PATCHES.store(mount, std::sync::atomic::Ordering::Relaxed);
}

/// Whether the lettered patch archives mount ([`set_letter_patches`]).
pub fn letter_patches() -> bool {
    LETTER_PATCHES.load(std::sync::atomic::Ordering::Relaxed)
}

/// The letter of a `patch-?.MPQ` name whose one character is a letter, lowercased.
fn patch_letter(name: &str) -> Option<u8> {
    let c = *name.as_bytes().get("patch-".len())?;
    (is_patch_glob_match(name) && c.is_ascii_alphabetic()).then(|| c.to_ascii_lowercase())
}

/// Whether `name` mounts: any archive with the lettered patches in, else all but the lettered
/// ones outside [`KEPT_LETTERS`].
fn mounts(name: &str, letters: bool) -> bool {
    letters || patch_letter(name).is_none_or(|c| KEPT_LETTERS.contains(&c))
}

/// Whether the archive `name` is the kept one whose client tables are passed over: `patch-Z` with
/// the lettered patches out.
fn passes_over_tables(name: &str, letters: bool) -> bool {
    !letters && patch_letter(name) == Some(KEPT_WITHOUT_TABLES)
}

/// A client table's path, `DBFilesClient\*.dbc` in either slash and any case.
fn is_client_table(name: &str) -> bool {
    let n = name.to_ascii_lowercase().replace('/', "\\");
    n.starts_with("dbfilesclient\\") && n.ends_with(".dbc")
}

/// [`mount_order`] with the lettered patches in (`letters`) or out.
fn mount_order_with(dir_names: &[String], letters: bool) -> Result<Vec<String>> {
    let find = |want: &str| {
        dir_names
            .iter()
            .find(|n| n.eq_ignore_ascii_case(want))
            .cloned()
    };
    let mut order = Vec::with_capacity(VANILLA_BASE_ORDER.len());
    for base in VANILLA_BASE_ORDER.iter().rev() {
        let Some(name) = find(base) else {
            bail!("Failed to open archive Data\\{base}: the file is not there");
        };
        order.push(name);
    }
    order.reverse();
    order.extend(find("patch.MPQ"));
    let mut patches: Vec<String> = dir_names
        .iter()
        .filter(|n| is_patch_glob_match(n))
        .filter(|n| mounts(n, letters))
        .cloned()
        .collect();
    patches.sort_by_key(|n| n.to_ascii_lowercase());
    order.extend(patches);
    order.extend(find("speech2.MPQ"));
    Ok(order)
}

impl Chain {
    /// Open a `Data` directory's archives in [`mount_order`], or a single `.MPQ` file.
    ///
    /// Deviation: an archive that fails to open is an error. In 1.12.1 a failed base archive is
    /// fatal (Error #134: `0x4038ea` → `0x64d0e0` → `0x64cfa0` → `0x64cc80`, `ExitProcess`) and
    /// only a failing patch archive is skipped, silently; benilla fails on that too, because a
    /// skipped corrupt archive surfaces only as missing files far downstream.
    pub fn open(path: &Path) -> Result<Self> {
        let mut archives = Vec::new();
        let mut tables_passed_over = None;
        if path.is_dir() {
            let mut names: Vec<String> = std::fs::read_dir(path)
                .with_context(|| format!("listing {}", path.display()))?
                .filter_map(|entry| {
                    let entry = entry.ok()?;
                    // `path().is_file()` follows symlinks (`read_dir`'s file_type doesn't).
                    entry.path().is_file().then(|| entry.file_name())
                })
                .filter_map(|name| name.into_string().ok())
                .collect();
            // read_dir order is arbitrary; sort so case-variant ties resolve deterministically.
            names.sort();
            let order = mount_order(&names)
                .with_context(|| format!("mounting the archives in {}", path.display()))?;
            for name in order {
                if passes_over_tables(&name, letter_patches()) {
                    tables_passed_over = Some(archives.len());
                }
                let mpq = path.join(&name);
                archives.push(
                    Archive::open(&mpq).with_context(|| format!("opening {}", mpq.display()))?,
                );
            }
        } else {
            archives.push(
                Archive::open(path).with_context(|| format!("opening MPQ {}", path.display()))?,
            );
        }
        let mut chain = Self {
            archives,
            locale: Locale::default(),
            tables_passed_over,
        };
        chain.locale = crate::wow_ini::client_locale(&chain);
        Ok(chain)
    }

    /// The client locale, from the chain's `Wow.ini` (`0x402350`): its index picks the column of
    /// every localized DBC string.
    pub fn locale(&self) -> Locale {
        self.locale
    }

    /// The same archives read as another locale, for a test of the column a loader reads.
    #[cfg(test)]
    pub(crate) fn with_locale(mut self, locale: Locale) -> Self {
        self.locale = locale;
        self
    }

    /// The highest-priority archive with an entry for `name`, a delete marker included, as a
    /// tombstone shadows every lower copy: check [`Archive::is_delete_marker`] for a readable file.
    fn resolve(&self, name: &str) -> Option<&Archive> {
        let table = self.tables_passed_over.is_some() && is_client_table(name);
        self.archives
            .iter()
            .enumerate()
            .rev()
            .find(|(i, a)| !(table && self.tables_passed_over == Some(*i)) && a.contains(name))
            .map(|(_, a)| a)
    }

    /// Whether `name` (`/` or `\`, any case) is a readable file, not a delete marker.
    pub fn contains(&self, name: &str) -> bool {
        self.resolve(name)
            .is_some_and(|a| !a.is_delete_marker(name))
    }

    /// The path of the archive `name` resolves to, for debugging and extraction.
    pub fn find_file_archive(&self, name: &str) -> Option<&Path> {
        self.resolve(name).map(|a| a.path())
    }

    /// Read a file by internal path (`/` or `\`) from its winning archive.
    pub fn read(&self, name: &str) -> Result<Vec<u8>> {
        let archive = self.archive_for(name)?;
        archive
            .read_file(name)
            .with_context(|| format!("reading {name} from {}", archive.path().display()))
    }

    /// The archive `name` reads from, as a cheap handle: a caller holding the chain behind a lock
    /// looks the file up under it and reads (`Archive::open_file`) after releasing it. No I/O.
    pub fn archive_for(&self, name: &str) -> Result<Archive> {
        let archive = self
            .resolve(name)
            .ok_or_else(|| anyhow!("file not in patch chain: {name}"))?;
        // A tombstone deletes the path from the composite: not found, never a stale lower copy.
        if archive.is_delete_marker(name) {
            bail!(
                "file deleted from patch chain: {name} (tombstoned by {})",
                archive.path().display()
            );
        }
        Ok(archive.clone())
    }

    /// `&mut` alias of [`Chain::read`] for call sites that thread a `&mut Chain`.
    pub fn read_file(&mut self, name: &str) -> Result<Vec<u8>> {
        self.read(name)
    }

    /// The chain's named files with sizes, for development and extraction; a file in no listfile
    /// (most of `texture.MPQ`) is readable by name but not listed. Unions every archive's
    /// `(listfile)`, as each names only its own files; sizes come from the winning archive.
    pub fn list(&self) -> Result<Vec<ChainEntry>> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for archive in &self.archives {
            let Ok(listfile) = archive.read_file("(listfile)") else {
                continue;
            };
            for raw in String::from_utf8_lossy(&listfile).split([';', '\r', '\n']) {
                let name = raw.trim();
                // Dedupe the way MPQ hashing compares names: any case, `/` and `\` alike.
                if name.is_empty() || !seen.insert(name.replace('/', "\\").to_ascii_lowercase()) {
                    continue;
                }
                if let Some(a) = self.resolve(name) {
                    // A tombstoned path is not a file in the composite.
                    if a.is_delete_marker(name) {
                        continue;
                    }
                    out.push(ChainEntry {
                        name: name.to_string(),
                        size: a.file_size(name).unwrap_or(0) as u64,
                    });
                }
            }
        }
        Ok(out)
    }

    /// `EnumerateArchiveFiles` (`0x401470`): every `(listfile)` line that begins with `prefix`,
    /// without ASCII case and with `\` only as `\` (`SStrCmpI` at `0x4014fe`), as written and
    /// unresolved. The archives are the mount's slots below the base ones, the patches and
    /// `speech2.MPQ` in their opening order (`0x4014a0`-`0x4014bf`, up to `[0x882740]`), then
    /// `interface.MPQ`, base slot 6 (`0x4014c1`-`0x4014e1`); a slot with no archive is passed over.
    ///
    /// Not walked, as benilla mounts neither: the `speech2` child record each patch gets beside a
    /// real `speech2.MPQ` (`0x648e80` at `0x403886`), which the reference's slots also hold and
    /// which names its parent's `speech2\`-prefixed files, and an SZip archive, `0x648fb0`'s
    /// type-1 arm (`0x668b30`; `0x648e38` types any name not ending `.mpq`). A child's type word is
    /// never written (`0x648e85`-`0x648ea0`, `SMemAlloc` without the zero flag), so which arm
    /// reads it is not fixed by the bytes.
    pub fn enumerate_archive_files(&self, prefix: &str) -> Vec<String> {
        let named = |a: &&Archive, name: &str| {
            a.path()
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.eq_ignore_ascii_case(name))
        };
        let base = |a: &&Archive| VANILLA_BASE_ORDER.iter().any(|b| named(a, b));
        let interface = self.archives.iter().find(|a| named(a, "interface.MPQ"));
        let mut out = Vec::new();
        for archive in self.archives.iter().filter(|a| !base(a)).chain(interface) {
            if let Ok(listfile) = archive.read_file("(listfile)") {
                listfile_lines(&listfile, prefix, &mut out);
            }
        }
        out
    }
}

/// The longest line `0x648fb0` keeps: its buffer takes bytes while below `[ebp-5]` of `[ebp-0x108]`
/// (`0x64902a`-`0x649031`), and drops the rest of a longer one.
const LISTFILE_LINE_MAX: usize = 0x103;

/// `EnumerateArchiveListfile` (`0x648fb0`) over one listfile, with `0x4014f0`'s prefix test: a line
/// ends at a CR or LF (`0x649022`, `0x649026`); an empty one, and one whose text from its last dot
/// is `.md5` without case (`0x865bd8`, `0x64905f`), is passed over. Deviation: a last line with no
/// CR or LF after it is passed too, because `0x648fb0` ends at the buffer's end without a flush
/// (`0x64907f`) and drops it, a bug that loses a listfile's last name when it lacks a newline.
fn listfile_lines(listfile: &[u8], prefix: &str, out: &mut Vec<String>) {
    let mut line: Vec<u8> = Vec::with_capacity(LISTFILE_LINE_MAX);
    for &b in listfile {
        if b != b'\r' && b != b'\n' {
            if line.len() < LISTFILE_LINE_MAX {
                line.push(b);
            }
            continue;
        }
        pass_line(&line, prefix, out);
        line.clear();
    }
    pass_line(&line, prefix, out);
}

/// One finished listfile line, passed unless empty, a `.md5` or outside the prefix.
fn pass_line(line: &[u8], prefix: &str, out: &mut Vec<String>) {
    let md5 = line
        .iter()
        .rposition(|&c| c == b'.')
        .is_some_and(|dot| line[dot..].eq_ignore_ascii_case(b".md5"));
    let under =
        line.len() >= prefix.len() && line[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes());
    if !line.is_empty() && !md5 && under {
        out.push(String::from_utf8_lossy(line).into_owned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines end at CR or LF; the prefix compares without case and reads `/` as itself; `.md5`
    /// lines and empty lines are passed over, an unterminated last line is kept; a long line is cut.
    #[test]
    fn a_listfile_walk_passes_the_lines_under_the_prefix() {
        let long = format!("Interface\\Icons\\{}", "x".repeat(400));
        let text = format!(
            "Interface\\Icons\\Spell_A.blp\r\ninterface\\ICONS\\b.blp\n\nInterface/Icons/c.blp\n\
             Interface\\Icons\\d.blp.MD5\rTextures\\e.blp\n{long}\nInterface\\Icons\\last.blp"
        );
        let mut out = Vec::new();
        listfile_lines(text.as_bytes(), "Interface\\Icons\\", &mut out);
        assert_eq!(out.len(), 4, "{out:?}");
        assert_eq!(out[0], "Interface\\Icons\\Spell_A.blp");
        assert_eq!(out[1], "interface\\ICONS\\b.blp");
        assert_eq!(out[2].len(), LISTFILE_LINE_MAX);
        assert_eq!(
            out[3], "Interface\\Icons\\last.blp",
            "the unterminated last line"
        );
    }

    /// A minimal V1 archive holding stored files, its tables encrypted as the reader expects: the
    /// MPQ string hash and table cipher, written out here since `benilla-mpq` keeps its own private.
    fn fixture_mpq(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut table = [0u32; 0x500];
        let mut seed: u32 = 0x0010_0001;
        for i in 0..0x100 {
            for j in 0..5 {
                seed = (seed * 125 + 3) % 0x2A_AAAB;
                let hi = (seed & 0xFFFF) << 16;
                seed = (seed * 125 + 3) % 0x2A_AAAB;
                table[i + j * 0x100] = hi | (seed & 0xFFFF);
            }
        }
        let hash = |name: &str, kind: usize| {
            let (mut s1, mut s2): (u32, u32) = (0x7FED_7FED, 0xEEEE_EEEE);
            for b in name.bytes() {
                let ch = b.to_ascii_uppercase() as u32;
                s1 = table[kind + ch as usize] ^ s1.wrapping_add(s2);
                s2 = ch
                    .wrapping_add(s1)
                    .wrapping_add(s2)
                    .wrapping_add(s2 << 5)
                    .wrapping_add(3);
            }
            s1
        };
        let encrypt = |data: &mut [u32], mut key: u32| {
            let mut seed: u32 = 0xEEEE_EEEE;
            for v in data.iter_mut() {
                seed = seed.wrapping_add(table[0x400 + (key & 0xFF) as usize]);
                let plain = *v;
                *v = plain ^ key.wrapping_add(seed);
                key = (!key << 0x15).wrapping_add(0x1111_1111) | (key >> 0x0B);
                seed = plain
                    .wrapping_add(seed)
                    .wrapping_add(seed << 5)
                    .wrapping_add(3);
            }
        };
        const SLOTS: usize = 16;
        let hash_pos = 32u32;
        let block_pos = hash_pos + SLOTS as u32 * 16;
        let mut data_pos = block_pos + files.len() as u32 * 16;
        let mut hashes = vec![0xFFFF_FFFFu32; SLOTS * 4];
        let mut blocks = Vec::new();
        let mut body = Vec::new();
        for (i, (name, bytes)) in files.iter().enumerate() {
            let mut slot = hash(name, 0) as usize & (SLOTS - 1);
            while hashes[slot * 4 + 3] != 0xFFFF_FFFF {
                slot = (slot + 1) & (SLOTS - 1);
            }
            hashes[slot * 4..slot * 4 + 4].copy_from_slice(&[
                hash(name, 0x100),
                hash(name, 0x200),
                0,
                i as u32,
            ]);
            blocks.extend([
                data_pos,
                bytes.len() as u32,
                bytes.len() as u32,
                0x8000_0000,
            ]);
            body.extend_from_slice(bytes);
            data_pos += bytes.len() as u32;
        }
        encrypt(&mut hashes, hash("(hash table)", 0x300));
        encrypt(&mut blocks, hash("(block table)", 0x300));
        let mut out = Vec::new();
        for w in [
            0x1A51_504D,
            32,
            data_pos,
            0,
            hash_pos,
            block_pos,
            SLOTS as u32,
        ] {
            out.extend_from_slice(&w.to_le_bytes());
        }
        out.extend_from_slice(&(files.len() as u32).to_le_bytes());
        // The 16-bit format version and block size shift (bytes 12..16) stay 0.
        for w in hashes.into_iter().chain(blocks) {
            out.extend_from_slice(&w.to_le_bytes());
        }
        out.extend_from_slice(&body);
        out
    }

    /// The walk reads the patches and `speech2.MPQ` in mount order, then `interface.MPQ`, and no
    /// other base archive, each listfile's lines as written.
    #[test]
    fn the_archive_walk_reads_the_patches_then_interface_mpq() {
        let dir = std::env::temp_dir().join(format!(
            "benilla-chain-walk-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for archive in VANILLA_BASE_ORDER
            .iter()
            .chain(&["patch.MPQ", "patch-2.MPQ", "speech2.MPQ"])
        {
            let line = format!("X\\{archive}\r\nY\\{archive}\r\n");
            std::fs::write(
                dir.join(archive),
                fixture_mpq(&[("(listfile)", line.as_bytes())]),
            )
            .unwrap();
        }
        let chain = Chain::open(&dir).expect("open the fixture chain");
        let walked = chain.enumerate_archive_files("x\\");
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(
            walked,
            [
                "X\\patch.MPQ",
                "X\\patch-2.MPQ",
                "X\\speech2.MPQ",
                "X\\interface.MPQ"
            ]
        );
    }

    fn owned(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    #[test]
    fn patch_glob_matches_exactly_one_character_case_insensitively() {
        assert!(is_patch_glob_match("patch-2.MPQ"));
        assert!(is_patch_glob_match("patch-3.MPQ"));
        assert!(is_patch_glob_match("PATCH-A.mpq"));
        assert!(!is_patch_glob_match("patch-.MPQ"));
        assert!(!is_patch_glob_match("patch-10.MPQ"));
        assert!(!is_patch_glob_match("patch-33.MPQ"));
        assert!(!is_patch_glob_match("patch.MPQ"));
        assert!(!is_patch_glob_match("patch-2.MPQ.bak"));
        assert!(!is_patch_glob_match("mypatch-2.MPQ"));
    }

    /// The ten base archives, in the reference's mount order, with `extra` beside them.
    fn with_bases(extra: &[&str]) -> Vec<String> {
        let mut v: Vec<String> = VANILLA_BASE_ORDER.iter().map(|n| n.to_string()).collect();
        v.extend(extra.iter().map(|n| n.to_string()));
        v
    }

    #[test]
    fn mount_order_is_the_carved_law() {
        // base.MPQ is telemetry-only in the reference and never mounts.
        let mut dir = with_bases(&[
            "patch-2.MPQ",
            "backup.MPQ",
            "base.MPQ",
            "patch.MPQ",
            "eula.html",
            "patch-3.MPQ",
            "speech2.MPQ",
        ]);
        dir.reverse();
        let got = mount_order(&dir).unwrap();
        assert_eq!(&got[..10], &with_bases(&[])[..]);
        assert_eq!(
            &got[10..],
            &owned(&["patch.MPQ", "patch-2.MPQ", "patch-3.MPQ", "speech2.MPQ"])[..]
        );
    }

    /// With the lettered archives switched off, the numbered patches and the two kept letters
    /// still mount in their order.
    #[test]
    fn the_letter_switch_drops_the_lettered_patches_but_the_kept_ones() {
        assert_eq!(patch_letter("patch-A.mpq"), Some(b'a'));
        assert_eq!(patch_letter("PATCH-z.MPQ"), Some(b'z'));
        assert_eq!(patch_letter("patch-3.mpq"), None);
        assert_eq!(patch_letter("patch.MPQ"), None);
        assert_eq!(patch_letter("patch-AB.mpq"), None);
        let dir = with_bases(&[
            "patch-A.mpq",
            "patch-2.MPQ",
            "patch-Z.mpq",
            "patch-R.mpq",
            "patch-W.mpq",
            "patch.MPQ",
        ]);
        assert_eq!(
            &mount_order_with(&dir, false).unwrap()[10..],
            &owned(&["patch.MPQ", "patch-2.MPQ", "patch-R.mpq", "patch-Z.mpq"])[..]
        );
        assert_eq!(
            &mount_order_with(&dir, true).unwrap()[10..],
            &owned(&[
                "patch.MPQ",
                "patch-2.MPQ",
                "patch-A.mpq",
                "patch-R.mpq",
                "patch-W.mpq",
                "patch-Z.mpq"
            ])[..]
        );
        assert!(passes_over_tables("patch-Z.mpq", false));
        assert!(!passes_over_tables("patch-Z.mpq", true));
        assert!(!passes_over_tables("patch-R.mpq", false));
        assert!(!passes_over_tables("patch-9.mpq", false));
    }

    #[test]
    fn patch_sort_is_ascending_and_case_folded() {
        let dir = with_bases(&["patch-B.MPQ", "patch-3.MPQ", "patch-a.MPQ", "patch-2.MPQ"]);
        assert_eq!(
            &mount_order(&dir).unwrap()[10..],
            &owned(&["patch-2.MPQ", "patch-3.MPQ", "patch-a.MPQ", "patch-B.MPQ"])[..]
        );
    }

    #[test]
    fn base_archives_are_found_case_insensitively() {
        let dir: Vec<String> = VANILLA_BASE_ORDER
            .iter()
            .map(|n| n.to_ascii_uppercase())
            .chain(["PATCH.mpq".to_string()])
            .collect();
        let got = mount_order(&dir).unwrap();
        assert_eq!(got.len(), 11);
        assert_eq!(got[0], "DBC.MPQ");
        assert_eq!(got[10], "PATCH.mpq");
    }

    /// A missing base archive ends the mount at once (`0x4038ef`, Error #134), naming the first
    /// the reference's loop (`model` down to `dbc`) fails to open; a missing `speech2.MPQ`, `patch`
    /// or `patch-?` is not an error.
    #[test]
    fn a_missing_base_archive_is_an_error_naming_it() {
        for missing in VANILLA_BASE_ORDER {
            let dir: Vec<String> = with_bases(&["patch.MPQ"])
                .into_iter()
                .filter(|n| n != missing)
                .collect();
            let err = mount_order(&dir).expect_err(missing).to_string();
            assert!(
                err.contains(&format!("Failed to open archive Data\\{missing}")),
                "{err}"
            );
        }
        // Two missing: the one the reference tries first, `model`, is the one named.
        let dir: Vec<String> = with_bases(&[])
            .into_iter()
            .filter(|n| n != "dbc.MPQ" && n != "model.MPQ")
            .collect();
        assert!(mount_order(&dir)
            .unwrap_err()
            .to_string()
            .contains("model.MPQ"));
        assert!(
            mount_order(&[]).is_err(),
            "an empty Data folder mounts nothing"
        );
        assert!(
            mount_order(&with_bases(&[])).is_ok(),
            "no patch, no speech2"
        );
    }

    /// The error reaches `Chain::open`'s caller (the boot's fatal dialog) with the folder.
    #[test]
    fn open_of_a_folder_missing_a_base_archive_names_it() {
        let dir = std::env::temp_dir().join(format!("benilla_chain_nobase_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("patch.MPQ"), b"x").unwrap();
        let err = match Chain::open(&dir) {
            Err(e) => format!("{e:#}"),
            Ok(_) => panic!("a folder with no base archive must not open"),
        };
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            err.contains("Failed to open archive Data\\model.MPQ"),
            "{err}"
        );
        assert!(err.contains(&dir.display().to_string()), "{err}");
    }
}
