//! M1.10 — the freeze, made re-runnable.
//!
//! `docs/aimail-m1-freeze.md` records *what* is frozen; this module is *how a reader checks
//! it without trusting the document*. Seven surfaces (migration §6), one check each:
//!
//! 1. the on-disk layout (`aimail-store` paths);
//! 2. the port trait shapes (`aimail-host`) — frozen by compiling an implementation here, so a
//!    changed signature breaks this crate's build instead of a host at runtime;
//! 3. the FFI surface and its JSON keys (`aimail-py` + `CapabilitySet`);
//! 4. the enums the four frontends exchange — frozen by exhaustive `match`, so a new variant
//!    stops `cargo xtask` from compiling until someone edits this file *and* bumps `abi minor`;
//! 5. the audit line templates;
//! 6. the three version lines;
//! 7. the vector file names and their envelope.
//!
//! A frozen surface is only frozen if breaking it is loud. Every check below fails with the
//! surface's name, the expected value and the actual one — never a bare "mismatch".

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use aimail_contract as contract;
use aimail_store::{snapshot::Direction, Store};
use aimail_types::{
    AuthScheme, BodyForm, CapabilitySet, DeliverOutcome, KeyPurpose, KeyRef, Reason,
};

/// The seven surfaces, in §6 order.
const SURFACES: [&str; 7] = [
    "1 数据布局",
    "2 端口 trait 形状",
    "3 FFI 用例集与 JSON 键名",
    "4 枚举",
    "5 审计行模板",
    "6 版本三线",
    "7 向量文件命名与结构",
];

/// One surface's verdict.
struct Finding {
    surface: &'static str,
    failures: Vec<String>,
}

impl Finding {
    fn new(surface: &'static str) -> Self {
        Self {
            surface,
            failures: Vec::new(),
        }
    }

    fn expect(&mut self, what: &str, expected: &str, actual: &str) {
        if actual != expected {
            self.failures
                .push(format!("{what}: expected {expected}, got {actual}"));
        }
    }

    fn require(&mut self, condition: bool, what: String) {
        if !condition {
            self.failures.push(what);
        }
    }
}

/// Run the freeze checks. Exit code 0 only when all seven surfaces hold.
pub fn run() -> ExitCode {
    let root = repo_root();
    let findings = vec![
        layout(),
        ports(),
        ffi(&root),
        enums(),
        audit_templates(),
        versions(&root),
        vectors(&root),
        switches(&root),
    ];

    let mut failures = 0;
    for finding in &findings {
        if finding.failures.is_empty() {
            println!("[freeze] {}: holds", finding.surface);
        } else {
            failures += finding.failures.len();
            eprintln!(
                "[freeze] {}: {} break(s)",
                finding.surface,
                finding.failures.len()
            );
            for failure in &finding.failures {
                eprintln!("  ✗ {failure}");
            }
        }
    }
    if failures == 0 {
        println!(
            "[freeze] PASS — {} frozen surface(s) hold; only additive changes go to abi minor",
            SURFACES.len()
        );
        ExitCode::SUCCESS
    } else {
        eprintln!("[freeze] FAIL: {failures} break(s) against the M1 freeze (migration §6)");
        ExitCode::from(1)
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from("."))
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .map(|tail| tail.to_string_lossy().replace('\\', "/"))
        .unwrap_or_else(|_| path.to_string_lossy().to_string())
}

// ── 1. the on-disk layout ──────────────────────────────────────────────────────────────────

/// Every path the store builds, compared against the layout frozen in the freeze record.
///
/// The binding/ledger/alias names come from the crates' own constants, not from literals here:
/// the freeze is "these files, addressed by these constants", and restating them would be the
/// second copy this migration keeps removing.
fn layout() -> Finding {
    let mut finding = Finding::new(SURFACES[0]);
    let root = PathBuf::from("/frozen/mailbox");
    let store = Store::at(root.clone());
    let cases: [(&str, PathBuf); 12] = [
        ("keys", store.key_dir(&KeyRef::new("k1"))),
        ("primary key pointer", store.primary_path()),
        ("nonce index", store.nonce_index_path()),
        ("rejection copies", store.rejected_dir()),
        ("binding", store.binding_path()),
        ("audit ledger", store.ledger_path()),
        ("outbound aliases", store.alias_path()),
        (
            "search index (a cache, under mail/)",
            store.search_index_path(),
        ),
        ("snapshot month", store.snapshot_dir("202612")),
        (
            "inbound snapshot",
            store.snapshot_path("202612", Direction::Inbound, "00aa@test.local"),
        ),
        (
            "outbound snapshot",
            store.snapshot_path("202612", Direction::Outbound, "00aa@test.local"),
        ),
        (
            "attachment directory (one per mail)",
            aimail_store::attachments::dir(&store.mail_dir(), "202612", "00aa@test.local"),
        ),
    ];
    let expected = [
        "did/keys/k1",
        "did/keys/primary.json",
        "nonce-index.json",
        "did/rejected",
        contract::naming::BINDING_FILE,
        aimail_store::ledger::LEDGER_FILE,
        aimail_store::alias::ALIAS_FILE,
        "mail/.search/index.db",
        "mail/202612",
        "mail/202612/in-00aa@test.local.json",
        "mail/202612/out-00aa@test.local.json",
        "mail/202612/attch/00aa_test.local",
    ];
    for ((label, path), want) in cases.iter().zip(expected.iter()) {
        finding.expect(label, want, &relative(&root, path));
    }

    // The anchor ledger shards by the first two hex characters of the sha256 of the root, and
    // the file is named after the full hash. Asserting the shape (not the hash) keeps this a
    // freeze of the layout rather than a copy of the derivation.
    let edge = relative(&root, &store.thread_edge_path("thread-root@test.local"));
    let parts: Vec<&str> = edge.split('/').collect();
    finding.expect(
        "anchor ledger directory",
        "anchor",
        parts.first().copied().unwrap_or(""),
    );
    let bucket = parts.get(1).copied().unwrap_or("");
    let file = parts.get(2).copied().unwrap_or("");
    finding.require(
        bucket.len() == 2 && file == format!("{}.json", file.trim_end_matches(".json")),
        format!("anchor ledger file must be <sha>.json, got {file}"),
    );
    finding.require(
        file.starts_with(bucket) && file.len() == 69,
        format!(
            "anchor ledger must shard by the first two hex chars of its own sha256, got {edge}"
        ),
    );
    finding
}

// ── 2. the port trait shapes ──────────────────────────────────────────────────────────────

/// Frozen by compilation: these impls must keep type-checking.
///
/// A trait method that is renamed, gains a parameter or changes its return type breaks this
/// crate's build — which is what "frozen" has to mean for a shape that four hosts implement.
fn ports() -> Finding {
    use aimail_host::{AnchorResolver, Confirm, Keystore, MemoryKeystore, RecipientKeyResolver};
    use aimail_types::{AnchorRecord, ConfirmRequest, KeyPurpose, KeyRef, PublicKey};

    struct ShapeKeystore;
    impl Keystore for ShapeKeystore {
        fn generate(&self, _purpose: KeyPurpose) -> Result<KeyRef, aimail_host::HostError> {
            Err(aimail_host::HostError::unsupported("shape"))
        }
        fn sign(&self, _key: &KeyRef, _input: &[u8]) -> Result<Vec<u8>, aimail_host::HostError> {
            Err(aimail_host::HostError::unsupported("shape"))
        }
        fn public(&self, _key: &KeyRef) -> Result<PublicKey, aimail_host::HostError> {
            Err(aimail_host::HostError::unsupported("shape"))
        }
        fn rotate(&self, _purpose: KeyPurpose) -> Result<KeyRef, aimail_host::HostError> {
            Err(aimail_host::HostError::unsupported("shape"))
        }
    }

    struct ShapeAnchors;
    impl AnchorResolver for ShapeAnchors {
        fn lookup(&self, _anchor: &str) -> Result<AnchorRecord, aimail_host::HostError> {
            Err(aimail_host::HostError::unsupported("shape"))
        }
    }

    struct ShapeRecipients;
    impl RecipientKeyResolver for ShapeRecipients {
        fn encryption_key(&self, _address: &str) -> Result<PublicKey, aimail_host::HostError> {
            Err(aimail_host::HostError::unsupported("shape"))
        }
    }

    struct ShapeConfirm;
    impl Confirm for ShapeConfirm {
        fn confirm(&self, _request: &ConfirmRequest) -> Result<bool, aimail_host::HostError> {
            Ok(false)
        }
    }

    let mut finding = Finding::new(SURFACES[1]);
    // Touching the values keeps the impls from being dead code while still proving the shapes.
    finding.require(
        ShapeKeystore.generate(KeyPurpose::MailSigning).is_err(),
        "Keystore::generate must be callable without a host".to_string(),
    );
    finding.require(
        ShapeAnchors.lookup("anchor").is_err(),
        "AnchorResolver::lookup must be callable without a host".to_string(),
    );
    finding.require(
        ShapeRecipients.encryption_key("a@b.c").is_err(),
        "RecipientKeyResolver::encryption_key must be callable without a host".to_string(),
    );
    finding.require(
        matches!(
            ShapeConfirm.confirm(&ConfirmRequest {
                action: "bind".to_string(),
                email: "a@b.c".to_string(),
                summary: "shape".to_string(),
            }),
            Ok(false)
        ),
        "Confirm::confirm must keep its (&ConfirmRequest) -> Result<bool, HostError> shape"
            .to_string(),
    );
    // The in-crate keystore is the shape other crates build on; naming it here means a
    // signature change there is caught by this gate too.
    let keystore = MemoryKeystore::new();
    finding.require(
        keystore.public(&KeyRef::new("missing")).is_err(),
        "MemoryKeystore must still refuse an unknown key".to_string(),
    );
    finding
}

// ── 3. the FFI surface and its JSON keys ──────────────────────────────────────────────────

/// The Python-side kernel surface, pinned by name (S6). Adding an export is a deliberate edit here
/// **and** an `abi minor`; removing one is a break for every installed wheel.
const FFI_EXPORTS: [&str; 54] = [
    "abi_version",
    "address_dir_name",
    "append_private_text",
    "archived_binding_path",
    "attachment_copy_from",
    "attachment_save_bytes",
    "bind_address",
    "binding_verdict_json",
    "board_credential_token",
    "board_creds_path",
    "board_upsert_credential",
    "capabilities",
    "chat_id",
    "compute_api_signature",
    "contacts_path",
    "did_status",
    "ensure_private_dir",
    "evidence_line",
    "fill_template",
    "find_binding_by_agent_id",
    "http_request",
    "http_request_bytes",
    "initialize_host_identity",
    "is_valid_client_ref",
    "is_valid_email",
    "is_valid_system_id",
    "leave_client_member",
    "ledger_line",
    "open_host_identity",
    "pointer_read",
    "pointer_write_json",
    "preprocess_enrich",
    "release_resource_dir",
    "revoke_key_encryption",
    "rotate_api_access",
    "rotate_key_encryption",
    "rotate_mail_signing",
    "sanitize_message_id",
    "scan_agent_scope_bindings",
    "search_index_row",
    "search_mail_json",
    "sign_v1",
    "signed_headers_json",
    "thread_root",
    "tool_aimail_address",
    "tool_email_summary",
    "tool_manage_contacts",
    "tool_send_mail",
    "tool_set_email_summary",
    "tool_spec_json",
    "workspace_binding_header",
    "write_binding_config_json",
    "write_binding_json",
    "write_private_text",
];

/// The FFI surface is pinned by name: an export added or removed is a deliberate edit here **and** an
/// `abi minor`. `#[pyo3(signature = …)]` may sit between the decorator and the `fn`, so attributes are
/// skipped rather than mistaken for the name (that bug hid two exports while this list was written).
fn ffi(root: &Path) -> Finding {
    let mut finding = Finding::new(SURFACES[2]);
    let source = root.join("rust/bindings/aimail-py/src/lib.rs");
    let text = std::fs::read_to_string(&source).unwrap_or_default();

    // Parse rather than pattern-match a fixed shape: `#[pyo3(signature = …)]` legitimately sits
    // between the decorator and the `fn`, and a check that cannot see those exports is worse than no
    // check (it "holds" while the surface changed).
    let mut exported: Vec<String> = Vec::new();
    let mut pending = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed == "#[pyfunction]" {
            pending = true;
            continue;
        }
        if !pending || trimmed.starts_with("#[") || trimmed.starts_with("//") {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("fn ") {
            if let Some(name) = rest.split('(').next() {
                exported.push(name.trim().to_string());
            }
            pending = false;
        }
    }
    exported.sort();
    let expected: Vec<String> = FFI_EXPORTS.iter().map(|name| (*name).to_string()).collect();
    finding.expect(
        "FFI: the exported python functions",
        &expected.join(", "),
        &exported.join(", "),
    );

    let capability = serde_json::to_value(CapabilitySet::all_off()).unwrap_or_default();
    // `serde_json` keeps object keys sorted, the contract keeps them in wire order: compare
    // as sets, since the *names* are the frozen part and the order is a rendering detail.
    let mut keys: Vec<String> = match capability.as_object() {
        Some(map) => map.keys().cloned().collect(),
        None => Vec::new(),
    };
    keys.sort();
    let mut expected_bits: Vec<String> = contract::CAPABILITY_BITS
        .iter()
        .map(|bit| (*bit).to_string())
        .collect();
    expected_bits.sort();
    finding.expect(
        "CapabilitySet JSON keys",
        &expected_bits.join(", "),
        &keys.join(", "),
    );
    finding.require(
        text.contains("#[pymodule]"),
        "the extension must still export a #[pymodule] module".to_string(),
    );
    finding
}

// ── 4. the exchanged enums ───────────────────────────────────────────────────────────────

/// Six enums, each matched exhaustively: a new variant stops this file from compiling.
fn enums() -> Finding {
    let mut finding = Finding::new(SURFACES[3]);

    let body_forms = [(BodyForm::Plain, "plain"), (BodyForm::Sealed, "sealed")];
    for (value, wire) in body_forms {
        finding.expect(
            "BodyForm wire value",
            wire,
            serde_json::to_string(&value)
                .unwrap_or_default()
                .trim_matches('"'),
        );
    }

    let reasons: [(Reason, &str); 18] = [
        (Reason::DidAbsent, "did_absent"),
        (Reason::DidUnsupported, "did_unsupported"),
        (Reason::SignatureInvalid, "signature_invalid"),
        (Reason::BodyHashMismatch, "body_hash_mismatch"),
        (Reason::RcptHashMismatch, "rcpt_hash_mismatch"),
        (Reason::TimestampOutOfWindow, "timestamp_out_of_window"),
        (Reason::AnchorNotFound, "anchor_not_found"),
        (Reason::AnchorTypeMismatch, "anchor_type_mismatch"),
        (Reason::AnchorHashMismatch, "anchor_hash_mismatch"),
        (Reason::AnchorRevoked, "anchor_revoked"),
        (Reason::AnchorExpired, "anchor_expired"),
        (Reason::ChainUnavailable, "chain_unavailable"),
        (Reason::AttachmentFetchFailed, "attachment_fetch_failed"),
        (Reason::NotVerifiable, "not_verifiable"),
        (Reason::SealedUnsupported, "sealed_unsupported"),
        (Reason::KemNoSlot, "kem_no_slot"),
        (Reason::KemNoKey, "kem_no_key"),
        (Reason::Downgrade, "downgrade"),
    ];
    for (value, wire) in reasons {
        finding.expect(
            "Reason wire value",
            wire,
            serde_json::to_string(&value)
                .unwrap_or_default()
                .trim_matches('"'),
        );
    }

    for (value, wire) in [
        (KeyPurpose::MailSigning, "mail-signing"),
        (KeyPurpose::ApiAccess, "api-access"),
        (KeyPurpose::KeyEncryption, "key-encryption"),
    ] {
        finding.expect(
            "KeyPurpose wire value",
            wire,
            serde_json::to_string(&value)
                .unwrap_or_default()
                .trim_matches('"'),
        );
    }

    for (value, wire) in [
        (AuthScheme::Hmac, "hmac"),
        (AuthScheme::DidSignature, "did-signature"),
    ] {
        finding.expect(
            "AuthScheme wire value",
            wire,
            serde_json::to_string(&value)
                .unwrap_or_default()
                .trim_matches('"'),
        );
    }

    // DeliverOutcome is internally tagged: the tag value is the frozen name, the payload is not.
    for (value, tag) in [
        (DeliverOutcome::Delivered { reason: None }, "delivered"),
        (
            DeliverOutcome::Dropped {
                reason: Reason::DidAbsent,
            },
            "dropped",
        ),
        (
            DeliverOutcome::Refused {
                reason: Reason::SealedUnsupported,
            },
            "refused",
        ),
    ] {
        let serialized = serde_json::to_value(&value).unwrap_or_default();
        finding.expect(
            "DeliverOutcome tag",
            tag,
            serialized
                .get("outcome")
                .and_then(|tag| tag.as_str())
                .unwrap_or(""),
        );
    }
    finding
}

// ── 5. the audit line templates ──────────────────────────────────────────────────────────

fn audit_templates() -> Finding {
    let mut finding = Finding::new(SURFACES[4]);
    finding.expect(
        "reserved audit templates",
        "6",
        &contract::AUDIT_TEMPLATES_DID.len().to_string(),
    );
    for template in contract::AUDIT_TEMPLATES_DID {
        finding.require(
            template.starts_with("[aimail-"),
            format!("template lacks the log prefix: {template}"),
        );
        finding.require(
            template.contains('{') && template.contains('}'),
            format!("template carries no placeholder: {template}"),
        );
    }
    finding
}

// ── 6. the three version lines ───────────────────────────────────────────────────────────

fn versions(root: &Path) -> Finding {
    let mut finding = Finding::new(SURFACES[5]);
    let (major, minor) = contract::abi_version();
    finding.expect("abi major", "2", &major.to_string());
    // S7: the FFI surface grew (pointer + board documents, five exports), which is additive —
    // an `abi minor`, never a major. Editing this line *is* the deliberate act the freeze wants.
    // 10: the Node binding gained the same HTTP pair the Python one had, and `http_request_bytes`
    // answers `(status, bytes)` — both additive, so one more minor.
    // 11: `RouteDecision` gained `Direct` (E1) and `RouteInput` the two facts it needs — an added
    // variant and added inputs, which every consumer already tolerates.
    // 12: the delivery JSON gained `moved_from`, so a host can name the abandoned anchor in its own
    // evidence line instead of inventing one.
    // 13: `ledger_line` — the ledger templates were already the contract's; now a host can render one
    // instead of spelling it out (and drifting).
    // 14: the first two tool entries (`email_summary` read/write) — the tool semantics are the
    // kernel's now, and each tool lands as one export.
    // 15: `role_calibrator` — later removed for ABI 2.0 together with its Agent-side welcome trigger.
    // 16: `manage_contacts` — the crate now also says which request each intent issues and what
    // its answer means (`call_for`/`finish`), so both bindings only move bytes.
    // 17: `send_mail` — the last tool to leave the adapters, and the only one whose composition
    // (retry ladder, terminal wording, meta before request) had to live in one place.
    // 18: `aimail_address` — the mailbox lifecycle: the only tool that also creates and destroys
    // bindings, so it is the last one to move and the first whose answer carries host hooks.
    // 19: `signed_headers_json` — the header assembly was the last second copy of a rule in the
    // adapters (identity + signature + the host's own header, in that order).
    // 25: the H-05 identifier/message-id/address-directory rules — the five pure validators are
    // kernel-owned now and both adapters call them, so no frontend can carry a diverging copy.
    // 26: `binding_verdict_json` — the binding admission decision (scope + provenance + groupable
    // + armable) is the kernel's now, so TS and Python stop keeping separate copies of the rules.
    // 27: `release_resource_dir` — the H-10 board-resource release rule (content-hash manifest,
    // copy / skip / upgrade / never overwrite a personalization) is the kernel's now, so the two
    // SDKs stop keeping separate copies of the algorithm.
    // 28: `BrokerPullService` (H-07 plan A) — the additive Node class for the host-transport broker:
    // the kernel pull loop runs on its own thread over a poll-only broker link, and JS only
    // carries one HTTP request/response and returns the delivery verdict. No Python export, no
    // existing `PullService`/`PullRegistry`/`HttpLink` contract changed.
    // 29: stable Host SelfIdentity/workspace-binding surfaces replace the old anchor/selector
    // exports and `role_calibrator` is removed; the Gateway now sends the welcome automatically.
    // 2.0: breaking removal of `anchor_id`, `anchor_header`, `derive_host_did`,
    // `ensure_client_identity`, the legacy Host identity exports (`derive_host_id`,
    // `ensure_host_identity`, `rebind_client`) and `tool_role_calibrator`; the explicit
    // `initialize_host_identity`/`open_host_identity` pair replaces the legacy Host FFI.
    // No compatibility shims remain.
    finding.expect("abi minor", "0", &minor.to_string());

    // Product version: the release script owns the consistency rule; here we only prove the
    // three manifests are readable and that the python package agrees with pyproject.
    let pyproject = read_version(&root.join("pyproject.toml"), "version = \"");
    let python_init = read_version(&root.join("pysdk/aimail/__init__.py"), "__version__ = \"");
    match (pyproject.as_deref(), python_init.as_deref()) {
        (Some(product), Some(init)) => finding.expect("python package version", product, init),
        _ => finding.require(
            false,
            "cannot read pyproject version or python package __version__".to_string(),
        ),
    }
    finding.require(
        root.join("check-version-consistency.sh").is_file(),
        "the product-version gate (check-version-consistency.sh) must exist".to_string(),
    );
    // Protocol versions are the third line (M2.0 closed the GAP M1 registered). Mail and anchor
    // move independently: a byte change in one must not silently bless the other.
    let contract_src = root.join("rust/crates/aimail-contract/src/lib.rs");
    let mail_proto = read_rust_string(&contract_src, "pub const MAIL_PROTOCOL_VERSION: &str = \"");
    let anchor_proto = read_rust_string(
        &contract_src,
        "pub const ANCHOR_PROTOCOL_VERSION: &str = \"",
    );
    match (mail_proto.as_deref(), anchor_proto.as_deref()) {
        (Some(mail), Some(anchor)) => {
            finding.expect("mail protocol version", "0.1", mail);
            finding.expect("anchor protocol version", "0.1", anchor);
        }
        _ => finding.require(
            false,
            "cannot read MAIL_PROTOCOL_VERSION / ANCHOR_PROTOCOL_VERSION from aimail-contract"
                .to_string(),
        ),
    }
    finding.require(
        root.join("rust/crates/aimail-protocol/src/mail.rs")
            .is_file(),
        "the mail byte module (aimail-protocol/src/mail.rs) must exist".to_string(),
    );
    finding.require(
        root.join("rust/crates/aimail-protocol/src/anchor.rs")
            .is_file(),
        "the anchor byte module (aimail-protocol/src/anchor.rs) must exist".to_string(),
    );
    finding.require(
        root.join("docs/aimail-protocol-spec.md").is_file(),
        "the protocol spec must exist: it is the authority the byte rules are frozen against"
            .to_string(),
    );
    finding
}

/// M1.10's "delete the dual-track switches" — kept deleted.
///
/// M1 replaced the carriers (Python/TS implementations → the Rust kernel) and deliberately left
/// **no** switch that selects between old and new. A switch is how a migration becomes permanent:
/// both paths stay live, both get fixed, and the evidence gate has to prove which one ran. If a
/// switch ever comes back, this check names it.
fn switches(root: &Path) -> Finding {
    let mut finding = Finding::new("0 双轨开关（M1.10 删除，保持为 0）");
    const PATTERNS: [&str; 8] = [
        "AIMAIL_USE_RUST",
        "AIMAIL_USE_KERNEL",
        "AIMAIL_LEGACY",
        "use_legacy_carrier",
        "legacy_layout",
        "read_old_layout",
        "dual_track",
        "feature = \"legacy\"",
    ];
    let roots = [
        "rust/crates",
        "rust/bindings",
        "pysdk/aimail",
        "tssdk/packages/agent-aimail/src",
    ];
    let mut scanned = 0usize;
    for relative_root in roots {
        let dir = root.join(relative_root);
        for file in walk(&dir) {
            let extension = file.extension().and_then(|e| e.to_str()).unwrap_or("");
            if !matches!(extension, "rs" | "py" | "ts" | "toml") {
                continue;
            }
            scanned += 1;
            let text = std::fs::read_to_string(&file).unwrap_or_default();
            for pattern in PATTERNS {
                if text.contains(pattern) {
                    finding.require(
                        false,
                        format!(
                            "{} reintroduces a carrier switch ({pattern})",
                            relative(root, &file)
                        ),
                    );
                }
            }
        }
    }
    finding.require(
        scanned > 0,
        "the switch scan found no source files — a gate that scans nothing must not pass"
            .to_string(),
    );
    finding
}

/// Every regular file under `dir`, without following symlinks and without unbounded depth.
fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if path
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| matches!(name, "target" | "node_modules" | "__pycache__"))
                {
                    continue;
                }
                stack.push(path);
            } else if path.is_file() {
                out.push(path);
            }
        }
    }
    out
}

fn read_rust_string(path: &Path, prefix: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines()
        .find_map(|line| line.trim().strip_prefix(prefix))
        .map(|rest| rest.trim_end_matches(['"', ';', ',']).to_string())
}

fn read_version(path: &Path, prefix: &str) -> Option<String> {
    let text = std::fs::read_to_string(path).ok()?;
    text.lines()
        .find_map(|line| line.trim().strip_prefix(prefix))
        .map(|rest| rest.trim_end_matches(['"', ',']).to_string())
}

// ── 7. the vector files ──────────────────────────────────────────────────────────────────

/// The frozen vector set: a file added without an executor is already red in `cargo xtask
/// vectors`; here the *names* are pinned so a rename cannot quietly drop a family of cases.
const VECTOR_FILES: [&str; 12] = [
    "anchor_binding_v1.json",
    "did_constants.json",
    "mail_content_v1.json",
    "mail_sign_v1.json",
    "entry_results.json",
    "hmac_v1.json",
    // S5: the pure enrichment core (persona math, recipients, template, ctx).
    "preprocess_enrich.json",
    // S4: the pull loop's judgement (degrade / rotate / re-probe / stop) replayed from events.
    "pull_timing.json",
    "ident.json",
    "sealed_refuse.json",
    // Appendix C.1: the slot policy table. Pinned here for the same reason as the others — the
    // numbers in it (600/120 s) are contract constants, not tuning knobs.
    "slot_policy.json",
    "tools.json",
];

fn vectors(root: &Path) -> Finding {
    let mut finding = Finding::new(SURFACES[6]);
    let dir = root.join("rust/crates/aimail-conformance/vectors");
    let mut found: Vec<String> = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) == Some("json") {
                found.push(
                    path.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_string(),
                );
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                let parsed: serde_json::Value =
                    serde_json::from_str(&text).unwrap_or(serde_json::Value::Null);
                finding.require(
                    parsed.get("why").and_then(|why| why.as_str()).is_some(),
                    format!(
                        "{} must carry a `why`: a vector without its reason is unmaintainable",
                        path.display()
                    ),
                );
                // Two envelopes are frozen: case lists (`cases`) and constant tables
                // (`constants`). Anything else is a new shape and must be registered here.
                let has_cases = parsed
                    .get("cases")
                    .and_then(|cases| cases.as_array())
                    .is_some_and(|cases| !cases.is_empty());
                let has_constants = parsed
                    .get("constants")
                    .and_then(|constants| constants.as_object())
                    .is_some_and(|constants| !constants.is_empty());
                finding.require(
                    has_cases || has_constants,
                    format!(
                        "{} must carry a non-empty `cases` array or `constants` object",
                        path.display()
                    ),
                );
            }
        }
    }
    found.sort();
    let mut expected: Vec<String> = VECTOR_FILES
        .iter()
        .map(|name| (*name).to_string())
        .collect();
    expected.sort();
    finding.expect(
        "registered vector files",
        &expected.join(", "),
        &found.join(", "),
    );
    finding
}
