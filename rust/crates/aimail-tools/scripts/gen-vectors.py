"""Regenerate `aimail-conformance/vectors/tools.json` from the SHIPPED Python.

    python3 rust/crates/aimail-tools/scripts/gen-vectors.py \
        > rust/crates/aimail-conformance/vectors/tools.json

Every `expected` is whatever `python/aimail/aimail_tools.py` / `aimail_board.py` returned for
that `input` — nothing here is hand-written, and nothing is compared against the Rust side.
A case whose value depends on the clock or on randomness is given a fixed value (uuid4 pinned,
`now` supplied) instead of being skipped: a skipped case is the one that breaks silently.
"""
import json
import os
import re
import sys
import tempfile
import urllib.parse
import uuid as _uuid
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(REPO / "python" / "aimail"))

# Isolated mailbox: the vector run must not read or write the developer's own ~/.aimail.
HOME = tempfile.mkdtemp(prefix="aimail-vectors-")
os.environ["AIMAIL_HOME"] = HOME
os.environ["HOME"] = HOME

import aimail_board  # noqa: E402
import aimail_tools as tools  # noqa: E402

cases = []


def add(kind, inp, expected):
    cases.append({"kind": kind, "input": inp, "expected": expected})


def value(payload):
    return {"value": payload}


def refusal(payload):
    return {"refusal": payload}


# ── message ids ──────────────────────────────────────────────────────────────────────────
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


class _FixedUuid:
    hex = "0123456789abcdef0123456789abcdef"


_orig_uuid4 = _uuid.uuid4
_uuid.uuid4 = lambda: _FixedUuid()
for domain in ["test.local", ""]:
    header = tools._build_message_id({"domain": domain} if domain else {})
    add("message_id_header",
        {"hex": _FixedUuid.hex, "domain": domain},
        value(header))
_uuid.uuid4 = _orig_uuid4

for stored, mid in [(None, " <solo@test.local> "), ("<root@x>", "<child@x>")]:
    expected = tools._resolve_thread_id(mid) if stored is None else stored
    add("thread_id_of", {"stored": stored, "message_id": mid}, value(expected))

for refs in ["<a@x>  <b@x>", ["<a@x>", " <b@x> ", ""], []]:
    if isinstance(refs, str):
        expected = [r.strip() for r in refs.split() if r.strip()]
    else:
        expected = [str(r).strip() for r in refs if str(r).strip()]
    add("references_of", {"references": refs}, value(expected))

# ── board ───────────────────────────────────────────────────────────────────────────────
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
aimail_board._board_creds_path = lambda: None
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

# ── search ──────────────────────────────────────────────────────────────────────────────
_orig_open = tools._open_search_index
_orig_scan = tools._scan_snapshot_files
tools._open_search_index = lambda: None
tools._scan_snapshot_files = lambda *a, **k: []


def _complete(args):
    full = {"scope": "all", "since": "", "until": "", "from": "", "limit": None, "query": ""}
    full.update(args)
    return full


SEARCH_CASES = [
    {"scope": "inbox"},
    {"scope": "all", "since": "2026-1-1"},
    {"scope": "all", "until": "2026-13-01"},
    {"scope": "all", "since": "2026-12-02", "until": "2026-12-01"},
    {"scope": "inbound", "query": "Invoice  Paid"},
    {"scope": "all", "query": "hello world"},
]
for args in SEARCH_CASES:
    out = tools.search_mail(**args)
    if out.get("success") is False:
        add("search_validate", _complete(args), refusal(out))
    else:
        words = [w.lower() for w in (args.get("query") or "").split() if w.strip()]
        add("search_validate", _complete(args), value({
            "scope": args.get("scope", "all"),
            "since": args.get("since", ""),
            "until": args.get("until", ""),
            "from": args.get("from_", "").lower(),
            "limit": 20,
            "words": words,
            "fts_safe": all(len(w) >= 3 and w.isalnum() for w in words),
        }))
tools._open_search_index = _orig_open
tools._scan_snapshot_files = _orig_scan

for words in [["hello", "world"], ["hi"], [], ["a@b.com"]]:
    add("fts_query", {"words": words}, value(tools._fts_query(words)))

for text, words, width in [
    ("hay needle hay", ["needle"], 10),
    ("needle at the start", ["needle"], 10),
    ("no match here", ["needle"], 10),
    ("line\nneedle", ["needle"], 8),
    ("角色 需求文档", ["需求"], 6),
    ("", ["needle"], 10),
]:
    add("make_snippet", {"text": text, "words": words, "width": width},
        value(tools._make_snippet(text, words, width)))

for raw in ["a@x, b@x ,, c@x", ["a@x", "b@x"], {"to": ["a@x"], "cc": ["c@x"]},
            {"cc": ["c@x"]}, None, "", []]:
    add("norm_to_json", {"value": raw}, value(tools._norm_to_json(raw)))

for words, subject, body, att in [
    (["invoice"], "Invoice 42", "body", ""),
    (["invoice"], "other", "an invoice inside", ""),
    (["invoice"], "other", "body", "invoice text"),
    (["invoice", "paid"], "invoice", "paid", ""),
    ([], "anything", "anything", ""),
]:
    if words:
        subj_hit = subject and all(w in subject.lower() for w in words)
        body_hit = body and all(w in body.lower() for w in words)
        att_hit = att and all(w in att.lower() for w in words)
        if subj_hit:
            matched_in, src = "subject", subject
        elif body_hit:
            matched_in, src = "body", body
        elif att_hit:
            matched_in, src = "attachment", att
        else:
            matched_in, src = "subject", subject
        snippet = tools._make_snippet(src, words)
    else:
        matched_in, snippet = "", ""
    add("match_of",
        {"words": words, "subject": subject, "body": body, "att_text": att},
        value({"matched_in": matched_in, "snippet": snippet}))

for ext, size in [(".md", 10), (".TXT", 10), (".png", 10),
                  (".txt", 512 * 1024 + 1)]:
    path = Path(HOME) / ("a" + ext)
    path.write_bytes(b"x" * size)
    add("is_text_attachment", {"extension": ext, "size": size},
        value(tools._is_text_attachment(path)))

for date in ["2026-12-01", "2026-1-1", "20261201", "", "2026-12-01T00"]:
    add("is_date", {"date": date}, value(bool(re.match(r"^\d{4}-\d{2}-\d{2}$", date))))

# ── summaries ───────────────────────────────────────────────────────────────────────────
for mid, summary in [
    ("  ", "x"),
    ("<m@x>", None),
    ("<m@x>", 42),
    ("<m@x>", "测" * 2001),
]:
    out = tools.set_email_summary(mid, summary)
    add("summary_validate",
        {"message_id": mid, "summary": summary, "thread_id": mid, "now": None},
        refusal(out))

# the write paths, with the thread already resolved and the clock supplied
NOW = "2026-12-01T00:00:00"
_orig_resolve = tools._resolve_thread_id
tools._resolve_thread_id = lambda mid: "t1"
_orig_now = tools.datetime


class _FixedNow:
    @staticmethod
    def now():
        return _FixedNow()

    @staticmethod
    def isoformat():
        return NOW


tools.datetime = _FixedNow
for summary in ["   ", "kept"]:
    out = tools.set_email_summary("<m@x>", summary)
    kind = "delete" if not summary.strip() else "store"
    payload = {"kind": kind, "thread_id": "t1"}
    if kind == "store":
        payload["summary"] = summary
        payload["updated_at"] = NOW
    add("summary_validate",
        {"message_id": "<m@x>", "summary": summary, "thread_id": "t1", "now": NOW},
        value(payload))
tools.datetime = _orig_now
tools._resolve_thread_id = _orig_resolve

for tid, thread_file in [("", None), ("t1", None), ("t1", {"summary": "agreed"}),
                         ("t1", {"thread_id": "t1"})]:
    if tid == "":
        out = tools.email_summary("")
    else:
        path = tools._thread_path(tid)
        path.parent.mkdir(parents=True, exist_ok=True)
        if thread_file is None:
            path.unlink(missing_ok=True)
        else:
            path.write_text(json.dumps(thread_file), encoding="utf-8")
        tools._resolve_thread_id = lambda mid, _tid=tid: _tid
        out = tools.email_summary("<m@x>")
        tools._resolve_thread_id = _orig_resolve
    add("summary_read", {"thread_id": tid, "thread_file": thread_file}, value(out))

# ── contacts ───────────────────────────────────────────────────────────────────────────
PROFILE = {
    "gateway_url": "http://gateway.invalid",
    "api_key": "k",
    "email": "agent@example.com",
    "manager_address": "manager@example.com",
}
captured_send = {}


class _FakeClient:
    def __init__(self, *a, **k):
        pass

    def send_mail(self, **kwargs):
        captured_send.update(kwargs)
        return {"status": 202, "error": ""}

    def check_whitelist_value(self, *a, **k):
        return {"in_contacts": False, "direction": "all"}

    def delete_whitelist_by_value(self, *a, **k):
        return {"status": 204}


tools._GatewayClient = _FakeClient
tools._load_profile_config = lambda: PROFILE

for action, address, direction in [
    ("check", "", "all"),
    ("add", "", "all"),
    ("remove", "", "all"),
    ("update", "", "all"),
    ("update", "a@x", ""),
    ("frobnicate", "a@x", "all"),
    ("check", "a@x", "to"),
    ("remove", "a@x", "all"),
    ("add", "bob@example.com", "from"),
]:
    captured_send.clear()
    out = tools.manage_contacts(action, address, direction)
    if out is None or (isinstance(out, dict) and "error" in out):
        expected = refusal(out)
    elif action == "add" and captured_send:
        expected = value({"kind": "approval", "to": captured_send["to"],
                          "subject": captured_send["subject"],
                          "body": captured_send["body"]})
    elif action == "check":
        expected = value({"kind": "check", "address": address, "direction": direction})
    else:
        expected = value({"kind": "remove", "address": address})
    add("manage_contacts",
        {"action": action, "address": address, "direction": direction,
         "description": "", "configured": True,
         "manager_address": PROFILE["manager_address"],
         "email": PROFILE["email"]},
        expected)

tools._load_profile_config = lambda: None
for action in ["check", "add"]:
    out = tools.manage_contacts(action, "a@x", "all")
    add("manage_contacts",
        {"action": action, "address": "a@x", "direction": "all", "description": "",
         "configured": False, "manager_address": "", "email": ""},
        refusal(out))

tools._load_profile_config = lambda: dict(PROFILE, manager_address="")
out = tools.manage_contacts("add", "bob@example.com", "from")
add("manage_contacts",
    {"action": "add", "address": "bob@example.com", "direction": "from",
     "description": "", "configured": True, "manager_address": "",
     "email": PROFILE["email"]},
    refusal(out))

# contact_profile by name: the gateway lookup is the only input that varies
class _FakeLookup(_FakeClient):
    results = []

    def get_contacts_by_name(self, name):
        return _FakeLookup.results


tools._GatewayClient = _FakeLookup
tools._load_profile_config = lambda: PROFILE
for results in [[], [{"address": "a@x", "profile": {"name": "Ann"}}],
                [{"address": "a@x", "profile": None},
                 {"address": "b@x", "profile": {"name": "Ann"}}]]:
    _FakeLookup.results = results
    out = tools.contact_profile(name="Ann")
    add("contact_profile_by_name", {"name": "Ann", "candidates": results}, value(out))

# ── send_mail recipients + sender, and the welcome envelope ──────────────────────────────
sent = {}


class _SendClient(_FakeClient):
    def __init__(self, *a, **k):
        pass

    def send_mail(self, **kwargs):
        sent.update(kwargs)
        return {"status": 202, "email_id": "e1", "message_id": kwargs.get("message_id", "")}

    def upload_attachment(self, *a, **k):
        return {"status": 201, "attachment_id": "a1"}


tools._GatewayClient = _SendClient
tools._load_profile_config = lambda: PROFILE

SEND_CASES = [
    (["a@x", "b@x"], None),
    ("a@x, b@x", None),
    ("a@x,b@x ,, c@x", "c@y, d@y"),
    ([" a@x "], ["c@y", " d@y ", ""]),
    ("a@x", ""),
]
for to, cc in SEND_CASES:
    sent.clear()
    out = tools.send_mail(to=to, subject="s", body="b", cc=cc)
    if "to" not in sent:
        raise SystemExit(f"send_mail did not call the transport: {out}")
    add("send_wire_to", {"to": to}, value(sent["to"]))
    add("send_cc", {"cc": cc}, value(sent.get("cc")))

# persona sender selection: reply keeps the thread's address, a new mail needs approval
for stored, current, approved in [(None, None, False),
                                  (None, "fresh", False),
                                  (None, "fresh", True),
                                  ("agent.reply@test.local", None, False)]:
    sent.clear()
    tools._load_profile_config = lambda: PROFILE
    tools.list_personas = lambda: (["fresh"] if approved else [])
    _orig_persona = tools._current_persona_name
    tools._current_persona_name = lambda: current
    _orig_meta = tools._load_message_meta
    tools._load_message_meta = lambda mid: (
        {"my_aimail_addr": stored} if stored else None
    )
    out = tools.send_mail(to="a@x", subject="s", body="b",
                          message_id=("<thread@x>" if stored else None))
    tools._current_persona_name = _orig_persona
    tools._load_message_meta = _orig_meta
    expected = sent.get("sender") if "sender" in sent else PROFILE["email"]
    add("sender_of",
        {"base_email": PROFILE["email"], "stored_persona": stored,
         "current_persona": current, "persona_approved": approved},
        value(expected))

# role_calibrator: success and failure envelopes, transport injected
tools._load_profile_config = lambda: PROFILE
tools._GatewayClient = _SendClient
for status, response in [(202, {"email_id": "e1", "message_id": "m1",
                               "cc": ["manager@example.com"]}),
                         (200, {"email_id": "e1", "message_id": "m1"}),
                         (403, {"error": "not an agent scope"}),
                         (0, {})]:
    tools._GatewayClient._request = lambda self, *a, **k: dict(response, status=status)
    out = tools.role_calibrator()
    add("welcome_envelope", {"status": status, "response": response}, value(out))

tools._load_profile_config = lambda: None
add("welcome_envelope", {"status": None, "response": {}}, value(tools.role_calibrator()))

# ── aimail_address: every branch of the lifecycle table ─────────────────────────────────
import aimail_base as base  # noqa: E402

ACTIVE = {
    "api_key": "key-1",
    "system_id": "sid1",
    "email": "a@test.local",
    "path": "/mail/a/binding.json",
    "paused": False,
}
ARCHIVED = "/mail/a/binding.json.archived"
POINTER = {"written": True, "path": "/profile/ptr"}


def _patch_base(active, archived_path, single, others, store, store_side_effects):
    base.find_binding_by_email = lambda email: {
        "active": active,
        "active_path": (active or {}).get("path", ""),
        "archived_path": archived_path,
    }
    base.get_binding_context = lambda: {"address_model": "single"} if single else {}
    base.iter_agentmail_configs = lambda sid="": [{"email": e, "paused": False} for e in others]
    base.is_agent_scope_binding = lambda cfg: True
    # Which store helpers the decision actually reached. A failure envelope produced *after*
    # a store call is an answer (the binding was read/written), not a pre-decision refusal —
    # the distinction the Rust side encodes as `Decision::Refuse` vs a composed envelope.
    def touched(name, result):
        def call(*args, **kwargs):
            store_side_effects.append(name)
            return result
        return call

    base.restore_binding = touched("restore", store.get("restore", {}))
    base.set_binding_paused = touched("pause", store.get("paused", {}))
    base.archive_binding = touched("archive", store.get("archive", {}))
    base.clear_pointer_if_email_match = touched(
        "pointer", store.get("pointer", {"cleared": False, "reason": "no-profile"}))
    base.set_agent_context = lambda l, s: None
    base._fire_binding_created = lambda cfg: None


tools._lifecycle_profile_dir = lambda profile_home=None: "/profile"
tools._lifecycle_pointer_write = lambda d, sid, email: {
    "pointer_written": True,
    "pointer_path": "/profile/ptr",
}


class _PersistClient(_FakeClient):
    def __init__(self, *a, **k):
        pass

    def activate_address_code_persist(self, code, address, **kwargs):
        return {"success": True, "code": code, "address": address, **kwargs}


ADDRESS_CASES = []


def address_case(name, *, action, email, code="", gateway_url="", env_gateway_url="",
                 active=None, archived_path="", single=False, others=None, store=None):
    ADDRESS_CASES.append({
        "name": name,
        "input": {
            "action": action,
            "email": email,
            "code": code,
            "gateway_url": gateway_url,
            "env_gateway_url": env_gateway_url,
            "active": active,
            "archived_path": archived_path,
            "single_address_host": single,
            "other_active_emails": others or [],
            "pointer": POINTER,
            "pointer_clear": (store or {}).get("pointer", {"cleared": False, "path": ""}),
            "store": {
                "success": (store or {}).get("outcome", {}).get("success", True),
                "reason": (store or {}).get("outcome", {}).get("reason", ""),
                "path": (store or {}).get("outcome", {}).get("path", ""),
                "archived": (store or {}).get("outcome", {}).get("archived", ""),
                "detail": (store or {}).get("outcome", {}).get("detail"),
                # what the restored binding file will say; the Rust side is told, the Python
                # side re-reads the file it wrote (see _patch_base)
                "restored_email": (store or {}).get("restore", {}).get("restored_email", email),
                "system_id": (store or {}).get("restore", {}).get("system_id", "sid1"),
            },
        },
    })


RESTORE_DIR = Path(HOME) / "restore"


def _write_binding_file(email: str, system_id: str = "sid1") -> str:
    """A real binding file: the shipped restore path re-reads it, so a fixture must exist."""
    RESTORE_DIR.mkdir(parents=True, exist_ok=True)
    path = RESTORE_DIR / f"agentmail-{email.split('@')[0]}.json"
    path.write_text(json.dumps({"email": email, "system_id": system_id,
                                "api_key": "key-1"}), encoding="utf-8")
    return str(path)


RESTORE_PATH = _write_binding_file("a@test.local")
RESTORE_MISMATCH_PATH = _write_binding_file("other@test.local")

address_case("bad-action", action="move", email="a@test.local")
address_case("missing-email", action="pause", email="  ")
address_case("already-bound", action="bind", email="A@Test.Local", code="unused",
             active=ACTIVE)
address_case("already-bound-upper", action="BIND ", email="a@test.local",
             active=dict(ACTIVE, email="a@test.local"))
address_case("restore", action="bind", email="a@test.local", archived_path=ARCHIVED,
             store={"restore": {"success": True, "reason": "restored",
                                "path": RESTORE_PATH,
                                "restored_email": "a@test.local", "system_id": "sid1"},
                    "outcome": {"success": True, "reason": "restored",
                                "path": RESTORE_PATH}})
address_case("restore-failed", action="bind", email="a@test.local", archived_path=ARCHIVED,
             store={"restore": {"success": False, "reason": "rename-failed",
                                "path": RESTORE_PATH},
                    "outcome": {"success": False, "reason": "rename-failed",
                                "path": RESTORE_PATH}})
address_case("restore-email-mismatch", action="bind", email="a@test.local",
             archived_path=ARCHIVED,
             store={"restore": {"success": True, "reason": "restored",
                                "path": RESTORE_MISMATCH_PATH,
                                "restored_email": "other@test.local",
                                "system_id": "sid1"},
                    "outcome": {"success": True, "reason": "restored",
                                "path": RESTORE_MISMATCH_PATH}})
address_case("second-address", action="bind", email="a@test.local", code="CODE-1",
             single=True, others=["b@test.local"])
address_case("no-context", action="bind", email="a@test.local")
address_case("gateway-url-required", action="bind", email="a@test.local", code="CODE-1")
address_case("activate-from-call", action="bind", email="a@test.local", code="CODE-1",
             gateway_url="https://call.invalid", env_gateway_url="https://env.invalid")
address_case("activate-from-env", action="bind", email="a@test.local", code="CODE-1",
             env_gateway_url="https://env.invalid")
for action in ["pause", "resume", "unbind"]:
    address_case(f"{action}-not-bound", action=action, email="a@test.local")
    address_case(f"{action}-not-bound-archived", action=action, email="a@test.local",
                 archived_path=ARCHIVED)
address_case("pause-ok", action="pause", email="a@test.local", active=ACTIVE,
             store={"paused": {"success": True, "reason": "paused",
                               "path": "/mail/a/binding.json"},
                    "outcome": {"success": True, "reason": "paused",
                                "path": "/mail/a/binding.json"}})
address_case("pause-already", action="pause", email="a@test.local", active=ACTIVE,
             store={"paused": {"success": True, "reason": "already-paused",
                               "path": "/mail/a/binding.json"},
                    "outcome": {"success": True, "reason": "already-paused",
                                "path": "/mail/a/binding.json"}})
address_case("pause-write-failed", action="pause", email="a@test.local", active=ACTIVE,
             store={"paused": {"success": False, "reason": "write-failed",
                               "path": "/mail/a/binding.json", "detail": "OSError"},
                    "outcome": {"success": False, "reason": "write-failed",
                                "path": "/mail/a/binding.json", "detail": "OSError"}})
address_case("resume-ok", action="resume", email="a@test.local", active=ACTIVE,
             store={"paused": {"success": True, "reason": "resumed",
                               "path": "/mail/a/binding.json"},
                    "outcome": {"success": True, "reason": "resumed",
                                "path": "/mail/a/binding.json"}})
address_case("unbind-archived", action="unbind", email="a@test.local", active=ACTIVE,
             store={"archive": {"success": True, "reason": "archived",
                                "path": "/mail/a/binding.json",
                                "archived": ARCHIVED},
                    "pointer": {"cleared": True, "reason": "cleared",
                                "path": "/profile/ptr"},
                    "outcome": {"success": True, "reason": "archived",
                                "path": "/mail/a/binding.json", "archived": ARCHIVED}})
address_case("unbind-email-mismatch", action="unbind", email="a@test.local", active=ACTIVE,
             store={"archive": {"success": False, "reason": "email-mismatch",
                                "path": "/mail/a/binding.json",
                                "archived": ARCHIVED},
                    "outcome": {"success": False, "reason": "email-mismatch",
                                "path": "/mail/a/binding.json", "archived": ARCHIVED}})

tools._GatewayClient = _PersistClient
tools._load_profile_config = lambda: PROFILE
for case in ADDRESS_CASES:
    spec = case["input"]
    store_side_effects = []
    _patch_base(spec["active"], spec["archived_path"], spec["single_address_host"],
                spec["other_active_emails"], {
                    "restore": dict(case["input"]["store"], **{
                        "restored_email": case["input"]["store"]["restored_email"],
                        "system_id": case["input"]["store"]["system_id"],
                    }),
                    # `detail` only exists on real write failures; a null in the fixture would
                    # put `"detail": null` in the envelope and no shipped path ever does that.
                    "paused": {k: v for k, v in case["input"]["store"].items()
                               if k in ("success", "reason", "path", "detail") and v is not None},
                    "archive": {k: v for k, v in case["input"]["store"].items()
                                if k in ("success", "reason", "path", "archived", "detail")
                                and v is not None},
                    "pointer": case["input"]["pointer_clear"],
                }, store_side_effects)
    if spec["env_gateway_url"]:
        os.environ["AIMAIL_GW_URL"] = spec["env_gateway_url"]
    else:
        os.environ.pop("AIMAIL_GW_URL", None)
    out = tools.aimail_address(spec["action"], code=spec["code"], email=spec["email"],
                               gateway_url=spec["gateway_url"] or None)
    if out.get("success") and out.get("address") and "code" in out:
        # mode ③: the persist call was made — record its arguments, not its result
        expected = {"kind": "activate", "email": out["address"], "code": out["code"],
                    "gateway_url": spec["gateway_url"] or spec["env_gateway_url"]}
        add("address_tool", spec, value(expected))
    elif out.get("success") is False and not store_side_effects:
        add("address_tool", spec, refusal(out))
    else:
        add("address_tool", spec, value(out))

doc = {
    "why": (
        "M1.9 byte-compatibility for the mail tools: every `expected` below was produced by the "
        "SHIPPED Python (python/aimail/aimail_tools.py + aimail_board.py) before the Rust port, "
        "and a drift changes what a user's tool call does — a wrong board path, a silently "
        "clamped search, a summary refused with the wrong code. Regenerate with "
        "rust/crates/aimail-tools/scripts/gen-vectors.py; cases whose value depends on the clock "
        "or on randomness are fed a fixed value rather than skipped."
    ),
    "generated_by": "python/aimail/aimail_tools.py + python/aimail/aimail_board.py",
    "cases": cases,
}

# The restore fixtures live in a temporary mailbox; pin the root so regenerating the file is
# byte-identical instead of churning on a random suffix.
print(json.dumps(doc, ensure_ascii=False, indent=2).replace(HOME, "<home>"))
