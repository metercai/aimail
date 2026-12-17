//! Offline encrypted backup/restore for one AIMail Client key.
//!
//! The passphrase is read from `AIMAIL_CLIENT_BACKUP_PASSWORD` (never argv). This binary is an
//! operator tool, not an FFI export: host plugins do not get a private-key export path.

use std::path::PathBuf;
use std::process::ExitCode;

use aimail_store::client;
use aimail_store::client_backup;

const PASSWORD_ENV: &str = "AIMAIL_CLIENT_BACKUP_PASSWORD";

fn value(args: &[String], name: &str) -> Option<String> {
    args.windows(2)
        .find(|pair| pair[0] == name)
        .map(|pair| pair[1].clone())
}

fn home(args: &[String]) -> PathBuf {
    value(args, "--home")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("AIMAIL_HOME")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        })
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|value| !value.is_empty())
                .map(|value| PathBuf::from(value).join(".aimail"))
        })
        .unwrap_or_else(|| PathBuf::from(".aimail"))
}

fn password() -> Result<String, String> {
    std::env::var(PASSWORD_ENV)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{PASSWORD_ENV} must be set"))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let Some(command) = args.get(1).map(String::as_str) else {
        eprintln!("usage: aimail-client-backup <backup|restore> --home PATH ...");
        return ExitCode::from(2);
    };
    let home = home(&args);
    let password = match password() {
        Ok(value) => value,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    match command {
        "backup" => {
            let Some(out) = value(&args, "--out") else {
                eprintln!("backup requires --out FILE");
                return ExitCode::from(2);
            };
            let client_id = match value(&args, "--client") {
                Some(id) => id,
                None => match client::current_client_identity(&home) {
                    Some((id, _)) => id,
                    None => {
                        eprintln!("no current AIMail Client key in {}", home.display());
                        return ExitCode::from(1);
                    }
                },
            };
            let bytes = match client_backup::backup_client(&home, &client_id, &password) {
                Ok(bytes) => bytes,
                Err(error) => {
                    eprintln!("backup failed: {}", error.detail);
                    return ExitCode::from(1);
                }
            };
            if let Err(error) = aimail_store::private::write_atomic(&PathBuf::from(&out), &bytes) {
                eprintln!("backup write failed: {error}");
                return ExitCode::from(1);
            }
            println!(
                "{}",
                serde_json::json!({
                    "status": "backed_up",
                    "client_id": client_id,
                    "path": out,
                    "bytes": bytes.len(),
                })
            );
            ExitCode::SUCCESS
        }
        "restore" => {
            let Some(input) = value(&args, "--in") else {
                eprintln!("restore requires --in FILE");
                return ExitCode::from(2);
            };
            let bytes = match std::fs::read(&input) {
                Ok(bytes) => bytes,
                Err(error) => {
                    eprintln!("backup read failed: {error}");
                    return ExitCode::from(1);
                }
            };
            match client_backup::restore_client(&home, &bytes, &password) {
                Ok(client_id) => {
                    println!(
                        "{}",
                        serde_json::json!({"status": "restored", "client_id": client_id})
                    );
                    ExitCode::SUCCESS
                }
                Err(error) => {
                    eprintln!("restore failed: {}", error.detail);
                    ExitCode::from(1)
                }
            }
        }
        other => {
            eprintln!("unknown command: {other}");
            ExitCode::from(2)
        }
    }
}
