//! Process-level bridge to did-sdk's Host execution identity.
//!
//! AIMail processes establish a Host main runtime for an explicit host home instead of creating
//! legacy Host SelfIdentity files under `AIMAIL_HOME/hosts`. The process owns one main runtime per
//! canonical host home; repeated opens return the same runtime.
//!
//! Only [`initialize_main`] creates Host state and a HostSeed. [`open_main`] never creates either
//! one: a missing or invalid Host fails closed. The explicit init/open entries are exposed through
//! the Node and Python bindings; bind/leave/address-release signing resolves the already-open
//! process Host runtime. Legacy `AIMAIL_HOME/hosts` state, Client Rebind and the old backup bundle
//! are intentionally not read or recreated here.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use aimail_host::HostError;
use did_sdk::host::{HostContext, HostRuntime};
use did_sdk::{AnchorProofRoots, DidSdkConfig, DidSdkError, DidStore, StoreScope, TrustRootSource};
use serde::Serialize;

static RUNTIMES: OnceLock<Mutex<HashMap<PathBuf, HostRuntime>>> = OnceLock::new();

fn runtimes() -> &'static Mutex<HashMap<PathBuf, HostRuntime>> {
    RUNTIMES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn lock_runtimes() -> MutexGuard<'static, HashMap<PathBuf, HostRuntime>> {
    runtimes()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn canonical_home(host_home: &Path) -> Result<PathBuf, HostError> {
    let canonical = std::fs::canonicalize(host_home).map_err(|error| {
        HostError::failed(format!(
            "Host home {} is unavailable: {error}",
            host_home.display()
        ))
    })?;
    if !canonical.is_dir() {
        return Err(HostError::failed(format!(
            "Host home {} is not a directory",
            canonical.display()
        )));
    }
    Ok(canonical)
}

/// Open the Host-scope did-sdk store (keys, credentials, documents) for a canonical host home.
fn open_host_store(canonical: &Path) -> Result<DidStore, HostError> {
    let mut config = DidSdkConfig::default();
    config.store_root = canonical.join("store");
    config.store_scope = StoreScope::for_host_home(canonical)
        .map_err(|error| HostError::failed(format!("Host store scope: {error}")))?;
    config.password_file = canonical.join("store.password");
    config
        .open_store()
        .map_err(|error| HostError::failed(format!("Host store: {error}")))
}

/// Drive a did-sdk Host future from AIMail's synchronous entry points.
///
/// did-sdk's Host state and trust-roots document reads use `tokio::fs`; a Tokio runtime context
/// must therefore be entered while the future is polled. We do not nest `Runtime::block_on`, so
/// this remains usable from sync FFI callers and test threads that are not already on a worker.
fn block_on<F: std::future::Future>(future: F) -> F::Output {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("Host future runtime");
    let _guard = runtime.enter();
    futures_executor::block_on(future)
}

fn initialize_main_with<F>(host_home: &Path, initialize: F) -> Result<HostContext, HostError>
where
    F: FnOnce(&Path, &DidStore) -> Result<HostRuntime, DidSdkError>,
{
    let canonical = canonical_home(host_home)?;
    let mut runtimes = lock_runtimes();
    if runtimes.contains_key(&canonical) {
        return Err(HostError::refused(
            "a Host main runtime is already open for this host home",
        ));
    }
    let store = open_host_store(&canonical)?;
    let runtime = initialize(&canonical, &store).map_err(|error| {
        HostError::failed(format!("Host runtime initialization failed: {error}"))
    })?;
    let context = runtime.context();
    runtimes.insert(canonical, runtime);
    Ok(context)
}

fn open_main_with<F>(host_home: &Path, open: F) -> Result<HostContext, HostError>
where
    F: FnOnce(&Path, &DidStore) -> Result<HostRuntime, DidSdkError>,
{
    let canonical = canonical_home(host_home)?;
    let mut runtimes = lock_runtimes();
    if let Some(runtime) = runtimes.get(&canonical) {
        return Ok(runtime.context());
    }
    let store = open_host_store(&canonical)?;
    let runtime = open(&canonical, &store)
        .map_err(|error| HostError::failed(format!("Host runtime open failed: {error}")))?;
    let context = runtime.context();
    runtimes.insert(canonical, runtime);
    Ok(context)
}

/// Initialize a new Host in an explicit, already existing host home.
///
/// This is the only entry point that creates Host state and a HostSeed. It returns the process
/// [`HostContext`] and keeps the Host main runtime alive for the lifetime of the process. The call
/// fails when this process already has a runtime for the home or when Host state/seed already exists.
///
/// First provisioning without an explicit trust-roots file uses did-sdk's compile-time bundle; a
/// non-empty bundle is required. After the one write the roots come only from the Host store's
/// `host-trust-roots/current` document.
pub fn initialize_main(host_home: &Path) -> Result<HostContext, HostError> {
    initialize_main_with_trust_roots_file(host_home, None)
}

/// Initialize a new Host with an explicit first-provisioning trust-roots file.
///
/// The file is a JSON array of Ed25519 `did:key` AnchorProof signer roots. Passing `Some(path)`
/// selects the File source and never falls back to the compiled bundle; `None` uses did-sdk's
/// compile-time bundle. After successful initialization only the Host store document is read.
pub fn initialize_main_with_trust_roots_file(
    host_home: &Path,
    trust_roots_file: Option<&Path>,
) -> Result<HostContext, HostError> {
    let source = trust_roots_file
        .map(|path| TrustRootSource::File(path.to_path_buf()))
        .unwrap_or(TrustRootSource::Compiled);
    initialize_main_with(host_home, move |canonical, store| {
        block_on(HostRuntime::initialize_main_with_store_and_trust_roots(
            canonical, store, source,
        ))
    })
}

/// Read the verified AnchorProof roots from the open Host's `host-trust-roots` document.
pub fn trust_roots_for_host_id(host_id: &str) -> Result<AnchorProofRoots, HostError> {
    let runtime = lock_runtimes()
        .values()
        .find(|runtime| runtime.host_id() == host_id)
        .cloned()
        .ok_or_else(|| HostError::refused("Host identity is not open in this process"))?;
    block_on(runtime.trust_roots())
        .map_err(|error| HostError::failed(format!("Host trust roots: {error}")))
}

/// Read the verified AnchorProof roots for a Host home.
///
/// Uses the live main runtime when this process has one; otherwise opens the Host-scope store and
/// uses did-sdk's read-only `host_trust_roots` verification. It never consults the initialization
/// source (File or Compiled) after the Host was created.
pub fn trust_roots_for_host_home(host_home: &Path) -> Result<AnchorProofRoots, HostError> {
    let canonical = canonical_home(host_home)?;
    if let Some(runtime) = lock_runtimes().get(&canonical).cloned() {
        return block_on(runtime.trust_roots())
            .map_err(|error| HostError::failed(format!("Host trust roots: {error}")));
    }
    let store = open_host_store(&canonical)?;
    block_on(did_sdk::host::host_trust_roots(&canonical, &store))
        .map_err(|error| HostError::failed(format!("Host trust roots: {error}")))
}

/// Read the verified AnchorProof roots of the Host named by an address binding.
pub fn trust_roots_for_binding_dir(binding_dir: &Path) -> Result<AnchorProofRoots, HostError> {
    let path = binding_dir.join(aimail_contract::naming::BINDING_FILE);
    let bytes = std::fs::read(&path).map_err(|error| {
        HostError::refused(format!(
            "binding {} is unavailable: {error}",
            path.display()
        ))
    })?;
    let doc = crate::binding::BindingDoc::parse(&bytes)
        .map_err(|error| HostError::refused(format!("binding is unreadable: {error}")))?;
    let host_id = doc.text("host_id");
    if host_id.trim().is_empty() {
        return Err(HostError::refused(
            "binding has no host_id for Host trust roots",
        ));
    }
    if let Ok(roots) = trust_roots_for_host_id(&host_id) {
        return Ok(roots);
    }
    // Synchronous SDK entry points (and the deterministic L2 drivers) call `send` in a fresh
    // process without first opening the Host main runtime. The Host profile home is still known
    // from the standard environment variable; open it read-only, verify it is the binding's Host,
    // and then read the same signed trust-roots document from its did-sdk store.
    if let Ok(host_home) = std::env::var("AIMAIL_AGENT_HOME") {
        let host_home = host_home.trim();
        if !host_home.is_empty() {
            // A host process already holds the main lock; a direct SDK driver cannot, and must
            // not, acquire it. The did-sdk read-only helper verifies the Host state and signed
            // trust-roots document without the home lock.
            if let Ok(roots) = trust_roots_for_host_home(Path::new(host_home)) {
                return Ok(roots);
            }
        }
    }
    trust_roots_for_host_id(&host_id)
}

/// Find an address binding under an AIMail home and read its Host's trust roots.
pub fn trust_roots_for_binding_identity(
    home: &Path,
    email: &str,
) -> Result<AnchorProofRoots, HostError> {
    let wanted = email.trim().to_ascii_lowercase();
    let leaf = crate::binding::BindingFile::at(home)
        .scan("")
        .into_iter()
        .find(|(_, doc)| doc.email() == wanted)
        .and_then(|(path, _)| path.parent().map(Path::to_path_buf))
        .ok_or_else(|| HostError::refused(format!("no binding for {email}")))?;
    trust_roots_for_binding_dir(&leaf)
}

/// Open an existing Host in an explicit, already existing host home.
///
/// This never creates Host state or a HostSeed. A repeated open returns the existing process
/// runtime for the canonical home; a missing or invalid Host fails closed.
pub fn open_main(host_home: &Path) -> Result<HostContext, HostError> {
    open_main_with(host_home, |canonical, store| {
        block_on(HostRuntime::open_main_with_store(canonical, store))
    })
}

/// One process-level Host identity view returned by the explicit init/open FFI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HostRuntimeIdentity {
    /// Stable HostID.
    pub host_id: String,
    /// AIMail protocol alias for the current HostDID (bare `did:key` multibase).
    pub host_did: String,
    /// Current did-sdk HostDID (`did:key:` form).
    pub host_did_full: String,
    /// Canonical Host home.
    pub host_home: String,
    /// Current HostKeyBinding generation.
    pub generation: u64,
    /// Current HostKeyBinding hash.
    pub host_key_binding_hash: String,
    /// Whether this process owns the Host main runtime.
    pub is_main: bool,
}

/// Describe the current identity of one live Host context.
#[must_use]
pub fn identity_of(context: &HostContext) -> HostRuntimeIdentity {
    let host_did_full = context.host_did();
    HostRuntimeIdentity {
        host_id: context.host_id().to_string(),
        host_did: host_did_full
            .strip_prefix("did:key:")
            .unwrap_or(&host_did_full)
            .to_string(),
        host_did_full,
        host_home: context.host_home().to_string_lossy().into_owned(),
        generation: context.current_generation(),
        host_key_binding_hash: context.current_host_key_binding().binding_hash(),
        is_main: context.is_main(),
    }
}

/// Return the live process context for a HostID, if this process opened it.
#[must_use]
pub fn context_for_host_id(host_id: &str) -> Option<HostContext> {
    lock_runtimes()
        .values()
        .find(|runtime| runtime.host_id() == host_id)
        .map(HostRuntime::context)
}

/// Return the live process context for a canonical Host home, if this process opened it.
#[must_use]
pub fn context_for_host_home(host_home: &Path) -> Option<HostContext> {
    let canonical = canonical_home(host_home).ok()?;
    lock_runtimes().get(&canonical).map(HostRuntime::context)
}

/// Identity view for one HostID.
///
/// Uses the open Host main runtime when this process owns it. A direct SDK helper running beside
/// the host process may not acquire the main-home lock; in that case read and validate the Host
/// state document through the Host store using the standard Host profile-home environment.
#[must_use]
pub fn identity_for_host_id(host_id: &str) -> Option<HostRuntimeIdentity> {
    if let Some(context) = context_for_host_id(host_id) {
        return Some(identity_of(&context));
    }
    let host_home = std::env::var("AIMAIL_AGENT_HOME").ok()?;
    let canonical = canonical_home(Path::new(host_home.trim())).ok()?;
    let store = open_host_store(&canonical).ok()?;
    let identity = block_on(did_sdk::host::host_current_identity(&canonical, &store)).ok()?;
    if identity.host_id != host_id {
        return None;
    }
    Some(HostRuntimeIdentity {
        host_id: identity.host_id,
        host_did: identity
            .host_did
            .strip_prefix("did:key:")
            .unwrap_or(&identity.host_did)
            .to_string(),
        host_did_full: identity.host_did,
        host_home: identity.host_home,
        generation: identity.generation,
        host_key_binding_hash: identity.host_key_binding_hash,
        is_main: false,
    })
}

/// Identity view for one open Host home.
#[must_use]
pub fn identity_for_host_home(host_home: &Path) -> Option<HostRuntimeIdentity> {
    context_for_host_home(host_home).map(|context| identity_of(&context))
}

fn normalized_host_did(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if !aimail_ident::is_valid_client_ref(trimmed) {
        return None;
    }
    Some(
        trimmed
            .strip_prefix("did:key:")
            .unwrap_or(trimmed)
            .to_string(),
    )
}

/// Sign with the current HostDID of one open HostID.
///
/// The caller-supplied HostID and HostDID must both name the current process Host. This is the
/// single signing entry for AIMail's legacy client proofs after the Host identity migration.
pub fn sign_host_payload(
    host_id: &str,
    host_did: &str,
    payload: &[u8],
) -> Result<Vec<u8>, HostError> {
    let context = context_for_host_id(host_id)
        .ok_or_else(|| HostError::refused("Host identity is not open in this process"))?;
    let expected = normalized_host_did(&context.host_did())
        .ok_or_else(|| HostError::failed("open Host runtime returned an invalid HostDID"))?;
    let requested = normalized_host_did(host_did)
        .ok_or_else(|| HostError::refused("client id is not a HostDID"))?;
    if requested != expected {
        return Err(HostError::refused(
            "HostDID is not the current Host identity",
        ));
    }
    context
        .sign_current(payload)
        .map_err(|error| HostError::failed(format!("Host signature: {error}")))
}

/// Produce the Host acceptance proof for one proposed PrincipalHostBinding.
///
/// The HostBinding claims must name this open HostID and a HostKeyBinding pin that is not ahead
/// of the current process Host. This is the single signing entry for AddressHostBinding acceptance
/// during activation and other HostBinding flows.
pub fn accept_principal_host_binding_for_host(
    host_id: &str,
    claims: &serde_json::Value,
) -> Result<serde_json::Value, HostError> {
    let context = context_for_host_id(host_id)
        .ok_or_else(|| HostError::refused("Host identity is not open in this process"))?;
    let claims: did_sdk::host::HostBindingClaims = serde_json::from_value(claims.clone())
        .map_err(|error| HostError::refused(format!("invalid HostBinding claims: {error}")))?;
    let proof = did_sdk::host::accept_principal_host_binding(&context, &claims)
        .map_err(|error| HostError::failed(format!("HostBinding acceptance: {error}")))?;
    serde_json::to_value(proof)
        .map_err(|error| HostError::failed(format!("serialize HostBinding acceptance: {error}")))
}

/// Find the open Host context whose current HostDID matches one client id and sign with it.
pub fn sign_host_payload_for_client(client_id: &str, payload: &[u8]) -> Result<Vec<u8>, HostError> {
    let requested = normalized_host_did(client_id)
        .ok_or_else(|| HostError::refused("client id is not a HostDID"))?;
    let context = lock_runtimes()
        .values()
        .find(|runtime| {
            normalized_host_did(&runtime.host_did()).as_deref() == Some(requested.as_str())
        })
        .map(HostRuntime::context)
        .ok_or_else(|| HostError::refused("Host identity is not open in this process"))?;
    context
        .sign_current(payload)
        .map_err(|error| HostError::failed(format!("Host signature: {error}")))
}

#[cfg(all(test, feature = "test-host-provider"))]
mod tests {
    #![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    use did_sdk::host::{
        HostBindingClaims, HostBindingState, HostFingerprintProvider, MemoryHostSeedStore,
    };

    struct FixedProvider;

    impl HostFingerprintProvider for FixedProvider {
        fn provider_id(&self) -> &str {
            "test.provider"
        }

        fn read(&self) -> Result<String, DidSdkError> {
            Ok("aimail-host-runtime-test".into())
        }
    }

    fn test_providers() -> Vec<Arc<dyn HostFingerprintProvider>> {
        vec![Arc::new(FixedProvider)]
    }

    struct TempHome {
        path: PathBuf,
    }

    impl TempHome {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_nanos())
                .unwrap_or_default();
            let path = std::env::temp_dir().join(format!(
                "aimail-host-runtime-{}-{sequence}-{nanos}",
                std::process::id()
            ));
            std::fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for TempHome {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }

    fn forget_runtime(home: &Path) {
        let canonical = canonical_home(home).unwrap();
        let _ = lock_runtimes().remove(&canonical);
    }

    #[test]
    fn initialize_and_open_keep_one_main_runtime_per_home() {
        let home = TempHome::new();
        let seed_store = Arc::new(MemoryHostSeedStore::new());
        let seed_for_init = seed_store.clone();
        let initialized = initialize_main_with(&home.path, move |canonical| {
            block_on(HostRuntime::initialize_main_with_providers(
                canonical,
                test_providers(),
                seed_for_init,
            ))
        })
        .unwrap();
        let host_id = initialized.host_id().to_string();
        let host_did = initialized.host_did();
        assert!(initialized.sign_current(b"host-runtime").is_ok());

        let duplicate = initialize_main(&home.path).unwrap_err();
        assert_eq!(duplicate.code, "refused");

        let cached = open_main(&home.path).unwrap();
        assert_eq!(cached.host_id(), host_id);
        assert_eq!(cached.host_did(), host_did);

        drop(initialized);
        drop(cached);
        forget_runtime(&home.path);

        let seed_for_open = seed_store.clone();
        let reopened = open_main_with(&home.path, move |canonical| {
            block_on(HostRuntime::open_main_with_providers(
                canonical,
                test_providers(),
                seed_for_open,
            ))
        })
        .unwrap();
        assert_eq!(reopened.host_id(), host_id);
        assert_eq!(reopened.host_did(), host_did);
        assert!(reopened.sign_current(b"host-runtime").is_ok());

        drop(reopened);
        forget_runtime(&home.path);
    }

    #[test]
    fn open_never_creates_host_state() {
        let home = TempHome::new();
        let seed_store = Arc::new(MemoryHostSeedStore::new());
        let seed_for_open = seed_store.clone();
        let error = open_main_with(&home.path, move |canonical| {
            block_on(HostRuntime::open_main_with_providers(
                canonical,
                test_providers(),
                seed_for_open,
            ))
        })
        .unwrap_err();
        assert_eq!(error.code, "host-error");
        assert!(lock_runtimes()
            .get(&canonical_home(&home.path).unwrap())
            .is_none());

        let seed_for_init = seed_store.clone();
        let initialized = initialize_main_with(&home.path, move |canonical| {
            block_on(HostRuntime::initialize_main_with_providers(
                canonical,
                test_providers(),
                seed_for_init,
            ))
        })
        .unwrap();
        assert!(initialized.host_id().starts_with("host_"));

        drop(initialized);
        forget_runtime(&home.path);
    }

    #[test]
    fn address_host_binding_acceptance_uses_open_host_context() {
        let home = TempHome::new();
        let seed_store = Arc::new(MemoryHostSeedStore::new());
        let seed_for_init = seed_store.clone();
        let context = initialize_main_with(&home.path, move |canonical| {
            block_on(HostRuntime::initialize_main_with_providers(
                canonical,
                test_providers(),
                seed_for_init,
            ))
        })
        .unwrap();
        let host_id = context.host_id().to_string();
        let current = context.current_host_key_binding();
        let claims = HostBindingClaims {
            issuer: "did:key:z6MkTestAuthority".into(),
            subject_kind: "address".into(),
            subject_id: "alice@example.test".into(),
            host_id: host_id.clone(),
            role: None,
            scope: None,
            workspace: None,
            valid_from: 1,
            valid_until: None,
            binding_state: HostBindingState::Active,
            initial_host_key_binding_hash: current.binding_hash(),
            initial_hkb_generation: current.generation,
            issuer_host: context.host_ref(),
        };
        let value = serde_json::to_value(&claims).unwrap();
        let proof = accept_principal_host_binding_for_host(&host_id, &value).unwrap();
        assert_eq!(proof["host_id"], host_id);
        assert_eq!(proof["host_did"], context.host_did());
        assert!(proof["signature"].is_array());
        assert!(accept_principal_host_binding_for_host("host_not_open", &value).is_err());
        drop(context);
        forget_runtime(&home.path);
    }
}
