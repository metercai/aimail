//! Role templates: the `prompt_rules` lookup (S5b, first piece).
//!
//! A mail can carry a role name (`X-AIMail-Prompt`, a board channel, the welcome path) and the
//! pipeline injects that role's text into the prompt. Which file that is, in which order, and
//! whether a generic fallback is allowed, is a contract the shipped Python states precisely
//! (`aimail_base::_read_role_file`) and both SDKs re-implement:
//!
//! 1. **address level** — `systems/<sid>/<address>/role_prompt/<name>.md` (an override);
//! 2. **system level** — `systems/<sid>/board/role_prompt/<name>.md`;
//! 3. **`common.md`** — *only* when the caller allows it, and only the board channel does
//!    (ruling 2026-10-25: the a2a board keeps a generic template when the named role is missing,
//!    while whoami / calibration / prompt_rules must **not** inject the generic text).
//!
//! Getting step 3 wrong is not cosmetic: injecting `common.md` into a `role_calibrator` turn makes
//! an agent answer as the board's generic role instead of doing what was asked. So the lookup
//! returns what it searched, and a miss is an explicit empty result rather than an exception —
//! "no injection, chain continues" is the shipped behaviour.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use aimail_store::binding::BindingFile;

/// The fallback file name the board channel may use.
pub const COMMON_ROLE_FILE: &str = "common.md";

/// What a role lookup found, and where it looked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleLookup {
    /// The file's text, `""` on a miss (the caller continues without injecting).
    pub text: String,
    /// The file that was read, `None` on a miss.
    pub path: Option<PathBuf>,
    /// Every path tried, in order — for the "role file missing, searched: …" line.
    pub searched: Vec<PathBuf>,
    /// Whether the answer came from the generic fallback rather than the named role.
    pub used_common: bool,
}

impl RoleLookup {
    /// Whether a role was found at all.
    #[must_use]
    pub fn found(&self) -> bool {
        self.path.is_some()
    }
}

/// The two directories a role can live in, under one aimail home.
#[derive(Debug, Clone)]
pub struct RoleDirs {
    /// The address-level override directory (`…/role_prompt`), `None` when the address is empty.
    address_dir: Option<PathBuf>,
    /// The system-level directory (`…/board/role_prompt`).
    system_dir: PathBuf,
}

impl RoleDirs {
    /// Resolve the directories for one agent (parity: `_read_role_file`'s two roots).
    ///
    /// `system_id` falls back to `default` when empty — the same value the Python uses when no
    /// config is loaded, so a kernel without a profile still finds the system-level roles.
    #[must_use]
    pub fn resolve(home: &Path, system_id: &str, address: &str) -> Self {
        let sid = if system_id.trim().is_empty() {
            "default"
        } else {
            system_id.trim()
        };
        let systems = home.join("systems").join(sid);
        let cleaned = address.trim();
        Self {
            address_dir: if cleaned.is_empty() {
                None
            } else {
                Some(
                    systems
                        .join(BindingFile::dir_name(cleaned))
                        .join("role_prompt"),
                )
            },
            system_dir: systems.join("board").join("role_prompt"),
        }
    }

    /// The address-level override directory, when there is an address.
    #[must_use]
    pub fn address_dir(&self) -> Option<&Path> {
        self.address_dir.as_deref()
    }

    /// The system-level directory.
    #[must_use]
    pub fn system_dir(&self) -> &Path {
        &self.system_dir
    }
}

/// Look up one role template (parity: `aimail_base::_read_role_file`).
///
/// `name` is case-insensitive (the file name is lowercased before lookup). `allow_common` is the
/// board channel's privilege, not a default: passing `true` from anywhere else would inject the
/// generic text into a turn that asked for something specific.
#[must_use]
pub fn read_role(
    home: &Path,
    system_id: &str,
    address: &str,
    name: &str,
    allow_common: bool,
) -> RoleLookup {
    let dirs = RoleDirs::resolve(home, system_id, address);
    let file = format!("{}.md", name.trim().to_lowercase());

    let mut searched: Vec<PathBuf> = Vec::new();
    if let Some(dir) = dirs.address_dir.as_ref() {
        searched.push(dir.join(&file));
    }
    searched.push(dirs.system_dir.join(&file));
    if allow_common {
        searched.push(dirs.system_dir.join(COMMON_ROLE_FILE));
    }

    for (index, path) in searched.iter().enumerate() {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let used_common = index + 1 == searched.len() && allow_common && file != COMMON_ROLE_FILE;
        return RoleLookup {
            text,
            path: Some(path.clone()),
            searched,
            used_common,
        };
    }

    RoleLookup {
        text: String::new(),
        path: None,
        searched,
        used_common: false,
    }
}

#[cfg(test)]
mod tests {
    // Test code may assert hard: a failed expectation is the point.
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    fn home(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("aimail-roles-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn write(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).expect("mkdir");
        std::fs::write(path, text).expect("write");
    }

    #[test]
    fn the_address_override_wins_over_the_system_level_file() {
        let home = home("override");
        let dirs = RoleDirs::resolve(&home, "system-1", "alice@test.local");
        write(
            &dirs.address_dir().unwrap().join("reviewer.md"),
            "address text",
        );
        write(&dirs.system_dir().join("reviewer.md"), "system text");

        let found = read_role(&home, "system-1", "alice@test.local", "reviewer", false);
        assert_eq!(found.text, "address text");
        assert!(!found.used_common);
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_system_level_file_is_the_second_choice() {
        let home = home("system");
        let dirs = RoleDirs::resolve(&home, "system-1", "alice@test.local");
        write(&dirs.system_dir().join("reviewer.md"), "system text");

        let found = read_role(&home, "system-1", "alice@test.local", "reviewer", false);
        assert_eq!(found.text, "system text");
        assert_eq!(
            found.path.as_deref(),
            Some(dirs.system_dir().join("reviewer.md").as_path())
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn common_md_is_a_board_privilege_not_a_default() {
        let home = home("common");
        let dirs = RoleDirs::resolve(&home, "system-1", "alice@test.local");
        write(
            &dirs.system_dir().join(COMMON_ROLE_FILE),
            "generic board text",
        );

        // The board channel may fall back…
        let board = read_role(&home, "system-1", "alice@test.local", "reviewer", true);
        assert_eq!(board.text, "generic board text");
        assert!(
            board.used_common,
            "the caller must know it got the generic text"
        );

        // …whoami / calibration / prompt_rules must not, or the agent answers as the board.
        let strict = read_role(&home, "system-1", "alice@test.local", "reviewer", false);
        assert_eq!(strict.text, "");
        assert!(!strict.found());
        assert_eq!(strict.searched.len(), 2, "no common.md in the search list");
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn a_miss_reports_what_it_searched_in_order() {
        let home = home("miss");
        let dirs = RoleDirs::resolve(&home, "system-1", "alice@test.local");
        let found = read_role(&home, "system-1", "alice@test.local", "reviewer", true);
        assert_eq!(found.text, "");
        assert!(!found.found());
        assert_eq!(
            found.searched,
            vec![
                dirs.address_dir().unwrap().join("reviewer.md"),
                dirs.system_dir().join("reviewer.md"),
                dirs.system_dir().join(COMMON_ROLE_FILE),
            ],
            "the missing-file line quotes exactly these paths"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn the_name_is_case_insensitive_and_the_file_is_lowercased() {
        let home = home("case");
        let dirs = RoleDirs::resolve(&home, "system-1", "");
        write(&dirs.system_dir().join("reviewer.md"), "text");
        assert_eq!(
            read_role(&home, "system-1", "", "Reviewer", false).text,
            "text"
        );
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn an_empty_system_id_uses_the_default_system_directory() {
        let home = home("default");
        let dirs = RoleDirs::resolve(&home, "", "");
        write(&dirs.system_dir().join("reviewer.md"), "default text");
        assert_eq!(
            read_role(&home, "", "", "reviewer", false).text,
            "default text"
        );
        assert!(dirs
            .system_dir()
            .ends_with("systems/default/board/role_prompt"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn without_an_address_the_override_directory_is_not_searched() {
        let dirs = RoleDirs::resolve(Path::new("/home/.aimail"), "system-1", "");
        assert!(dirs.address_dir().is_none());
        let found = read_role(
            Path::new("/nonexistent-aimail-home"),
            "system-1",
            "",
            "x",
            false,
        );
        assert_eq!(found.searched.len(), 1);
    }
}
