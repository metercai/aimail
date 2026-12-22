"""The host side of the inbound loop: deliver → on_email → feed.

The loop's own behaviour (backoff, 409, demotion, rotation, re-probe) is the kernel's and is tested
there (`aimail-transport::service`, 13 scenarios). What is tested here is the contract this SDK owes a
host: what `on_email` receives, what each verdict means, and that stopping works.
"""
from __future__ import annotations

import json
import os
import sys
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "pysdk"))
sys.path.insert(0, str(ROOT / "pysdk" / "aimail"))

from aimail.com import _ffi  # noqa: E402
from aimail.tools import aimail_tools  # noqa: E402

CONFIG = json.dumps({
    "base_url":"http://127.0.0.1:9","agent_system_id":"z6MkgQB86vLpropjvzbjDknebJTW76GWSXWqCDLqthYfy1Lf",
    "api_key": "key",
    "identity": "a@test.local",
    "mode": "poll",
    "interval_ms": 1,
})


def scripted(*polls: dict):
    return _ffi.PullService.scripted(CONFIG, json.dumps({"polls": list(polls)}))


def mail(delivery_id: int, subject: str = "hi") -> dict:
    return {
        "kind": "mail",
        "deliveries": [{
            "id": delivery_id,
            "email": "a@test.local",
            "headers": {},
            "body": {"message_id": f"m-{delivery_id}", "subject": subject, "to": "a@test.local"},
        }],
    }


def client() -> aimail_tools._GatewayClient:
    return aimail_tools._GatewayClient("http://127.0.0.1:9", identity="a@test.local")


def test_a_delivery_reaches_the_host_and_is_acked():
    seen = []

    def on_email(delivery):
        seen.append(delivery)

    stats = client().start_polling(on_email, max_rounds=3, _service=scripted(mail(7)))

    assert len(seen) == 1
    delivery = seen[0]
    assert delivery["id"] == 7
    # `body` is the *preprocessed* payload: the kernel normalised the id and parsed the address.
    assert delivery["body"]["message_id"] == "m-7"
    assert delivery["body"]["my_aimail_addr"] == "a@test.local"
    assert stats["acked"] == 1


def test_a_skipped_delivery_is_not_acked():
    stats = client().start_polling(
        lambda delivery: {"status": "skip", "reason": "paused"},
        max_rounds=3,
        _service=scripted(mail(11)),
    )
    assert stats["skipped"] == 1
    assert stats["acked"] == 0


def test_a_raising_host_does_not_stop_the_loop_and_is_not_acked():
    calls = []

    def on_email(delivery):
        calls.append(delivery["id"])
        raise RuntimeError("host says no")

    stats = client().start_polling(on_email, max_rounds=3, _service=scripted(mail(13)))
    assert calls == [13]
    assert stats["errors"] == 1
    assert stats["acked"] == 0


def test_an_idle_step_is_waited_and_the_loop_continues():
    # No scripted poll left after the first: the kernel answers "idle", which must not end the loop.
    services = scripted(mail(17))
    stats = client().start_polling(
        lambda delivery: None, max_rounds=4, _service=services
    )
    assert stats["acked"] == 1


def test_stop_event_ends_the_loop_without_delivering():
    import threading

    stop = threading.Event()
    stop.set()
    delivered = []
    stats = client().start_polling(
        lambda delivery: delivered.append(delivery), stop_event=stop, _service=scripted(mail(19))
    )
    assert delivered == []
    assert stats["acked"] == 0


def test_a_repeated_id_is_offered_once_and_a_declined_one_comes_back():
    # The kernel keeps the `seen` set the old loops had: a gateway that re-offers an id must not make
    # the host see the same mail twice, and a skip must leave the id eligible again.
    seen = []

    def on_email(delivery):
        seen.append(delivery["id"])
        return {"status": "skip", "reason": "paused"} if len(seen) == 1 else None

    # Round 1: id 1 twice (one offer). Round 2: id 1 again (comes back after the skip).
    service = scripted(mail(1), mail(1), mail(1))
    stats = client().start_polling(on_email, max_rounds=5, _service=service)

    assert seen == [1, 1], "the duplicate offer was dropped, the declined id returned"
    assert stats["skipped"] == 1
    assert stats["acked"] == 1


def test_max_rounds_bounds_the_loop():
    stats = client().start_polling(lambda delivery: None, max_rounds=1, _service=scripted())
    assert stats["acked"] == 0
