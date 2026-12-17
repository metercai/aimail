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
  A4p C1.7  a poll holder that goes silent      → takeover within the poll TTL (120 s)
  A4s C1.7  a frozen (half-open) stream holder   → takeover within the stream TTL (600 s)

Every step records what the gateway actually answered. A clause whose observation never happened
is reported as GAP, never as PASS: the judgement function below has no default-true branch.

Usage: python3 lease_conformance.py --binding <binding.json> --smtp <port>
                                    [--ttl-poll 120] [--ttl-stream 600] [--epsilon 30] [--skip-ttl] [--out <json>]
Exit code is always 0 — the caller reads the JSON (`verdict` + `checks`); a checker that exits
non-zero on RED would be indistinguishable from a checker that crashed.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parents[4] / "pysdk"))
import threading
import time
import urllib.error
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", "..", "..", ".."))
sys.path.insert(0, os.path.join(REPO, "pysdk", "aimail"))

STREAM_PATH = "/api/v1/aimail-client/pending/stream"
POLL_PATH = "/api/v1/aimail-client/pending"
ACK_PATH = "/api/v1/aimail-client/pending/ack"


def _anchor(cfg: dict) -> str:
    email = str(cfg.get("email") or "").lower()
    anchor = str(cfg.get("workspace_path") or "")
    if not (email and anchor):
        return ""
    return "%s;%s" % (email, hashlib.sha256(
        (email + "\u0000" + anchor).encode("utf-8")).hexdigest())


def _headers(cfg: dict, client_id: str, accept: str, method: str, path: str, body: bytes) -> dict:
    m3 = os.environ.get("L2_M3") == "1"
    h = {"Accept": accept, "X-Aimail-Client": client_id,
         "X-Aimail-Client-Id": str(cfg.get("agent_system_id") or ""),
         "X-Aimail-Client": client_id}
    claim = _anchor(cfg)
    if claim:
        h["X-Aimail-Anchor"] = claim
    email = str(cfg.get("email") or "").lower()
    if m3:
        site = os.environ.get("M3_PYTHONPATH") or ""
        home = os.environ.get("AIMAIL_HOME") or ""
        if not site or not home:
            raise RuntimeError("M3 lease probe requires M3_PYTHONPATH and AIMAIL_HOME")
        if site not in sys.path:
            sys.path.insert(0, site)
        from aimail.com import _ffi
        extra = {k: v for k, v in h.items() if not k.lower().startswith("x-api-")}
        h.update(json.loads(_ffi.signed_headers_json(
            email, claim, method, path, body, json.dumps(extra))))
        return h
    from aimail.com import _ffi  # the harness calls the legacy signer through the native core
    h["X-Api-Identity"] = email
    h.update(_ffi.core_module().compute_api_signature(
        str(cfg.get("api_key") or ""), method, path, body) or {})
    return h


class Reader:
    """One SSE connection. `drain=False` keeps the socket open while nobody reads it — a suspended
    host, which is the only shape where the lease TTL decides anything."""

    def __init__(self, cfg: dict, client_id: str, drain: bool = True):
        self.cfg, self.client_id, self.drain = cfg, client_id, drain
        self.seen: list[int] = []
        self.status: int | None = None
        self.body = ""
        self.error = ""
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
            finally:
                # A refusal is a *response*: reading its body without closing leaked one socket per
                # probe, and after ~15 refusals every later urlopen in this process failed with
                # EMFILE — which reads exactly like "the gateway went away" (status 0 everywhere).
                try:
                    e.close()
                except Exception:  # noqa: BLE001
                    pass
            return
        except Exception as e:  # noqa: BLE001
            self.status = 0
            self.body = "connect failed: %s" % e
            self.error = "%s: %s" % (type(e).__name__, e)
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
        # Do not leave the reader thread holding a socket while the caller moves on: a stale
        # keeper would look like a second holder to the next probe.
        try:
            self._thread.join(2)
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
        finally:
            try:
                e.close()          # same leak as in Reader: a refused poll is still a response
            except Exception:  # noqa: BLE001
                pass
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
    # The two contract constants (附 C.1 C1.7). Defaults mirror the gateway's
    # SLOT_POLL_LEASE_SECS / SLOT_STREAM_LEASE_SECS; the gate passes them explicitly so a change on
    # either side shows up as a red instead of drifting quietly.
    ap.add_argument("--ttl-poll", type=float,
                    default=float(os.environ.get("SLOT_LEASE_TTL_POLL_S", 120)))
    ap.add_argument("--ttl-stream", type=float,
                    default=float(os.environ.get("SLOT_LEASE_TTL_STREAM_S", 600)))
    ap.add_argument("--epsilon", type=float, default=30.0)
    ap.add_argument("--skip-ttl", action="store_true",
                    help="record C1.7 as N/A instead of waiting TTL+epsilon (quick mode); the row is "
                         "still printed — a skipped probe is never silently green")
    ap.add_argument("--out", default="")
    a = ap.parse_args()

    cfg = json.load(open(a.binding, encoding="utf-8"))
    email = str(cfg.get("email") or "")
    pid = os.getpid()
    evidence: dict = {"ttl_poll": a.ttl_poll, "ttl_stream": a.ttl_stream,
                      "epsilon": a.epsilon, "checks": [], "steps": []}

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

    # ── A4p / A4s: the two TTLs (C1.7) ─────────────────────────────────────────────────────
    # They are different numbers because the two transports prove liveness differently: a poll
    # holder renews by polling (120 s), a stream holder renews by connecting (600 s ≥ the 300 s
    # stream life, so a healthy stream can never be displaced mid-stream). Asserting one number for
    # both would either kill healthy poll-only hosts or let a frozen stream holder sit for the rest
    # of the day.
    def _takeover(cap: float, label: str) -> tuple:
        # Cadence matters: the guard here is the gateway's own lease arithmetic, so probing every
        # few seconds only adds connect churn (and churn is what a half-open holder's slot release
        # would be confused with). 12 s of patience per attempt covers a slow accept; 8 s between
        # attempts keeps the cap tight without hammering.
        t0 = time.time()
        last = None
        last_err = ""
        while time.time() - t0 < cap:
            cand = Reader(cfg, "lease-take-%s-%d-%d" % (label, pid, int(time.time()))).start().wait(12)
            last, last_err = cand.status, cand.error
            if cand.status == 200:
                cand.stop()
                return round(time.time() - t0, 1), last
            cand.stop()
            time.sleep(8)
        return None, "%s%s" % (last, (" (%s)" % last_err) if last_err else "")

    # A4p: a client that polls once and then goes silent must lose the slot within the poll TTL.
    poll_id = "lease-polldead-%d" % pid
    first = poll(cfg, poll_id, timeout_ms=1000)
    evidence["steps"].append({"step": "A4p-poll-holder", **first})
    if first.get("status") != 200:
        record("C1.7", {"result": "GAP",
                        "detail": "the poll holder could not take the slot (status %s) — the slot "
                                  "was not free, so the poll TTL was never exercised"
                                  % first.get("status")}, check="poll-ttl")
    else:
        cap = a.ttl_poll + a.epsilon
        took, last = _takeover(cap, "poll")
        evidence["steps"].append({"step": "A4p-poll-ttl-takeover", "seconds_until_takeover": took,
                                  "last_status": last, "cap_seconds": cap})
        record("C1.7", judge(200 if took is not None else 409, 200,
                             what="takeover after a silent poll holder (cap %.0f s, ttl %.0f s) — "
                                  "last attempt answered %s" % (cap, a.ttl_poll, last)),
               observed=took, check="poll-ttl", cap_seconds=cap)

    # A4s: a frozen stream holder must lose the slot within the stream TTL.
    if a.skip_ttl:
        record("C1.7", {"result": "N/A",
                        "detail": "stream TTL probe skipped (--skip-ttl, quick mode): a frozen "
                                  "stream holder's takeover (%.0f s) is NOT verified in this run"
                                  % a.ttl_stream}, check="stream-ttl")
    else:
        F = Reader(cfg, "lease-frozen-%d" % pid, drain=False).start().wait(30)
        evidence["steps"].append({"step": "A4s-frozen-holder", "status": F.status})
        if F.status != 200:
            record("C1.7", {"result": "GAP",
                            "detail": "the frozen holder could not take the slot (status %s)" % F.status},
                   check="stream-ttl")
        else:
            cap = a.ttl_stream + a.epsilon
            took, last = _takeover(cap, "stream")
            evidence["steps"].append({"step": "A4s-stream-ttl-takeover",
                                      "seconds_until_takeover": took, "last_status": last,
                                      "cap_seconds": cap})
            record("C1.7", judge(200 if took is not None else 409, 200,
                                 what="takeover after a frozen stream holder (cap %.0f s, ttl "
                                      "%.0f s) — last attempt answered %s"
                                      % (cap, a.ttl_stream, last)),
                   observed=took, check="stream-ttl", cap_seconds=cap)
        F.stop()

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
