//! Where a mail's attachments land, and how their bytes are written.
//!
//! Four call sites did this themselves (Python inbound and outbound, TypeScript inbound and outbound)
//! and they disagreed in the way that matters: two wrote the file with the process umask (`0644`),
//! two tightened it afterwards, and one of those only after a `chmod` that a crash could skip. The
//! layout was identical in all four — `{mail dir}/{yyyymm}/attch/{safe mid}/` — which is the signature
//! of a rule that belongs in one place.
//!
//! Attachment files are **mail content**, so they follow the same rule as the snapshots beside them:
//! parents `0700`, the file `0600` at creation, written through a unique temp and renamed. They are
//! written as bytes, never as a string: an attachment is routinely a `.docx` or a PDF, and a round trip
//! through UTF-8 would corrupt it while looking like it worked.

use std::path::{Path, PathBuf};

use crate::StoreError;

/// The directory one mail's attachments live in: `{mail dir}/{yyyymm}/attch/{safe mid}/`.
#[must_use]
pub fn dir(mail_dir: &Path, yyyymm: &str, message_id: &str) -> PathBuf {
    mail_dir
        .join(yyyymm)
        .join("attch")
        .join(aimail_contract::sanitize_message_id(message_id))
}

/// One attachment file. `file_name` is reduced to its base name: the name comes from a mail header,
/// and a header is not allowed to choose a directory.
#[must_use]
pub fn path(mail_dir: &Path, yyyymm: &str, message_id: &str, file_name: &str) -> PathBuf {
    dir(mail_dir, yyyymm, message_id).join(base_name(file_name))
}

/// The declared name, without any path part. An empty result falls back to `attachment`, because a
/// directory entry with no name is not a file.
fn base_name(file_name: &str) -> String {
    Path::new(file_name).file_name().map_or_else(
        || "attachment".to_string(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Write attachment bytes: `0700` directories, `0600` at creation, atomic rename. Returns the path.
pub fn save(
    mail_dir: &Path,
    yyyymm: &str,
    message_id: &str,
    file_name: &str,
    bytes: &[u8],
) -> Result<PathBuf, StoreError> {
    let target = path(mail_dir, yyyymm, message_id, file_name);
    if let Some(parent) = target.parent() {
        crate::create_private_dirs(parent)?;
    }
    crate::write_private(&target, bytes)?;
    Ok(target)
}

/// Copy an existing file into the attachment directory under `file_name` (its own name by default).
pub fn copy_from(
    mail_dir: &Path,
    yyyymm: &str,
    message_id: &str,
    file_name: &str,
    source: &Path,
) -> Result<PathBuf, StoreError> {
    let bytes =
        std::fs::read(source).map_err(|error| StoreError::Io(error, source.to_path_buf()))?;
    save(mail_dir, yyyymm, message_id, file_name, &bytes)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn mail_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "aimail-attach-{tag}-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[cfg(unix)]
    #[test]
    fn the_layout_and_the_permissions_are_the_ones_the_sdks_wrote() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = mail_dir("layout");
        let written = save(&root, "202612", "<a@b>", "report.pdf", b"%PDF-1.4\n").expect("save");
        assert_eq!(
            written,
            root.join("202612")
                .join("attch")
                .join("a_b")
                .join("report.pdf")
        );
        assert_eq!(std::fs::read(&written).expect("read"), b"%PDF-1.4\n");
        let file = std::fs::metadata(&written)
            .expect("stat")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(
            file, 0o600,
            "an attachment is mail content: 0600 at creation"
        );
        let parent = std::fs::metadata(written.parent().expect("parent"))
            .expect("stat")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(parent, 0o700);
    }

    #[test]
    fn a_header_name_cannot_choose_a_directory() {
        let root = mail_dir("traversal");
        let written = save(&root, "202612", "m1", "../../etc/passwd", b"x").expect("save");
        assert_eq!(
            written,
            root.join("202612").join("attch").join("m1").join("passwd")
        );
    }

    #[test]
    fn bytes_survive_a_binary_round_trip() {
        // The reason this takes `&[u8]`: a `.docx` through a string is silently corrupted.
        let root = mail_dir("binary");
        let bytes: Vec<u8> = (0u8..=255).collect();
        let written = save(&root, "202612", "m1", "blob.bin", &bytes).expect("save");
        assert_eq!(std::fs::read(&written).expect("read"), bytes);
    }

    #[test]
    fn copying_a_local_file_keeps_its_bytes_and_takes_the_given_name() {
        let root = mail_dir("copy");
        let source = root.join("source.txt");
        std::fs::write(&source, b"hello").expect("write");
        let copied = copy_from(&root, "202612", "m1", "renamed.txt", &source).expect("copy");
        assert_eq!(
            copied.file_name().and_then(|n| n.to_str()),
            Some("renamed.txt")
        );
        assert_eq!(std::fs::read(&copied).expect("read"), b"hello");
    }
}
