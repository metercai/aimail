#!/usr/bin/env python3
"""lease_conformance.py — C15 judged against 附 C.1, on a gateway we hold ourselves.

Why this cannot live inside a host journey: C15's new clauses are about *the holder's own*
behaviour (C1.3/C1.4: a fallback poll must not release the slot), and during a journey the
holder is the host, whose client id we do not control. `cases/s9_single_slot.sh` still runs
inside the journey and keeps judging C1.1 from the outside; this script is the other half —
it takes the slot itself, so every step below names the exact client id that holds it.

Judged clauses (contract `docs/aimail-host-sse-contract-v2.md` 附 C.1):

  A1  C1.1  a stranger's SSE while we hold  → 409
  A2  C1.3  the HOLDER's own long-poll      → 200   (fallback is a continuation, not a new client)
  A2b C1.4  a stranger's SSE right after    → 409   (the continuation must not release the slot)
  A2c       mail injected after the fallback still reaches the holder
  A3  C1.5  two concurrent polls, different ids → exactly one 200, the other 409
  A4  C1.7  a half-open (frozen) holder → a new client id takes over within TTL+epsilon

Every step records what the gateway actually answered. A clause whose observation never happened
is reported as GAP, never as PASS: the judgement function below has no default-true branch.

Usage: python3 lease_conformance.py --binding <binding.json> --smtp <port>
                                    [--ttl 180] [--epsilon 30] [--out <json>]
Exit code is always 0 — the caller reads the JSON (`verdict` + `checks`); a checker that exits
non-zero on RED would be indistinguishable from a checker that crashed.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
import threading
import time
import urllib.error
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", "..", "..", ".."))
sys.path.insert(0, os.path.join(REPO, "python", "aimail"))

STREAM_PATH = "/api/v1/agent-system/pending/stream"
POLL_PATH = "/api/v1/agent-system/pending"
ACK_PATH = "/api/v1/agent-system/pending/ack"


def _anchor(cfg: dict) -> str:
    email = str(cfg.get("email") or "").lower()
    anchor = str(cfg.get("workspace_path") or "")
    if not (email and anchor):
        return ""
    return "%s;%s" % (email, hashlib.sha256(
        (email + "\u0000" + anchor).encode("utf-8")).hexdigest())


def _headers(cfg: dict, client_id: str, accept: str, method: str, path: str, body: bytes) -> dict:
    from aimail_base import compute_api_signature  # the same signer the SDK uses

    h = {"Accept": accept, "X-Aimail-Client": client_id,
         "X-Api-Identity": str(cfg.get("email") or "").lower(),
         "X-Agent-System-Id": str(cfg.get("agent_system_id") or "")}
    claim = _anchor(cfg)
    if claim:
        h["X-Aimail-Anchor"] = claim
    h.update(compute_api_signature(str(cfg.get("api_key") or ""), method, path, body) or {})
    return h


class Reader:
    """One SSE connection. `drain=False` keeps the socket open while nobody reads it — a suspended
    host, which is the only shape where the lease TTL decides anything."""

    def __init__(self, cfg: dict, client_id: str, drain: bool = True):
        self.cfg, self.client_id, self.drain = cfg, client_id, drain
        self.seen: list[int] = []
        self.status: int | None = None
        self.body = ""
        self._stop = threading.Event()
        self._resp = None
        self._thread = threading.Thread(target=self._run, daemon=True)

    def start(self) -> "Reader":
        self._thread.start()
        return self

    def _run(self) -> None:
        url = str(self.cfg.get("gateway_url") or "").rstrip("/") + STREAM_PATH
        req = urllib.request.Request(
            url, headers=_headers(self.cfg, self.client_id, "text/event-stream", "GET",
                                  STREAM_PATH, b""), method="GET")
        try:
            self._resp = urllib.request.urlopen(req, timeout=30)
            self.status = self._resp.status
        except urllib.error.HTTPError as e:
            self.status = e.code
            try:
                self.body = e.read(300).decode("utf-8", "replace")
            except Exception:  # noqa: BLE001
                pass
            return
        except Exception as e:  # noqa: BLE001
            self.status = 0
            self.body = "connect failed: %s" % e
            return
        if not self.drain:
            while not self._stop.is_set():
                time.sleep(0.5)
            return
        event = ""
        while not self._stop.is_set():
            try:
                line = self._resp.readline()
            except Exception:  # noqa: BLE001
                break
            if not line:
                break
            text = line.decode("utf-8", "replace").rstrip("\n")
            if text.startswith("event:"):
                event = text.split(":", 1)[1].strip()
            elif text.startswith("data:") and event in ("mail", ""):
                try:
                    payload = json.loads(text.split(":", 1)[1].strip())
                except Exception:  # noqa: BLE001
                    continue
                for batch in payload.get("batches") or []:
                    for d in batch.get("deliveries") or []:
                        if isinstance(d.get("id"), int) and d["id"] not in self.seen:
                            self.seen.append(d["id"])

    def wait(self, seconds: float) -> "Reader":
        deadline = time.time() + seconds
        while time.time() < deadline and self.status is None:
            time.sleep(0.2)
        return self

    def stop(self) -> None:
        self._stop.set()
        try:
            if self._resp is not None:
                self._resp.close()
        except Exception:  # noqa: BLE001
            pass


def poll(cfg: dict, client_id: str, timeout_ms: int = 1500, limit: int = 20) -> dict:
    body = json.dumps({"limit": limit, "timeout_ms": timeout_ms}).encode()
    url = str(cfg.get("gateway_url") or "").rstrip("/") + POLL_PATH
    req = urllib.request.Request(
        url, data=body, method="POST",
        headers={**_headers(cfg, client_id, "application/json", "POST", POLL_PATH, body),
                 "Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=timeout_ms / 1000.0 + 20) as resp:
            raw, status = resp.read(4000).decode("utf-8", "replace"), resp.status
    except urllib.error.HTTPError as e:
        try:
            raw = e.read(300).decode("utf-8", "replace")
        except Exception:  # noqa: BLE001
            raw = ""
        status = e.code
    except Exception as e:  # noqa: BLE001
        return {"status": 0, "error": "poll failed: %s" % e, "ids": []}
    ids: list[int] = []
    try:
        for batch in json.loads(raw).get("batches") or []:
            for d in batch.get("deliveries") or []:
                if isinstance(d.get("id"), int):
                    ids.append(d["id"])
    except Exception:  # noqa: BLE001
        pass
    return {"status": status, "body": raw[:200], "ids": ids}


def ack(cfg: dict, client_id: str, ids: list[int]) -> int:
    body = json.dumps({"ids": ids}).encode()
    url = str(cfg.get("gateway_url") or "").rstrip("/") + ACK_PATH
    req = urllib.request.Request(
        url, data=body, method="POST",
        headers={**_headers(cfg, client_id, "application/json", "POST", ACK_PATH, body),
                 "Content-Type": "application/json"})
    try:
        with urllib.request.urlopen(req, timeout=20) as resp:
            return resp.status
    except urllib.error.HTTPError as e:
        return e.code
    except Exception:  # noqa: BLE001
        return 0


def inject(smtp_port: int, email: str, label: str) -> str:
    import smtplib
    from email.message import EmailMessage

    mid = "<lease-%s-%d@example.com>" % (label, int(time.time()))
    m = EmailMessage()
    m["From"] = "ext-sender@example.com"
    m["To"] = email
    m["Subject"] = "lease conformance %s" % label
    m["Message-ID"] = mid
    m.set_content("lease conformance %s" % label)
    s = smtplib.SMTP("127.0.0.1", smtp_port, timeout=20)
    s.send_message(m)
    s.quit()
    return mid


def judge(status, expected: int, *, what: str) -> dict:
    """No default-true branch: an unobserved status is GAP, a wrong one is RED."""
    if not isinstance(status, int) or status == 0:
        return {"result": "GAP", "detail": "%s: no answer from the gateway" % what}
    if status == expected:
        return {"result": "PASS", "detail": "%s: %s" % (what, status)}
    return {"result": "RED", "detail": "%s: expected %s, got %s" % (what, expected, status)}


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--binding", required=True)
    ap.add_argument("--smtp", type=int, required=True)
    ap.add_argument("--ttl", type=float, default=float(os.environ.get("SLOT_LEASE_TTL_S", 180)))
    ap.add_argument("--epsilon", type=float, default=30.0)
    ap.add_argument("--skip-ttl", action="store_true",
                    help="record C1.7 as N/A instead of waiting TTL+epsilon (quick mode); the row is "
                         "still printed — a skipped probe is never silently green")
    ap.add_argument("--out", default="")
    a = ap.parse_args()

    cfg = json.load(open(a.binding, encoding="utf-8"))
    email = str(cfg.get("email") or "")
    pid = os.getpid()
    evidence: dict = {"ttl": a.ttl, "epsilon": a.epsilon, "checks": [], "steps": []}

    def record(clause: str, verdict: dict, **extra) -> None:
        evidence["checks"].append({"clause": clause, **verdict, **extra})

    # ── A1/A2/A2b/A2c: the holder's own transports ─────────────────────────────────────────
    holder_id = "lease-holder-%d" % pid
    H = Reader(cfg, holder_id).start().wait(30)
    evidence["steps"].append({"step": "A1-holder-takes-slot", "status": H.status, "client": holder_id})
    if H.status != 200:
        record("C1.1", {"result": "GAP",
                        "detail": "the holder itself could not take the slot (status %s) — "
                                  "nothing below would mean what it claims" % H.status})
    else:
        stranger = Reader(cfg, "lease-stranger-%d" % pid).start().wait(10)
        evidence["steps"].append({"step": "A1-stranger-sse", "status": stranger.status})
        record("C1.1", judge(stranger.status, 409, what="stranger SSE while a lease is held"),
               observed=stranger.status)
        stranger.stop()

        # The continuation: the HOLDER polls. Same key, same client id.
        cont = poll(cfg, holder_id, timeout_ms=1500)
        evidence["steps"].append({"step": "A2-holder-poll", **cont})
        record("C1.3", judge(cont.get("status"), 200, what="holder's own long-poll (fallback)"),
               observed=cont.get("status"))

        # …and the slot must still be the holder's: 附 C.1 C1.4.
        after = Reader(cfg, "lease-after-%d" % pid).start().wait(10)
        evidence["steps"].append({"step": "A2b-stranger-sse-after-holder-poll",
                                  "status": after.status})
        record("C1.4", judge(after.status, 409,
                             what="stranger SSE after the holder's fallback poll"),
               observed=after.status, holder_connection_open=True)
        after.stop()

        # The fallback must not have broken delivery to the holder either.
        before = list(H.seen)
        mid = inject(a.smtp, email, "a2c")
        deadline = time.time() + 120          # relay hop + gateway sweep; 45 s was measured too tight
        while time.time() < deadline and not [i for i in H.seen if i not in before]:
            time.sleep(1)
        got = [i for i in H.seen if i not in before]
        evidence["steps"].append({"step": "A2c-delivery-after-fallback", "mail": mid,
                                  "before": before, "after": list(H.seen)})
        if got:
            record("C1.3", {"result": "PASS", "detail": "mail after the fallback reached the holder"},
                   observed=got, check="delivery")
        else:
            record("C1.3", {"result": "GAP",
                            "detail": "mail after the fallback never reached the holder and never "
                                      "reached anyone else either — cannot tell loss from lag"},
                   observed=[], check="delivery")
        ack(cfg, holder_id, list(H.seen))
        H.stop()
        time.sleep(1.5)

    # ── A3: two concurrent polls, different client ids (C1.5) ──────────────────────────────
    res: dict = {}

    def _poll(cid: str) -> None:
        res[cid] = poll(cfg, cid, timeout_ms=4000)

    t1 = threading.Thread(target=_poll, args=("lease-p1-%d" % pid,), daemon=True)
    t2 = threading.Thread(target=_poll, args=("lease-p2-%d" % pid,), daemon=True)
    t1.start()
    time.sleep(0.3)
    t2.start()
    t1.join(40)
    t2.join(40)
    statuses = sorted(r.get("status") for r in res.values())
    evidence["steps"].append({"step": "A3-two-concurrent-polls",
                              "polls": {c: {"status": r.get("status"), "ids": r.get("ids")}
                                        for c, r in res.items()}})
    if not statuses or 0 in statuses:
        record("C1.5", {"result": "GAP",
                        "detail": "one of the concurrent polls never answered (statuses %s)"
                                  % statuses})
    elif statuses.count(200) == 1 and statuses.count(409) == 1:
        record("C1.5", {"result": "PASS",
                        "detail": "exactly one poll took the slot, the other was refused"})
    else:
        record("C1.5", {"result": "RED",
                        "detail": "concurrent polls answered %s — a long-poll must take the slot, "
                                  "so two clients must not both be served" % statuses})

    # ── A4: a frozen holder must lose the slot within TTL+epsilon (C1.7) ───────────────────
    frozen_id = "lease-frozen-%d" % pid
    if a.skip_ttl:
        record("C1.7", {"result": "N/A",
                        "detail": "TTL probe skipped (--skip-ttl, quick mode): a frozen holder's "
                                  "takeover is NOT verified in this run"})
        F = None
    else:
        F = Reader(cfg, frozen_id, drain=False).start().wait(30)
        evidence["steps"].append({"step": "A4-frozen-holder", "status": F.status,
                                  "client": frozen_id})
        if F.status != 200:
            record("C1.7", {"result": "GAP",
                            "detail": "the frozen holder could not take the slot (status %s) — the "
                                      "slot was not free, so TTL was never exercised" % F.status})
        else:
            t0 = time.time()
            takeover = None
            last = None
            cap = a.ttl + a.epsilon
            while time.time() - t0 < cap:
                cand = Reader(cfg, "lease-take-%d-%d" % (pid, int(time.time()))).start().wait(6)
                last = cand.status
                cand.stop()
                if cand.status == 200:
                    takeover = round(time.time() - t0, 1)
                    break
                time.sleep(4)
            evidence["steps"].append({"step": "A4-takeover", "seconds_until_takeover": takeover,
                                      "last_status": last, "cap_seconds": cap})
            if takeover is None:
                record("C1.7", {"result": "RED",
                                "detail": "a frozen holder was not displaced within %.0f s (TTL "
                                          "%.0f + epsilon %.0f); the last new client got %s"
                                          % (cap, a.ttl, a.epsilon, last)},
                       observed=None, cap_seconds=cap)
            else:
                record("C1.7", {"result": "PASS",
                                "detail": "frozen holder displaced after %s s (TTL %s)"
                                          % (takeover, a.ttl)}, observed=takeover)
        F.stop()

    # ── verdict ───────────────────────────────────────────────────────────────────────────
    results = [c["result"] for c in evidence["checks"]]
    if not results:
        verdict = "GAP"
    elif "RED" in results:
        verdict = "RED"
    elif "GAP" in results:
        verdict = "GAP"
    elif "N/A" in results:
        verdict = "PARTIAL"          # not green: a skipped probe must never read as proven
    else:
        verdict = "PASS"
    evidence["verdict"] = verdict
    text = json.dumps(evidence, ensure_ascii=False, indent=2)
    if a.out:
        with open(a.out, "w", encoding="utf-8") as fh:
            fh.write(text + "\n")
    print(text)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
