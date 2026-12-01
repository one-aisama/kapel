//! Stale code map check and rebuild on disk (R-092).

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::codemap::{SourceFile, build_map};

/// How the code map on disk relates to the module headers.
#[derive(Debug, PartialEq, Eq)]
pub enum MapState {
    Fresh,
    Stale,
    /// The sorted paths of the modules without a header: the check is red.
    MissingHeader(Vec<String>),
}

/// Every `.rs` file under `root/crates/*/src`, sorted by path; symbolic links are not followed.
/// Crate folders, folders and files whose names start with a dot are skipped.
/// A missing `crates` folder gives an empty list.
pub fn collect_sources(root: &Path) -> io::Result<Vec<SourceFile>> {
    let mut files = Vec::new();
    let crates = match fs::read_dir(root.join("crates")) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(files),
        Err(error) => return Err(error),
    };
    for entry in crates {
        let entry = entry?;
        if entry.file_name().as_encoded_bytes().starts_with(b".") || !entry.file_type()?.is_dir() {
            continue;
        }
        let src = entry.path().join("src");
        match fs::symlink_metadata(&src) {
            Ok(meta) if meta.is_dir() => walk(root, &src, &mut files)?,
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

fn walk(root: &Path, dir: &Path, files: &mut Vec<SourceFile>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let kind = entry.file_type()?;
        let path = entry.path();
        if kind.is_dir() {
            walk(root, &path, files)?;
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
            let relative = path.strip_prefix(root).map_err(io::Error::other)?;
            let parts: Vec<_> = relative.iter().map(|part| part.to_string_lossy()).collect();
            files.push(SourceFile {
                path: parts.join("/"),
                text: fs::read_to_string(&path)?,
            });
        }
    }
    Ok(())
}

/// Compares the map on disk, each CRLF read as LF, with the text built from the sources;
/// a missing map is stale.
pub fn check_map(root: &Path, map_path: &Path) -> io::Result<MapState> {
    let built = match build_map(&collect_sources(root)?) {
        Ok(text) => text,
        Err(missing) => return Ok(MapState::MissingHeader(missing)),
    };
    match fs::read(map_path) {
        Ok(current) => {
            let kept = |&(at, &byte): &(usize, &u8)| byte != b'\r' || current.get(at + 1) != Some(&b'\n');
            let read = current.iter().enumerate().filter(kept).map(|(_, byte)| byte);
            if read.eq(built.as_bytes()) {
                Ok(MapState::Fresh)
            } else {
                Ok(MapState::Stale)
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(MapState::Stale),
        Err(error) => Err(error),
    }
}

/// Replaces the map file with the built map; with a missing header nothing is written.
pub fn rebuild_map(root: &Path, map_path: &Path) -> io::Result<MapState> {
    match build_map(&collect_sources(root)?) {
        Ok(text) => {
            replace_file(map_path, text.as_bytes())?;
            Ok(MapState::Fresh)
        }
        Err(missing) => Ok(MapState::MissingHeader(missing)),
    }
}

/// Writes a new temporary file beside `path`, syncs it and renames it over `path`, so a crash
/// or a full disk never leaves `path` cut off.
fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    static CALLS: AtomicU64 = AtomicU64::new(0);
    let call = CALLS.fetch_add(1, Ordering::Relaxed);
    let temporary = path.with_file_name(format!(".code-map-{}-{call}.tmp", process::id()));
    let mut file = File::create_new(&temporary)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    // Closed before the rename and the removal: Windows may refuse them on an open file.
    drop(file);
    let replaced = written.and_then(|()| fs::rename(&temporary, path));
    if replaced.is_err() {
        // The first error is the one to report, so a failed removal is ignored.
        drop(fs::remove_file(&temporary));
    }
    replaced
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A temp root with one module of the given text, removed when dropped.
    struct TestRoot(PathBuf);

    impl TestRoot {
        fn new(name: &str, module: &str) -> io::Result<Self> {
            let dir = format!("kapel-code-{}-{name}", std::process::id());
            let root = Self(std::env::temp_dir().join(dir));
            let src = root.0.join("crates/demo/src");
            fs::create_dir_all(&src)?;
            fs::write(src.join("lib.rs"), module)?;
            Ok(root)
        }

        fn map(&self) -> PathBuf {
            self.0.join("code-map.md")
        }
    }

    impl Drop for TestRoot {
        fn drop(&mut self) {
            drop(fs::remove_dir_all(&self.0));
        }
    }

    #[test]
    fn manual_edit_is_stale_and_overwritten_by_rebuild() -> io::Result<()> {
        let root = TestRoot::new("edit", "//! Demo.\n")?;
        assert_eq!(rebuild_map(&root.0, &root.map())?, MapState::Fresh);
        let built = fs::read_to_string(root.map())?;
        assert!(built.contains("| `crates/demo/src/lib.rs` | Demo. |"));
        fs::write(root.map(), format!("{built}manual edit\n"))?;
        assert_eq!(check_map(&root.0, &root.map())?, MapState::Stale);
        assert_eq!(rebuild_map(&root.0, &root.map())?, MapState::Fresh);
        assert_eq!(fs::read_to_string(root.map())?, built);
        assert_eq!(check_map(&root.0, &root.map())?, MapState::Fresh);
        Ok(())
    }

    #[test]
    fn crlf_map_is_fresh_and_edited_crlf_map_is_stale() -> io::Result<()> {
        let root = TestRoot::new("crlf", "//! Demo.\n")?;
        assert_eq!(rebuild_map(&root.0, &root.map())?, MapState::Fresh);
        let crlf = fs::read_to_string(root.map())?.replace('\n', "\r\n");
        fs::write(root.map(), &crlf)?;
        assert_eq!(check_map(&root.0, &root.map())?, MapState::Fresh);
        fs::write(root.map(), format!("{crlf}manual edit\r\n"))?;
        assert_eq!(check_map(&root.0, &root.map())?, MapState::Stale);
        Ok(())
    }

    #[test]
    fn missing_header_is_red_and_nothing_is_written() -> io::Result<()> {
        let root = TestRoot::new("header", "fn demo() {}\n")?;
        let red = MapState::MissingHeader(vec!["crates/demo/src/lib.rs".to_string()]);
        assert_eq!(check_map(&root.0, &root.map())?, red);
        assert_eq!(rebuild_map(&root.0, &root.map())?, red);
        assert!(!root.map().exists());
        Ok(())
    }

    #[test]
    fn missing_map_is_stale() -> io::Result<()> {
        let root = TestRoot::new("nomap", "//! Demo.\n")?;
        assert_eq!(check_map(&root.0, &root.map())?, MapState::Stale);
        Ok(())
    }

    fn paths(root: &TestRoot) -> io::Result<Vec<String>> {
        Ok(collect_sources(&root.0)?.into_iter().map(|file| file.path).collect())
    }

    #[test]
    fn nested_sources_are_sorted_across_crates_without_other_files() -> io::Result<()> {
        let root = TestRoot::new("nested", "//! Demo.\n")?;
        for file in [
            "demo/src/b/deep/mod.rs",
            "demo/src/a.rs",
            "demo/src/b/notes.md",
            "demo/src/rs",
            "demo/src/a.rs.bak",
            "demo-x/src/lib.rs",
            "alpha/src/lib.rs",
            "zeta/src/lib.rs",
        ] {
            let path = root.0.join("crates").join(file);
            fs::create_dir_all(path.with_file_name(""))?;
            fs::write(path, "//! Demo.\n")?;
        }
        let expected = [
            "crates/alpha/src/lib.rs",
            "crates/demo-x/src/lib.rs",
            "crates/demo/src/a.rs",
            "crates/demo/src/b/deep/mod.rs",
            "crates/demo/src/lib.rs",
            "crates/zeta/src/lib.rs",
        ];
        assert_eq!(paths(&root)?, expected);
        Ok(())
    }

    #[test]
    fn dot_names_are_not_collected() -> io::Result<()> {
        let root = TestRoot::new("dots", "//! Demo.\n")?;
        for file in [".hidden/src/lib.rs", "demo/src/.folder/inner.rs", "demo/src/.hidden.rs"] {
            let path = root.0.join("crates").join(file);
            fs::create_dir_all(path.with_file_name(""))?;
            fs::write(path, "fn demo() {}\n")?;
        }
        assert_eq!(paths(&root)?, ["crates/demo/src/lib.rs"]);
        Ok(())
    }

    #[test]
    fn crates_as_a_regular_file_is_an_error() -> io::Result<()> {
        let root = TestRoot::new("cratesfile", "//! Demo.\n")?;
        fs::remove_dir_all(root.0.join("crates"))?;
        fs::write(root.0.join("crates"), "")?;
        assert!(collect_sources(&root.0).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_links_are_not_followed() -> io::Result<()> {
        use std::os::unix::fs::symlink;
        let root = TestRoot::new("links", "//! Demo.\n")?;
        let outside = root.0.join("outside");
        fs::create_dir_all(&outside)?;
        fs::write(outside.join("out.rs"), "//! Out.\n")?;
        let src = root.0.join("crates/demo/src");
        symlink(outside.join("out.rs"), src.join("file.rs"))?;
        symlink(&outside, src.join("folder"))?;
        let linked = root.0.join("crates/linked");
        fs::create_dir_all(&linked)?;
        symlink(&outside, linked.join("src"))?;
        assert_eq!(paths(&root)?, ["crates/demo/src/lib.rs"]);
        Ok(())
    }

    #[test]
    fn root_without_crates_gives_an_empty_map() -> io::Result<()> {
        let root = TestRoot::new("nocrates", "//! Demo.\n")?;
        fs::remove_dir_all(root.0.join("crates"))?;
        assert_eq!(paths(&root)?, Vec::<String>::new());
        assert_eq!(rebuild_map(&root.0, &root.map())?, MapState::Fresh);
        assert_eq!(check_map(&root.0, &root.map())?, MapState::Fresh);
        let expected = "# Code map — built by `tools/bm codemap` from module headers; do not edit by hand\n\
                        \n\
                        | File | Purpose |\n\
                        |---|---|\n\
                        \n";
        assert_eq!(fs::read_to_string(root.map())?, expected);
        Ok(())
    }

    #[test]
    fn lone_cr_in_the_map_is_stale() -> io::Result<()> {
        let root = TestRoot::new("lonecr", "//! Demo.\n")?;
        assert_eq!(rebuild_map(&root.0, &root.map())?, MapState::Fresh);
        let built = fs::read_to_string(root.map())?;
        let crlf = built.replace('\n', "\r\n");
        for edited in [
            built.replacen("Demo.", "De\rmo.", 1),
            format!("{built}\r"),
            crlf.replacen("\r\n", "\r\r\n", 1),
        ] {
            fs::write(root.map(), &edited)?;
            assert_eq!(check_map(&root.0, &root.map())?, MapState::Stale, "{edited:?}");
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rebuild_replaces_the_map_and_a_hard_link_keeps_the_old_text() -> io::Result<()> {
        let root = TestRoot::new("replace", "//! Demo.\n")?;
        let old = root.0.join("old-map.md");
        fs::write(root.map(), "old text\n")?;
        fs::hard_link(root.map(), &old)?;
        assert_eq!(rebuild_map(&root.0, &root.map())?, MapState::Fresh);
        assert_eq!(fs::read_to_string(old)?, "old text\n");
        assert_eq!(check_map(&root.0, &root.map())?, MapState::Fresh);
        Ok(())
    }

    #[test]
    fn successful_and_failed_rebuilds_leave_no_extra_file() -> io::Result<()> {
        let root = TestRoot::new("noextra", "//! Demo.\n")?;
        let names = || -> io::Result<Vec<_>> {
            let entries = fs::read_dir(&root.0)?.map(|entry| Ok(entry?.file_name()));
            let mut names = entries.collect::<io::Result<Vec<_>>>()?;
            names.sort();
            Ok(names)
        };
        assert_eq!(rebuild_map(&root.0, &root.map())?, MapState::Fresh);
        assert_eq!(names()?, ["code-map.md", "crates"]);
        fs::remove_file(root.map())?;
        fs::create_dir(root.map())?;
        fs::write(root.map().join("kept"), "")?;
        assert!(rebuild_map(&root.0, &root.map()).is_err());
        assert_eq!(names()?, ["code-map.md", "crates"]);
        Ok(())
    }
}
