"""The ledger templates must be FILLED, not shipped with their placeholders.

Why this file exists: `ledger_line` kept only string fields, so `{streams}` and
`{bindings}` — numbers — were dropped and every host logged the raw template
`[aimail-pull] SSE reconcile: {streams} gateway stream(s) from {bindings}
binding(s)` for a whole milestone. The L2 rows that read a reconcile count
reported "not in the log tail" and nobody could tell why: the line was there,
just never filled.

Numbers and booleans are part of the contract too (a count is the fact these
templates exist to carry), so this pins them at the FFI boundary.
"""

from __future__ import annotations


def _line(name, fields):
    # `_ffi` directly (the kernel boundary), with the package dir added here rather than relying on
    # conftest: its `pop(0)` races `core_stage()`'s own insert and can drop the path.
    import os
    import sys

    here = os.path.dirname(os.path.abspath(__file__))
    pkg = os.path.join(here, "..", "..", "..", "pysdk", "aimail")
    if pkg not in sys.path:
        sys.path.insert(0, pkg)
    from aimail.com import _ffi

    return _ffi.ledger_line(name, fields)


def test_counts_are_rendered_not_left_as_placeholders():
    line = _line("pull.reconcile", '{"streams": 2, "bindings": 3}')
    assert line == "[aimail-pull] SSE reconcile: 2 gateway stream(s) from 3 binding(s)"
    assert "{" not in line and "}" not in line


def test_strings_and_booleans_render_side_by_side():
    line = _line(
        "pull.group",
        '{"asid": "z6MkwWcnuhjTqA6CFy2erM144qhfjKitdmQ3cz5xHB9Anzx1", "gateway": "http://gw", "members": "a@x, b@x", '
        '"rep": "a@x", "active": 1, "total": 2}',
    )
    assert line == (
        "[aimail-pull] aggregate agent:z6MkwWcnuhjTqA6CFy2erM144qhfjKitdmQ3cz5xHB9Anzx1 gw=http://gw members=[a@x, b@x] "
        "(rep a@x, 1/2 active)"
    )


def test_a_missing_field_stays_visible_rather_than_silently_empty():
    # The kernel renders an unfilled field verbatim ("a bug you can read"); what must NOT happen is a
    # field being dropped because of its type.
    line = _line("pull.ack", '{"count": 7, "gateway": "http://gw"}')
    assert line == "[aimail-pull] ack 7 id(s) gw=http://gw"
