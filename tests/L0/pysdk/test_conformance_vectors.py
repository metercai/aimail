# -*- coding: utf-8 -*-
"""I5 — the Python SDK recomputes the shared conformance vectors itself.

Why this file exists (M1 remediation R1-c, `docs/aimail-m1-remediation.md` §7 G-I5)
-----------------------------------------------------------------------------------
`cargo xtask vectors` proves the *kernel* matches the vectors. It says nothing about
whether the Python SDK — which ships to users today — still produces the same bytes. The
first M1 was signed off with "the kernel has N passing cases", while the two SDKs kept
their own copies of the same logic; a drift between them was invisible until a host broke.

So the vectors become a three-language contract: the same JSON file is executed by
`cargo xtask vectors` (Rust), by this suite (Python), and by
`tssdk/packages/agent-aimail/test/conformance-vectors.test.ts` (TypeScript). Each side
recomputes the expected value **with its own code**, and a mismatch names the vector.

Coverage is declared, not discovered
------------------------------------
Every file under `rust/crates/aimail-conformance/vectors/` must appear either in `COVERED`
(an executor below recomputes it) or in `DECLARED_GAPS` (with the reason and the layer
that will cover it). A new vector file therefore fails this suite until someone decides —
"a vector nobody runs proves nothing" applies to the SDK side too, and silently skipping
files is how a gate becomes decoration.

After R5 the covered families keep working here because the SDK body is replaced by an
FFI call to the kernel: the vectors stay the contract, only the implementation moves.
"""
from __future__ import annotations

import json
import hashlib
import subprocess
import sys
from pathlib import Path

import pytest

sys.path.insert(0, "pysdk/aimail")  # same convention as the other L0 py suites (repo root CWD)

from aimail.com import aimail_base  # noqa: E402
from aimail.com import _contract_generated as gen  # noqa: E402
from aimail.com import workspace_binding as v2_workspace_binding  # noqa: E402
from aimail.com import thread as v2_thread  # noqa: E402

_REPO = Path(__file__).resolve().parents[3]
_VECTORS = _REPO / "rust" / "crates" / "aimail-conformance" / "vectors"

#: Vector files this suite recomputes with the shipped Python.
COVERED = {
    "ident.json": "HostID/workspace-binding/thread identity (com/workspace_binding.py, com/thread.py)",
    "did_constants.json": "mail-layer wire constants (_contract_generated.py from aimail-contract)",
    "preprocess_enrich.json": (
        "the pure enrichment core (aimail_base.parse_aimail_persona / _recipients_text / "
        "fill_template / build_ctx)"
    ),
}

#: Vector files NOT recomputed here yet — reason + the layer that will cover them.
#: Printed on every run so the gap stays visible; never silently dropped.
DECLARED_GAPS = {
    "hmac_v1.json": (
        "retired with M3 DID-only auth: the Python SDK no longer computes v1 HMAC signatures "
        "(the kernel's Rust vectors still cover the gateway/admin signing crate)"
    ),
    "tools.json": (
        "mixed coverage: the generator (rust/crates/aimail-tools/scripts/gen-vectors.py) recomputes "
        "the Python-computable cases from the current SDK/kernel and runs under the generator test; "
        "15 pure kinds moved into the kernel with no Python implementation and are frozen in "
        "rust-only-tools-vectors.json. The Rust executor still checks all 151 cases"
    ),
    "pull_timing.json": (
        "S4/S7: the pull loop's judgement is now aimail-transport::pull_machine; the Python SDK still "
        "has its own loop, so replaying this file here would assert against a different "
        "implementation than the one that will ship. Replayed on the Rust side today "
        "(`cargo xtask vectors`), and here once S7 makes the SDK call the kernel"
    ),
    "slot_policy.json": (
        "L3: the slot decision table belongs to aimail-transport::slot; the Python side has the "
        "backoff numbers but no slot state machine, so a recomputation today would assert "
        "against a different implementation than the one that will ship"
    ),
    "entry_results.json": (
        "M2: entry-side header parsing is DID mail-layer behaviour; no SDK implementation exists "
        "before the M2 trust loop"
    ),
    "sealed_refuse.json": (
        "M2: sealed-v1 refusal is DID mail-layer behaviour; no SDK implementation exists before M2"
    ),
    "mail_content_v1.json": (
        "M2.1: Content-v1 is kernel-only. The Python SDK assembles mail through the kernel "
        "(aimail._core -> aimail-tools::send); there is no second byte implementation to "
        "recompute here, so the Rust executor is the contract surface"
    ),
    "mail_sign_v1.json": (
        "M2.1: the seven-line object and DID-Signature parsing live in aimail-protocol; Python "
        "will consume them through the kernel in M2.3, not reimplement them"
    ),
    "anchor_binding_v1.json": (
        "M2.1: anchor preimages and BLAKE2b-256 live in aimail-protocol::anchor; Python will "
        "rebuild them through the kernel in M2.4, not reimplement them"
    ),
}


def _load(name: str) -> dict:
    return json.loads((_VECTORS / name).read_text(encoding="utf-8"))


def _fail(vector: str, index: int, case: dict, expected, actual) -> None:
    label = case.get("kind") or case.get("name") or "?"
    pytest.fail(f"{vector} case #{index} ({label}): expected {expected!r}, got {actual!r}")


def test_every_vector_file_has_an_executor_or_a_declared_gap() -> None:
    files = sorted(p.name for p in _VECTORS.glob("*.json"))
    assert files, f"no vectors under {_VECTORS} — the kernel vectors are the contract surface"
    unknown = [f for f in files if f not in COVERED and f not in DECLARED_GAPS]
    assert not unknown, (
        "vector file(s) with no Python executor and no declared gap: "
        + ", ".join(unknown)
        + " — add an executor here (I5) or declare the gap with a reason and the layer that covers it"
    )
    stale = [f for f in COVERED if f not in files]
    assert not stale, f"declared covered but missing on disk: {', '.join(stale)}"
    stale_gap = [f for f in DECLARED_GAPS if f not in files]
    assert not stale_gap, f"declared gap but missing on disk: {', '.join(stale_gap)}"


def test_declared_gaps_are_printed() -> None:
    """A gap that only exists in a document is a gap nobody budgeted for."""
    for name, why in sorted(DECLARED_GAPS.items()):
        print(f"[I5-py] GAP {name}: {why}")


def test_tools_vector_generator_matches_the_committed_vector() -> None:
    """The legacy generator must stay runnable against the current SDK and reproduce tools.json."""
    script = _REPO / "rust" / "crates" / "aimail-tools" / "scripts" / "gen-vectors.py"
    proc = subprocess.run(
        [sys.executable, str(script)],
        cwd=str(_REPO),
        capture_output=True,
        text=True,
        timeout=120,
        check=False,
    )
    assert proc.returncode == 0, (
        f"{script.name} failed with rc={proc.returncode}\nstdout:\n{proc.stdout}\nstderr:\n{proc.stderr}"
    )
    generated = json.loads(proc.stdout)
    committed = _load("tools.json")
    assert generated == committed, (
        "tools.json is stale: run rust/crates/aimail-tools/scripts/gen-vectors.py and commit its "
        "output (the generator must use current Python/kernel APIs plus the frozen Rust-only cases)"
    )


def test_ident_vectors() -> None:
    data = _load("ident.json")
    cases = data.get("cases") or []
    assert cases, "ident.json has no cases"
    for i, case in enumerate(cases):
        kind = case["kind"]
        if kind == "workspace_binding":
            email = str(case["email"]).strip().lower()
            host_id = str(case["host_id"]).strip()
            path = str(case["workspace_path"])
            actual = ""
            if email and host_id and path:
                digest = hashlib.sha256()
                digest.update(b"AddressWorkspaceBinding-v1")
                digest.update(b"\0")
                digest.update(email.encode())
                digest.update(b"\0")
                digest.update(host_id.encode())
                digest.update(b"\0")
                digest.update(path.encode())
                actual = digest.hexdigest()
        elif kind == "workspace_binding_header":
            actual = v2_workspace_binding.workspace_binding_header(case["bindings"])
        elif kind == "host_id":
            home = str(case["home"]).strip()
            fingerprint = str(case["fingerprint"]).strip()
            digest = hashlib.sha256()
            digest.update(b"AIMailHostID-v1")
            digest.update(b"\0")
            digest.update(home.encode())
            digest.update(b"\0")
            digest.update(fingerprint.encode())
            actual = "host_" + digest.hexdigest()
        elif kind == "thread_root":
            actual = v2_thread.thread_root(case.get("payload") or {}, case.get("headers") or {})
        elif kind == "chat_id":
            actual = v2_thread.chat_id_for(case["root"], case.get("anchor", ""))
        else:
            pytest.fail(
                f"ident.json case #{i}: no Python executor for kind {kind!r} (I5 coverage drifted)"
            )
        if actual != case["expected"]:
            _fail("ident.json", i, case, case["expected"], actual)


def test_preprocess_enrich_vectors() -> None:
    """The pure enrichment core: this file was *generated* from these very functions.

    On the Python side the check is therefore a contract statement, not a discovery — and that is
    exactly the point: it pins what the other two languages must reproduce, and it fails the day
    someone edits `parse_aimail_persona` without regenerating the vector.
    """
    data = _load("preprocess_enrich.json")
    cases = data.get("cases") or []
    assert cases, "preprocess_enrich.json has no cases"
    for i, case in enumerate(cases):
        kind = case["kind"]
        if kind == "persona":
            persona, profile, sys_name = aimail_base.parse_aimail_persona(
                case["email"], case.get("system_name", "")
            )
            actual = {"persona": persona, "profile": profile, "sys_name": sys_name}
        elif kind == "recipients_text":
            actual = aimail_base._recipients_text(dict(case.get("payload") or {}))
        elif kind == "fill_template":
            actual = aimail_base.fill_template(case["text"], dict(case.get("ctx") or {}))
        elif kind == "build_ctx":
            built = aimail_base.build_ctx(dict(case.get("payload") or {}), {}, None)
            actual = {key: str(value) for key, value in built.items()}
        elif kind == "header_addrs":
            actual = [list(item) for item in aimail_base.header_addrs(case["header"])]
        elif kind == "base_email":
            actual = aimail_base.base_email(case["email"], case.get("system_name", ""))
        elif kind == "aimed":
            block = aimail_base.recipients_block(
                dict(case.get("payload") or {}), dict(case.get("headers") or {}))
            actual = aimail_base.aimed_facts(
                case["me"], case["profile"], case.get("system_name", ""), block,
                dict(case.get("headers") or {}), case.get("body", ""))
        else:
            pytest.fail(f"preprocess_enrich.json case #{i}: no Python executor for kind {kind!r}")
        if actual != case["expected"]:
            _fail("preprocess_enrich.json", i, case, case["expected"], actual)


def test_did_constants_vectors() -> None:
    """The generated Python shim must equal the vector's wire values.

    Not a behaviour test: it is the third copy of the mail-layer constants, so the only way
    for it to be green is for the vector and `cargo xtask gen` to agree.
    """
    data = _load("did_constants.json")
    consts = data.get("constants") or {}
    assert consts, "did_constants.json has no constants"
    for name, want in consts.items():
        if not hasattr(gen, name):
            pytest.fail(
                f"did_constants.json: no Python shim constant {name} — add it to aimail-contract "
                f"and re-run `cargo xtask gen`"
            )
        actual = getattr(gen, name)
        ok = list(actual) == list(want) if isinstance(want, list) else actual == want
        if not ok:
            pytest.fail(f"did_constants.json {name}: expected {want!r}, got {actual!r}")
