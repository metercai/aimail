//! Executing `aimail_address`: the four lifecycle actions against the local files, plus the one
//! cloud call a bind may need.
//!
//! This module exists because both SDKs had grown the same 240 lines twice — and they had already
//! disagreed. The Python tool restores an archive even when the caller supplied a new code; the
//! TypeScript one refuses to (a supplied code must win, contract §13.4). Python's single-address
//! refusal names `existing_emails` and a `hint`; TypeScript names `existing_email`. TypeScript has a
//! `move` action Python never had. Those are one contract with two answers, so the deciding and the
//! file work live here now.
//!
//! What stays in the host, deliberately, is what only it can know or do:
//!
//! * **which profile directory owns the pointer** — the adapter resolves it (`~`, relative paths
//!   and the host's own home are the host's business);
//! * **the host's address model** (`single`) and its binding context (`agent_system_id`,
//!   `workspace_path`) — declarations a plugin makes;
//! * **one canonical workspace holds one active mailbox binding** (H-09, owner 2026-12-19) —
//!   OpenClaw/DSH guarantee one agent per workspace, and this binding layer refuses a second
//!   address sharing that workspace before a code is spent;
//! * **the hot-add / hot-remove callbacks** — this module says *when* a binding appeared or went
//!   away, the host runs its own runtime hook;
//! * **the transport** — `Activation` is a port, so this crate still owns no socket.

use serde_json::{json, Value};

/// The suffix an archived binding carries, appended to the binding file name.
pub const ARCHIVED_SUFFIX: &str = ".unbound";

/// The five actions. `move` is the one the TypeScript SDK had and Python did not; it is a refusal
/// by design (re-anchoring needs a new code), so it costs nothing to accept on both sides.
pub const ACTIONS: [&str; 5] = ["bind", "pause", "resume", "unbind", "move"];

/// What the host knows and the kernel cannot.
#[derive(Debug, Clone, Default)]
pub struct Host {
    /// `AIMAIL_HOME`: the `systems/` tree lives under it.
    pub home: std::path::PathBuf,
    /// The executing profile's directory — the pointer's owner. Empty means "no pointer side effect",
    /// which is the shipped degradation, not an error.
    pub profile_dir: String,
    /// The host's address model: `single` refuses a second address before a code is spent.
    pub address_model: String,
    /// Host binding context, written into a new binding.
    pub agent_system_id: String,
    /// Stable Client HostID for this host/profile.
    pub host_id: String,
    /// The workspace this binding anchors to, written into a new binding.
    pub workspace_path: String,
    /// `AIMAIL_GW_URL`, used only when the call passed no gateway.
    pub env_gateway_url: String,
    /// The host's clock, ISO-8601 UTC (the binding records `activated_at`).
    pub now: String,
}

/// The one network call a bind may make.
///
/// `activate` performs the DID activation and returns its reply as JSON (`binding_path` on success,
/// or a failure carrying `error`/`status`).
pub trait Activation {
    /// Redeem one activation code.
    fn activate(
        &self,
        code: &str,
        email: &str,
        gateway_url: &str,
        agent_system_id: &str,
        host_id: &str,
        workspace_path: &str,
    ) -> Value;

    /// Release one address's active workspace binding on the gateway.
    ///
    /// The default refuses every release; a host that wires the owner-release route overrides
    /// this. The lifecycle never archives a binding unless this returns `success: true`.
    fn release(
        &self,
        _email: &str,
        _system_id: &str,
        _gateway_url: &str,
        _host_id: &str,
        _client_id: &str,
        _workspace_binding: &str,
    ) -> Value {
        json!({
            "success": false,
            "error": "address release is unavailable",
            "status": 0,
            "retryable": false,
        })
    }
}

/// The tool's answer plus the two host hooks the adapter may fire.
#[derive(Debug, Clone, Default)]
pub struct Outcome {
    /// The tool result, exactly as the model sees it.
    pub value: Value,
    /// The binding document that just appeared (bind): the host may hot-add it.
    pub added: Option<Value>,
    /// The binding document that just went away (unbind): the host may hot-stop it.
    pub removed: Option<Value>,
}

/// The arguments, already strings.
#[derive(Debug, Clone, Default)]
pub struct Request {
    /// One of [`ACTIONS`].
    pub action: String,
    /// The address this acts on.
    pub email: String,
    /// One-time activation code (bind only).
    pub code: String,
    /// Gateway URL from the call.
    pub gateway_url: String,
}

/// Everything the address has on disk: its active binding and its archive.
#[derive(Debug, Clone, Default)]
pub struct Traces {
    /// The active document and its path.
    pub active: Option<(Value, std::path::PathBuf)>,
    /// The archived copy's path, when it exists.
    pub archived: Option<std::path::PathBuf>,
}

/// Where an address's files are: `<home>/systems/*/<dir_name(address)>/<BINDING_FILE>`.
///
/// The scan is the rule both SDKs wrote: every system, the cleaned directory name, and a
/// case-insensitive comparison against the file's own `email` field (a directory name alone proves
/// nothing).
#[must_use]
pub fn traces(home: &std::path::Path, email: &str) -> Traces {
    let want = email.trim().to_lowercase();
    let dir = aimail_store::binding::BindingFile::dir_name(&want);
    let mut out = Traces::default();
    let Ok(entries) = std::fs::read_dir(home.join("systems")) else {
        return out;
    };
    let mut systems: Vec<std::path::PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    systems.sort();
    for system in systems {
        let binding = system
            .join(&dir)
            .join(aimail_contract::naming::BINDING_FILE);
        if out.active.is_none() {
            if let Ok(bytes) = std::fs::read(&binding) {
                if let Ok(document) = serde_json::from_slice::<Value>(&bytes) {
                    let file_email = document
                        .get("email")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_lowercase();
                    if file_email == want {
                        out.active = Some((document, binding.clone()));
                    }
                }
            }
        }
        if out.archived.is_none() {
            let archived =
                aimail_store::binding::BindingFile::archived_path(&binding, ARCHIVED_SUFFIX);
            if archived.is_file() {
                out.archived = Some(archived);
            }
        }
    }
    out
}

/// Every *other* address with an active, unpaused binding — the fact a single-address host needs.
#[must_use]
pub fn other_active_addresses(home: &std::path::Path, email: &str) -> Vec<String> {
    let want = email.trim().to_lowercase();
    let mut out: Vec<String> = Vec::new();
    let Ok(entries) = std::fs::read_dir(home.join("systems")) else {
        return out;
    };
    let mut systems: Vec<std::path::PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    systems.sort();
    for system in systems {
        let Ok(dirs) = std::fs::read_dir(&system) else {
            continue;
        };
        let mut addresses: Vec<std::path::PathBuf> = dirs
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        addresses.sort();
        for address in addresses {
            let binding = address.join(aimail_contract::naming::BINDING_FILE);
            let Ok(bytes) = std::fs::read(&binding) else {
                continue;
            };
            let Ok(document) = serde_json::from_slice::<Value>(&bytes) else {
                continue;
            };
            let found = document
                .get("email")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_lowercase();
            let paused = document.get("paused").and_then(Value::as_bool) == Some(true);
            if !found.is_empty() && found != want && !paused && !out.contains(&found) {
                out.push(found);
            }
        }
    }
    out
}

/// The bind refusal for a workspace another active mailbox already holds — or whose claim cannot
/// be verified. `None` means the workspace is free and the bind may continue.
fn workspace_refusal(
    email: &str,
    workspace: &str,
    claim: &aimail_store::binding::WorkspaceUse,
) -> Option<Outcome> {
    use aimail_store::binding::WorkspaceUse;
    let (reason, error_code, error, hint, other, claimed) = match claim {
        WorkspaceUse::Free => return None,
        WorkspaceUse::Occupied {
            email: other,
            workspace_path,
        } => (
            "workspace-in-use",
            "WORKSPACE_IN_USE",
            format!(
                "workspace {workspace} already holds active mailbox {other}; one workspace holds \
                 one mailbox — unbind or move {other} (moving requires re-activation) before \
                 binding {email}"
            ),
            "one workspace holds one mailbox; unbind the occupying mailbox, or move it by \
             re-activating with a new address code, then bind this address — the activation \
             code was NOT consumed",
            other.as_str(),
            workspace_path.as_str(),
        ),
        WorkspaceUse::Unverifiable {
            email: other,
            workspace_path,
        } => (
            "workspace-unverifiable",
            "WORKSPACE_UNVERIFIABLE",
            format!(
                "cannot verify that workspace {workspace} is free: {other} claims workspace \
                 {workspace_path}, which cannot be resolved for a canonical comparison — \
                 refusing rather than risk two mailboxes sharing one workspace"
            ),
            "one workspace holds one mailbox; make the occupying binding's workspace path \
             resolvable (or unbind that mailbox), then bind this address — the activation code \
             was NOT consumed",
            other.as_str(),
            workspace_path.as_str(),
        ),
    };
    Some(Outcome {
        value: json!({
            "success": false,
            "action": "bind",
            "reason": reason,
            "error_code": error_code,
            "error": error,
            "hint": hint,
            "retryable": false,
            "email": email,
            "existing_email": other,
            "workspace_path": workspace,
            "existing_workspace_path": claimed,
        }),
        ..Outcome::default()
    })
}

/// Write `{profile}/<POINTER_FILE>` = {system_id, email} — the discovery pointer.
///
/// Best-effort on purpose: a failed pointer degrades discovery, it does not invalidate a binding.
fn pointer_write(host: &Host, system_id: &str, email: &str, out: &mut Value) {
    let dir = host.profile_dir.trim();
    let (written, path) = if dir.is_empty() {
        (false, String::new())
    } else {
        let expanded = expand_home(dir);
        let pointer = expanded.join(aimail_contract::naming::POINTER_FILE);
        let document = json!({ "system_id": system_id, "email": email });
        match aimail_store::private::write_text(
            &pointer,
            format!(
                "{}\n",
                serde_json::to_string_pretty(&document).unwrap_or_default()
            )
            .as_bytes(),
        ) {
            Ok(_) => (true, pointer.to_string_lossy().to_string()),
            Err(_) => (false, String::new()),
        }
    };
    out["pointer_written"] = json!(written);
    out["pointer_path"] = json!(path);
}

/// Remove `{profile}/<POINTER_FILE>` **only** when it names the unbound address.
fn pointer_clear(host: &Host, email: &str) -> (bool, String, String) {
    let dir = host.profile_dir.trim();
    if dir.is_empty() {
        return (false, String::new(), "no-profile".to_string());
    }
    let pointer = expand_home(dir).join(aimail_contract::naming::POINTER_FILE);
    if !pointer.is_file() {
        return (false, String::new(), "absent".to_string());
    }
    let Ok(bytes) = std::fs::read(&pointer) else {
        return (false, String::new(), "unreadable".to_string());
    };
    let Ok(document) = serde_json::from_slice::<Value>(&bytes) else {
        return (false, String::new(), "unreadable".to_string());
    };
    let found = document
        .get("email")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if found != email {
        return (
            false,
            pointer.to_string_lossy().to_string(),
            "email-mismatch".to_string(),
        );
    }
    match std::fs::remove_file(&pointer) {
        Ok(()) => (
            true,
            pointer.to_string_lossy().to_string(),
            "cleared".to_string(),
        ),
        Err(_) => (
            false,
            pointer.to_string_lossy().to_string(),
            "unlink-failed".to_string(),
        ),
    }
}

/// Expand a leading `~` and make the path absolute.
///
/// A relative profile directory must never land against whatever working directory the agent's
/// process happens to have — the pointer is discovered by another process later.
fn expand_home(dir: &str) -> std::path::PathBuf {
    let path = std::path::PathBuf::from(dir);
    let expanded = if let Ok(rest) = path.strip_prefix("~") {
        match std::env::var_os("HOME") {
            Some(home) => std::path::PathBuf::from(home).join(rest),
            None => path,
        }
    } else {
        path
    };
    if expanded.is_absolute() {
        expanded
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(&expanded))
            .unwrap_or(expanded)
    }
}

/// The exact-address gate every rename passes: case and all (discovery is lenient, acting is not).
fn file_email(path: &std::path::Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let document: Value = serde_json::from_slice(&bytes).ok()?;
    Some(
        document
            .get("email")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
    )
}

/// Archive the active binding (a rename; the key bytes survive) and report the store's reason.
fn archive(
    active: &std::path::Path,
    email: &str,
) -> (bool, String, std::path::PathBuf, Option<String>) {
    let archived = aimail_store::binding::BindingFile::archived_path(active, ARCHIVED_SUFFIX);
    let active_exists = active.is_file();
    let archived_exists = archived.is_file();
    if archived_exists && !active_exists {
        return (true, "already-archived".to_string(), archived, None);
    }
    if !active_exists {
        return (false, "not-bound".to_string(), archived, None);
    }
    if file_email(active).as_deref() != Some(email) {
        return (false, "email-mismatch".to_string(), archived, None);
    }
    match std::fs::rename(active, &archived) {
        Ok(()) => (true, "archived".to_string(), archived, None),
        Err(error) => (
            false,
            "rename-failed".to_string(),
            archived,
            Some(error.kind().to_string()),
        ),
    }
}

/// Flip the local `paused` flag. Reads the file fresh so a concurrent writer is not clobbered.
fn set_paused(
    active: &std::path::Path,
    paused: bool,
    email: &str,
) -> (bool, String, Option<String>) {
    let Ok(bytes) = std::fs::read(active) else {
        return (false, "not-bound".to_string(), None);
    };
    let Ok(mut document) = serde_json::from_slice::<Value>(&bytes) else {
        return (false, "unreadable".to_string(), None);
    };
    let found = document
        .get("email")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if !email.is_empty() && found != email {
        return (false, "email-mismatch".to_string(), None);
    }
    if (document.get("paused").and_then(Value::as_bool) == Some(true)) == paused {
        return (
            true,
            if paused {
                "already-paused"
            } else {
                "already-active"
            }
            .to_string(),
            None,
        );
    }
    if let Some(object) = document.as_object_mut() {
        if paused {
            object.insert("paused".to_string(), Value::Bool(true));
        } else {
            object.remove("paused");
        }
    }
    let Ok(text) = serde_json::to_string_pretty(&document) else {
        return (false, "write-failed".to_string(), None);
    };
    match aimail_store::private::write_text(active, format!("{text}\n").as_bytes()) {
        Ok(_) => (
            true,
            if paused { "paused" } else { "resumed" }.to_string(),
            None,
        ),
        Err(_) => (false, "write-failed".to_string(), None),
    }
}

/// Refuse a local lifecycle operation when the binding does not belong to this Host and current
/// workspace. The HostID is the stable identity, the HostDID is the current client key, and the
/// canonical workspace path is the session's ownership proof. All three are compared before any
/// local mutation or Gateway release.
fn owner_refusal(action: &str, email: &str, document: &Value, host: &Host) -> Option<Outcome> {
    let host_id = host.host_id.trim();
    let client_id = host.agent_system_id.trim();
    let bound_host = document
        .get("host_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let bound_client = document
        .get("agent_system_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if host_id.is_empty()
        || client_id.is_empty()
        || bound_host != host_id
        || bound_client != client_id
    {
        return Some(Outcome {
            value: json!({
                "success": false,
                "action": action,
                "reason": "not-owner",
                "error_code": "HOST_ID_MISMATCH",
                "email": email,
                "error": "this address binding belongs to another HostID or HostDID",
                "hint": "local lifecycle actions are limited to the Host and current HostDID that \
                         own the binding",
                "retryable": false,
            }),
            ..Outcome::default()
        });
    }

    let bound_workspace = document
        .get("workspace_path")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    let current_workspace = host.workspace_path.trim();
    let same_workspace = match (
        std::fs::canonicalize(bound_workspace),
        std::fs::canonicalize(current_workspace),
    ) {
        (Ok(bound), Ok(current)) => bound == current,
        _ => false,
    };
    if !same_workspace {
        let error = if bound_workspace.is_empty() {
            format!("{email} carries no workspace_path to verify ownership")
        } else if current_workspace.is_empty() {
            format!("the calling host/session supplied no workspace for {email}")
        } else {
            format!(
                "the current workspace {current_workspace} does not hold {email}; its binding is \
                 anchored at {bound_workspace}"
            )
        };
        return Some(Outcome {
            value: json!({
                "success": false,
                "action": action,
                "reason": "not-owner",
                "error_code": "WORKSPACE_MISMATCH",
                "email": email,
                "error": error,
                "hint": format!(
                    "{action} is limited to the session/workspace that owns the address binding"
                ),
                "retryable": false,
            }),
            ..Outcome::default()
        });
    }
    None
}

/// Run one lifecycle call.
#[must_use]
pub fn lifecycle(request: &Request, host: &Host, activation: &dyn Activation) -> Outcome {
    let action = request.action.trim().to_lowercase();
    let email = request.email.trim().to_lowercase();
    if !ACTIONS.contains(&action.as_str()) {
        return Outcome {
            value: json!({
                "success": false,
                "action": action,
                "reason": "bad-action",
                "error": "action must be one of bind|pause|resume|unbind|move",
            }),
            ..Outcome::default()
        };
    }
    if email.is_empty() {
        return Outcome {
            value: json!({
                "success": false,
                "action": action,
                "reason": "missing-email",
                "error": "email is required — the mailbox this acts on",
            }),
            ..Outcome::default()
        };
    }
    let traces = traces(&host.home, &email);

    if action == "bind" {
        // A single-address host refuses a second mailbox *before* a code is spent: a consumed code
        // cannot be re-issued, so the order is the only thing that protects the user.
        if host.address_model == "single" {
            let others = other_active_addresses(&host.home, &email);
            if let Some(other) = others.first() {
                // Evidence is written once, by the side that owns the wording: the kernel, into the
                // AgentSystemId's own log. stderr alone reached nobody (measured 2026-12-05: the record
                // existed, no fixture and no operator could read it), and a per-host copy would drift.
                {
                    use std::io::Write;
                    let asid = if host.agent_system_id.trim().is_empty() {
                        "unknown".to_string()
                    } else {
                        host.agent_system_id.trim().replace(['/', '\\', ' '], "_")
                    };
                    let line = format!(
                        "{}\n",
                        json!({
                            "ts": host.now,
                            "src": "kernel",
                            "success": false,
                            "event": "aimail-address-refused",
                            "action": "bind",
                            "reason": "second-address",
                            "error_code": "SINGLE_ADDRESS_HOST",
                            "failed": "wake",
                            "retryable": false,
                            "email": email,
                            "existing_email": other,
                            "address_model": host.address_model,
                        })
                    );
                    let dir = host.home.join("logs");
                    let written = std::fs::create_dir_all(&dir).is_ok()
                        && std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(dir.join(format!("aimail-{asid}.log")))
                            .map(|mut f| f.write_all(line.as_bytes()).is_ok())
                            .unwrap_or(false);
                    if !written {
                        eprint!("{line}");
                    }
                }
                return Outcome {
                    value: json!({
                        "success": false,
                        "action": "bind",
                        "reason": "second-address",
                        "error_code": "SINGLE_ADDRESS_HOST",
                        "failed": "wake",
                        "error": format!(
                            "this host holds a single active address ({other}); unbind it before \
                             binding {email} — no activation code was consumed"
                        ),
                        "hint": "unbind the current mailbox first, or run on a multi-address host; \
                                 the activation code was NOT consumed",
                        "retryable": false,
                        "email": email,
                        "existing_email": other,
                        "existing_emails": others,
                    }),
                    ..Outcome::default()
                };
            }
        }
        // No-code bind: a local DID-bound identity is the idempotent short-circuit. A supplied
        // code always goes to the Gateway, even when an active local binding exists, because
        // renewal, address-key rotation and the authoritative binding state are Gateway facts.
        if request.code.trim().is_empty() {
            if let Some((document, path)) = traces.active.as_ref() {
                let has_did = ["did_mail", "did_anchor_id"].iter().any(|field| {
                    document
                        .get(*field)
                        .and_then(Value::as_str)
                        .map(|value| !value.trim().is_empty())
                        .unwrap_or(false)
                });
                if has_did {
                    if let Some(refusal) = owner_refusal("bind", &email, document, host) {
                        return refusal;
                    }
                    let system_id = document
                        .get("system_id")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let mut value = crate::address::already_bound(
                        &email,
                        &system_id,
                        &path.to_string_lossy(),
                        false,
                        "",
                    );
                    pointer_write(host, &system_id, &email, &mut value);
                    return Outcome {
                        value,
                        ..Outcome::default()
                    };
                }
            }
        }
        // H-09 (owner 2026-12-19): one canonical workspace holds one active mailbox. This is the
        // binding-layer guarantee behind "one workspace = one agent": a second address must be
        // refused here, before an archive is restored or an activation code is redeemed. Mode ①
        // above excludes the address itself, and a paused binding still occupies its workspace.
        if let Some(refusal) = workspace_refusal(
            &email,
            host.workspace_path.trim(),
            &aimail_store::binding::BindingFile::at(&host.home)
                .workspace_use(&email, host.workspace_path.trim()),
        ) {
            return refusal;
        }
        // An archived binding is never a code-less restore source. Re-binding needs an activation
        // code from the manager so the Gateway can restore the same mapping authoritatively.
        if request.code.trim().is_empty() && traces.archived.is_some() {
            return Outcome {
                value: json!({
                    "success": false,
                    "action": "bind",
                    "reason": "code_required",
                    "error_code": "CODE_REQUIRED",
                    "email": email,
                    "error": "this address is unbound locally; request an activation code from \
                              the manager and bind again — archived bindings cannot be restored \
                              without the Gateway",
                    "retryable": false,
                    "gateway_calls": 0,
                }),
                ..Outcome::default()
            };
        }
        // Mode ③: cloud activation.
        if request.code.trim().is_empty() {
            return Outcome {
                value: json!({
                    "success": false,
                    "action": "bind",
                    "reason": "not-bound",
                    "error_code": "NO_ACTIVATION_CONTEXT",
                        "error": "no local binding (active or archived) for this address and no \
                                  activation code given",
                    "hint": "binding happens during install; nothing to do in this conversation",
                    "retryable": false,
                    "email": email,
                }),
                ..Outcome::default()
            };
        }
        let gateway = if request.gateway_url.trim().is_empty() {
            host.env_gateway_url.trim().to_string()
        } else {
            request.gateway_url.trim().to_string()
        };
        if gateway.is_empty() {
            return Outcome {
                value: json!({
                    "success": false,
                    "action": "bind",
                    "reason": "gateway-url-required",
                    "error": "gateway_url is required for cloud activation (or set AIMAIL_GW_URL)",
                    "email": email,
                }),
                ..Outcome::default()
            };
        }
        let reply = activation.activate(
            request.code.trim(),
            &email,
            &gateway,
            host.agent_system_id.trim(),
            host.host_id.trim(),
            host.workspace_path.trim(),
        );
        return activate(&email, &gateway, host, &reply);
    }

    // pause / resume / unbind (and move) all need an ACTIVE local binding.
    let Some((document, active)) = traces.active.as_ref() else {
        let extra = if traces.archived.is_some() {
            " (an archived binding exists — an activation code is required to re-bind)"
        } else {
            ""
        };
        return Outcome {
            value: json!({
                "success": false,
                "action": action,
                "reason": "not-bound",
                "error": format!("no active local binding for {email}{extra}"),
                "email": email,
            }),
            ..Outcome::default()
        };
    };

    if action == "move" {
        // Re-anchoring is not a local edit: the gateway holds the anchor it received at activation
        // and refuses pulls presenting another one (contract §13.3). Editing the file here would
        // leave the address permanently unpullable, so this action says what actually moves it.
        let registered = document
            .get("workspace_path")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        return Outcome {
            value: json!({
                "success": false,
                "action": "move",
                "reason": "re-activation-required",
                "email": email,
                "error": format!(
                    "this address is bound to workspace {} in the Gateway's AddressWorkspaceBinding; \
                     moving it requires an owner unbind and then re-activation with a new address code \
                     — editing the binding locally only makes the pull fail with \
                     workspace_binding_mismatch",
                    if registered.is_empty() { "(none)" } else { &registered }
                ),
                "system_id": document.get("system_id").cloned().unwrap_or(Value::Null),
                "workspace_path": registered,
            }),
            ..Outcome::default()
        };
    }

    if let Some(refusal) = owner_refusal(&action, &email, document, host) {
        return refusal;
    }

    if action == "pause" {
        let (success, reason, detail) = set_paused(active, true, &email);
        return Outcome {
            value: crate::address::paused(
                &email,
                success,
                &reason,
                &active.to_string_lossy(),
                detail.as_deref(),
            ),
            ..Outcome::default()
        };
    }
    if action == "resume" {
        let (success, reason, detail) = set_paused(active, false, &email);
        let value = crate::address::resumed(
            &email,
            success,
            &reason,
            &active.to_string_lossy(),
            detail.as_deref(),
        );
        return Outcome {
            value,
            added: if success && reason == "resumed" {
                Some(document.clone())
            } else {
                None
            },
            ..Outcome::default()
        };
    }

    // Authoritative owner release: the Gateway must confirm before anything is archived locally.
    // A failed network/4xx call leaves the active binding and the pointer untouched.
    let host_id = host.host_id.trim();
    let client_id = host.agent_system_id.trim();
    let workspace_binding = document
        .get("workspace_binding")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let system_id = document
        .get("system_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    let gateway_url = document
        .get("gateway_url")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if !aimail_store::client::valid_workspace_binding(&workspace_binding)
        || !aimail_store::binding::BindingFile::valid_system_id(&system_id)
        || gateway_url.is_empty()
    {
        return Outcome {
            value: json!({
                "success": false,
                "action": "unbind",
                "reason": "not-owner",
                "error_code": "WORKSPACE_BINDING_MISSING",
                "email": email,
                "error": "this binding carries no valid workspace binding or Gateway/system id",
                "retryable": false,
            }),
            ..Outcome::default()
        };
    }
    let release = activation.release(
        &email,
        &system_id,
        &gateway_url,
        host_id,
        client_id,
        &workspace_binding,
    );
    if release.get("success").and_then(Value::as_bool) != Some(true) {
        return Outcome {
            value: json!({
                "success": false,
                "action": "unbind",
                "reason": "release_failed",
                "error_code": "GATEWAY_RELEASE_FAILED",
                "email": email,
                "error": release
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or("gateway did not release the workspace binding"),
                "status": release.get("status").cloned().unwrap_or(Value::Null),
                "retryable": release.get("retryable").cloned().unwrap_or(json!(false)),
                "local_binding_retained": true,
                "gateway_release": release,
            }),
            ..Outcome::default()
        };
    }

    let (success, reason, archived, detail) = archive(active, &email);
    let mut value = {
        let (cleared, path, _why) = if success && reason == "archived" {
            pointer_clear(host, &email)
        } else {
            (false, String::new(), String::new())
        };
        crate::address::unbound(
            &email,
            &crate::address::UnbindFacts {
                success,
                reason: &reason,
                path: &active.to_string_lossy(),
                archived: &archived.to_string_lossy(),
                detail: detail.as_deref(),
                pointer_cleared: cleared,
                pointer_path: &path,
            },
        )
    };
    value["archived"] = json!(archived.to_string_lossy());
    value["binding_state"] = json!("unbound");
    value["gateway_release"] = release;
    Outcome {
        value,
        removed: if success && reason == "archived" {
            Some(document.clone())
        } else {
            None
        },
        ..Outcome::default()
    }
}

/// Finish a successful DID activation: the binding was written by the kernel's bind flow; add
/// the system connection file and the profile pointer.
fn activate(email: &str, gateway: &str, host: &Host, reply: &Value) -> Outcome {
    let status = reply.get("status").and_then(Value::as_i64).unwrap_or(0);
    let error = reply
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let binding_path = reply
        .get("binding_path")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string();
    if binding_path.is_empty() {
        return Outcome {
            value: crate::address::activation_failure(status, error),
            ..Outcome::default()
        };
    }
    let binding: Value = match std::fs::read(&binding_path)
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
    {
        Some(binding) => binding,
        None => {
            return Outcome {
                value: crate::address::activation_failure(
                    status,
                    "the activation succeeded but its DID binding could not be read",
                ),
                ..Outcome::default()
            };
        }
    };
    let has_did = ["did_mail", "did_anchor_id"].iter().any(|field| {
        binding
            .get(*field)
            .and_then(Value::as_str)
            .map(|value| !value.trim().is_empty())
            .unwrap_or(false)
    });
    if !has_did {
        return Outcome {
            value: crate::address::activation_failure(
                status,
                "activation response carried no DID binding",
            ),
            ..Outcome::default()
        };
    }
    let system_id = binding
        .get("system_id")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let address = binding
        .get("email")
        .and_then(Value::as_str)
        .filter(|value| !value.trim().is_empty())
        .unwrap_or(email)
        .to_string();
    let domain = binding
        .get("domain")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();

    // The system's connection file is create-if-absent: an existing system keeps its own facts.
    let connection = host
        .home
        .join("systems")
        .join(&system_id)
        .join("aimail_gateway.json");
    if !connection.is_file() {
        let document = json!({
            "gateway_url": gateway,
            "system_id": system_id,
            "domain": domain,
            "scope": "agent",
        });
        if let Ok(text) = serde_json::to_string_pretty(&document) {
            let _ = aimail_store::private::write_text(&connection, format!("{text}\n").as_bytes());
        }
    }

    let manager = binding
        .get("manager_address")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let mut value = json!({
        "success": true,
        "action": "bind",
        "reason": "activated",
        "email_address": address,
        "email": address,
        "system_id": system_id,
        "expires_at": binding.get("expires_at").cloned().unwrap_or(json!("")),
        "manager_address": manager,
        "config_path": binding_path,
        "gateway_calls": 1,
    });
    pointer_write(host, &system_id, &address, &mut value);
    Outcome {
        value,
        added: Some(binding),
        ..Outcome::default()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;
    use std::cell::RefCell;

    struct Script {
        reply: Value,
        calls: RefCell<Vec<(String, String, String)>>,
        /// Simulates the kernel bind flow writing a DID binding during activation.
        binding: Option<(std::path::PathBuf, Value)>,
        release: Option<Value>,
    }

    impl Script {
        fn new(reply: Value) -> Self {
            Self {
                reply,
                calls: RefCell::new(Vec::new()),
                binding: None,
                release: None,
            }
        }

        fn with_binding(mut self, path: std::path::PathBuf, document: Value) -> Self {
            self.binding = Some((path, document));
            self
        }

        fn with_release(mut self, reply: Value) -> Self {
            self.release = Some(reply);
            self
        }
    }

    impl Activation for Script {
        fn activate(
            &self,
            code: &str,
            email: &str,
            gateway_url: &str,
            agent_system_id: &str,
            _host_id: &str,
            workspace_path: &str,
        ) -> Value {
            self.calls.borrow_mut().push((
                code.to_string(),
                email.to_string(),
                format!("{gateway_url}|{agent_system_id}|{workspace_path}"),
            ));
            if let Some((path, document)) = &self.binding {
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let _ = std::fs::write(
                    path,
                    serde_json::to_vec_pretty(document).unwrap_or_default(),
                );
            }
            self.reply.clone()
        }

        fn release(
            &self,
            _email: &str,
            _system_id: &str,
            _gateway_url: &str,
            _host_id: &str,
            _client_id: &str,
            _workspace_binding: &str,
        ) -> Value {
            self.release.clone().unwrap_or_else(|| {
                json!({
                    "success": true,
                    "status": "released",
                    "binding_state": "unbound",
                    "mapping_version": 1,
                })
            })
        }
    }

    struct Env {
        home: std::path::PathBuf,
        profile: std::path::PathBuf,
        workspace: std::path::PathBuf,
    }

    fn env(tag: &str) -> Env {
        let root = std::env::temp_dir().join(format!(
            "aimail-lifecycle-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("aimail");
        let profile = root.join("profile");
        let workspace = root.join("workspace");
        std::fs::create_dir_all(&home).expect("home");
        std::fs::create_dir_all(&profile).expect("profile");
        std::fs::create_dir_all(&workspace).expect("workspace");
        Env {
            home,
            profile,
            workspace,
        }
    }

    fn host(space: &Env) -> Host {
        Host {
            home: space.home.clone(),
            profile_dir: space.profile.to_string_lossy().to_string(),
            address_model: String::new(),
            agent_system_id: "z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1".to_string(),
            host_id: HOST_ID.to_string(),
            workspace_path: space.workspace.to_string_lossy().to_string(),
            env_gateway_url: String::new(),
            now: "2026-12-03T10:00:00Z".to_string(),
        }
    }

    /// A real directory the canonicalizer can resolve; the lifecycle refuses to compare a
    /// workspace it cannot canonicalize when another binding claims one.
    fn workspace(space: &Env, name: &str) -> std::path::PathBuf {
        let dir = space.home.parent().expect("root").join(name);
        std::fs::create_dir_all(&dir).expect("workspace");
        dir
    }

    const ADDR: &str = "agent@test.local";
    const HOST_ID: &str = "host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const WORKSPACE_BINDING: &str =
        "1ca93fb661cba2d5a7e8cccfc261e72411b641880e5b4cd90412966cc5cb3fe4";

    fn write_binding(space: &Env, address: &str, key: &str, extra: Value) -> std::path::PathBuf {
        write_binding_for(space, "system-1", address, key, extra)
    }

    fn write_binding_for(
        space: &Env,
        system: &str,
        address: &str,
        did: &str,
        extra: Value,
    ) -> std::path::PathBuf {
        let layout = aimail_store::binding::BindingFile::at(&space.home);
        let path = layout.path_for(system, address);
        std::fs::create_dir_all(path.parent().expect("dir")).expect("dirs");
        let mut document = json!({
            "agent_id": "agent",
            "email": address,
            "gateway_url": "http://127.0.0.1:9",
            "domain": "test.local",
            "system_id": system,
            "agent_system_id": "z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1",
            "host_id": HOST_ID,
            "workspace_binding": WORKSPACE_BINDING,
            "workspace_path": space.workspace.to_string_lossy(),
            "mapping_version": 1,
            "did_mail": did,
            "did_anchor_id": format!("anchor:{did}"),
            "binding_source": "activate-address-code",
            "activated_at": "2026-12-03T10:00:00Z",
        });
        if let (Some(base), Some(extra)) = (document.as_object_mut(), extra.as_object()) {
            for (key, value) in extra {
                base.insert(key.clone(), value.clone());
            }
        }
        std::fs::write(
            &path,
            format!("{}\n", serde_json::to_string_pretty(&document).unwrap()),
        )
        .expect("write");
        path
    }

    /// A script that succeeds at cloud activation and writes the DID binding it reports.
    fn activating_script(space: &Env, email: &str, workspace_path: &str) -> Script {
        let binding_path =
            aimail_store::binding::BindingFile::at(&space.home).path_for("system-2", email);
        let document = json!({
            "agent_id": "agent",
            "email": email,
            "gateway_url": "http://gw.test",
            "domain": "test.local",
            "system_id": "system-2",
            "agent_system_id": "z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1",
            "host_id": HOST_ID,
            "workspace_binding": WORKSPACE_BINDING,
            "mapping_version": 1,
            "did_mail": "did:key:new",
            "did_anchor_id": "anchor:new",
            "did_api": "did:key:api",
            "workspace_path": workspace_path,
        });
        let reply = json!({
            "success": true,
            "binding_path": binding_path,
            "system_id": "system-2",
            "email_address": email,
            "expires_at": "",
        });
        Script::new(reply).with_binding(binding_path, document)
    }

    fn cleanup(space: &Env) {
        let _ = std::fs::remove_dir_all(space.home.parent().unwrap());
    }

    fn ask(action: &str, code: &str) -> Request {
        Request {
            action: action.to_string(),
            email: ADDR.to_string(),
            code: code.to_string(),
            gateway_url: String::new(),
        }
    }

    #[test]
    fn a_bad_action_and_a_missing_email_are_named() {
        let space = env("args");
        let script = Script::new(json!({}));
        let bad = lifecycle(&ask("explode", ""), &host(&space), &script);
        assert_eq!(bad.value["reason"], json!("bad-action"));
        let mut missing = ask("pause", "");
        missing.email = String::new();
        let empty = lifecycle(&missing, &host(&space), &script);
        assert_eq!(empty.value["reason"], json!("missing-email"));
        assert!(script.calls.borrow().is_empty());
        cleanup(&space);
    }

    #[test]
    fn an_existing_key_is_bound_without_a_call_and_the_pointer_is_healed() {
        let space = env("idempotent");
        write_binding(&space, ADDR, "k-1", json!({}));
        let script = Script::new(json!({}));
        let out = lifecycle(&ask("bind", ""), &host(&space), &script);
        assert_eq!(out.value["success"], json!(true));
        assert_eq!(out.value["reason"], json!("already_bound"));
        assert_eq!(out.value["gateway_calls"], json!(0));
        assert_eq!(out.value["pointer_written"], json!(true));
        assert!(script.calls.borrow().is_empty(), "no code was supplied");
        let pointer = space.profile.join(aimail_contract::naming::POINTER_FILE);
        let document: Value =
            serde_json::from_slice(&std::fs::read(&pointer).expect("pointer")).expect("json");
        assert_eq!(document["email"], json!(ADDR));
        assert_eq!(document["system_id"], json!("system-1"));
        cleanup(&space);
    }

    #[test]
    fn an_archived_binding_requires_a_code_and_is_not_restored() {
        let space = env("restore");
        let active = write_binding(&space, ADDR, "k-1", json!({ "paused": true }));
        let archived = aimail_store::binding::BindingFile::archived_path(&active, ARCHIVED_SUFFIX);
        std::fs::rename(&active, &archived).expect("archive");
        let script = Script::new(json!({}));
        let out = lifecycle(&ask("bind", ""), &host(&space), &script);
        assert_eq!(out.value["reason"], json!("code_required"));
        assert_eq!(out.value["error_code"], json!("CODE_REQUIRED"));
        assert_eq!(out.value["gateway_calls"], json!(0));
        assert!(!active.is_file(), "the archive is not a restore source");
        assert!(archived.is_file());
        assert!(script.calls.borrow().is_empty());
        cleanup(&space);
    }

    #[test]
    fn a_supplied_code_beats_the_archive() {
        let space = env("codewins");
        let active = write_binding(&space, ADDR, "k-old", json!({}));
        std::fs::rename(
            &active,
            aimail_store::binding::BindingFile::archived_path(&active, ARCHIVED_SUFFIX),
        )
        .expect("archive");
        let binding_path =
            aimail_store::binding::BindingFile::at(&space.home).path_for("system-2", ADDR);
        let document = json!({
            "agent_id": "agent", "email": ADDR,
            "gateway_url": "http://gw.test", "domain": "test.local",
            "system_id": "system-2", "agent_system_id": "z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1",
            "host_id": HOST_ID, "workspace_binding": WORKSPACE_BINDING,
            "did_mail": "did:key:new",
            "did_anchor_id": "anchor:new", "did_api": "did:key:api",
        });
        let script = Script::new(json!({
            "success": true, "binding_path": binding_path,
            "system_id": "system-2", "email_address": ADDR,
            "expires_at": "",
        }))
        .with_binding(binding_path, document);
        let mut request = ask("bind", "addr-1");
        request.gateway_url = "http://gw.test".to_string();
        let out = lifecycle(&request, &host(&space), &script);
        assert_eq!(out.value["reason"], json!("activated"));
        assert_eq!(
            script.calls.borrow().len(),
            1,
            "the code is redeemed, not the archive"
        );
        cleanup(&space);
    }

    #[test]
    fn a_second_address_on_a_single_address_host_is_refused_before_any_call() {
        let space = env("single");
        write_binding(&space, "other@test.local", "k-1", json!({}));
        let script = Script::new(json!({}));
        let mut host = host(&space);
        host.address_model = "single".to_string();
        let out = lifecycle(&ask("bind", "addr-1"), &host, &script);
        assert_eq!(out.value["reason"], json!("second-address"));
        assert_eq!(out.value["error_code"], json!("SINGLE_ADDRESS_HOST"));
        assert_eq!(out.value["failed"], json!("wake"));
        assert_eq!(out.value["existing_email"], json!("other@test.local"));
        assert!(script.calls.borrow().is_empty());
        cleanup(&space);
    }

    #[test]
    fn a_paused_mailbox_does_not_count_as_another_active_address() {
        let space = env("pausedothee");
        write_binding(&space, "other@test.local", "k-1", json!({ "paused": true }));
        let script = Script::new(json!({}));
        let mut host = host(&space);
        host.address_model = "single".to_string();
        let mut request = ask("bind", "");
        request.email = "new@test.local".to_string();
        let out = lifecycle(&request, &host, &script);
        assert_ne!(out.value["reason"], json!("second-address"));
        cleanup(&space);
    }

    #[test]
    fn an_activation_persists_the_binding_the_connection_file_and_the_pointer() {
        let space = env("activate");
        let binding_path =
            aimail_store::binding::BindingFile::at(&space.home).path_for("system-9", ADDR);
        let document = json!({
            "agent_id": "agent", "email": ADDR,
            "gateway_url": "http://gw.test", "domain": "test.local",
            "system_id": "system-9",
            "agent_system_id": "z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1", "host_id": HOST_ID,
            "workspace_binding": WORKSPACE_BINDING, "mapping_version": 1,
            "did_mail": "did:key:new",
            "did_anchor_id": "anchor:new", "did_api": "did:key:api",
            "binding_source": "activate-address-code",
            "manager_address": "boss@corp.test",
            "workspace_path": space.workspace.to_string_lossy(),
            "activated_at": "2026-12-03T10:00:00Z",
            "expires_at": "2027-01-01T00:00:00Z",
        });
        let reply = json!({
            "success": true, "binding_path": binding_path,
            "system_id": "system-9", "email_address": ADDR,
            "expires_at": "2027-01-01T00:00:00Z",
            "manager_address": "boss@corp.test",
        });
        let script = Script::new(reply).with_binding(binding_path, document);
        let mut request = ask("bind", "addr-9");
        request.gateway_url = "http://gw.test".to_string();
        let out = lifecycle(&request, &host(&space), &script);
        assert_eq!(out.value["success"], json!(true));
        assert_eq!(out.value["reason"], json!("activated"));
        assert_eq!(out.value["gateway_calls"], json!(1));
        assert_eq!(script.calls.borrow()[0].0, "addr-9");
        assert!(script.calls.borrow()[0].2.starts_with(&format!(
            "http://gw.test|z6MkfEZ8BR24TVmqYmjUoj2vMz7LHNPTdmhYMXfnrGjUdbj1|{}",
            space.workspace.to_string_lossy()
        )));

        let layout = aimail_store::binding::BindingFile::at(&space.home);
        let binding = layout.path_for("system-9", ADDR);
        let document: Value =
            serde_json::from_slice(&std::fs::read(&binding).expect("binding")).expect("json");
        assert_eq!(document["did_mail"], json!("did:key:new"));
        assert_eq!(document["binding_source"], json!("activate-address-code"));
        assert_eq!(document["manager_address"], json!("boss@corp.test"));
        assert_eq!(
            document["workspace_path"],
            json!(space.workspace.to_string_lossy())
        );
        assert_eq!(document["activated_at"], json!("2026-12-03T10:00:00Z"));
        let connection = space.home.join("systems/system-9/aimail_gateway.json");
        assert!(connection.is_file());
        let pointer = space.profile.join(aimail_contract::naming::POINTER_FILE);
        assert!(pointer.is_file());
        assert!(out.added.is_some(), "the host is told to hot-add it");
        cleanup(&space);
    }

    #[test]
    fn a_rejected_code_becomes_the_documented_failure_class() {
        let space = env("rejected");
        let script = Script::new(json!({ "success": false, "status": 403, "error": "nope" }));
        let mut request = ask("bind", "addr-1");
        request.gateway_url = "http://gw.test".to_string();
        let out = lifecycle(&request, &host(&space), &script);
        assert_eq!(out.value["success"], json!(false));
        assert_eq!(out.value["error_code"], json!("CODE_ADDRESS_MISMATCH"));
        assert_eq!(out.value["retryable"], json!(false));
        cleanup(&space);
    }

    #[test]
    fn pause_and_resume_flip_the_flag_and_report_the_idempotent_case() {
        let space = env("pause");
        write_binding(&space, ADDR, "k-1", json!({}));
        let script = Script::new(json!({}));
        let first = lifecycle(&ask("pause", ""), &host(&space), &script);
        assert_eq!(first.value["reason"], json!("paused"));
        assert!(first.value["note"]
            .as_str()
            .unwrap()
            .contains("cloud key is untouched"));
        let again = lifecycle(&ask("pause", ""), &host(&space), &script);
        assert_eq!(again.value["reason"], json!("already-paused"));
        let resumed = lifecycle(&ask("resume", ""), &host(&space), &script);
        assert_eq!(resumed.value["reason"], json!("resumed"));
        assert!(resumed.added.is_some(), "resume asks the host to hot-add");
        let active = aimail_store::binding::BindingFile::at(&space.home).path_for("system-1", ADDR);
        let document: Value =
            serde_json::from_slice(&std::fs::read(&active).expect("binding")).expect("json");
        assert_eq!(document.get("paused"), None);
        cleanup(&space);
    }

    #[test]
    fn pausing_without_a_binding_is_refused_and_mentions_the_archive() {
        let space = env("nobind");
        let active = write_binding(&space, ADDR, "k-1", json!({}));
        std::fs::rename(
            &active,
            aimail_store::binding::BindingFile::archived_path(&active, ARCHIVED_SUFFIX),
        )
        .expect("archive");
        let script = Script::new(json!({}));
        let out = lifecycle(&ask("pause", ""), &host(&space), &script);
        assert_eq!(out.value["reason"], json!("not-bound"));
        assert!(out
            .value
            .get("error")
            .and_then(Value::as_str)
            .unwrap()
            .contains("an archived binding exists"));
        cleanup(&space);
    }

    #[test]
    fn unbind_archives_and_clears_only_this_profiles_pointer() {
        let space = env("unbind");
        let active = write_binding(&space, ADDR, "k-1", json!({}));
        // a pointer for ANOTHER address must survive
        let pointer = space.profile.join(aimail_contract::naming::POINTER_FILE);
        std::fs::write(
            &pointer,
            "{\"system_id\":\"s\",\"email\":\"other@test.local\"}",
        )
        .expect("pointer");
        let script = Script::new(json!({}));
        let out = lifecycle(&ask("unbind", ""), &host(&space), &script);
        assert_eq!(out.value["reason"], json!("archived"));
        assert_eq!(out.value["pointer_cleared"], json!(false));
        assert!(!active.is_file());
        assert!(
            pointer.is_file(),
            "another mailbox's pointer is never touched"
        );
        assert!(out.removed.is_some(), "the host is told to stop the loop");

        // now the same profile's own pointer, on a fresh binding
        std::fs::rename(
            aimail_store::binding::BindingFile::archived_path(&active, ARCHIVED_SUFFIX),
            &active,
        )
        .expect("restore");
        std::fs::write(
            &pointer,
            format!("{{\"system_id\":\"s\",\"email\":\"{ADDR}\"}}"),
        )
        .expect("pointer");
        let again = lifecycle(&ask("unbind", ""), &host(&space), &script);
        assert_eq!(again.value["reason"], json!("archived"));
        assert_eq!(
            again.value["pointer_cleared"],
            json!(true),
            "its own pointer goes"
        );
        assert!(!pointer.is_file());

        // a second unbind has no active binding: not-bound, and it says where the key is
        let third = lifecycle(&ask("unbind", ""), &host(&space), &script);
        assert_eq!(third.value["reason"], json!("not-bound"));
        assert!(third
            .value
            .get("error")
            .and_then(Value::as_str)
            .unwrap()
            .contains("an archived binding exists"));
        cleanup(&space);
    }

    #[test]
    fn move_explains_that_re_activation_is_what_actually_moves_an_address() {
        let space = env("move");
        write_binding(&space, ADDR, "k-1", json!({ "workspace_path": "/old/ws" }));
        let script = Script::new(json!({}));
        let out = lifecycle(&ask("move", ""), &host(&space), &script);
        assert_eq!(out.value["reason"], json!("re-activation-required"));
        assert!(out.value["error"].as_str().unwrap().contains("/old/ws"));
        cleanup(&space);
    }

    #[test]
    fn unbind_keeps_the_local_binding_when_gateway_release_fails() {
        let space = env("release-failed");
        let active = write_binding(&space, ADDR, "k-1", json!({}));
        let script = Script::new(json!({})).with_release(json!({
            "success": false,
            "status": 409,
            "error": "workspace_binding_conflict",
            "retryable": false,
        }));
        let out = lifecycle(&ask("unbind", ""), &host(&space), &script);
        assert_eq!(out.value["success"], json!(false));
        assert_eq!(out.value["reason"], json!("release_failed"));
        assert_eq!(out.value["error_code"], json!("GATEWAY_RELEASE_FAILED"));
        assert_eq!(out.value["local_binding_retained"], json!(true));
        assert!(
            active.is_file(),
            "a failed release must not archive locally"
        );
        assert!(out.removed.is_none(), "the host must keep the loop armed");
        let archived = aimail_store::binding::BindingFile::archived_path(&active, ARCHIVED_SUFFIX);
        assert!(!archived.is_file());
        cleanup(&space);
    }

    #[test]
    fn owner_checks_refuse_lifecycle_from_another_workspace_before_mutation_or_release() {
        let space = env("owner-workspace");
        let bound_workspace = workspace(&space, "owner-bound-ws");
        let caller_workspace = workspace(&space, "owner-other-ws");
        let active = write_binding(
            &space,
            ADDR,
            "k-1",
            json!({ "workspace_path": bound_workspace.to_string_lossy() }),
        );
        let before = std::fs::read(&active).expect("binding bytes");
        let script = Script::new(json!({}));
        let mut host = host(&space);
        host.workspace_path = caller_workspace.to_string_lossy().to_string();

        for action in ["pause", "resume", "unbind"] {
            let out = lifecycle(&ask(action, ""), &host, &script);
            assert_eq!(out.value["success"], json!(false), "{action}");
            assert_eq!(out.value["reason"], json!("not-owner"), "{action}");
            assert_eq!(
                out.value["error_code"],
                json!("WORKSPACE_MISMATCH"),
                "{action}"
            );
            assert_eq!(
                std::fs::read(&active).expect("binding still active"),
                before,
                "{action} must not mutate the binding"
            );
            assert!(
                !aimail_store::binding::BindingFile::archived_path(&active, ARCHIVED_SUFFIX)
                    .is_file(),
                "{action} must not archive or release"
            );
        }

        let bind = lifecycle(&ask("bind", ""), &host, &script);
        assert_eq!(bind.value["reason"], json!("not-owner"));
        assert_eq!(bind.value["error_code"], json!("WORKSPACE_MISMATCH"));
        assert_eq!(
            std::fs::read(&active).expect("binding still active"),
            before
        );
        cleanup(&space);
    }

    #[test]
    fn owner_checks_refuse_a_foreign_host_id_or_host_did() {
        let space = env("owner-host");
        let active = write_binding(&space, ADDR, "k-1", json!({}));
        let before = std::fs::read(&active).expect("binding bytes");
        let script = Script::new(json!({}));

        for change in ["host_id", "agent_system_id"] {
            let mut host = host(&space);
            if change == "host_id" {
                host.host_id =
                    "host_ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
                        .to_string();
            } else {
                host.agent_system_id =
                    "z6Mknkm1figyGzeG2WUHoiF7C2vucmdisY3sp1pbeMcbcgyH".to_string();
            }
            for action in ["pause", "resume", "unbind", "bind"] {
                let out = lifecycle(&ask(action, ""), &host, &script);
                assert_eq!(out.value["success"], json!(false), "{change}/{action}");
                assert_eq!(out.value["reason"], json!("not-owner"), "{change}/{action}");
                assert_eq!(
                    out.value["error_code"],
                    json!("HOST_ID_MISMATCH"),
                    "{change}/{action}"
                );
                assert_eq!(
                    std::fs::read(&active).expect("binding still active"),
                    before
                );
            }
        }
        cleanup(&space);
    }

    #[test]
    fn no_profile_directory_means_no_pointer_side_effect() {
        let space = env("noprofile");
        write_binding(&space, ADDR, "k-1", json!({}));
        let script = Script::new(json!({}));
        let mut host = host(&space);
        host.profile_dir = String::new();
        let out = lifecycle(&ask("bind", ""), &host, &script);
        assert_eq!(out.value["reason"], json!("already_bound"));
        assert_eq!(out.value["pointer_written"], json!(false));
        assert_eq!(out.value["pointer_path"], json!(""));
        cleanup(&space);
    }

    #[test]
    fn a_second_address_in_one_workspace_is_refused_before_the_code_is_spent() {
        let space = env("workspace-in-use");
        let ws = workspace(&space, "shared-workspace");
        write_binding(
            &space,
            "other@test.local",
            "k-1",
            json!({ "workspace_path": ws.to_string_lossy() }),
        );
        let script = Script::new(json!({}));
        let mut host = host(&space);
        host.workspace_path = ws.to_string_lossy().to_string();
        let mut request = ask("bind", "addr-1");
        request.email = "second@test.local".to_string();
        let out = lifecycle(&request, &host, &script);
        assert_eq!(out.value["success"], json!(false));
        assert_eq!(out.value["reason"], json!("workspace-in-use"));
        assert_eq!(out.value["error_code"], json!("WORKSPACE_IN_USE"));
        assert_eq!(out.value["existing_email"], json!("other@test.local"));
        assert!(out.value["error"]
            .as_str()
            .unwrap()
            .contains("one workspace"));
        assert!(out.value["hint"].as_str().unwrap().contains("NOT consumed"));
        assert!(
            script.calls.borrow().is_empty(),
            "the activation code is never consumed"
        );
        cleanup(&space);
    }

    #[test]
    fn a_different_workspace_may_bind_a_second_address() {
        let space = env("workspace-different");
        let ws_a = workspace(&space, "ws-a");
        let ws_b = workspace(&space, "ws-b");
        write_binding(
            &space,
            "other@test.local",
            "k-1",
            json!({ "workspace_path": ws_a.to_string_lossy() }),
        );
        let script = activating_script(&space, "second@test.local", &ws_b.to_string_lossy());
        let mut host = host(&space);
        host.workspace_path = ws_b.to_string_lossy().to_string();
        let mut request = ask("bind", "addr-1");
        request.email = "second@test.local".to_string();
        request.gateway_url = "http://gw.test".to_string();
        let out = lifecycle(&request, &host, &script);
        assert_eq!(out.value["reason"], json!("activated"));
        assert_eq!(script.calls.borrow().len(), 1);
        cleanup(&space);
    }

    #[test]
    fn a_paused_binding_still_occupies_its_workspace() {
        let space = env("workspace-paused");
        let ws = workspace(&space, "occupied");
        write_binding(
            &space,
            "other@test.local",
            "k-1",
            json!({ "workspace_path": ws.to_string_lossy(), "paused": true }),
        );
        let script = Script::new(json!({}));
        let mut host = host(&space);
        host.workspace_path = ws.to_string_lossy().to_string();
        let mut request = ask("bind", "addr-1");
        request.email = "second@test.local".to_string();
        let out = lifecycle(&request, &host, &script);
        assert_eq!(out.value["reason"], json!("workspace-in-use"));
        assert_eq!(out.value["error_code"], json!("WORKSPACE_IN_USE"));
        assert!(script.calls.borrow().is_empty());
        cleanup(&space);
    }

    #[test]
    fn an_archived_binding_no_longer_occupies_its_workspace() {
        let space = env("workspace-archived");
        let ws = workspace(&space, "freed");
        let active = write_binding(
            &space,
            "other@test.local",
            "k-1",
            json!({ "workspace_path": ws.to_string_lossy() }),
        );
        std::fs::rename(
            &active,
            aimail_store::binding::BindingFile::archived_path(&active, ARCHIVED_SUFFIX),
        )
        .expect("archive");
        let script = activating_script(&space, "second@test.local", &ws.to_string_lossy());
        let mut host = host(&space);
        host.workspace_path = ws.to_string_lossy().to_string();
        let mut request = ask("bind", "addr-1");
        request.email = "second@test.local".to_string();
        request.gateway_url = "http://gw.test".to_string();
        let out = lifecycle(&request, &host, &script);
        assert_eq!(out.value["reason"], json!("activated"));
        assert_eq!(script.calls.borrow().len(), 1);
        cleanup(&space);
    }

    #[test]
    fn an_address_does_not_conflict_with_its_own_workspace() {
        let space = env("workspace-self");
        let ws = workspace(&space, "self");
        write_binding(
            &space,
            ADDR,
            "k-1",
            json!({ "workspace_path": ws.to_string_lossy() }),
        );
        let script = Script::new(json!({}));
        let mut host = host(&space);
        host.workspace_path = ws.to_string_lossy().to_string();
        let out = lifecycle(&ask("bind", ""), &host, &script);
        assert_eq!(out.value["success"], json!(true));
        assert_eq!(out.value["reason"], json!("already_bound"));
        assert!(script.calls.borrow().is_empty(), "no code was supplied");
        cleanup(&space);
    }

    #[test]
    fn a_code_less_bind_refuses_an_archive_even_when_its_workspace_is_free() {
        let space = env("workspace-restore");
        let ws = workspace(&space, "restore");
        let active = write_binding(
            &space,
            ADDR,
            "k-1",
            json!({ "workspace_path": ws.to_string_lossy() }),
        );
        std::fs::rename(
            &active,
            aimail_store::binding::BindingFile::archived_path(&active, ARCHIVED_SUFFIX),
        )
        .expect("archive");
        let script = Script::new(json!({}));
        let mut host = host(&space);
        host.workspace_path = ws.to_string_lossy().to_string();
        let out = lifecycle(&ask("bind", ""), &host, &script);
        assert_eq!(out.value["reason"], json!("code_required"));
        assert_eq!(out.value["gateway_calls"], json!(0));
        assert!(script.calls.borrow().is_empty());
        cleanup(&space);
    }

    #[cfg(unix)]
    #[test]
    fn workspace_comparison_uses_canonical_paths() {
        let space = env("workspace-symlink");
        let real = workspace(&space, "real-ws");
        let link = space.home.parent().unwrap().join("link-ws");
        std::os::unix::fs::symlink(&real, &link).expect("symlink");

        for (bound, caller) in [(&real, &link), (&link, &real)] {
            write_binding(
                &space,
                "other@test.local",
                "k-1",
                json!({ "workspace_path": bound.to_string_lossy() }),
            );
            let script = Script::new(json!({}));
            let mut host = host(&space);
            host.workspace_path = caller.to_string_lossy().to_string();
            let mut request = ask("bind", "addr-1");
            request.email = "second@test.local".to_string();
            let out = lifecycle(&request, &host, &script);
            assert_eq!(out.value["error_code"], json!("WORKSPACE_IN_USE"));
            assert!(script.calls.borrow().is_empty());
        }
        cleanup(&space);
    }

    #[test]
    fn an_unresolvable_workspace_claim_fails_closed() {
        let space = env("workspace-unresolvable");
        let ws = workspace(&space, "existing");
        let missing = space.home.parent().unwrap().join("missing-workspace");

        // The occupying binding's path is missing: it cannot be compared to the caller's workspace.
        write_binding(
            &space,
            "other@test.local",
            "k-1",
            json!({ "workspace_path": missing.to_string_lossy() }),
        );
        let script = Script::new(json!({}));
        let mut host = host(&space);
        host.workspace_path = ws.to_string_lossy().to_string();
        let mut request = ask("bind", "addr-1");
        request.email = "second@test.local".to_string();
        let out = lifecycle(&request, &host, &script);
        assert_eq!(out.value["reason"], json!("workspace-unverifiable"));
        assert_eq!(out.value["error_code"], json!("WORKSPACE_UNVERIFIABLE"));
        assert!(script.calls.borrow().is_empty());

        // The caller's path is missing while another active binding claims a real workspace.
        write_binding(
            &space,
            "other@test.local",
            "k-1",
            json!({ "workspace_path": ws.to_string_lossy() }),
        );
        host.workspace_path = missing.to_string_lossy().to_string();
        let out = lifecycle(&request, &host, &script);
        assert_eq!(out.value["error_code"], json!("WORKSPACE_UNVERIFIABLE"));
        assert!(script.calls.borrow().is_empty());
        cleanup(&space);
    }

    #[test]
    fn a_host_without_a_workspace_makes_no_claim() {
        let space = env("workspace-empty");
        let ws = workspace(&space, "occupied");
        write_binding(
            &space,
            "other@test.local",
            "k-1",
            json!({ "workspace_path": ws.to_string_lossy() }),
        );
        let script = activating_script(&space, "second@test.local", "");
        let mut host = host(&space);
        host.workspace_path = String::new();
        let mut request = ask("bind", "addr-1");
        request.email = "second@test.local".to_string();
        request.gateway_url = "http://gw.test".to_string();
        let out = lifecycle(&request, &host, &script);
        assert_eq!(out.value["reason"], json!("activated"));
        assert_eq!(script.calls.borrow().len(), 1);
        cleanup(&space);
    }
}
