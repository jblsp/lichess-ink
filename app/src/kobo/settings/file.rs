use super::{Preferences, Theme};
use lichess_ink::cloud::{EngineSource, HASH_MB_VALUES, MULTIPV_MAX, SEARCH_SECONDS, THREADS_MAX};
use std::{
    fs::{self, Metadata, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};
use toml_edit::{DocumentMut, Item, Value};

const LIMIT: usize = 16 * 1024;

pub(super) fn load(path: &Path) -> io::Result<Preferences> {
    match read(path) {
        Ok((doc, _)) => Ok(preferences(&doc)),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            let defaults = Preferences::default();
            let mut doc = parse(&format!(
                r#"# Edit this file while Lichess Ink is closed. Restart the app to load changes.
# local_engine (used when Cloud has no evaluation): {:?}
# search_secs: {SEARCH_SECONDS:?}
# multipv: 1 to {MULTIPV_MAX}; threads: 1 to {THREADS_MAX}
# hash_mb: {HASH_MB_VALUES:?}
[engine]

# Set each option to true or false.
[analysis]

[otb]

# Choose "light" or "dark". Kobo's reading theme only applies to books.
[display]
"#,
                EngineSource::LOCAL.map(EngineSource::key),
            ))?;
            update(&mut doc, None, defaults)?;
            publish(path, None, &doc)?;
            Ok(defaults)
        }
        Err(err) => Err(err),
    }
}

pub(super) fn save(path: &Path, previous: Preferences, next: Preferences) -> io::Result<()> {
    // Merge just this edit into the current file, not the launch-time document.
    let (mut doc, original) = read(path)?;
    update(&mut doc, Some(previous), next)?;
    publish(path, Some(&original), &doc)
}

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

fn parse(text: &str) -> io::Result<DocumentMut> {
    // The parser's error includes the offending line; keep it out of device logs.
    text.parse().map_err(|_| invalid("malformed settings TOML"))
}

fn read(path: &Path) -> io::Result<(DocumentMut, Metadata)> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(invalid("settings path is not a regular file"));
    }
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(invalid("settings path is not a regular file"));
    }
    if metadata.len() > LIMIT as u64 {
        return Err(invalid("settings file exceeds 16 KiB"));
    }
    let mut text = String::with_capacity(metadata.len() as usize + 1);
    file.take(LIMIT as u64 + 1).read_to_string(&mut text)?;
    if text.len() > LIMIT {
        return Err(invalid("settings file exceeds 16 KiB"));
    }
    Ok((parse(&text)?, metadata))
}

fn preferences(doc: &DocumentMut) -> Preferences {
    let mut prefs = Preferences::default();
    if doc
        .get("display")
        .and_then(|d| d.get("theme"))
        .and_then(Item::as_str)
        == Some("dark")
    {
        prefs.theme = Theme::Dark;
    }
    if let Some(table) = doc.get("engine") {
        let e = &mut prefs.engine;
        let integer = |key: &str| table.get(key)?.as_integer();
        e.local_engine = table
            .get("local_engine")
            .and_then(Item::as_str)
            .and_then(EngineSource::parse)
            .unwrap_or(e.local_engine);
        e.search_secs = integer("search_secs")
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(e.search_secs);
        e.multipv = integer("multipv")
            .and_then(|n| u8::try_from(n).ok())
            .unwrap_or(e.multipv);
        // Keep this reader's default for an unsupported thread count.
        e.threads = integer("threads")
            .and_then(|n| u8::try_from(n).ok())
            .filter(|n| (1..=THREADS_MAX).contains(n))
            .unwrap_or(e.threads);
        e.hash_mb = integer("hash_mb")
            .and_then(|n| u32::try_from(n).ok())
            .unwrap_or(e.hash_mb);
        *e = e.normalized();
    }
    if let Some(table) = doc.get("analysis") {
        let a = &mut prefs.analysis;
        let flag = |key: &str, default| table.get(key).and_then(Item::as_bool).unwrap_or(default);
        a.show_best_move_arrows = flag("show_best_move_arrows", a.show_best_move_arrows);
        a.show_checkable_king = flag("show_checkable_king", a.show_checkable_king);
        a.show_trapped_pieces = flag("show_trapped_pieces", a.show_trapped_pieces);
        a.show_pinned_pieces = flag("show_pinned_pieces", a.show_pinned_pieces);
        a.show_undefended_pieces = flag("show_undefended_pieces", a.show_undefended_pieces);
        a.show_mainline_analysis = flag("show_mainline_analysis", a.show_mainline_analysis);
        a.show_gauge = flag("show_gauge", a.show_gauge);
    }
    if let Some(table) = doc.get("otb") {
        let flag = |key: &str| table.get(key).and_then(Item::as_bool).unwrap_or(false);
        prefs.otb.flip_pieces_after_move = flag("flip_pieces_after_move");
        prefs.otb.blindfold = flag("blindfold");
    }
    prefs
}

fn update(
    doc: &mut DocumentMut,
    previous: Option<Preferences>,
    next: Preferences,
) -> io::Result<()> {
    macro_rules! set {
        ($section:ident.$key:ident $(, $encode:path)?) => {{
            let value = next.$section.$key;
            if previous.is_none_or(|old| old.$section.$key != value) {
                $(let value = $encode(value);)?
                replace(doc, stringify!($section), stringify!($key), value.into())?;
            }
        }};
    }
    set!(engine.local_engine, EngineSource::key);
    set!(engine.search_secs, i64::from);
    set!(engine.multipv, i64::from);
    set!(engine.threads, i64::from);
    set!(engine.hash_mb, i64::from);
    set!(analysis.show_best_move_arrows);
    set!(analysis.show_checkable_king);
    set!(analysis.show_trapped_pieces);
    set!(analysis.show_pinned_pieces);
    set!(analysis.show_undefended_pieces);
    set!(analysis.show_mainline_analysis);
    set!(analysis.show_gauge);
    set!(otb.flip_pieces_after_move);
    set!(otb.blindfold);
    if previous.is_none_or(|old| old.theme != next.theme) {
        let mode = if next.theme == Theme::Dark {
            "dark"
        } else {
            "light"
        };
        replace(doc, "display", "theme", mode.into())?;
    }
    Ok(())
}

fn replace(doc: &mut DocumentMut, section: &str, key: &str, mut value: Value) -> io::Result<()> {
    let table = doc
        .entry(section)
        .or_insert_with(toml_edit::table)
        .as_table_like_mut()
        .ok_or_else(|| invalid("settings section is not a table"))?;
    let item = table.entry(key).or_insert(Item::None);
    match item {
        Item::None => {}
        Item::Value(old) if !old.is_inline_table() => {
            *value.decor_mut() = std::mem::take(old.decor_mut());
        }
        _ => return Err(invalid("setting conflicts with a table")),
    }
    *item = Item::Value(value);
    Ok(())
}

fn publish(path: &Path, original: Option<&Metadata>, doc: &DocumentMut) -> io::Result<()> {
    let mut bytes = [0; LIMIT];
    let mut remaining = bytes.as_mut_slice();
    write!(remaining, "{doc}").map_err(|_| invalid("updated settings file exceeds 16 KiB"))?;
    let len = LIMIT - remaining.len();

    // A killed worker can leave a sibling behind. Never reuse or remove it.
    let nonce = getrandom::u64().map_err(|_| io::Error::other("settings temp name failed"))?;
    let temp = path.with_file_name(format!(".settings-{nonce:016x}.tmp"));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)?;
    let result = (|| {
        file.write_all(&bytes[..len])?;
        file.flush()?;
        file.sync_all()?;
        // The adapter serializes writes. Recheck after sync so a disappeared or
        // replaced file isn't mistaken for the one we read before this edit.
        match (original, fs::symlink_metadata(path)) {
            (None, Err(err)) if err.kind() == io::ErrorKind::NotFound => {}
            (_, Err(err)) => return Err(err),
            (Some(old), Ok(now))
                if now.is_file()
                    && now.dev() == old.dev()
                    && now.ino() == old.ino()
                    && now.len() == old.len()
                    && now.modified()? == old.modified()? => {}
            _ => return Err(invalid("settings changed during save")),
        }
        fs::rename(&temp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use lichess_ink::{AnalysisSettings, cloud::EngineSettings};
    use std::{os::unix::fs::symlink, path::PathBuf};

    struct Fixture(PathBuf);

    impl Fixture {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("ink-toml-{}", getrandom::u64().unwrap()));
            fs::create_dir(&dir).unwrap();
            Self(dir.join("settings.toml"))
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(self.0.parent().unwrap()).unwrap();
        }
    }

    fn edited() -> Preferences {
        Preferences {
            theme: Theme::Dark,
            engine: EngineSettings {
                local_engine: EngineSource::Clockwork,
                search_secs: 30,
                multipv: MULTIPV_MAX,
                threads: THREADS_MAX,
                hash_mb: 64,
            },
            otb: lichess_ink::OtbPreferences {
                flip_pieces_after_move: true,
                blindfold: true,
            },
            analysis: AnalysisSettings {
                show_best_move_arrows: false,
                show_checkable_king: true,
                show_trapped_pieces: true,
                show_pinned_pieces: true,
                show_undefended_pieces: true,
                show_mainline_analysis: false,
                show_gauge: false,
            },
        }
    }

    #[test]
    fn first_launch_documents_defaults_and_every_field_round_trips() {
        let fixture = Fixture::new();
        let path = &fixture.0;
        let defaults = load(path).unwrap();
        assert_eq!(defaults, Preferences::default());
        assert_eq!(defaults.engine.threads, 1);
        let original = fs::read_to_string(path).unwrap();
        assert!(original.contains("# Edit") && original.contains("Restart"));
        for source in EngineSource::LOCAL {
            assert!(original.contains(source.key()));
        }
        let doc = parse(&original).unwrap();
        assert_eq!(doc.len(), 4);
        assert_eq!(doc["display"]["theme"].as_str(), Some("light"));
        assert_eq!(doc["otb"].as_table().unwrap().len(), 2);
        assert_eq!(doc["engine"].as_table().unwrap().len(), 5);
        assert_eq!(doc["analysis"].as_table().unwrap().len(), 7);
        save(path, defaults, edited()).unwrap();
        assert_eq!(load(path).unwrap(), edited());
        save(path, edited(), defaults).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), original);
    }

    #[test]
    fn unknown_and_unsupported_themes_default_to_light() {
        for value in ["'system'", "'unknown'", "true", "0"] {
            let doc = parse(&format!("[display]\ntheme = {value}")).unwrap();
            assert_eq!(preferences(&doc).theme, Theme::Light);
        }
    }

    #[test]
    fn hand_edits_obey_local_engine_slider_and_integer_limits() {
        let engine = |settings: &str| {
            let text = format!("[engine]\n{settings}");
            preferences(&parse(&text).unwrap()).engine
        };
        for source in EngineSource::LOCAL {
            let text = format!("local_engine = '{}'", source.key());
            assert_eq!(engine(&text).local_engine, source);
        }
        let legacy = engine("local_engine = 'cfish'\nsearch_secs = 4");
        assert_eq!(legacy.local_engine, EngineSource::Stockfish19Small);
        assert_eq!(legacy.search_secs, 4);
        for secs in SEARCH_SECONDS {
            assert_eq!(engine(&format!("search_secs = {secs}")).search_secs, secs);
        }
        for mb in HASH_MB_VALUES {
            assert_eq!(engine(&format!("hash_mb = {mb}")).hash_mb, mb);
        }
        for lines in 1..=MULTIPV_MAX {
            assert_eq!(engine(&format!("multipv = {lines}")).multipv, lines);
        }
        for threads in 1..=THREADS_MAX {
            assert_eq!(engine(&format!("threads = {threads}")).threads, threads);
        }
        for settings in [
            "local_engine = 'cloud'\nsearch_secs = 3\nmultipv = 0\nthreads = 5\nhash_mb = 12",
            "local_engine = 'other'\nsearch_secs = 31\nmultipv = 6\nthreads = 0\nhash_mb = 128",
            "local_engine = 1\nsearch_secs = '2'\nmultipv = true\nthreads = 2.0\nhash_mb = [4]",
            "search_secs = 4294967300\nmultipv = 258\nthreads = -254\nhash_mb = 4294967360",
        ] {
            assert_eq!(engine(settings), EngineSettings::default());
        }
    }

    #[test]
    fn save_merges_only_changed_keys_preserving_hand_edits_and_decorations() {
        let fixture = Fixture::new();
        let path = &fixture.0;
        let text = "\
# custom
[engine]
threads   =  2  # cores
hash_mb = 'invalid'
local_engine = 'clockwork'
[analysis]
show_gauge = false
show_mainline_analysis = 0
show_trapped_pieces = true
[other]
custom = 0x10
";
        fs::write(path, text).unwrap();
        let before = load(path).unwrap();
        assert_eq!(before.engine.threads, 2);
        assert_eq!(before.engine.hash_mb, EngineSettings::default().hash_mb);
        assert_eq!(before.engine.local_engine, EngineSource::Clockwork);
        assert!(!before.analysis.show_gauge);
        assert!(before.analysis.show_mainline_analysis);
        assert!(before.analysis.show_trapped_pieces);
        let hand_edited = text.replace("show_gauge = false", "show_gauge = true  # new");
        fs::write(path, &hand_edited).unwrap();
        let mut after = before;
        after.engine.threads = 3;
        save(path, before, after).unwrap();
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            hand_edited.replace("  2  # cores", "  3  # cores")
        );
    }

    #[test]
    fn inserts_missing_keys_and_sections_without_replacing_tables() {
        let fixture = Fixture::new();
        let path = &fixture.0;
        fs::write(path, "engine = { threads = 2, extra = 3 }\n").unwrap();
        let before = load(path).unwrap();
        let mut after = before;
        after.engine.hash_mb = 32;
        after.analysis.show_gauge = false;
        save(path, before, after).unwrap();
        assert_eq!(load(path).unwrap(), after);
        assert_eq!(
            read(path).unwrap().0["engine"]["extra"].as_integer(),
            Some(3)
        );

        for text in ["analysis = 42\n", "[analysis.show_gauge]\nnote = 1\n"] {
            fs::write(path, text).unwrap();
            assert!(save(path, before, after).is_err());
            assert_eq!(fs::read_to_string(path).unwrap(), text);
        }
    }

    #[test]
    fn rejects_invalid_or_oversized_files_without_disclosing_or_replacing_them() {
        let fixture = Fixture::new();
        let path = &fixture.0;
        let defaults = Preferences::default();
        let oversized = vec![b' '; LIMIT + 1];
        for bytes in [b"[private-notes".as_slice(), b"\xff", &oversized] {
            fs::write(path, bytes).unwrap();
            let err = load(path).unwrap_err();
            assert!(!err.to_string().contains("private-notes"));
            assert!(save(path, defaults, edited()).is_err());
            assert_eq!(fs::read(path).unwrap(), bytes);
        }
        let full = format!("#{}\n", "x".repeat(LIMIT - 2));
        fs::write(path, &full).unwrap();
        assert_eq!(load(path).unwrap(), defaults);
        assert!(save(path, defaults, edited()).is_err());
        assert_eq!(fs::read_to_string(path).unwrap(), full);
        fs::write(path, "engine.threads = 2").unwrap();
        assert_eq!(load(path).unwrap().engine.threads, 2);
    }

    #[test]
    fn refuses_non_files_and_never_recreates_missing_files_on_save() {
        let fixture = Fixture::new();
        let path = &fixture.0;
        let target = path.with_file_name("target");
        let defaults = Preferences::default();
        assert!(save(path, defaults, edited()).is_err());
        assert!(!path.exists());
        symlink(&target, path).unwrap();
        assert!(load(path).is_err());
        assert!(!target.exists());
        fs::write(&target, "# unrelated").unwrap();
        assert!(load(path).is_err());
        assert!(save(path, defaults, edited()).is_err());
        assert!(path.is_symlink());
        assert_eq!(fs::read_to_string(&target).unwrap(), "# unrelated");
        fs::remove_file(path).unwrap();
        fs::create_dir(path).unwrap();
        assert!(load(path).is_err());
        assert!(save(path, defaults, edited()).is_err());
        assert!(path.is_dir());
    }

    #[test]
    fn failed_publish_cleans_only_its_own_temp_and_keeps_the_newer_file() {
        let fixture = Fixture::new();
        let path = &fixture.0;
        let interrupted = path.with_file_name(".settings-0000000000000000.tmp");
        fs::write(&interrupted, "partial").unwrap();
        load(path).unwrap();
        let (doc, original) = read(path).unwrap();
        fs::write(path, "engine.hash_mb = 32\n").unwrap();
        assert!(publish(path, Some(&original), &doc).is_err());
        assert!(publish(path, None, &doc).is_err());
        assert_eq!(load(path).unwrap().engine.hash_mb, 32);
        assert_eq!(fs::read_to_string(interrupted).unwrap(), "partial");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 2);
    }
}
