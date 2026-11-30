"""The only module that imports the native extension (rule F5).

Everything in the Python package that needs the kernel goes through here, so ABI checking and
error mapping exist in exactly one place.

Why a wrapper instead of importing ``aimail._core`` where needed:

* a wheel built for another ABI major must fail **at import**, with an installation hint, rather
  than half-working until the first call (F5: "MUST NOT 带病运行");
* a missing extension must produce one diagnosable message instead of an ``ImportError`` at a
  random call site;
* when the FFI surface grows (F4/F6 and beyond), call sites do not change — only this module does.

M1 surface: ``abi_version()`` and ``capabilities()``. Everything else still lives in Python.
"""

from __future__ import annotations

from typing import Any

#: ABI major this Python code was written against. Must equal the extension's major.
EXPECTED_ABI_MAJOR = 1

_INSTALL_HINT = (
    "This looks like a wheel built for a different ABI. Reinstall the published package "
    "(pip install --force-reinstall agent-aimail) or, in a source checkout, "
    "run `maturin develop` (or `pip install .`) so aimail/_core.<abi>.so is built."
)


class CoreUnavailable(RuntimeError):
    """The native extension is missing or was built for an incompatible ABI."""


try:  # pragma: no cover - the happy path is exercised by every other test
    from . import _core  # type: ignore[attr-defined]
except ImportError as exc:  # pragma: no cover - depends on the build state
    raise CoreUnavailable(
        f"aimail._core is not available ({exc}). {_INSTALL_HINT}"
    ) from exc


def abi_version() -> tuple[int, int]:
    """The extension's ABI ``(major, minor)``, asserted before use (rule F5)."""
    major, minor = _core.abi_version()
    if major != EXPECTED_ABI_MAJOR:
        raise CoreUnavailable(
            f"aimail._core ABI major is {major}, this package expects "
            f"{EXPECTED_ABI_MAJOR}. {_INSTALL_HINT}"
        )
    return (major, minor)


def capabilities() -> dict[str, Any]:
    """The four feature bits this build reports (rule F24). M1: all ``False``."""
    return dict(_core.capabilities())


def core_module() -> Any:
    """The extension module itself, for call sites that need it directly."""
    return _core


__all__ = [
    "EXPECTED_ABI_MAJOR",
    "CoreUnavailable",
    "abi_version",
    "capabilities",
    "core_module",
]
