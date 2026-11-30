//! `aimail._core` — the native half of the Python package.
//!
//! M1 ships exactly two things here, and both are deliberate:
//!
//! * [`abi_version`] — the pair the Python side asserts at import (rule F5). A wheel whose
//!   ABI major does not match what `python/aimail/_ffi.py` expects must fail loudly at import,
//!   not half-work at call time.
//! * [`capabilities`] — the four feature bits (rule F24), all `false` for the whole of M1. They
//!   exist now so the four frontends agree on the shape before M2/M3 switch behaviour on.
//!
//! Nothing else is exposed yet on purpose: every further entry point is part of the frozen FFI
//! surface (master §5.5), so it is added when the case it serves exists, not in anticipation.

#![forbid(unsafe_code)]

use pyo3::prelude::*;
use pyo3::types::PyDict;

/// The ABI version `(major, minor)` the bindings were built for.
///
/// Python callers compare the major against their own constant and refuse to continue on a
/// mismatch (F5: no best-effort run on an unknown ABI).
#[pyfunction]
fn abi_version() -> (u16, u16) {
    aimail_contract::abi_version()
}

/// The feature bits this build reports (F24).
///
/// M1: every bit `false`. The names come from `aimail_contract::CAPABILITY_BITS`, so a frontend
/// cannot invent a fifth bit or spell one differently.
#[pyfunction]
fn capabilities(py: Python<'_>) -> PyResult<Py<PyDict>> {
    let dict = PyDict::new(py);
    for bit in aimail_contract::CAPABILITY_BITS {
        dict.set_item(bit, false)?;
    }
    Ok(dict.into())
}

/// The module definition. `module-name = "aimail._core"` in pyproject decides where it lands.
#[pymodule]
fn _core(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(abi_version, m)?)?;
    m.add_function(wrap_pyfunction!(capabilities, m)?)?;
    m.add("__doc__", "AIMail kernel: ABI and capability surface")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    #[test]
    fn abi_version_matches_the_contract_crate() {
        // The binding must not carry its own copy of the version: one source, one number.
        assert_eq!(super::abi_version(), (1, 0));
        assert_eq!(super::abi_version(), aimail_contract::abi_version());
    }

    #[test]
    fn capability_bits_are_the_contracts_four() {
        assert_eq!(aimail_contract::CAPABILITY_BITS.len(), 4);
        assert!(aimail_contract::CAPABILITY_BITS.contains(&"sealed-v1"));
    }
}
