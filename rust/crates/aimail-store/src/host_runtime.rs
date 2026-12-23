//! Process-level bridge to did-sdk's Host execution identity.
//!
//! AIMail processes establish a Host main runtime for an explicit host home instead of creating
//! legacy Host SelfIdentity files under `AIMAIL_HOME/hosts`. The process owns one main runtime per
//! canonical host home; repeated opens return the same runtime.
//!
//! Only [`initialize_main`] creates Host state and a HostSeed. [`open_main`] never creates either
//! one: a missing or invalid Host fails closed. Host home selection, Host main/child process
//! adoption and the rotation/backup migration are not wired into the legacy request paths yet.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, OnceLock};

use aimail_host::HostError;
use did_sdk::host::{HostContext, HostRuntime};
use did_sdk::DidSdkError;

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
    did_sdk::canonical_host_home(host_home)
        .map(PathBuf::from)
        .map_err(|error| HostError::failed(format!("Host home is unavailable: {error}")))
}

fn initialize_main_with<F>(host_home: &Path, initialize: F) -> Result<HostContext, HostError>
where
    F: FnOnce(&Path) -> Result<HostRuntime, DidSdkError>,
{
    let canonical = canonical_home(host_home)?;
    let mut runtimes = lock_runtimes();
    if runtimes.contains_key(&canonical) {
        return Err(HostError::refused(
            "a Host main runtime is already open for this host home",
        ));
    }
    let runtime = initialize(&canonical).map_err(|error| {
        HostError::failed(format!("Host runtime initialization failed: {error}"))
    })?;
    let context = runtime.context();
    runtimes.insert(canonical, runtime);
    Ok(context)
}

fn open_main_with<F>(host_home: &Path, open: F) -> Result<HostContext, HostError>
where
    F: FnOnce(&Path) -> Result<HostRuntime, DidSdkError>,
{
    let canonical = canonical_home(host_home)?;
    let mut runtimes = lock_runtimes();
    if let Some(runtime) = runtimes.get(&canonical) {
        return Ok(runtime.context());
    }
    let runtime = open(&canonical)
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
pub fn initialize_main(host_home: &Path) -> Result<HostContext, HostError> {
    initialize_main_with(host_home, |canonical| {
        futures_executor::block_on(HostRuntime::initialize_main(canonical))
    })
}

/// Open an existing Host in an explicit, already existing host home.
///
/// This never creates Host state or a HostSeed. A repeated open returns the existing process
/// runtime for the canonical home; a missing or invalid Host fails closed.
pub fn open_main(host_home: &Path) -> Result<HostContext, HostError> {
    open_main_with(host_home, |canonical| {
        futures_executor::block_on(HostRuntime::open_main(canonical))
    })
}

#[cfg(all(test, feature = "test-host-provider"))]
mod tests {
    #![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    use did_sdk::host::{HostFingerprintProvider, MemoryHostSeedStore};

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
            futures_executor::block_on(HostRuntime::initialize_main_with_providers(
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
            futures_executor::block_on(HostRuntime::open_main_with_providers(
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
            futures_executor::block_on(HostRuntime::open_main_with_providers(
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
            futures_executor::block_on(HostRuntime::initialize_main_with_providers(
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
}
