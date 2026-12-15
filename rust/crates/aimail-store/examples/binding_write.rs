#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
//! Write one binding file through `aimail-store`, for the byte-equivalence script.
//!
//! `crates/aimail-store/scripts/compare-binding-bytes.py` drives this: it produces the same
//! binding twice — once with the shipped Python (`save_agent_config`) and once here — and then
//! compares the bytes, the permissions and the path suffix. The point is not "the Rust writer
//! works" but "a user's existing file is not rewritten into a different shape", which is the
//! failure mode the plan calls out as risk 4.
//!
//! Usage:
//!   binding_write <home> <system_id> <address> <json-file>   # parse the file, write it as a binding
//!   binding_write <home> <system_id> <address> --rewrite     # read the binding, write it back

use std::path::PathBuf;

use aimail_store::binding::{BindingDoc, BindingFile};

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.len() != 4 {
        eprintln!("usage: binding_write <home> <system_id> <address> <json-file|--rewrite>");
        return std::process::ExitCode::from(2);
    }
    let home = PathBuf::from(&args[0]);
    let system_id = &args[1];
    let address = &args[2];
    let layout = BindingFile::at(&home);

    let doc = if args[3] == "--rewrite" {
        match layout.read(system_id, address) {
            Ok(Some(doc)) => doc,
            Ok(None) => {
                eprintln!(
                    "binding_write: no binding to rewrite at {}",
                    layout.path_for(system_id, address).display()
                );
                return std::process::ExitCode::from(1);
            }
            Err(error) => {
                eprintln!("binding_write: cannot read binding: {error}");
                return std::process::ExitCode::from(1);
            }
        }
    } else {
        let bytes = match std::fs::read(&args[3]) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("binding_write: cannot read {}: {error}", args[3]);
                return std::process::ExitCode::from(1);
            }
        };
        match BindingDoc::parse(&bytes) {
            Ok(doc) => doc,
            Err(error) => {
                eprintln!("binding_write: input is not a binding document: {error}");
                return std::process::ExitCode::from(1);
            }
        }
    };

    match layout.write(system_id, address, &doc) {
        Ok(path) => {
            println!("{}", path.display());
            std::process::ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("binding_write: cannot write binding: {error}");
            std::process::ExitCode::from(1)
        }
    }
}
