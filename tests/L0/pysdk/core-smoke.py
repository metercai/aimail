#!/usr/bin/env python3
"""core-smoke.py — import the native extension the way the wheel would, without maturin (S6 / R4-c).

Why this exists and why it is not `maturin develop`: maturin builds a wheel, installs it and resolves
dependencies, which takes minutes; L0 runs on every commit. The thing L0 must know is much smaller —
"the extension loads, its ABI pair is what the Python side expects, and a real call returns the value
the vectors pin". `importlib` over the cdylib answers exactly that in about a second.

What it would catch: a pyo3 signature that stopped compiling into a module, an ABI minor left behind
when the surface grew, a panicking `PyResult`, an export that was renamed without touching the
Python caller, and a `tool_spec_json()` that no longer parses.

Usage: python3 tests/L0/pysdk/core-smoke.py          (expects `cargo build -p aimail-py` to have run)
"""

from __future__ import annotations

import importlib.util
import json
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[3]


def fail(message: str) -> None:
    print(f"[core-smoke] FAIL: {message}")
    raise SystemExit(1)


def find_extension() -> Path:
    """The cdylib cargo produced (`lib_core.so` / `.dylib` / `core.dll`)."""
    debug = REPO / "rust" / "target" / "debug"
    for name in ("lib_core.so", "lib_core.dylib", "core.dll", "lib_core.dll"):
        candidate = debug / name
        if candidate.is_file():
            return candidate
    fail(
        f"no native extension under {debug} — run `cargo build -p aimail-py` first "
        "(the L0 rust step does it; a bare pytest run does not)"
    )
    raise SystemExit(1)


def main() -> int:
    path = find_extension()
    spec = importlib.util.spec_from_file_location("_core", path)
    if spec is None or spec.loader is None:
        fail(f"cannot build an import spec for {path}")
    module = importlib.util.module_from_spec(spec)
    try:
        spec.loader.exec_module(module)
    except Exception as error:  # noqa: BLE001 — any load failure is the verdict
        fail(f"importing {path.name} raised {error!r}")

    abi = module.abi_version()
    # Major is the compatibility promise; the minor grows additively (the freeze pins the exact
    # export list by name, so pinning the minor here would only add churn).
    if tuple(abi)[0] != 1 or tuple(abi)[1] < 2:
        fail(f"abi_version() = {abi}, expected 1.x with x >= 2")
    print(f"  ✓ abi_version() = {tuple(abi)}")

    # The vector-pinned value: `anchor_id` is the same hash the gateway re-checks, so a drift here
    # would silently re-point every mailbox.
    anchor = module.anchor_id("Alice@Test.Local", "/work")
    expected_anchor = "dd1281b184059ce1a45a7f0d1dd490d659d9576ac0d8ac1cb7ec447d7e0c7337"
    if anchor != expected_anchor:
        fail(f"anchor_id() = {anchor!r}, expected {expected_anchor!r} (see ident.json)")
    print("  ✓ anchor_id() matches the conformance vector")

    spec_text = module.tool_spec_json()
    try:
        parsed = json.loads(spec_text)
    except ValueError as error:
        fail(f"tool_spec_json() is not JSON: {error}")
    tools = parsed.get("tools") if isinstance(parsed, dict) else parsed
    if not isinstance(tools, list) or len(tools) != 15:
        fail(f"tool_spec_json() carries {len(tools) if isinstance(tools, list) else '?'} tools, expected 15")
    print("  ✓ tool_spec_json() parses and carries 15 tools")

    # One call per remaining export: a name that exists but panics on its happy path is worse than a
    # missing one, because the caller only finds out in production.
    calls = {
        "capabilities": lambda: module.capabilities(),
        "anchor_header": lambda: module.anchor_header([("Alice@Test.Local", "/work")]),
        "thread_root": lambda: module.thread_root('{"references": ["<r1>"]}', "{}"),
        "chat_id": lambda: module.chat_id("root-1", ""),
        "sign_v1": lambda: module.sign_v1("k-1", "GET", "/api/v1/whoami", "", 1765144656000),
        "route_decide": lambda: module.route_decide(True, True, True, "none", None, None, None),
        "evidence_line": lambda: module.evidence_line("session-gone", "t1", "/w", "s0", "s1"),
        "fill_template": lambda: module.fill_template("hi {{A}}", '{"A":"there"}'),
        "contacts_path": lambda: module.contacts_path(["a@x.test"]),
        "preprocess_enrich": lambda: module.preprocess_enrich(
            '{"message_id": "m1", "to": "reviewer.alice@x.test"}', str(REPO / "no-such-home")
        ),
    }
    for name, call in calls.items():
        try:
            value = call()
        except Exception as error:  # noqa: BLE001
            fail(f"{name}() raised {error!r}")
        if name == "thread_root" and value != "r1":
            fail(f"thread_root() = {value!r}, expected 'r1'")
        if name == "capabilities" and set(value) != {
            "did-sign",
            "did-verify",
            "sealed-v1",
            "did-http-auth",
        }:
            fail(f"capabilities() = {value!r}")
        if name == "route_decide" and not str(value).startswith("{"):
            fail(f"route_decide() = {value!r}, expected a JSON object")
    print(f"  ✓ {len(calls)} further export(s) answered on their happy path")

    # S6b: the loop handle. Driven from Python, no thread and no callback — which is also the answer
    # to "can the process exit": nothing is left running when this block ends.
    session = module.PullSession()
    if json.loads(session.step('{"kind": "start", "at_ms": 0}')) != [{"effect": "probe"}]:
        fail("PullSession.step(start) did not ask for a probe")
    effects = json.loads(
        session.step('{"kind": "probe_accepted", "content_type": "text/event-stream", "at_ms": 0}')
    )
    if [e["effect"] for e in effects] != ["open-stream"]:
        fail(f"a 200 text/event-stream must open a stream, got {effects}")
    drops = ["a", "b", "c"]
    for index, reason in enumerate(drops):
        effects = json.loads(
            session.step(
                json.dumps({"kind": "stream_dropped", "reason": reason, "at_ms": (index + 1) * 1000})
            )
        )
    if [e["effect"] for e in effects] != ["poll"]:
        fail(f"three consecutive drops must demote to polling, got {effects}")
    state = json.loads(session.state())
    if state["mode"] != "poll":
        fail(f"state() mode = {state['mode']!r}, expected 'poll'")
    stop = json.loads(session.stop())
    if [e["effect"] for e in stop] != ["stop"]:
        fail(f"stop() must return the stop effect, got {stop}")
    if not json.loads(session.state())["stopped"]:
        fail("state() still says running after stop()")
    print("  ✓ PullSession: probe → stream → three drops demote → stop, driven from Python")

    # The inbound service: one object, five calls, no transport in Python. The scripted link is the
    # only test seam — the same loop runs, over a gateway that answers from JSON.
    service = module.PullService.scripted(
        '{"base_url":"http://127.0.0.1:9","identity":"a@test.local","mode":"poll","interval_ms":1}',
        '{"polls":[{"kind":"mail","deliveries":[{"id":7,"email":"a@test.local",'
        '"headers":{},"body":{"subject":"hi","to":"a@test.local"}}]}]}',
    )
    step = json.loads(service.advance())
    if step.get("step") != "deliver" or step.get("delivery_id") != 7:
        fail(f"PullService.advance() did not deliver: {step}")
    if step.get("payload", {}).get("subject") != "hi":
        fail(f"PullService delivered an unprocessed payload: {step}")
    service.feed('{"status":"accepted"}')
    idle = json.loads(service.advance())
    if idle.get("step") not in {"idle", "stop"}:
        fail(f"PullService.advance() after the round: {idle}")
    stats = json.loads(service.stats())
    if stats.get("delivered") != 1 or stats.get("acked") != 1:
        fail(f"PullService.stats() = {stats}")
    print("  ✓ PullService: scripted poll → deliver → feed → ack, five calls, no transport in Python")

    print("[L0] core smoke: ok")
    return 0


if __name__ == "__main__":
    sys.exit(main())
