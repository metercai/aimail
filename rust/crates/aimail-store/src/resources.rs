//! Board-resource release — the content-hash policy both SDKs share (audit H-10).
//!
//! The TypeScript and Python SDKs each carried a copy of this loop (read `.md` files, hash them, compare
//! against a per-directory manifest, copy or skip). Two copies of a "never overwrite the user's file"
//! rule are two chances to disagree about what "the user edited it" means, and the release is exactly
//! the place where a mistake destroys a personalized role prompt. The decision now lives here; the
//! adapters keep only *where* the resources are and *which* system they belong to.
//!
//! # The one rule
//!
//! Only `*.md` files in the source directory are considered, in filename order. The target directory
//! holds `.aimail-resources.json`, mapping filename -> SHA-256 of the content this SDK last released.
//! For each source file:
//!
//! * target missing -> copy, record the source hash (`copied` + 1);
//! * target content == source content -> skip; if the manifest has no/stale record, record the source
//!   hash and mark the manifest dirty (a pre-manifest install gets its baseline) but do not rewrite
//!   the target (`skipped` + 1);
//! * target content differs and the manifest record equals the target hash -> the user did not edit
//!   it, so upgrade (copy), record the source hash (`updated` + 1, manifest dirty);
//! * otherwise -> skip and never overwrite (`skipped` + 1).
//!
//! mtime is never an overwrite authority: an SDK upgrade unpacked with an older timestamp must still
//! take effect, and a user edit with an older timestamp must still be kept. The manifest is written
//! when it is dirty or absent, sorted and pretty-printed with a trailing newline, atomically, `0600`.
//!
//! Paths are concrete directories supplied by the caller — this module never reads `AIMAIL_HOME`,
//! system ids or environment variables. Names come from `read_dir` and are used as single basenames:
//! separators and non-regular entries (symlinks, directories) are ignored, so neither a symlinked
//! source file nor a symlinked target can redirect the copy outside the target directory.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::StoreError;

/// The per-directory release manifest (same name both SDKs have always used).
pub const MANIFEST: &str = ".aimail-resources.json";

/// What one release of one directory did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct ReleaseCounts {
    /// New files written where no target existed.
    pub copied: u64,
    /// Existing files upgraded because their content still matched the recorded release hash.
    pub updated: u64,
    /// Files left alone: same content, user-personalized, unrecorded, or not a regular file.
    pub skipped: u64,
}

impl ReleaseCounts {
    /// Sum another directory's counts into this one (the adapters release several mapped subdirs).
    pub fn add(&mut self, other: Self) {
        self.copied += other.copied;
        self.updated += other.updated;
        self.skipped += other.skipped;
    }
}

/// Release `source` into `target`, returning the per-action counts.
///
/// Both paths are concrete directories. A missing target directory is created; a source that does
/// not exist, is not a directory, or cannot be read is an error, as is a target that exists but is
/// not a readable directory. Settings of the target directory are not changed.
pub fn release_dir(source: &Path, target: &Path) -> Result<ReleaseCounts, StoreError> {
    let source_meta =
        std::fs::metadata(source).map_err(|error| StoreError::Io(error, source.to_path_buf()))?;
    if !source_meta.is_dir() {
        return Err(not_a_directory(source, "resource source"));
    }
    match std::fs::metadata(target) {
        Ok(meta) if meta.is_dir() => {}
        Ok(_) => return Err(not_a_directory(target, "resource target")),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            std::fs::create_dir_all(target)
                .map_err(|error| StoreError::Io(error, target.to_path_buf()))?;
        }
        Err(error) => return Err(StoreError::Io(error, target.to_path_buf())),
    }
    // An unreadable target directory must be an error even when no file needs to be read from it.
    std::fs::read_dir(target).map_err(|error| StoreError::Io(error, target.to_path_buf()))?;

    // Collect the candidates first: only regular `*.md` files, and only names that are safe as a
    // single basename. Sorting the names makes the release order deterministic on every filesystem.
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for entry in
        std::fs::read_dir(source).map_err(|error| StoreError::Io(error, source.to_path_buf()))?
    {
        let entry = entry.map_err(|error| StoreError::Io(error, source.to_path_buf()))?;
        let file_type = entry
            .file_type()
            .map_err(|error| StoreError::Io(error, entry.path()))?;
        if !file_type.is_file() {
            // Symlinks and directories are not release candidates: a symlink in the seed could
            // point anywhere, and a directory can never become a file in the target.
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.ends_with(".md") || !is_safe_name(name) {
            continue;
        }
        files.push((name.to_string(), source.join(name)));
    }
    files.sort_by(|left, right| left.0.cmp(&right.0));

    let manifest_path = target.join(MANIFEST);
    let had_manifest = manifest_path.exists();
    let mut manifest = load_manifest(&manifest_path);
    let mut dirty = false;
    let mut counts = ReleaseCounts::default();

    for (name, src) in &files {
        let src_bytes =
            std::fs::read(src).map_err(|error| StoreError::Io(error, src.to_path_buf()))?;
        let src_hash = sha256_hex(&src_bytes);
        let dst = target.join(name);

        match std::fs::symlink_metadata(&dst) {
            Err(error) if error.kind() == ErrorKind::NotFound => {
                std::fs::copy(src, &dst)
                    .map_err(|error| StoreError::Io(error, dst.to_path_buf()))?;
                manifest.insert(name.clone(), src_hash);
                counts.copied += 1;
                dirty = true;
            }
            Err(error) => return Err(StoreError::Io(error, dst.to_path_buf())),
            Ok(meta) if !meta.file_type().is_file() => {
                // A symlink or directory where a resource file belongs: leave it untouched.
                counts.skipped += 1;
            }
            Ok(_) => {
                let dst_bytes = std::fs::read(&dst)
                    .map_err(|error| StoreError::Io(error, dst.to_path_buf()))?;
                let dst_hash = sha256_hex(&dst_bytes);
                if dst_hash == src_hash {
                    // Same content as the shipped file: keep the record in sync (a pre-manifest
                    // install gets its baseline on the next release) but do not rewrite the file.
                    if manifest.get(name).map(String::as_str) != Some(src_hash.as_str()) {
                        manifest.insert(name.clone(), src_hash);
                        dirty = true;
                    }
                    counts.skipped += 1;
                    continue;
                }
                let recorded = manifest.get(name).map(String::as_str).unwrap_or("");
                if !recorded.is_empty() && recorded == dst_hash {
                    // The user did not touch the file since the last release: safe to upgrade.
                    std::fs::copy(src, &dst)
                        .map_err(|error| StoreError::Io(error, dst.to_path_buf()))?;
                    manifest.insert(name.clone(), src_hash);
                    counts.updated += 1;
                    dirty = true;
                    continue;
                }
                // User-personalized (or no record): never overwrite.
                counts.skipped += 1;
            }
        }
    }

    if dirty || !had_manifest {
        write_manifest(&manifest_path, &manifest)?;
    }
    Ok(counts)
}

/// The manifest, tolerant of absence/corruption like both adapters were: a release cache that cannot
/// be read means "no record", not "fail the launch". Only string values are records.
fn load_manifest(path: &Path) -> BTreeMap<String, String> {
    let Ok(bytes) = std::fs::read(path) else {
        return BTreeMap::new();
    };
    let Ok(serde_json::Value::Object(object)) = serde_json::from_slice(&bytes) else {
        return BTreeMap::new();
    };
    object
        .into_iter()
        .filter_map(|(key, value)| match value {
            serde_json::Value::String(text) => Some((key, text)),
            _ => None,
        })
        .collect()
}

fn write_manifest(path: &Path, manifest: &BTreeMap<String, String>) -> Result<(), StoreError> {
    // `BTreeMap` sorts keys; `to_string_pretty` uses two spaces. The trailing newline is the form a
    // text editor and a diff expect, and it is the form the TypeScript writer already produced.
    let mut bytes = serde_json::to_string_pretty(manifest)
        .map_err(|error| StoreError::Corrupt(path.to_path_buf(), error))?;
    bytes.push('\n');
    // Atomic replace, `0600` at creation (parents already exist): the manifest is a release cache,
    // not a mailbox binding, but one file-writing rule is still better than two.
    crate::write_private(path, bytes.as_bytes())
}

fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// A name usable as one path component under the target directory.
fn is_safe_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name.contains('/')
        && !name.contains('\\')
        && !name.contains('\0')
}

fn not_a_directory(path: &Path, what: &str) -> StoreError {
    StoreError::Io(
        std::io::Error::new(
            ErrorKind::NotADirectory,
            format!("{what} is not a directory"),
        ),
        path.to_path_buf(),
    )
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn temp_paths(tag: &str) -> (PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!(
            "aimail-resources-test-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("clock")
                .as_nanos()
        ));
        (root.join("source"), root.join("target"))
    }

    fn write_source(source: &Path, name: &str, text: &str) {
        std::fs::create_dir_all(source).expect("source dir");
        std::fs::write(source.join(name), text).expect("source file");
    }

    fn manifest_of(target: &Path) -> BTreeMap<String, String> {
        let raw = std::fs::read_to_string(target.join(MANIFEST)).expect("manifest");
        serde_json::from_str(&raw).expect("manifest JSON")
    }

    #[test]
    fn copies_missing_files_and_writes_a_sorted_manifest() {
        let (source, target) = temp_paths("copy");
        write_source(&source, "b.md", "# b\n");
        write_source(&source, "a.md", "# a\n");
        write_source(&source, "ignored.txt", "not a resource\n");
        std::fs::create_dir_all(source.join("nested")).expect("nested source");
        std::fs::write(source.join("nested/c.md"), "# c\n").expect("nested file");

        let counts = release_dir(&source, &target).expect("release");
        assert_eq!(
            counts,
            ReleaseCounts {
                copied: 2,
                updated: 0,
                skipped: 0
            }
        );
        assert_eq!(
            std::fs::read_to_string(target.join("a.md")).expect("a"),
            "# a\n"
        );
        assert_eq!(
            std::fs::read_to_string(target.join("b.md")).expect("b"),
            "# b\n"
        );
        assert!(!target.join("ignored.txt").exists());
        assert!(!target.join("nested").exists());

        let manifest = manifest_of(&target);
        assert_eq!(
            manifest,
            BTreeMap::from([
                ("a.md".to_string(), sha256_hex(b"# a\n")),
                ("b.md".to_string(), sha256_hex(b"# b\n")),
            ])
        );
        let raw = std::fs::read_to_string(target.join(MANIFEST)).expect("manifest text");
        assert_eq!(
            raw,
            format!(
                "{{\n  \"a.md\": \"{}\",\n  \"b.md\": \"{}\"\n}}\n",
                sha256_hex(b"# a\n"),
                sha256_hex(b"# b\n")
            )
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(target.join(MANIFEST))
                .expect("manifest stat")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600, "the release manifest is private");
        }
    }

    #[test]
    fn second_release_skips_same_content() {
        let (source, target) = temp_paths("skip");
        write_source(&source, "a.md", "v1\n");
        release_dir(&source, &target).expect("first");
        let manifest_before =
            std::fs::read_to_string(target.join(MANIFEST)).expect("manifest before");
        let counts = release_dir(&source, &target).expect("second");
        assert_eq!(
            counts,
            ReleaseCounts {
                copied: 0,
                updated: 0,
                skipped: 1
            }
        );
        assert_eq!(
            std::fs::read_to_string(target.join(MANIFEST)).expect("manifest after"),
            manifest_before
        );
    }

    #[test]
    fn upgrades_when_source_changes_and_the_user_did_not() {
        let (source, target) = temp_paths("upgrade");
        write_source(&source, "common.md", "v1\n");
        release_dir(&source, &target).expect("first");
        write_source(&source, "common.md", "v2\n");
        let counts = release_dir(&source, &target).expect("upgrade");
        assert_eq!(
            counts,
            ReleaseCounts {
                copied: 0,
                updated: 1,
                skipped: 0
            }
        );
        assert_eq!(
            std::fs::read_to_string(target.join("common.md")).expect("target"),
            "v2\n"
        );
        assert_eq!(
            manifest_of(&target).get("common.md"),
            Some(&sha256_hex(b"v2\n"))
        );
    }

    #[test]
    fn never_overwrites_a_user_edited_file() {
        let (source, target) = temp_paths("personalized");
        write_source(&source, "common.md", "v1\n");
        release_dir(&source, &target).expect("first");
        std::fs::write(target.join("common.md"), "# my own prompt\n").expect("personalize");
        write_source(&source, "common.md", "v2\n");
        let counts = release_dir(&source, &target).expect("second");
        assert_eq!(
            counts,
            ReleaseCounts {
                copied: 0,
                updated: 0,
                skipped: 1
            }
        );
        assert_eq!(
            std::fs::read_to_string(target.join("common.md")).expect("target"),
            "# my own prompt\n"
        );
        assert_eq!(
            manifest_of(&target).get("common.md"),
            Some(&sha256_hex(b"v1\n"))
        );
    }

    #[test]
    fn no_record_never_overwrites_a_differing_target() {
        let (source, target) = temp_paths("no-record");
        write_source(&source, "common.md", "v2\n");
        std::fs::create_dir_all(&target).expect("target");
        std::fs::write(target.join("common.md"), "# mine\n").expect("target file");
        let counts = release_dir(&source, &target).expect("release");
        assert_eq!(counts.skipped, 1);
        assert_eq!(counts.updated, 0);
        assert_eq!(
            std::fs::read_to_string(target.join("common.md")).expect("target"),
            "# mine\n"
        );
        assert_eq!(
            manifest_of(&target).len(),
            0,
            "no baseline for an edited file"
        );
    }

    #[test]
    fn backfills_the_manifest_without_rewriting_an_identical_target() {
        let (source, target) = temp_paths("backfill");
        write_source(&source, "common.md", "v1\n");
        std::fs::create_dir_all(&target).expect("target");
        std::fs::write(target.join("common.md"), "v1\n").expect("target file");
        // A pre-manifest install: the file is byte-identical, so the next release must only record it.
        let before = std::fs::metadata(target.join("common.md")).expect("stat");
        let counts = release_dir(&source, &target).expect("release");
        assert_eq!(
            counts,
            ReleaseCounts {
                copied: 0,
                updated: 0,
                skipped: 1
            }
        );
        assert_eq!(
            manifest_of(&target).get("common.md"),
            Some(&sha256_hex(b"v1\n"))
        );
        let after = std::fs::metadata(target.join("common.md")).expect("stat");
        assert_eq!(before.len(), after.len());
    }

    #[test]
    fn backfills_a_stale_or_corrupt_manifest_when_content_matches() {
        let (source, target) = temp_paths("corrupt");
        write_source(&source, "common.md", "v1\n");
        std::fs::create_dir_all(&target).expect("target");
        std::fs::write(target.join("common.md"), "v1\n").expect("target file");
        std::fs::write(target.join(MANIFEST), "{not json").expect("corrupt manifest");
        let counts = release_dir(&source, &target).expect("release");
        assert_eq!(counts.skipped, 1);
        assert_eq!(
            manifest_of(&target).get("common.md"),
            Some(&sha256_hex(b"v1\n"))
        );

        // A corrupt manifest with a differing target is "no record": skip and leave both alone.
        std::fs::write(target.join("common.md"), "# mine\n").expect("target file");
        std::fs::write(target.join(MANIFEST), "{not json").expect("corrupt manifest");
        let counts = release_dir(&source, &target).expect("release");
        assert_eq!(counts.skipped, 1);
        assert_eq!(
            std::fs::read_to_string(target.join("common.md")).expect("target"),
            "# mine\n"
        );
        assert_eq!(
            std::fs::read_to_string(target.join(MANIFEST)).expect("manifest"),
            "{not json"
        );
    }

    #[test]
    fn missing_or_unreadable_directories_are_errors() {
        let (source, target) = temp_paths("errors");
        assert!(release_dir(&source, &target).is_err(), "missing source");

        std::fs::create_dir_all(&source).expect("source dir");
        let parent = source.parent().expect("parent");
        let source_file = parent.join("source-file");
        std::fs::write(&source_file, "x").expect("source file");
        assert!(
            release_dir(&source_file, &target).is_err(),
            "a file is not a source directory"
        );

        let missing_target = parent.join("file-target");
        std::fs::write(&missing_target, "x").expect("target file");
        assert!(
            release_dir(&source, &missing_target).is_err(),
            "a file is not a target directory"
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_cannot_redirect_the_release() {
        let (source, target) = temp_paths("symlinks");
        write_source(&source, "common.md", "v2\n");
        std::fs::create_dir_all(&target).expect("target");
        let outside = target.parent().expect("parent").join("outside.txt");
        std::fs::write(&outside, "v1\n").expect("outside");

        // A symlinked target must not be read-followed or overwritten, even when the manifest says
        // the external content is the last release (which would otherwise authorize an upgrade).
        std::fs::write(target.join("common.md"), "v1\n").expect("seed target");
        release_dir(&source, &target).expect("baseline");
        std::fs::remove_file(target.join("common.md")).expect("remove target");
        std::os::unix::fs::symlink(&outside, target.join("common.md")).expect("target symlink");
        let counts = release_dir(&source, &target).expect("release");
        assert_eq!(counts.skipped, 1);
        assert_eq!(
            std::fs::read_to_string(&outside).expect("outside"),
            "v1\n",
            "a target symlink must not be written through"
        );

        // A symlinked source is not a release candidate either.
        let (source_link, target_link) = temp_paths("source-symlink");
        std::fs::create_dir_all(&source_link).expect("source dir");
        let seeded = source_link.parent().expect("parent").join("seed.md");
        std::fs::write(&seeded, "seed\n").expect("seed");
        std::os::unix::fs::symlink(&seeded, source_link.join("common.md")).expect("source symlink");
        let counts = release_dir(&source_link, &target_link).expect("release");
        assert_eq!(counts.copied, 0);
        assert!(!target_link.join("common.md").exists());
    }

    #[cfg(unix)]
    #[test]
    fn names_containing_a_separator_are_not_release_candidates() {
        // On Unix a backslash is a legal filename character; on Windows it is a separator. Either
        // way it must never be joined into a target path, so the name is skipped on every host.
        let (source, target) = temp_paths("separator");
        write_source(&source, "evil\\name.md", "x\n");
        write_source(&source, "ok.md", "ok\n");
        let counts = release_dir(&source, &target).expect("release");
        assert_eq!(counts.copied, 1);
        assert!(!target.join("evil\\name.md").exists());
        assert!(target.join("ok.md").exists());
    }
}
