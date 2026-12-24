"""Regenerate `aimail-conformance/vectors/tools.json` from the CURRENT shipped Python.

    python3 rust/crates/aimail-tools/scripts/gen-vectors.py \
        > rust/crates/aimail-conformance/vectors/tools.json

The Python SDK now delegates most tool semantics to the kernel (`aimail._core`). A run therefore
needs the extension built in the checkout (`cargo build -p aimail-py` + stage it, or `maturin
develop`); importing `aimail` fails before generation if the extension is missing.

Two sources, deliberately separated:

* **Python-computable kinds** are generated here from the current shipped Python/public/kernel
  surface: ids/path helpers, board request plumbing, contact profile lookup, `norm_to_json`,
  text-attachment recognition, the activation error mapper and the binding admission verdict.
* **Rust-only kinds** have a pure implementation that moved into the kernel and is no longer
  exposed by Python. They are preserved verbatim in `rust-only-tools-vectors.json` (snapshot taken
  from the committed tools vectors before this generator repair). Keeping those cases is a
  coverage decision: this generator neither invents a Python stub nor silently drops them.

A case whose value depends on the clock or on randomness is given a fixed value (uuid4 pinned,
`now` supplied, fixed mailbox home) instead of being skipped: a skipped case is the one that breaks
silently.
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
import urllib.parse
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(REPO / "pysdk"))

# Isolated mailbox: the vector run must not read or write the developer's own ~/.aimail.
HOME = tempfile.mkdtemp(prefix="aimail-vectors-")
os.environ["AIMAIL_HOME"] = HOME
os.environ["HOME"] = HOME

from aimail.com import aimail_base as base  # noqa: E402
import aimail.tools.aimail_board as aimail_board  # noqa: E402
import aimail.tools.aimail_tools as tools  # noqa: E402

# The generator runs the shipped Python against a synthetic mailbox. Local-path helpers resolve
# their mail leaf through the profile config, so give them a deterministic isolated identity.
tools._load_profile_config = lambda: {
    "email": "probe@test.local",
    "system_id": "probe-system",
}

# The pure implementations moved to Rust for these kinds. Their cases are frozen in a separate
# source file and merged back in their original order below.
FROZEN_SOURCE = Path(__file__).with_name("rust-only-tools-vectors.json")
FROZEN = json.loads(FROZEN_SOURCE.read_text(encoding="utf-8"))
RUST_ONLY_KINDS = list(FROZEN["kinds"])
FROZEN_CASES = list(FROZEN["cases"])
if set(RUST_ONLY_KINDS) != {case["kind"] for case in FROZEN_CASES}:
    raise SystemExit(
        f"{FROZEN_SOURCE.name}: `kinds` and the kinds in `cases` disagree"
    )

cases = []
generated_kinds = set()
frozen_added = set()


def add(kind, inp, expected):
    if kind in RUST_ONLY_KINDS:
        raise SystemExit(f"{kind}: Python no longer computes this Rust-only kind")
    generated_kinds.add(kind)
    cases.append({"kind": kind, "input": inp, "expected": expected})


def value(payload):
    return {"value": payload}


def refusal(payload):
    return {"refusal": payload}


def add_preserved(*kinds):
    """Merge frozen cases in source order; every Rust-only kind is added exactly once."""
    wanted = set(kinds)
    missing = wanted - set(RUST_ONLY_KINDS)
    if missing:
        raise SystemExit(f"not in the frozen Rust-only source: {sorted(missing)}")
    already = wanted & frozen_added
    if already:
        raise SystemExit(f"Rust-only kind added twice: {sorted(already)}")
    for case in FROZEN_CASES:
        if case["kind"] in wanted:
            cases.append(case)
    frozen_added.update(wanted)


# ── message ids and local path helpers (current Python helpers) ────────────────────────────────
REAL_IDS = [
    "<0061ee844310415faced7c8c86ced0b4@test.local>",   # from tests/evidence message ids
    "<01e61eb5d53649f99edd61cac99dd3b8@test.local>",
    "  <a/b:c*d?e@f>  ",
    "plain-id",
    "",
]
for mid in REAL_IDS:
    add("sanitize_message_id", {"message_id": mid}, value(tools._sanitize_message_id(mid)))
    key = tools._sanitize_message_id(mid)
    rel = None if key == "" else tools._local_meta_path(mid).as_posix().split("/mail/", 1)[-1]
    add("meta_rel_path", {"message_id": mid}, value(rel))

for tid in ["a1", "<root@test.local>", "  spaced  "]:
    rel = tools._thread_path(tid).as_posix().split("/mail/", 1)[-1]
    add("thread_rel_path", {"message_id": tid}, value(rel))

# Rust-only: message-id construction, thread-id resolution and reference extraction now live in
# aimail-ident/aimail-tools and are not exposed by the current Python API.
add_preserved("message_id_header", "thread_id_of", "references_of")

# ── board tools (current Python implementation; transport captured at the client seam) ─────────
BOARDS = [
    "xk9mp2q.a2a@mail.example.com",
    "  XK9MP2Q.A2A@MAIL.EXAMPLE.COM  ",
    "web-redesign.a2a@company.com",
    "",
]
for address in BOARDS:
    add("board_id", {"address": address}, value(aimail_board._board_id_of(address)))

for handle in BOARDS + ["0123456789abcdef0123", "t_abc", "b_42", "plain.example.com"]:
    board_id, error = aimail_board._normalize_board(handle)
    add("board_normalize", {"handle": handle}, value({"id": board_id, "error": error}))

for text in ["abc-_.~/", "a b", "a+b", "角色", "t_1/2", "a@b.c", ""]:
    add("quote", {"input": text}, value(urllib.parse.quote(text)))

MEMBER = "agent@test.local"

captured_requests = []


def _fake_request(self, method, path, body=None, **kwargs):
    # Record and return an empty body: `_board_call` swallows exceptions, so raising here
    # would be read as a transport failure instead of a captured call.
    captured_requests.append({"method": method, "path": path, "body": body or {}})
    return {}


aimail_board._load_profile_config = lambda: {
    "gateway_url": "http://gateway.invalid",
    "api_key": "k",
    "email": MEMBER,
}
aimail_board._board_gateways = {}
aimail_board._get_board_token = lambda _board_id: None
aimail_board._GatewayClient._request = _fake_request

BOARD_ADDR = "xk9mp2q.a2a@mail.example.com"
BOARD_CALLS = {
    "board_status": lambda: aimail_board.board_status(BOARD_ADDR),
    "board_task_list": lambda: aimail_board.board_task_list(BOARD_ADDR),
    "board_task_show": lambda: aimail_board.board_task_show("t_42", BOARD_ADDR),
    "board_heartbeat": lambda: aimail_board.board_heartbeat("t_42", BOARD_ADDR, "still here"),
    "board_members": lambda: aimail_board.board_members(BOARD_ADDR, "bob@x.y"),
    "board_roles": lambda: aimail_board.board_roles(BOARD_ADDR, "reviewer"),
}
BOARD_ARGS = {
    "board": BOARD_ADDR,
    "member": MEMBER,
    "task_id": "t_42",
    "status": "open",
    "assignee": "alice@x.y",
    "email": "bob@x.y",
    "role": "reviewer",
    "note": "still here",
}
for name, call in BOARD_CALLS.items():
    # one call per tool with every optional filter set, plus the bare form below
    args = dict(BOARD_ARGS)
    if name == "board_task_list":
        args["status"] = ""
        args["assignee"] = ""
    captured_requests.clear()
    call()
    if not captured_requests:
        raise SystemExit(f"{name}: the request was not captured")
    add("board_request", {"tool": name, "args": args}, value(captured_requests[-1]))

# filters on, one tool at a time
for name, call in [
    ("board_task_list", lambda: aimail_board.board_task_list(BOARD_ADDR, "open", "alice@x.y")),
]:
    captured_requests.clear()
    call()
    if captured_requests:
        add("board_request", {"tool": name, "args": dict(BOARD_ARGS)},
            value(captured_requests[-1]))

for handle in ["t_1", "", "plain.example.com"]:
    out = json.loads(aimail_board._board_call(handle, "GET",
                                             "/api/v1/board/{board_id}/status"))
    add("board_request",
        {"tool": "board_status", "args": {"board": handle, "member": MEMBER}},
        refusal(out))

# Rust-only: search validation, FTS query construction, snippets and match selection now live in
# aimail-store::search and are not exposed by the current Python API.
add_preserved("search_validate", "fts_query", "make_snippet")

# ── search helpers still implemented in Python ────────────────────────────────────────────────
for raw in ["a@x, b@x ,, c@x", ["a@x", "b@x"], {"to": ["a@x"], "cc": ["c@x"]},
            {"cc": ["c@x"]}, None, "", []]:
    add("norm_to_json", {"value": raw}, value(tools._norm_to_json(raw)))

# Rust-only: `match_of` is part of the kernel search decision.
add_preserved("match_of")

for ext, size in [(".md", 10), (".TXT", 10), (".png", 10),
                  (".txt", 512 * 1024 + 1)]:
    path = Path(HOME) / ("a" + ext)
    path.write_bytes(b"x" * size)
    add("is_text_attachment", {"extension": ext, "size": size},
        value(tools._is_text_attachment(path)))

# Rust-only: date validation belongs to aimail-store::search.
add_preserved("is_date")

# ── summary / contacts / send / address: kernel-only pure semantics, frozen for coverage ───────
add_preserved("summary_validate", "summary_read")
add_preserved("manage_contacts")

# ── contact profile lookup (still implemented in Python) ──────────────────────────────────────
PROFILE = {
    "gateway_url": "http://gateway.invalid",
    "api_key": "k",
    "email": "agent@example.com",
    "manager_address": "manager@example.com",
}


class _FakeLookup:
    results = []

    def __init__(self, *args, **kwargs):
        pass

    def get_contacts_by_name(self, name):
        return self.results


tools._GatewayClient = _FakeLookup
tools._load_profile_config = lambda: PROFILE
for results in [[], [{"address": "a@x", "profile": {"name": "Ann"}}],
                [{"address": "a@x", "profile": None},
                 {"address": "b@x", "profile": {"name": "Ann"}}]]:
    _FakeLookup.results = results
    out = tools.contact_profile(name="Ann")
    add("contact_profile_by_name", {"name": "Ann", "candidates": results}, value(out))

# Rust-only: transport-side recipient/sender semantics moved to aimail-tools::send.
add_preserved("send_wire_to", "send_cc", "sender_of")

# Rust-only: the pure lifecycle decision table moved to aimail-tools::address.
add_preserved("address_tool")

# ── activation failure mapping and binding admission (current Python/kernel APIs) ──────────────
for result in (
    {"status": 409, "error": "workspace_binding_conflict"},
    {"status": 409, "error": "address already active"},
):
    add("activation_failure", result, value(tools._activate_failure_envelope(result)))

BASE_BINDING = {
    "email": "agent@example.com",
    "gateway_url": "https://gw.test",
    "domain": "example.com",
    "system_id": "system-1",
    "host_did": "z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1",
    "host_id": "host_0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    "workspace_binding": "1ca93fb661cba2d5a7e8cccfc261e72411b641880e5b4cd90412966cc5cb3fe4",
    "mapping_version": 1,
    "did_mail": "did:key:test-mail",
    "key_agreement_public_key": "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc",
    "agent_id": "agent",
    "binding_source": "activate-address-code",
    "activated_at": "2026-11-25T10:00:00Z",
}
for binding in (
    BASE_BINDING,
    {key: val for key, val in BASE_BINDING.items() if key != "host_id"},
    {
        key: val
        for key, val in BASE_BINDING.items()
        if key not in ("host_id", "workspace_binding", "mapping_version")
    },
):
    verdict = base._binding_verdict(binding, "", False)
    if verdict is None:
        raise SystemExit("binding verdict returned no object for a synthetic binding")
    add(
        "binding_verdict",
        {"binding": binding, "host_did": "", "refused_by_gateway": False},
        value(verdict),
    )

if frozen_added != set(RUST_ONLY_KINDS):
    raise SystemExit(
        "Rust-only kinds not preserved: "
        + ", ".join(sorted(set(RUST_ONLY_KINDS) - frozen_added))
    )

doc = {
    "why": (
        "Tool semantics contract. Python-computable cases are regenerated from the current "
        "shipped Python and kernel APIs by gen-vectors.py; kinds whose pure implementation moved "
        "into Rust and is no longer exposed by Python are preserved verbatim from "
        "rust-only-tools-vectors.json (see its `source`). A drift here changes what a user's "
        "tool call does; cases whose value depends on the clock or randomness are fed fixed "
        "values rather than skipped."
    ),
    "generated_by": (
        "pysdk/aimail current public/kernel APIs + "
        "rust/crates/aimail-tools/scripts/rust-only-tools-vectors.json (frozen Rust-only cases)"
    ),
    "cases": cases,
}

# Clock/temp-root cases live under one pinned temporary home so regenerating the file is
# byte-identical instead of churning on a random suffix.
print(json.dumps(doc, ensure_ascii=False, indent=2).replace(HOME, "<home>"))
