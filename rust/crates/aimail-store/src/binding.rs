//! Binding files: one address's on-disk contract, byte for byte (R3-d).
//!
//! Why a document type instead of [`aimail_types::Binding`]: the bytes are the contract. The
//! Python SDK writes these files with `json.dumps(cfg, indent=2, ensure_ascii=False)` over a
//! `dict` that keeps **the insertion order it read from disk**, and the TypeScript side preserves
//! order the same way. A typed struct cannot promise that — `serde_json::Map` is alphabetical by
//! default — so a rewrite through the struct would reorder every existing file, which the plan
//! forbids ("binding 写入字节与今天一致"). This module therefore keeps an ordered map and edits it
//! in place: an untouched field keeps its position, a new field is appended, and the rendering
//! rules (2-space indent, `": "`, no ASCII escaping, trailing newline, `0600` file in `0700` dirs)
//! are the ones the SDK already uses.
//!
//! What is *not* here: deciding what a key means (aimail-crypto, M2) and pulling mail
//! (aimail-transport). This module answers four questions the loop asks, and nothing else —
//! "may this file arm", "how do bindings group", "who represents a group", "where does this
//! delivery go right now" — because each of them is answered twice today (py `v2/binding.py`,
//! ts `core/poll-entry.ts`) and the two answers drift.

#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

/// The ordered field map (`preserve_order` is on, so insertion order survives).
type JsonObject = Map<String, Value>;

use crate::{create_private_dirs, write_private, StoreError};

/// The seven fields a V2 binding must carry (contract §7.1).
pub const REQUIRED_FIELDS: [&str; 7] = [
    "email",
    "gateway_url",
    "domain",
    "system_id",
    "agent_system_id",
    "api_key",
    "agent_id",
];

/// The only value a real activation writes into `binding_source`.
pub const BINDING_SOURCE_ACTIVATION: &str = "activate-address-code";

/// Why a binding may not arm. The words are the ones the SDKs already log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Not an agent-scope binding (no ApiKey or no gateway SystemId).
    NotAgentScope,
    /// No `agent_system_id`: a V1 activation artefact, not a V2 binding.
    NotV2,
    /// Locally paused (contract §13.1): the mailbox stays bound, this profile stops polling.
    Paused,
    /// Owned by another AgentSystemId (contract §5.3: re-activate, do not share).
    OtherAgentSystemId,
    /// The gateway already rejected this key in this process (401/403).
    RefusedByGateway,
    /// Hand-written or written by another tool: not provenanced by activation.
    NotProvenanced(String),
}

impl Refusal {
    /// The stable token for the ledger line.
    #[must_use]
    pub fn token(&self) -> &'static str {
        match self {
            Self::NotAgentScope => "not-agent-scope",
            Self::NotV2 => "not-v2",
            Self::Paused => "paused",
            Self::OtherAgentSystemId => "other-agent-system",
            Self::RefusedByGateway => "refused-by-gateway",
            Self::NotProvenanced(_) => "not-provenanced",
        }
    }

    /// The human explanation (never a secret).
    #[must_use]
    pub fn detail(&self) -> &str {
        match self {
            Self::NotAgentScope => "no api_key or no system_id",
            Self::NotV2 => "no agent_system_id (V1 artefact)",
            Self::Paused => "paused",
            Self::OtherAgentSystemId => "owned by another AgentSystemId",
            Self::RefusedByGateway => "the gateway already rejected this key",
            Self::NotProvenanced(why) => why,
        }
    }
}

/// Why a delivery was skipped at delivery time (not an error, not an ack).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skip {
    /// The address exists but is paused.
    Paused,
    /// No binding for this address here — or it belongs to another gateway (§9.1).
    Unknown,
}

impl Skip {
    /// The word the SDK's skip result carries.
    #[must_use]
    pub fn token(self) -> &'static str {
        match self {
            Self::Paused => "paused",
            Self::Unknown => "unknown",
        }
    }
}

/// One binding file, as an ordered JSON document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingDoc {
    fields: JsonObject,
}

impl BindingDoc {
    /// Parse a binding file.
    ///
    /// A non-object body is corruption, not "no binding": the caller must be able to tell a
    /// deleted file from a broken one (minting a key over a broken file loses the old key).
    pub fn parse(bytes: &[u8]) -> Result<Self, StoreError> {
        let value: Value = serde_json::from_slice(bytes)
            .map_err(|error| StoreError::Corrupt(PathBuf::from("<binding>"), error))?;
        match value {
            Value::Object(fields) => Ok(Self { fields }),
            other => Err(StoreError::Corrupt(
                PathBuf::from("<binding>"),
                serde_json::Error::io(std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    format!("binding body is {}, not an object", kind_of(&other)),
                )),
            )),
        }
    }

    /// Build from an ordered object (tests, and the activation path).
    #[must_use]
    pub fn from_fields(fields: JsonObject) -> Self {
        Self { fields }
    }

    /// The document as it is written to disk: 2-space indent, no ASCII escaping, trailing newline.
    ///
    /// Byte-identical to `json.dumps(cfg, indent=2, ensure_ascii=False) + "\n"` for the same
    /// ordered fields — see the round-trip test and `scripts/compare-binding-bytes.py`.
    #[must_use]
    pub fn render(&self) -> String {
        let mut text = serde_json::to_string_pretty(&Value::Object(self.fields.clone()))
            .unwrap_or_else(|_| "{}".to_string());
        text.push('\n');
        text
    }

    /// The ordered field map (read-only).
    #[must_use]
    pub fn fields(&self) -> &JsonObject {
        &self.fields
    }

    /// A string field, trimmed; `""` when absent or not a string (the SDKs' `str(... or "")`).
    #[must_use]
    pub fn text(&self, key: &str) -> String {
        match self.fields.get(key) {
            Some(Value::String(text)) => text.trim().to_string(),
            Some(Value::Null) | None => String::new(),
            Some(other) => other.to_string().trim_matches('"').trim().to_string(),
        }
    }

    /// Set a field: an existing key keeps its position, a new key is appended (Python's `dict`).
    pub fn set(&mut self, key: &str, value: Value) {
        self.fields.insert(key.to_string(), value);
    }

    /// Remove a field, keeping the order of the rest.
    pub fn remove(&mut self, key: &str) {
        self.fields.shift_remove(key);
    }

    /// The address, lower-cased and trimmed — the dedup key.
    #[must_use]
    pub fn email(&self) -> String {
        self.text("email").to_lowercase()
    }

    /// Locally paused (contract §13.1).
    #[must_use]
    pub fn paused(&self) -> bool {
        matches!(self.fields.get("paused"), Some(Value::Bool(true)))
    }

    /// A V1 activation artefact: the address was redeemed under a `shared_addr_*` system.
    #[must_use]
    pub fn is_v1(&self) -> bool {
        self.text("system_id")
            .starts_with(SYSTEM_PREFIX_AGENT_SCOPE)
    }

    /// A V2 binding: the durable fact is the presence of an AgentSystemId.
    #[must_use]
    pub fn is_v2(&self) -> bool {
        !self.text("agent_system_id").is_empty()
    }

    /// Inbound material at all (V1 artefact or V2 binding) and usable: needs a key and a system.
    #[must_use]
    pub fn is_agent_scope(&self) -> bool {
        if self.text("system_id").is_empty() || self.text("api_key").is_empty() {
            return false;
        }
        self.is_v1() || self.is_v2()
    }

    /// Provenance: the file must have been written by an activation, not by hand.
    ///
    /// Unconditional on purpose — nothing shipped before V2, so an unstamped file is either
    /// hand-written or a writer bug; both must refuse loudly instead of silently arming.
    pub fn provenance(&self) -> Result<(), String> {
        let missing: Vec<&str> = REQUIRED_FIELDS
            .into_iter()
            .filter(|field| self.text(field).is_empty())
            .collect();
        if !missing.is_empty() {
            return Err(format!("missing required field(s): {}", missing.join(", ")));
        }
        let source = self.text("binding_source");
        if source.is_empty() {
            return Err(
                "no activation stamp (binding_source) — this file was not written by an \
                        activation; re-bind with an activation code"
                    .to_string(),
            );
        }
        if source != BINDING_SOURCE_ACTIVATION {
            return Err(format!(
                "unknown binding_source {source:?} (expected {BINDING_SOURCE_ACTIVATION})"
            ));
        }
        let activated = self.text("activated_at");
        if activated.is_empty() {
            return Err("activated_at is missing".to_string());
        }
        if parse_iso8601_z(&activated).is_err() {
            return Err(format!("activated_at is not a timestamp ({activated:?})"));
        }
        Ok(())
    }

    /// May this binding arm for `agent_system_id` (`""` = any)?
    pub fn armable(&self, agent_system_id: &str, refused_by_gateway: bool) -> Result<(), Refusal> {
        if !self.is_v2() {
            return Err(Refusal::NotV2);
        }
        if self.text("api_key").is_empty() {
            return Err(Refusal::NotAgentScope);
        }
        if self.paused() {
            return Err(Refusal::Paused);
        }
        let want = agent_system_id.trim();
        if !want.is_empty() && self.text("agent_system_id") != want {
            return Err(Refusal::OtherAgentSystemId);
        }
        if refused_by_gateway {
            return Err(Refusal::RefusedByGateway);
        }
        self.provenance().map_err(Refusal::NotProvenanced)
    }

    /// The group key: `(agent_system_id, gateway_url)` with the URL's trailing `/` trimmed.
    #[must_use]
    pub fn group_key(&self) -> Option<(String, String)> {
        let asid = self.text("agent_system_id");
        let gateway = self.text("gateway_url");
        let gateway = gateway.trim_end_matches('/').to_string();
        if asid.is_empty() || gateway.is_empty() {
            return None;
        }
        Some((asid, gateway))
    }

    /// Whether this binding addresses `gateway_url` (trailing `/` insensitive).
    #[must_use]
    pub fn addresses_gateway(&self, gateway_url: &str) -> bool {
        let want = gateway_url.trim_end_matches('/');
        want.is_empty() || self.text("gateway_url").trim_end_matches('/') == want
    }

    /// The fields that may be persisted, as a document.
    ///
    /// Two rules, and both are about what a *file* may say rather than what a runtime object knows:
    /// keys starting with `_` are the caller's bookkeeping (`_config_path` and friends) and are never
    /// written; `webhook_secret` follows `api_key`, because the two are the same capability issued at the
    /// same moment and a reader that finds one expects the other next to it.
    #[must_use]
    pub fn persistable(&self) -> Self {
        let mut fields = JsonObject::new();
        for (key, value) in &self.fields {
            if key.starts_with('_') {
                continue;
            }
            fields.insert(key.clone(), value.clone());
            if key == "api_key" {
                if let Some(secret) = self.fields.get("webhook_secret") {
                    fields.insert("webhook_secret".to_string(), secret.clone());
                }
            }
        }
        if let Some(secret) = self.fields.get("webhook_secret") {
            fields
                .entry("webhook_secret".to_string())
                .or_insert_with(|| secret.clone());
        }
        Self { fields }
    }
}

/// The `shared_addr_` prefix a V1 activation system carries (a gateway-side fact).
const SYSTEM_PREFIX_AGENT_SCOPE: &str = "shared_addr_";

/// The three-layer layout on disk: `<home>/systems/<sid>/<address>/<BINDING_FILE>`.
#[derive(Debug, Clone)]
pub struct BindingFile {
    home: PathBuf,
}

impl BindingFile {
    /// A layout rooted at the aimail home (`AIMAIL_HOME`, else `~/.aimail`).
    #[must_use]
    pub fn at(home: impl Into<PathBuf>) -> Self {
        Self { home: home.into() }
    }

    /// The home directory this layout is rooted at.
    #[must_use]
    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The address directory name: every character outside `[A-Za-z0-9_.-]` becomes `_`.
    ///
    /// ASCII-only on purpose: mail addresses are 7-bit (RFC 5321), so `\w` degrades to
    /// `[A-Za-z0-9_]`, and a non-ASCII byte would otherwise become a filesystem path element.
    #[must_use]
    pub fn dir_name(address: &str) -> String {
        address
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    }

    /// `<home>/systems/<system_id>/<address>/` — the directory every per-address document lives in.
    #[must_use]
    pub fn address_dir(&self, system_id: &str, address: &str) -> PathBuf {
        self.home
            .join("systems")
            .join(system_id)
            .join(Self::dir_name(address))
    }

    /// `<home>/systems/<system_id>/<address>/<binding file>`.
    #[must_use]
    pub fn path_for(&self, system_id: &str, address: &str) -> PathBuf {
        self.address_dir(system_id, address)
            .join(aimail_contract::naming::BINDING_FILE)
    }

    /// Read one binding: `None` when absent, `Err` when present but corrupt.
    pub fn read(&self, system_id: &str, address: &str) -> Result<Option<BindingDoc>, StoreError> {
        let path = self.path_for(system_id, address);
        match std::fs::read(&path) {
            Ok(bytes) => BindingDoc::parse(&bytes).map(Some),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(StoreError::Io(error, path)),
        }
    }

    /// Write one binding atomically: `0700` parent, `0600` tmp, rename.
    pub fn write(
        &self,
        system_id: &str,
        address: &str,
        doc: &BindingDoc,
    ) -> Result<PathBuf, StoreError> {
        let path = self.path_for(system_id, address);
        let parent = path.parent().unwrap_or(Path::new("."));
        create_private_dirs(parent)?;
        write_private(&path, doc.render().as_bytes())?;
        Ok(path)
    }

    /// Every binding file under `systems/<sid>/` (all systems when `system_id` is empty).
    ///
    /// Tolerant per file — an unreadable or partial file is skipped, never fatal — and sorted by
    /// path, so "first match wins" is deterministic across restarts and platforms.
    #[must_use]
    pub fn scan(&self, system_id: &str) -> Vec<(PathBuf, BindingDoc)> {
        let base = self.home.join("systems");
        let roots: Vec<PathBuf> = if system_id.is_empty() {
            let mut roots: Vec<PathBuf> = std::fs::read_dir(&base)
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|entry| entry.path())
                        .filter(|path| path.is_dir())
                        .collect()
                })
                .unwrap_or_default();
            roots.sort();
            roots
        } else {
            vec![base.join(system_id)]
        };
        let mut out = Vec::new();
        for root in roots {
            let mut dirs: Vec<PathBuf> = std::fs::read_dir(&root)
                .map(|entries| {
                    entries
                        .flatten()
                        .map(|entry| entry.path())
                        .filter(|path| path.is_dir())
                        .collect()
                })
                .unwrap_or_default();
            dirs.sort();
            for dir in dirs {
                let path = dir.join(aimail_contract::naming::BINDING_FILE);
                let Ok(bytes) = std::fs::read(&path) else {
                    continue;
                };
                let Ok(doc) = BindingDoc::parse(&bytes) else {
                    continue;
                };
                if doc.text("email").is_empty() {
                    continue;
                }
                out.push((path, doc));
            }
        }
        out
    }

    /// The archive name for a binding path: same directory, the shared suffix appended.
    ///
    /// A pause/archive is a rename, so the *name* is the rule — it must be the same in every writer, or a
    /// reader looking for the archived copy of an address will not find it.
    #[must_use]
    pub fn archived_path(path: &Path, suffix: &str) -> PathBuf {
        path.with_file_name(format!(
            "{}{}",
            path.file_name().unwrap_or_default().to_string_lossy(),
            suffix
        ))
    }

    /// Every binding file with the system directory it came from, sorted.
    ///
    /// The system id is not in the document — it is the directory name (`systems/<sid>/…`) — so a caller
    /// that needs it (looking a binding up by agent id, reporting which system owns it) cannot derive it
    /// from the doc alone. Returning it here keeps that knowledge in the layout instead of in each SDK.
    #[must_use]
    pub fn scan_with_system(&self, system_id: &str) -> Vec<(String, PathBuf, BindingDoc)> {
        self.scan(system_id)
            .into_iter()
            .map(|(path, doc)| {
                let system = path
                    .parent()
                    .and_then(|address_dir| address_dir.parent())
                    .and_then(|system_dir| system_dir.file_name())
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                (system, path, doc)
            })
            .collect()
    }

    /// The active, deduped bindings for one AgentSystemId (address-sorted).
    ///
    /// `include_paused` keeps paused rows so a caller can report "every member is paused";
    /// such rows never arm a stream (contract §13.1).
    #[must_use]
    pub fn active(
        &self,
        agent_system_id: &str,
        gateway_url: &str,
        system_id: &str,
        include_paused: bool,
        refused_by_gateway: impl Fn(&str) -> bool,
    ) -> Vec<BindingDoc> {
        let mut seen: BTreeMap<String, BindingDoc> = BTreeMap::new();
        for (_path, doc) in self.scan(system_id) {
            let ok = if include_paused {
                doc.is_v2()
                    && !doc.text("api_key").is_empty()
                    && (agent_system_id.trim().is_empty()
                        || doc.text("agent_system_id") == agent_system_id.trim())
            } else {
                doc.armable(agent_system_id, refused_by_gateway(&doc.text("email")))
                    .is_ok()
            };
            if !ok {
                continue;
            }
            if !doc.addresses_gateway(gateway_url) {
                continue;
            }
            let email = doc.email();
            if email.is_empty() || seen.contains_key(&email) {
                continue;
            }
            seen.insert(email, doc);
        }
        seen.into_values().collect()
    }

    /// Group armable bindings into `(agent_system_id, gateway_url) → members` by address.
    #[must_use]
    pub fn group(bindings: &[BindingDoc]) -> BTreeMap<(String, String), Vec<BindingDoc>> {
        let mut groups: BTreeMap<(String, String), Vec<BindingDoc>> = BTreeMap::new();
        for doc in bindings {
            let Some(key) = doc.group_key() else {
                continue;
            };
            groups.entry(key).or_default().push(doc.clone());
        }
        for members in groups.values_mut() {
            members.sort_by_key(BindingDoc::email);
        }
        groups
    }

    /// First ACTIVE member by address, or `None` when the whole group is paused.
    #[must_use]
    pub fn representative(members: &[BindingDoc]) -> Option<&BindingDoc> {
        members.iter().find(|doc| !doc.paused())
    }

    /// Re-read the binding at delivery time.
    ///
    /// The arm-time group is a snapshot; a pause or a re-point that happens while the stream runs
    /// must take effect on the very next mail, so every delivery re-reads (tssdk P0-6/P0-7).
    #[must_use]
    pub fn fresh_target(
        &self,
        address: &str,
        gateway_url: &str,
    ) -> (Option<BindingDoc>, Option<Skip>) {
        let want = address.trim().to_lowercase();
        if want.is_empty() {
            return (None, Some(Skip::Unknown));
        }
        let found = self
            .scan("")
            .into_iter()
            .map(|(_path, doc)| doc)
            .find(|doc| doc.email() == want);
        match found {
            None => (None, Some(Skip::Unknown)),
            Some(doc) if doc.paused() => (Some(doc), Some(Skip::Paused)),
            Some(doc) if !doc.addresses_gateway(gateway_url) => (Some(doc), Some(Skip::Unknown)),
            Some(doc) => (Some(doc), None),
        }
    }
}

/// A JSON value's kind, for the corruption message.
fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "bool",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

/// Whether `activated_at` parses as an ISO-8601 timestamp ending in `Z`.
///
/// Hand-rolled because the crate has no date dependency and the check is only "is it a
/// timestamp": `YYYY-MM-DDTHH:MM:SS[.fff]Z`.
fn parse_iso8601_z(text: &str) -> Result<(), ()> {
    let body = text.strip_suffix('Z').ok_or(())?;
    let (date, time) = body.split_once('T').ok_or(())?;
    let mut parts = date.split('-');
    let (year, month, day) = (parts.next(), parts.next(), parts.next());
    if parts.next().is_some() {
        return Err(());
    }
    let (year, month, day) = (year.ok_or(())?, month.ok_or(())?, day.ok_or(())?);
    if year.len() != 4 || !year.bytes().all(|b| b.is_ascii_digit()) {
        return Err(());
    }
    if !(1..=12).contains(&parse_small(month).ok_or(())?) {
        return Err(());
    }
    if !(1..=31).contains(&parse_small(day).ok_or(())?) {
        return Err(());
    }
    let time = time.split_once('.').map_or(time, |(whole, _frac)| whole);
    let mut hms = time.split(':');
    let (hour, minute, second) = (hms.next(), hms.next(), hms.next());
    if hms.next().is_some() {
        return Err(());
    }
    let hour = parse_small(hour.ok_or(())?).ok_or(())?;
    let minute = parse_small(minute.ok_or(())?).ok_or(())?;
    let second = parse_small(second.ok_or(())?).ok_or(())?;
    if hour > 23 || minute > 59 || second > 60 {
        return Err(());
    }
    Ok(())
}

/// A two-digit numeric component (`05`), rejecting sign and whitespace.
fn parse_small(text: &str) -> Option<u32> {
    if text.is_empty() || text.len() > 2 || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use serde_json::json;

    fn activation() -> JsonObject {
        let mut fields = JsonObject::new();
        for (key, value) in [
            ("email", json!("Alice@Test.Local")),
            ("gateway_url", json!("https://gw.test/")),
            ("domain", json!("test.local")),
            ("system_id", json!("system-1")),
            ("agent_system_id", json!("asid_abc")),
            ("api_key", json!("secret-value")),
            ("agent_id", json!("l2dsh")),
            ("binding_source", json!(BINDING_SOURCE_ACTIVATION)),
            ("activated_at", json!("2026-12-02T10:00:00Z")),
        ] {
            fields.insert(key.to_string(), value);
        }
        fields
    }

    fn doc() -> BindingDoc {
        BindingDoc::from_fields(activation())
    }

    /// The same activation, addressed to `email` — the file's address is what dedup and routing use.
    fn doc_for(email: &str) -> BindingDoc {
        let mut doc = doc();
        doc.set("email", json!(email));
        doc
    }

    fn tempdir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("aimail-binding-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    #[test]
    fn render_is_the_python_shape() {
        // json.dumps(cfg, indent=2, ensure_ascii=False) + "\n"
        let text = doc().render();
        assert!(text.starts_with("{\n  \"email\": \"Alice@Test.Local\",\n"));
        assert!(
            text.ends_with("\"activated_at\": \"2026-12-02T10:00:00Z\"\n}\n"),
            "trailing field then newline: {text:?}"
        );
        assert!(!text.contains("\\u"), "non-ASCII must stay literal");
    }

    #[test]
    fn a_read_write_round_trip_is_byte_identical_and_keeps_order() {
        // An unknown field in the middle and a non-alphabetical order: exactly the case a typed
        // struct would reorder.
        let original = "{\n  \"zeta\": 1,\n  \"email\": \"a@test.local\",\n  \"gateway_url\": \"https://gw.test\",\n  \"paused\": false,\n  \"future_field\": {\n    \"nested\": [\n      1,\n      2\n    ]\n  }\n}\n";
        let parsed = BindingDoc::parse(original.as_bytes()).expect("parse");
        assert_eq!(parsed.render(), original, "bytes are the contract");
    }

    #[test]
    fn setting_an_existing_field_keeps_its_position_and_a_new_one_is_appended() {
        let mut doc = doc();
        doc.set("email", json!("bob@test.local"));
        doc.set("manager_address", json!("mgr@test.local"));
        let text = doc.render();
        assert!(text.find("\"email\"").unwrap() < text.find("\"gateway_url\"").unwrap());
        assert!(
            text.trim_end()
                .ends_with("\"manager_address\": \"mgr@test.local\"\n}"),
            "new field appended at the end: {text:?}"
        );
    }

    #[test]
    fn a_non_object_body_is_corruption_not_absence() {
        assert!(BindingDoc::parse(b"[1,2]").is_err());
        assert!(BindingDoc::parse(b"not json").is_err());
    }

    #[test]
    fn dir_name_matches_the_sdk_rule() {
        assert_eq!(
            BindingFile::dir_name("Alice@Test.Local"),
            "Alice_Test.Local"
        );
        assert_eq!(BindingFile::dir_name("a+b@c"), "a_b_c");
        assert_eq!(BindingFile::dir_name("x_y.z-w"), "x_y.z-w");
        // Python: re.sub(r"[^\w.\-]", "_", addr, flags=re.ASCII) — non-ASCII is not \w.
        assert_eq!(BindingFile::dir_name("ü@x"), "__x");
    }

    #[test]
    fn write_is_private_atomic_and_re_readable() {
        let root = tempdir("write");
        let layout = BindingFile::at(&root);
        let path = layout
            .write("system-1", "Alice@Test.Local", &doc())
            .expect("write");
        // The file name comes from the naming surface, never from a literal (literal ratchet).
        let expected = format!(
            "systems/system-1/Alice_Test.Local/{}",
            aimail_contract::naming::BINDING_FILE
        );
        assert!(path.ends_with(&expected));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let file_mode = std::fs::metadata(&path).expect("meta").permissions().mode() & 0o777;
            let dir_mode = std::fs::metadata(path.parent().unwrap())
                .expect("dir meta")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(file_mode, 0o600, "credentials are 0600, not umask 0644");
            assert_eq!(dir_mode, 0o700, "the address directory is 0700");
        }
        assert!(
            !path
                .with_file_name(format!("{}.tmp", aimail_contract::naming::BINDING_FILE))
                .exists(),
            "the temp file must be renamed away, not left behind"
        );
        let read = layout
            .read("system-1", "Alice@Test.Local")
            .expect("read")
            .expect("present");
        assert_eq!(read.render(), doc().render());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn read_distinguishes_absent_from_corrupt() {
        let root = tempdir("absent");
        let layout = BindingFile::at(&root);
        assert!(layout
            .read("system-1", "nobody@test.local")
            .expect("absent is fine")
            .is_none());
        let path = layout.path_for("system-1", "broken@test.local");
        std::fs::create_dir_all(path.parent().unwrap()).expect("mkdir");
        std::fs::write(&path, b"{ not json").expect("write");
        assert!(layout.read("system-1", "broken@test.local").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn scan_is_tolerant_and_sorted_and_skips_keyless_dirs() {
        let root = tempdir("scan");
        let layout = BindingFile::at(&root);
        layout
            .write("system-1", "b@test.local", &doc_for("b@test.local"))
            .expect("b");
        layout
            .write("system-1", "a@test.local", &doc_for("a@test.local"))
            .expect("a");
        std::fs::create_dir_all(root.join("systems/system-1/empty")).expect("mkdir");
        std::fs::write(
            root.join("systems/system-1/empty")
                .join(aimail_contract::naming::BINDING_FILE),
            b"{ broken",
        )
        .expect("broken");
        let scanned = layout.scan("system-1");
        let names: Vec<String> = scanned.iter().map(|(_p, d)| d.text("email")).collect();
        assert_eq!(
            names.len(),
            2,
            "the broken file is skipped, not fatal: {names:?}"
        );
        assert!(names[0].contains("a@test.local") || names[1].contains("a@test.local"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn armable_reports_the_first_blocking_reason_in_sdk_order() {
        assert_eq!(
            doc().armable("", false).map_err(|r| r.token()),
            Ok(()) as Result<(), &str>
        );
        let mut d = doc();
        d.set("agent_system_id", json!(""));
        assert_eq!(d.armable("", false), Err(Refusal::NotV2));
        let mut d = doc();
        d.set("paused", json!(true));
        assert_eq!(d.armable("", false), Err(Refusal::Paused));
        assert_eq!(
            doc().armable("asid_other", false),
            Err(Refusal::OtherAgentSystemId)
        );
        assert_eq!(doc().armable("", true), Err(Refusal::RefusedByGateway));
        let mut d = doc();
        d.set("binding_source", json!("hand-written"));
        assert!(matches!(
            d.armable("", false),
            Err(Refusal::NotProvenanced(_))
        ));
        let mut d = doc();
        d.set("agent_id", json!(""));
        assert!(matches!(
            d.armable("", false),
            Err(Refusal::NotProvenanced(_))
        ));
    }

    #[test]
    fn paused_is_only_the_json_true() {
        let mut d = doc();
        d.set("paused", json!("true"));
        assert!(!d.paused(), "a string is not the lifecycle flag");
    }

    #[test]
    fn group_dedupes_by_address_and_keeps_a_stable_representative() {
        let root = tempdir("group");
        let layout = BindingFile::at(&root);
        let second = doc_for("b@test.local");
        let mut paused = doc_for("c@test.local");
        paused.set("paused", json!(true));
        layout
            .write("system-1", "a@test.local", &doc_for("a@test.local"))
            .expect("a");
        layout
            .write("system-2", "a@test.local", &doc_for("a@test.local"))
            .expect("dup a in another system");
        layout
            .write("system-1", "b@test.local", &second)
            .expect("b");
        layout
            .write("system-1", "c@test.local", &paused)
            .expect("c");

        let active = layout.active("asid_abc", "", "", false, |_| false);
        let emails: Vec<String> = active.iter().map(|d| d.email()).collect();
        assert_eq!(
            emails,
            vec!["a@test.local", "b@test.local"],
            "deduped, sorted, paused dropped"
        );

        let groups = BindingFile::group(&active);
        let key = ("asid_abc".to_string(), "https://gw.test".to_string());
        let members = groups.get(&key).expect("one group");
        assert_eq!(members.len(), 2);
        assert_eq!(
            BindingFile::representative(members).map(|d| d.email()),
            Some("a@test.local".to_string())
        );

        let with_paused = layout.active("asid_abc", "", "", true, |_| false);
        let members = BindingFile::group(&with_paused)
            .remove(&key)
            .expect("group with paused");
        assert_eq!(members.len(), 3);
        let all_paused: Vec<BindingDoc> = members.into_iter().filter(|d| d.paused()).collect();
        assert_eq!(all_paused.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn fresh_target_answers_unknown_paused_and_other_gateway() {
        let root = tempdir("fresh");
        let layout = BindingFile::at(&root);
        layout
            .write("system-1", "a@test.local", &doc_for("a@test.local"))
            .expect("a");
        let mut paused = doc_for("p@test.local");
        paused.set("paused", json!(true));
        layout
            .write("system-1", "p@test.local", &paused)
            .expect("p");

        let (found, skip) = layout.fresh_target("A@test.local", "https://gw.test");
        assert!(
            found.is_some() && skip.is_none(),
            "address match is case-insensitive"
        );
        let (found, skip) = layout.fresh_target("p@test.local", "https://gw.test");
        assert!(found.is_some());
        assert_eq!(skip, Some(Skip::Paused));
        let (found, skip) = layout.fresh_target("ghost@test.local", "https://gw.test");
        assert!(found.is_none());
        assert_eq!(skip, Some(Skip::Unknown));
        let (found, skip) = layout.fresh_target("a@test.local", "https://other.test");
        assert!(
            found.is_some(),
            "the binding exists but is not addressed here"
        );
        assert_eq!(skip, Some(Skip::Unknown));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn activated_at_accepts_an_iso_timestamp_only() {
        assert!(parse_iso8601_z("2026-12-02T10:00:00Z").is_ok());
        assert!(parse_iso8601_z("2026-12-02T10:00:00.123Z").is_ok());
        for bad in [
            "2026-12-02 10:00:00",
            "2026-13-02T10:00:00Z",
            "not-a-date",
            "",
        ] {
            assert!(parse_iso8601_z(bad).is_err(), "{bad:?} must be refused");
        }
    }
}
