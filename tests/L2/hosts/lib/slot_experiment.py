#!/usr/bin/env python3
"""slot_experiment.py — the three facts 附 C needs, measured on a live gateway.

The question the contract leaves open (2026-12-01): §8 says "第二客户端 409" *and* "SSE 租约与长轮询
租约不同（见附 C）", and 附 C does not exist. Before writing it, three behaviours must be observed:

  E1  fan-out vs unicast — with two SSE readers connected, does a new mail arrive at both?
  E2  ack ownership      — after one reader acks an id, does another reader still receive it?
  E3  disconnect/replay  — when a reader drops with an uncaked delivery, what does a reconnecting
                           reader receive?

Design notes: the readers are the only consumers (no host SDK is attached), so nothing acks behind our
back. Every wait is bounded and every step records the ids it actually saw; when nothing arrives the
output says `seen: []` rather than inferring.

Usage: python3 slot_experiment.py --binding <binding.json> --smtp <port> [--seconds 12]
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import queue
import socket
import sys
import threading
import time
import urllib.error
import urllib.request

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.abspath(os.path.join(HERE, "..", "..", "..", ".."))
sys.path.insert(0, os.path.join(REPO, "python", "aimail"))

STREAM_PATH = "/api/v1/agent-system/pending/stream"
ACK_PATH = "/api/v1/agent-system/pending/ack"
POLL_PATH = "/api/v1/agent-system/pending"


class Reader:
    """One SSE reader: own client id, own connection, records the delivery ids it is handed."""

    def __init__(self, cfg: dict, client_id: str, drain: bool = True):
        self.cfg = cfg
        self.client_id = client_id
        self.drain = drain
        self.seen: list[int] = []
        self.status: int | None = None
        self.frames = 0
        self.pings = 0
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None
        self._resp = None

    def _headers(self) -> dict:
        from aimail.com.aimail_base import compute_api_signature

        email = str(self.cfg.get("email") or "").lower()
        anchor = str(self.cfg.get("workspace_path") or "")
        h = {
            "Accept": "text/event-stream",
            "X-Aimail-Client": self.client_id,
            "X-Api-Identity": email,
            "X-Agent-System-Id": str(self.cfg.get("agent_system_id") or ""),
        }
        if email and anchor:
            h["X-Aimail-Anchor"] = "%s;%s" % (
                email, hashlib.sha256((email + "\u0000" + anchor).encode()).hexdigest()
            )
        h.update(compute_api_signature(str(self.cfg.get("api_key") or ""), "GET",
                                       STREAM_PATH, b"") or {})
        return h

    def start(self) -> None:
        self._thread = threading.Thread(target=self._run, daemon=True)
        self._thread.start()

    def _run(self) -> None:
        url = str(self.cfg.get("gateway_url") or "").rstrip("/") + STREAM_PATH
        req = urllib.request.Request(url, headers=self._headers(), method="GET")
        try:
            self._resp = urllib.request.urlopen(req, timeout=30)
            self.status = self._resp.status
        except urllib.error.HTTPError as e:
            self.status = e.code
            return
        except Exception:
            self.status = 0
            return
        if not self.drain:
            # Half-open simulation: the connection stays up (no FIN) but the client never reads. A host
            # that is suspended or behind a black hole looks exactly like this to the server, and it is
            # the only case where the lease TTL decides who may take over.
            while not self._stop.is_set():
                time.sleep(1)
            return
        buf_event = ""
        while not self._stop.is_set():
            try:
                line = self._resp.readline()
            except Exception:
                break
            if not line:
                break
            text = line.decode("utf-8", "replace").rstrip("\n")
            if text.startswith("event:"):
                buf_event = text.split(":", 1)[1].strip()
            elif text.startswith(": ping"):
                self.pings += 1
            elif text.startswith("data:"):
                self.frames += 1
                if buf_event in ("mail", ""):
                    try:
                        payload = json.loads(text.split(":", 1)[1].strip())
                    except Exception:
                        continue
                    for batch in payload.get("batches") or []:
                        for d in batch.get("deliveries") or []:
                            did = d.get("id")
                            if isinstance(did, int) and did not in self.seen:
                                self.seen.append(did)

    def stop(self) -> None:
        self._stop.set()
        try:
            if self._resp is not None:
                self._resp.close()
        except Exception:
            pass

    def ack(self, ids: list[int]) -> int:
        body = json.dumps({"ids": ids}).encode()
        from aimail.com.aimail_base import compute_api_signature

        email = str(self.cfg.get("email") or "").lower()
        anchor = str(self.cfg.get("workspace_path") or "")
        h = {"Content-Type": "application/json", "X-Aimail-Client": self.client_id,
             "X-Api-Identity": email,
             "X-Agent-System-Id": str(self.cfg.get("agent_system_id") or "")}
        if email and anchor:
            h["X-Aimail-Anchor"] = "%s;%s" % (
                email, hashlib.sha256((email + "\u0000" + anchor).encode()).hexdigest())
        h.update(compute_api_signature(str(self.cfg.get("api_key") or ""), "POST",
                                       ACK_PATH, body) or {})
        req = urllib.request.Request(str(self.cfg.get("gateway_url") or "").rstrip("/") + ACK_PATH,
                                     data=body, headers=h, method="POST")
        try:
            with urllib.request.urlopen(req, timeout=20) as resp:
                return resp.status
        except urllib.error.HTTPError as e:
            return e.code
        except Exception:
            return 0

    def poll(self, client_id: str, timeout_ms: int = 1000, limit: int = 20) -> dict:
        """One long-poll round on the SAME key and the SAME headers as the stream, differing only in
        `X-Aimail-Client`. E6 passes the SSE holder's own id (the combination the contract describes:
        one client, two transports); E7 passes a stranger's id."""
        body = json.dumps({"limit": limit, "timeout_ms": timeout_ms}).encode()
        from aimail.com.aimail_base import compute_api_signature

        email = str(self.cfg.get("email") or "").lower()
        anchor = str(self.cfg.get("workspace_path") or "")
        h = {"Content-Type": "application/json", "X-Aimail-Client": client_id,
             "X-Api-Identity": email,
             "X-Agent-System-Id": str(self.cfg.get("agent_system_id") or "")}
        if email and anchor:
            h["X-Aimail-Anchor"] = "%s;%s" % (
                email, hashlib.sha256((email + "\u0000" + anchor).encode()).hexdigest())
        h.update(compute_api_signature(str(self.cfg.get("api_key") or ""), "POST",
                                       POLL_PATH, body) or {})
        req = urllib.request.Request(str(self.cfg.get("gateway_url") or "").rstrip("/") + POLL_PATH,
                                     data=body, headers=h, method="POST")
        try:
            with urllib.request.urlopen(req, timeout=timeout_ms / 1000.0 + 20) as resp:
                raw = resp.read(4000).decode("utf-8", "replace")
                status = resp.status
        except urllib.error.HTTPError as e:
            try:
                raw = e.read(400).decode("utf-8", "replace")
            except Exception:  # noqa: BLE001
                raw = ""
            status = e.code
        except Exception as e:  # noqa: BLE001
            return {"status": 0, "error": "request failed: %s" % e, "client": client_id}
        ids: list[int] = []
        try:
            payload = json.loads(raw)
            for batch in payload.get("batches") or []:
                for d in batch.get("deliveries") or []:
                    if isinstance(d.get("id"), int):
                        ids.append(d["id"])
        except Exception:  # noqa: BLE001 — non-JSON body is reported verbatim
            pass
        return {"status": status, "body": raw[:300], "ids": ids, "client": client_id}


def inject(smtp_port: int, email: str, label: str) -> str:
    from email.message import EmailMessage
    import smtplib

    mid = "<s9-%s@example.com>" % label
    m = EmailMessage()
    m["From"] = "ext-sender@example.com"
    m["To"] = email
    m["Subject"] = "S9 experiment %s" % label
    m["Message-ID"] = mid
    m.set_content("slot experiment %s" % label)
    s = smtplib.SMTP("127.0.0.1", smtp_port, timeout=20)
    s.send_message(m)
    s.quit()
    return mid


def settle(seconds: float) -> None:
    time.sleep(seconds)


def hold_mode(cfg: dict, client_id: str) -> int:
    """Child process: take the slot and hold it. The parent decides whether to close it cleanly, kill it,
    or SIGSTOP it (a frozen host is the only case where the lease TTL actually matters — a killed process
    closes its fds and the server sees EOF, which is indistinguishable from a clean exit)."""
    r = Reader(cfg, client_id)
    r.start()
    for _ in range(60):
        if r.status is not None:
            break
        time.sleep(0.5)
    print(json.dumps({"status": r.status, "client": client_id}), flush=True)
    while True:
        time.sleep(1)


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--hold", action="store_true", help="child mode: take the slot and hold it")
    ap.add_argument("--client", default="", help="client id for --hold")
    ap.add_argument("--binding", required=True)
    ap.add_argument("--smtp", type=int, required=True)
    ap.add_argument("--seconds", type=float, default=12.0, help="how long to watch after each step")
    ap.add_argument("--ttl-cap", type=float,
                    default=float(os.environ.get("SLOT_TTL_CAP", "300") or 300),
                    help="how long E5 keeps probing for takeover (a frozen holder releases only on TTL)")

    a = ap.parse_args()
    cfg = json.load(open(a.binding, encoding="utf-8"))
    if a.hold:
        return hold_mode(cfg, a.client or "hold-%d" % os.getpid())
    email = str(cfg.get("email") or "")
    out: dict = {"email": email, "steps": []}

    A = Reader(cfg, "exp-A-%d" % os.getpid())
    A.start()
    settle(3)

    # ── E1: fan-out vs unicast ────────────────────────────────────────────────────────────────
    m1 = inject(a.smtp, email, "e1")
    settle(a.seconds)
    out["steps"].append({
        "step": "E1-one-reader-baseline", "mail": m1,
        "readers": {"A": {"status": A.status, "seen": list(A.seen), "pings": A.pings}},
    })

    B = Reader(cfg, "exp-B-%d" % os.getpid())
    B.start()
    settle(3)
    m2 = inject(a.smtp, email, "e2")
    settle(a.seconds)
    out["steps"].append({
        "step": "E1-second-reader-fanout", "mail": m2,
        "readers": {
            "A": {"status": A.status, "seen": list(A.seen)},
            "B": {"status": B.status, "seen": list(B.seen), "pings": B.pings},
        },
    })

    # ── E2: ack ownership — one reader acks, a third reader appears ────────────────────────────
    ack_ids = list(A.seen) or list(B.seen)
    ack_status = A.ack(ack_ids) if ack_ids else 0
    settle(2)
    C = Reader(cfg, "exp-C-%d" % os.getpid())
    C.start()
    settle(3)
    m3 = inject(a.smtp, email, "e3")
    settle(a.seconds)
    out["steps"].append({
        "step": "E2-ack-then-third-reader", "mail": m3, "acked": ack_ids,
        "ack_status": ack_status,
        "readers": {
            "A": {"status": A.status, "seen": list(A.seen)},
            "B": {"status": B.status, "seen": list(B.seen)},
            "C": {"status": C.status, "seen": list(C.seen)},
        },
    })

    # ── E3: disconnect with an unacked delivery, then reconnect ────────────────────────────────
    before_b = list(B.seen)
    B.stop()
    settle(2)
    B2 = Reader(cfg, "exp-B2-%d" % os.getpid())
    B2.start()
    settle(a.seconds)
    out["steps"].append({
        "step": "E3-reconnect-replay", "unacked_before": before_b,
        "readers": {"B2": {"status": B2.status, "seen": list(B2.seen), "pings": B2.pings}},
    })

    # ── E4: does a CLEAN exit release the slot immediately? ──────────────────────────────────
    A.stop()          # closes the socket the way an exiting process does
    t0 = time.time()
    D = Reader(cfg, "exp-D-%d" % os.getpid())
    D.start()
    deadline = t0 + 60
    while time.time() < deadline and D.status is None:
        time.sleep(0.2)
    out["steps"].append({
        "step": "E4-clean-exit-release", "status": D.status,
        "seconds_until_accept": round(time.time() - t0, 2),
    })

    # E4's reader proved the release; it must let go before E5 can take the slot.
    D.stop()
    time.sleep(1.5)

    # ── E5: half-open lease (frozen host) — how long until takeover is allowed? ───────────────
    # SIGKILL would close the fds and the server would see EOF (indistinguishable from a clean exit),
    # so the crash case that needs a TTL is a connection that stays *open* with nobody reading.
    H = Reader(cfg, "exp-H-%d" % os.getpid(), drain=False)
    H.start()
    dl = time.time() + 20
    while time.time() < dl and H.status is None:
        time.sleep(0.2)
    out["steps"].append({"step": "E5-half-open-holder", "status": H.status})
    if H.status == 200:
        probe = Reader(cfg, "exp-P-%d" % os.getpid())
        probe.start()
        dl = time.time() + 10
        while time.time() < dl and probe.status is None:
            time.sleep(0.2)
        out["steps"].append({"step": "E5-second-client-while-held", "status": probe.status})
        probe.stop()

        t0 = time.time()
        accepted_at = None
        last = None
        while time.time() - t0 < a.ttl_cap:
            cand = Reader(cfg, "exp-T-%d-%d" % (os.getpid(), int(time.time() * 10)))
            cand.start()
            dl = time.time() + 5
            while time.time() < dl and cand.status is None:
                time.sleep(0.2)
            last = cand.status
            cand.stop()
            if cand.status == 200:
                accepted_at = time.time() - t0
                break
            time.sleep(3)
        out["steps"].append({
            "step": "E5-half-open-ttl",
            "seconds_until_takeover": None if accepted_at is None else round(accepted_at, 1),
            "last_status": last,
            "cap_seconds": a.ttl_cap,
        })
    else:
        out["steps"].append({"step": "E5-half-open-ttl",
                             "note": "holder could not take the slot (status %r)" % H.status})
    # ── E6..E10: one client, two transports — and whether the poll path honours the slot ─────
    # Contract intent (2026-12-01): the SSE stream and the long-poll are a *combination* for one
    # client — same key, same client id — so a half-open SSE must not lock that same client out of
    # the poll fallback. A *different* client id must be refused while the lease is live; that is
    # C15's 409 and it is what makes the single slot exclusive.
    #
    # The first pass of this experiment mixed two variables: whether the queue held pending mail,
    # and whether the incumbent reader was reading. E7 (stranger poll, pending mail) answered 200 and
    # *received the mail* while E9 (stranger poll, live reader) answered 409 — the same transport,
    # opposite verdicts. So the queue state is drained before E6/E7 and re-primed before E10.
    if H.status == 200:
        drained = H.ack(list(A.seen) + list(B.seen) + list(C.seen) + list(B2.seen))
        out["steps"].append({"step": "E6-precondition-ack-drain",
                             "acked_ids": list(A.seen), "ack_status": drained})
        out["steps"].append({"step": "E6-same-client-id-poll-empty",
                             **H.poll(H.client_id, timeout_ms=3000)})

        # E6b decides what E7's 200 means. If the same-id poll merely *reads* alongside the SSE lease,
        # H still holds it and a stranger's SSE must still be refused. If the poll moved the lease onto
        # the poll transport (released when that response ended), the stranger's SSE now succeeds —
        # and that mechanism is what 附 C has to name, because it decides what "the holder" means.
        after_poll = Reader(cfg, "exp-A6b-%d" % os.getpid())
        after_poll.start()
        dl = time.time() + 10
        while time.time() < dl and after_poll.status is None:
            time.sleep(0.2)
        out["steps"].append({"step": "E6b-stranger-sse-after-same-id-poll",
                             "status": after_poll.status, "holder_still_connected": True})
        after_poll.stop()
        out["steps"].append({"step": "E7-different-client-id-poll-empty",
                             **H.poll("exp-X-%d" % os.getpid(), timeout_ms=3000)})

        m10 = inject(a.smtp, email, "e10")
        settle(6)
        stolen = H.poll("exp-Z-%d" % os.getpid(), timeout_ms=3000)
        out["steps"].append({"step": "E10-different-client-id-poll-with-pending-mail",
                             "mail": m10, **stolen})

    # A fresh mail for E8/E9, and the half-open holder lets go so the SSE side starts clean.
    H.stop()
    time.sleep(1.5)
    res: dict = {}

    def _poll(cid: str) -> None:
        res[cid] = H.poll(cid, timeout_ms=6000)

    m8 = inject(a.smtp, email, "e8")
    settle(5)
    t1 = threading.Thread(target=_poll, args=("exp-P1-%d" % os.getpid(),), daemon=True)
    t2 = threading.Thread(target=_poll, args=("exp-P2-%d" % os.getpid(),), daemon=True)
    t1.start(); time.sleep(0.3); t2.start()
    t1.join(30); t2.join(30)
    out["steps"].append({"step": "E8-two-concurrent-polls", "mail": m8, "polls": {
        cid: {"status": r.get("status"), "ids": r.get("ids")} for cid, r in res.items()}})

    # E9: SSE reader that DOES read + a stranger's poll, one mail in between. Both transports are
    # live at the moment of injection, so whatever the gateway fans out is visible on both sides.
    S = Reader(cfg, "exp-S-%d" % os.getpid())
    S.start()
    settle(3)
    poll_holder: dict = {}

    def _poll_e9() -> None:
        poll_holder.update(H.poll("exp-Y-%d" % os.getpid(), timeout_ms=12000))

    t3 = threading.Thread(target=_poll_e9, daemon=True)
    t3.start()
    time.sleep(1.5)
    m9 = inject(a.smtp, email, "e9")
    t3.join(30)
    settle(3)
    out["steps"].append({
        "step": "E9-cross-transport-double-delivery", "mail": m9,
        "sse": {"status": S.status, "seen": list(S.seen)},
        "poll": {"status": poll_holder.get("status"), "ids": poll_holder.get("ids")},
    })
    S.stop()

    for r in (A, B, C, B2, D):
        r.stop()
    print(json.dumps(out, ensure_ascii=False, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
