#!/usr/bin/env python3
"""gen-enrich-vector.py — generate `preprocess_enrich.json` from the shipped Python.

S5 (enrichment pipeline) starts with the pure part: the persona math, the recipients flattening,
the `{{KEY}}` template filler and the `build_ctx` field set. Those four decide what the model is
*told* about a mail, so a drift changes behaviour without changing a byte on the wire.

The expectations must come from the implementation that ships, not from the port — otherwise the
vector only proves the port agrees with itself. So this script imports `aimail_base` and calls the
real functions. Regenerate after an intentional change:

    python3 rust/crates/aimail-preprocess/scripts/gen-enrich-vector.py
"""

from __future__ import annotations

import json
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(REPO / "python" / "aimail"))

import aimail_base  # noqa: E402

OUT = REPO / "rust" / "crates" / "aimail-conformance" / "vectors" / "preprocess_enrich.json"

PERSONA_CASES = [
    ("support.ql-biopharm.myco@aimail.token.tm", "myco"),
    ("ql-biopharm.myco@aimail.token.tm", "myco"),
    ("myco@aimail.token.tm", "myco"),
    ("support.alice@agent.com", ""),
    ("alice@agent.com", ""),
    ("alice@agent.com", "alice"),
    ("", ""),
    ("no-at-sign", ""),
    ("a.b.c.d@x.test", ""),
    ("a.b.c.d@x.test", "d"),
    ("support.ql-biopharm.myco@aimail.token.tm", ""),
    ("trail.@x.test", ""),
]

RECIPIENTS_CASES = [
    {"recipients": {"to": ["a@x.test", "b@x.test"], "cc": ["c@x.test"]}},
    {"recipients": {"to": [], "cc": []}},
    {"recipients": {"to": ["only@x.test"]}},
    {"recipients": "a@x.test, b@x.test"},
    {"recipients": ""},
    {},
    {"recipients": {"cc": ["cc-only@x.test"]}},
]

TEMPLATE_CASES = [
    (
        "from {{INQUIRY_SENDER}} about {{INQUIRY_SUBJECT}}",
        {"INQUIRY_SENDER": "a@x.test", "INQUIRY_SUBJECT": "hello"},
    ),
    ("{{A}}{{A}}{{A}}", {"A": "x"}),
    ("no placeholders", {"A": "x"}),
    ("{{MISSING}} stays", {"A": "x"}),
    ("count={{N}}", {"N": 3}),
    ("{{}}", {"": "empty-key"}),
    ("", {}),
]

CTX_CASES = [
    {},
    {
        "my_aimail_addr": "me@x.test",
        "board_id": "b" * 20,
        "board_role": "reviewer",
        "from_role": "support",
        "from": "them@x.test",
        "subject": "hi",
    },
    {"my_aimail_addr": "me@x.test", "subject": "only two"},
]


HEADER_CASES = [
    "Ann Lee <ann@x.test>, bob@y.test",
    "\"Doe, John <j@x.test>",
    "ann@x.test",
    "no-at-sign",
    "",
    "  ,  ",
    "Support <SUPPORT.alice@agent.test>, peer@corp.test",
]

BASE_EMAIL_CASES = [
    ("support.ql-biopharm.myco@aimail.token.tm", "myco"),
    ("support.alice@agent.test", ""),
    ("alice@agent.test", ""),
    ("no-at", ""),
]

AIMED_CASES = [
    # (me, profile, system_name, payload, headers, body)
    ("alice@agent.test", "alice", "",
     {"to": ["alice@agent.test"], "cc": []}, {"to": "Alice <alice@agent.test>"}, "hello"),
    ("alice@agent.test", "alice", "",
     {"to": ["alice@agent.test"], "cc": ["peer@corp.test"]}, {}, "hi"),
    ("alice@agent.test", "alice", "",
     {"to": ["support.alice@agent.test"], "cc": []}, {}, "thanks @alice"),
    ("alice@agent.test", "alice", "",
     {"to": ["alice@agent.test"], "cc": []}, {}, "alice please look"),
    ("alice@agent.test", "alice", "",
     {"to": ["alice@agent.test"], "cc": []}, {}, "alice: look"),
    ("alice@agent.test", "alice", "",
     {"to": ["alice@agent.test"], "cc": []}, {}, "alices mailbox"),
    ("alice@agent.test", "alice", "",
     {"to": ["alice@agent.test"], "cc": []}, {"to": "Alice Zhang <alice@agent.test>"},
     "ping @Alice"),
    ("", "alice", "", {"to": ["alice@agent.test"], "cc": []}, {}, "@alice"),
    ("ql-biopharm.myco@aimail.token.tm", "ql-biopharm", "myco",
     {"to": ["support.ql-biopharm.myco@aimail.token.tm"], "cc": []}, {}, "hi"),
]


def main() -> int:
    cases = []

    for email, system_name in PERSONA_CASES:
        persona, profile, sys_name = aimail_base.parse_aimail_persona(email, system_name)
        cases.append(
            {
                "kind": "persona",
                "email": email,
                "system_name": system_name,
                "expected": {"persona": persona, "profile": profile, "sys_name": sys_name},
            }
        )

    for payload in RECIPIENTS_CASES:
        cases.append(
            {
                "kind": "recipients_text",
                "payload": payload,
                "expected": aimail_base._recipients_text(dict(payload)),
            }
        )

    for text, ctx in TEMPLATE_CASES:
        cases.append(
            {
                "kind": "fill_template",
                "text": text,
                "ctx": ctx,
                "expected": aimail_base.fill_template(text, dict(ctx)),
            }
        )

    for payload in CTX_CASES:
        ctx = aimail_base.build_ctx(dict(payload), {}, None)
        # The three host-injected values are `""` when no provider is installed — that fallback is
        # the part the kernel has to reproduce; the injected values themselves stay on the host.
        cases.append(
            {
                "kind": "build_ctx",
                "payload": payload,
                "expected": {key: str(value) for key, value in ctx.items()},
            }
        )

    for header in HEADER_CASES:
        cases.append(
            {
                "kind": "header_addrs",
                "header": header,
                "expected": [list(item) for item in aimail_base.header_addrs(header)],
            }
        )

    for email, system_name in BASE_EMAIL_CASES:
        cases.append(
            {
                "kind": "base_email",
                "email": email,
                "system_name": system_name,
                "expected": aimail_base.base_email(email, system_name),
            }
        )

    for me, profile, system_name, payload, headers, body in AIMED_CASES:
        block = aimail_base.recipients_block(dict(payload), dict(headers))
        cases.append(
            {
                "kind": "aimed",
                "me": me,
                "profile": profile,
                "system_name": system_name,
                "payload": payload,
                "headers": headers,
                "body": body,
                "expected": aimail_base.aimed_facts(me, profile, system_name, block, dict(headers), body),
            }
        )

    document = {
        "why": (
            "S5: the enrichment pipeline decides what the model is told about a mail (persona, "
            "recipients, template fields, ctx). The expectations here were produced by the shipped "
            "Python (`parse_aimail_persona`, `_recipients_text`, `fill_template`, `build_ctx`) before "
            "the port, so a drift is one failing case with a name rather than a behaviour change "
            "nobody notices. The three host-injected ctx values (SOUL/skills/toolset) are pinned at "
            "their un-injected fallback: the values themselves stay on the host (inventory §2.1)."
        ),
        "generated_by": "python/aimail/aimail_base.py::{parse_aimail_persona,_recipients_text,fill_template,build_ctx,header_addrs,base_email,aimed_facts}",
        "cases": cases,
    }
    OUT.write_text(json.dumps(document, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    print(f"wrote {OUT.relative_to(REPO)} with {len(cases)} case(s)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
