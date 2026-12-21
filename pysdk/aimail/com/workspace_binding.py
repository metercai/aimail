# -*- coding: utf-8 -*-
"""workspace-binding — the workspace witness carried to the gateway.

The raw workspace path never leaves the Host. Activation computes the
``AddressWorkspaceBinding-v1`` digest over lower(email), the stable HostID and the canonical
workspace path, and stores it in the local binding. Every pull presents those digests in
``X-Aimail-Anchor`` as ``email;<workspace_binding>`` pairs. The header name is retained as an
opaque digest carrier; the old address+workspace hash is gone.
"""
from __future__ import annotations

WORKSPACE_BINDING_HEADER = "X-Aimail-Anchor"

try:  # package context
    from aimail.com import _ffi as _ffi
except ImportError:  # checkout context (`pysdk/aimail` on sys.path)
    from aimail.com import _ffi as _ffi


def _binding_pairs(bindings):
    for entry in bindings or []:
        entry = entry or {}
        yield (
            str(entry.get("email") or ""),
            str(entry.get("workspace_binding") or ""),
        )


workspace_binding_header = lambda bindings: _ffi.workspace_binding_header(  # noqa: E731
    list(_binding_pairs(bindings)))
