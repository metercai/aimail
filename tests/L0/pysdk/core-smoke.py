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
import shutil
import sys
import tempfile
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
    # CPython's source-file importer only recognizes the platform extension suffix. macOS cargo
    # names the cdylib `lib_core.dylib`, so copy it to a `.so` temporary name before loading. The
    # real package/wheel path (and Linux CI) uses the extension suffix directly.
    temp_dir = None
    if path.suffix == ".dylib":
        temp_dir = tempfile.mkdtemp(prefix="aimail-core-smoke-")
        copied = Path(temp_dir) / "lib_core.so"
        shutil.copyfile(path, copied)
        path = copied
    spec = importlib.util.spec_from_file_location("_core", path)
    if spec is None or spec.loader is None:
        fail(f"cannot build an import spec for {path}")
    module = importlib.util.module_from_spec(spec)
    try:
        spec.loader.exec_module(module)
    except Exception as error:  # noqa: BLE001 — any load failure is the verdict
        fail(f"importing {path.name} raised {error!r}")

    abi = module.abi_version()
    # The freeze pins the exact export list by name and `cargo xtask gen` pins the mirror
    # constants; this smoke uses the same deliberate pair. 2.0 is the breaking Host/workspace
    # identity ABI (removed exports are part of the same major).
    # exports with HostID + WorkspaceBinding surfaces and removes the client welcome trigger.
    if tuple(abi) != (2, 0):
        fail(f"abi_version() = {abi}, expected (2, 0)")
    print(f"  ✓ abi_version() = {tuple(abi)}")

    for name in ("derive_host_id", "ensure_host_identity", "rebind_client"):
        if hasattr(module, name):
            fail(f"removed legacy Host export {name} is still present")
    for name in ("initialize_host_identity", "open_host_identity"):
        if not hasattr(module, name):
            fail(f"missing explicit Host lifecycle export {name}")
    print("  ✓ Host identity uses explicit initialize/open")

    # The vector-pinned value: AddressWorkspaceBinding-v1 replaces the old address+workspace hash.
    binding = "1ab7996757517a040ef6abd0680138d771664c709dd13f3d732c2a8f900b2ebc"
    header = module.workspace_binding_header([("Alice@Test.Local", binding)])
    if header != f"alice@test.local;{binding}":
        fail(f"workspace_binding_header() = {header!r}")
    print("  ✓ workspace_binding_header() matches the conformance vector")

    spec_text = module.tool_spec_json()
    try:
        parsed = json.loads(spec_text)
    except ValueError as error:
        fail(f"tool_spec_json() is not JSON: {error}")
    tools = parsed.get("tools") if isinstance(parsed, dict) else parsed
    if not isinstance(tools, list) or len(tools) != 14:
        fail(f"tool_spec_json() carries {len(tools) if isinstance(tools, list) else '?'} tools, expected 14")
    print("  ✓ tool_spec_json() parses and carries 14 tools")

    # One call per remaining export: a name that exists but panics on its happy path is worse than a
    # missing one, because the caller only finds out in production.
    calls = {
        "capabilities": lambda: module.capabilities(),
        "workspace_binding_header": lambda: module.workspace_binding_header([("Alice@Test.Local", binding)]),
        "thread_root": lambda: module.thread_root('{"references": ["<r1>"]}', "{}"),
        "chat_id": lambda: module.chat_id("root-1", ""),
        "is_valid_system_id": lambda: module.is_valid_system_id("sys-1"),
        "is_valid_client_ref": lambda: module.is_valid_client_ref("z6Mkib6FoZ6kVqneVetYQQ3tzmQM3Q7YuAsyp319hrRNeKSh"),
        "is_valid_email": lambda: module.is_valid_email("agent@example.com"),
        "address_dir_name": lambda: module.address_dir_name("agent@example.com"),
        "sanitize_message_id": lambda: module.sanitize_message_id("<m@test.local>"),
        "binding_verdict_json": lambda: module.binding_verdict_json(
            json.dumps({ "email": "agent@example.com", "gateway_url": "https://gw.test", "domain": "example.com",
                "system_id": "system-1", "host_did": "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1",
                "host_id": "did:key:z6MkrFPxiAh899gsyv9BrVvTXgnYxWX2sPy1nGG8Bipi6mU9",
                "workspace_binding": "1ab7996757517a040ef6abd0680138d771664c709dd13f3d732c2a8f900b2ebc",
                "mapping_version": 1, "did_mail": "did:key:test-mail",
                "key_agreement_public_key": "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc",
                "agent_id": "agent", "binding_source": "activate-address-code", "activated_at": "2026-11-25T10:00:00Z"}),
            "", False),
        "sign_v1": lambda: module.sign_v1("k-1", "GET", "/api/v1/whoami", "", 1765144656000),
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
        if name == "is_valid_system_id" and value is not True:
            fail(f"is_valid_system_id() = {value!r}, expected True")
        if name == "is_valid_client_ref" and value is not True:
            fail(f"is_valid_client_ref() = {value!r}, expected True")
        if name == "is_valid_email" and value is not True:
            fail(f"is_valid_email() = {value!r}, expected True")
        if name == "address_dir_name" and value != "agent_example.com":
            fail(f"address_dir_name() = {value!r}, expected 'agent_example.com'")
        if name == "sanitize_message_id" and value != "m_test.local":
            fail(f"sanitize_message_id() = {value!r}, expected 'm_test.local'")
        if name == "binding_verdict_json":
            checked = json.loads(value)
            if checked.get("v1") is not False or checked.get("v2") is not True or checked.get("agent_scope") is not True:
                fail(f"binding_verdict_json() = {checked!r}, expected a valid V2 agent-scope verdict")
        if name == "capabilities" and set(value) != {
            "did-sign",
            "did-verify",
            "sealed-v1",
            "did-http-auth",
        }:
            fail(f"capabilities() = {value!r}")
    print(f"  ✓ {len(calls)} further export(s) answered on their happy path")

    # H-10: the board-resource release rule (content-hash manifest, copy/skip/upgrade, never
    # overwrite a personalization) is one kernel export both SDKs call.
    release_root = Path(tempfile.mkdtemp(prefix="aimail-release-smoke-"))
    try:
        source = release_root / "source"
        target = release_root / "target"
        source.mkdir()
        (source / "probe.md").write_text("smoke\n", encoding="utf-8")
        first = json.loads(module.release_resource_dir(str(source), str(target)))
        if first != {"copied": 1, "updated": 0, "skipped": 0}:
            fail(f"release_resource_dir() first = {first!r}, expected one copy")
        second = json.loads(module.release_resource_dir(str(source), str(target)))
        if second != {"copied": 0, "updated": 0, "skipped": 1}:
            fail(f"release_resource_dir() second = {second!r}, expected one skip")
    finally:
        shutil.rmtree(release_root, ignore_errors=True)
    print("  ✓ release_resource_dir(): copies once, skips the identical second release")

    # The inbound service: one object, five calls, no transport in Python. The scripted link is the
    # only test seam — the same loop runs, over a gateway that answers from JSON.
    service = module.PullService.scripted(
        '{"base_url":"http://127.0.0.1:9","identity":"a@test.local","host_did":"z6MkqEsTeawEG37U6BJz49QhSzL6nYKA8KPgsn99zRVzXjNn","mode":"poll","interval_ms":1}',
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
    if temp_dir is not None:
        shutil.rmtree(temp_dir, ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
