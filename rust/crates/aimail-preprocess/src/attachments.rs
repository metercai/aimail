//! Inbound attachments: where they land, what they are called, what gets a markdown twin (S5b-3).
//!
//! The download itself is I/O and stays with the caller (it needs the gateway client and the agent's
//! key). What is ported here is the part that decides *where a file appears on disk and under what
//! name* — and that part is load-bearing in two ways the shipped code makes easy to break:
//!
//! * **the name comes from the attachment, which is attacker-controlled.** `Path(fname).name` in
//!   the Python is a basename guard: without it a filename of `../../.ssh/authorized_keys` would
//!   write outside the message directory. The same guard is here, plus the `unnamed_attachment`
//!   fallback for an empty name.
//! * **the landing directory is per message, not per address.** `…/attch/<sanitised message id>/`
//!   is why two mails with `invoice.pdf` do not overwrite each other; a shared directory is the
//!   bug where a user's second invoice silently replaces the first.
//!
//! The month directory comes from the clock, so it is a parameter, not a `now()` call: the machine
//! that reproduces a fixture is not necessarily in the same month as the one that recorded it.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use aimail_tools::ids::sanitize_message_id;
use serde_json::Value;

/// Extensions the pipeline converts to markdown (parity: the `.docx/.xlsx/.html/.htm` tuple).
///
/// PDF is deliberately absent: the shipped code falls through to the host's PDF skill instead of
/// pretending a text extraction is faithful.
pub const MARKDOWN_EXTENSIONS: [&str; 4] = [".docx", ".xlsx", ".html", ".htm"];

/// Extensions whose text is inlined into the prompt (parity: `_TEXT_ATTACH_EXTS` / `TEXT_ATTACH_EXTS`).
pub const TEXT_EXTENSIONS: [&str; 17] = [
    ".txt",
    ".md",
    ".markdown",
    ".json",
    ".csv",
    ".eml",
    ".log",
    ".yaml",
    ".yml",
    ".toml",
    ".xml",
    ".html",
    ".py",
    ".js",
    ".ts",
    ".rs",
    ".sh",
];

/// The largest textual attachment inlined into the prompt (parity: 512 KiB).
pub const MAX_INLINE_BYTES: usize = 512 * 1024;

/// The markdown twin of one textual attachment, or `None` when there should not be one.
///
/// Three rules, each of which the shipped code learned: only listed extensions (a `.docx` is not text —
/// it needs a converter, and pretending otherwise corrupts it), only up to [`MAX_INLINE_BYTES`] (a big
/// file in a prompt is a cost with no benefit), and a fence longer than any run of backticks already in
/// the text (otherwise the text escapes its own fence and the prompt breaks).
#[must_use]
pub fn markdown_twin_text(name: &str, bytes: &[u8]) -> Option<Value> {
    let lower = name.to_lowercase();
    let suffix = &lower[lower.rfind('.')?..];
    if !TEXT_EXTENSIONS.contains(&suffix) {
        return None;
    }
    if bytes.len() > MAX_INLINE_BYTES {
        return None;
    }
    let text = String::from_utf8_lossy(bytes);
    let mut fence = String::from("```");
    while text.contains(&fence) {
        fence.push('`');
    }
    let body = text.trim_end();
    Some(serde_json::json!({
        "name": name,
        "text": format!("{fence}{}\n{body}\n{fence}", &suffix[1..]),
    }))
}

/// The markdown twin of a *converted* document (`.docx` / `.xlsx` / `.html`), or `None`.
///
/// Placeholder, deliberately internal: the converter is a kernel capability, not a host hook, so the
/// chain asks one function instead of every adapter shelling out to its own tool. Until the extraction
/// is implemented it answers `None`, which is exactly the shipped "no converter installed" behaviour —
/// the original file is still saved and still listed, it just has no text twin.
///
/// Filling this in must not change the signature: `name` is the stored attachment name, the answer is
/// the same `{name, text}` shape [`markdown_twin_text`] produces, so a converted document and a textual
/// one are indistinguishable downstream.
#[must_use]
pub fn converted_markdown(name: &str, bytes: &[u8]) -> Option<Value> {
    let _ = (name, bytes);
    None
}

/// One attachment the pipeline should download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedAttachment {
    /// The gateway-side id (`attachment_id`, else `id`).
    pub id: String,
    /// The file name as stored (basename only).
    pub filename: String,
    /// Where the bytes go.
    pub path: PathBuf,
    /// Whether a `.md` twin should be written next to it when conversion succeeds.
    pub markdown: Option<PathBuf>,
}

/// The plan for one message: the landing directory and the files to fetch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentPlan {
    /// `<home>/<YYYYMM>/attch/<sanitised message id>/`.
    pub directory: PathBuf,
    /// What to download, in payload order.
    pub items: Vec<PlannedAttachment>,
}

impl AttachmentPlan {
    /// Whether there is anything to do (an empty plan means "no download, no directory").
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

/// The landing directory for one message (`<home>/<YYYYMM>/attch/<sanitised id>/`).
///
/// `month` is supplied by the caller's clock (`YYYYMM`); a message whose id is empty still gets a
/// directory, keyed `unknown`, so the files of two id-less mails cannot collide with a real one.
#[must_use]
pub fn landing_directory(home: &Path, month: &str, message_id: &str) -> PathBuf {
    let key = sanitize_message_id(message_id);
    let key = if key.is_empty() {
        "unknown".to_string()
    } else {
        key
    };
    home.join(month).join("attch").join(key)
}

/// Plan the downloads for one payload (parity: the attachment block in `preprocess_mail_payload`).
///
/// Non-object entries are skipped, an entry without an id is skipped (there is nothing to request),
/// and an entry whose name is empty or resolves to a directory separator is stored as
/// `unnamed_attachment` — the three ways the shipped loop continues instead of failing a delivery.
#[must_use]
pub fn plan(home: &Path, month: &str, payload: &Value) -> AttachmentPlan {
    let message_id = payload
        .get("message_id")
        .and_then(|value| value.as_str())
        .unwrap_or("");
    let directory = landing_directory(home, month, message_id);
    let mut items = Vec::new();
    if let Some(Value::Array(list)) = payload.get("attachments") {
        for entry in list {
            let Some(object) = entry.as_object() else {
                continue;
            };
            let id = object
                .get("attachment_id")
                .or_else(|| object.get("id"))
                .and_then(|value| value.as_str())
                .unwrap_or("")
                .trim()
                .to_string();
            if id.is_empty() {
                continue;
            }
            let raw_name = object
                .get("filename")
                .or_else(|| object.get("name"))
                .and_then(|value| value.as_str())
                .unwrap_or("");
            let filename = safe_file_name(raw_name);
            let path = directory.join(&filename);
            let markdown = markdown_twin(&filename).map(|name| directory.join(name));
            items.push(PlannedAttachment {
                id,
                filename,
                path,
                markdown,
            });
        }
    }
    AttachmentPlan { directory, items }
}

/// The basename of an attachment name, with the shipped fallback.
///
/// `../..` and `/` are both stripped by taking the last path component; a name that is only
/// separators becomes `unnamed_attachment`, never the directory itself.
#[must_use]
pub fn safe_file_name(raw: &str) -> String {
    let trimmed = raw.trim();
    let base = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .trim()
        .to_string();
    if base.is_empty() || base == "." || base == ".." {
        "unnamed_attachment".to_string()
    } else {
        base
    }
}

/// The `.md` twin a convertible attachment gets, or `None` for everything else.
#[must_use]
fn markdown_twin(filename: &str) -> Option<String> {
    let lower = filename.to_lowercase();
    if !MARKDOWN_EXTENSIONS.iter().any(|ext| lower.ends_with(ext)) {
        return None;
    }
    let stem = match filename.rfind('.') {
        Some(index) if index > 0 => &filename[..index],
        _ => filename,
    };
    Some(format!("{stem}.md"))
}

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use serde_json::json;

    fn home() -> PathBuf {
        PathBuf::from("/home/user/.aimail")
    }

    #[test]
    fn the_directory_is_per_message_and_sharded_by_month() {
        let payload = json!({"message_id": "<0061ee@test.local>"});
        let plan = plan(&home(), "202612", &payload);
        assert_eq!(
            plan.directory,
            PathBuf::from("/home/user/.aimail/202612/attch/0061ee_test.local")
        );
        assert!(plan.is_empty(), "no attachments ⇒ nothing to do");
    }

    #[test]
    fn an_empty_message_id_still_gets_its_own_directory() {
        let plan = plan(&home(), "202612", &json!({}));
        assert_eq!(
            plan.directory,
            PathBuf::from("/home/user/.aimail/202612/attch/unknown")
        );
    }

    #[test]
    fn a_hostile_filename_cannot_escape_the_message_directory() {
        let payload = json!({
            "message_id": "m1",
            "attachments": [{"attachment_id": "a1", "filename": "../../.ssh/authorized_keys"}]
        });
        let plan = plan(&home(), "202612", &payload);
        let item = &plan.items[0];
        assert_eq!(item.filename, "authorized_keys");
        assert_eq!(
            item.path,
            PathBuf::from("/home/user/.aimail/202612/attch/m1/authorized_keys")
        );
    }

    #[test]
    fn an_empty_or_dot_name_falls_back_to_the_shipped_default() {
        assert_eq!(safe_file_name(""), "unnamed_attachment");
        assert_eq!(safe_file_name(".."), "unnamed_attachment");
        assert_eq!(safe_file_name(" / "), "unnamed_attachment");
        assert_eq!(safe_file_name("  report.pdf  "), "report.pdf");
    }

    #[test]
    fn three_ways_of_skipping_an_entry_are_all_skips() {
        let payload = json!({
            "message_id": "m1",
            "attachments": [
                "not-an-object",
                {"filename": "no-id.pdf"},
                {"attachment_id": "a1", "filename": "kept.pdf"}
            ]
        });
        let plan = plan(&home(), "202612", &payload);
        assert_eq!(plan.items.len(), 1);
        assert_eq!(plan.items[0].id, "a1");
        assert_eq!(plan.items[0].filename, "kept.pdf");
    }

    #[test]
    fn the_id_can_be_spelled_either_way_and_the_name_too() {
        let payload = json!({
            "message_id": "m1",
            "attachments": [{"id": "a2", "name": "legacy.pdf"}]
        });
        let plan = plan(&home(), "202612", &payload);
        assert_eq!(plan.items[0].id, "a2");
        assert_eq!(plan.items[0].filename, "legacy.pdf");
    }

    #[test]
    fn convertible_documents_get_a_markdown_twin_and_pdf_does_not() {
        let payload = json!({
            "message_id": "m1",
            "attachments": [
                {"attachment_id": "a1", "filename": "Spec.DOCX"},
                {"attachment_id": "a2", "filename": "sheet.xlsx"},
                {"attachment_id": "a3", "filename": "page.html"},
                {"attachment_id": "a4", "filename": "page.htm"},
                {"attachment_id": "a5", "filename": "contract.pdf"},
                {"attachment_id": "a6", "filename": "notes.txt"}
            ]
        });
        let plan = plan(&home(), "202612", &payload);
        let twins: Vec<Option<String>> = plan
            .items
            .iter()
            .map(|item| {
                item.markdown
                    .as_ref()
                    .map(|path| path.file_name().unwrap().to_string_lossy().to_string())
            })
            .collect();
        assert_eq!(
            twins,
            vec![
                Some("Spec.md".to_string()),
                Some("sheet.md".to_string()),
                Some("page.md".to_string()),
                Some("page.md".to_string()),
                None,
                None
            ],
            "PDF and plain text are not converted (a host skill handles them)"
        );
    }

    #[test]
    fn two_messages_with_the_same_filename_do_not_collide() {
        let first = plan(
            &home(),
            "202612",
            &json!({"message_id": "m1", "attachments": [{"id": "a", "filename": "invoice.pdf"}]}),
        );
        let second = plan(
            &home(),
            "202612",
            &json!({"message_id": "m2", "attachments": [{"id": "a", "filename": "invoice.pdf"}]}),
        );
        assert_ne!(first.items[0].path, second.items[0].path);
    }

    #[test]
    fn a_non_list_attachments_field_is_not_an_error() {
        for value in [json!({}), json!("none"), json!(null), json!(3)] {
            let payload = json!({"message_id": "m1", "attachments": value});
            assert!(plan(&home(), "202612", &payload).is_empty());
        }
    }
}
#[cfg(test)]
mod markdown_tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn a_text_attachment_gets_a_fenced_twin() {
        let twin = markdown_twin_text("note.md", b"# title\n").expect("twin");
        assert_eq!(twin["name"], "note.md");
        assert_eq!(twin["text"], "```md\n# title\n```");
    }

    #[test]
    fn the_fence_outgrows_backticks_in_the_text() {
        let twin = markdown_twin_text("x.txt", b"``` inside").expect("twin");
        let text = twin["text"].as_str().expect("text");
        assert!(text.starts_with("````"), "the fence must be longer: {text}");
        assert!(text.ends_with("````"));
    }

    #[test]
    fn a_document_or_a_huge_file_gets_no_twin() {
        assert!(
            markdown_twin_text("report.docx", b"PK..").is_none(),
            "binary needs a converter"
        );
        assert!(markdown_twin_text("no-extension", b"x").is_none());
        let big = vec![b'x'; MAX_INLINE_BYTES + 1];
        assert!(
            markdown_twin_text("big.txt", &big).is_none(),
            "too large to inline"
        );
    }
}
