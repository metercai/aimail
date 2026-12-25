"""agent-level runtime helpers — scenario 1 (address-code mailbox, no CLI).

The prompt-driven path ("activate my AIMail mailbox …") needs three things the
host must not hand-roll: the agent-level toolset, the skill file, and the pull
loop that feeds the host's inbound processing. They live here so every Python
host calls the same, tested code.

Board tools are included: an address-code mailbox can be a board MEMBER — the
invite mail carries its token and the inbound chain stores it (board_creds.json).
Creating a board is not an agent-level action (the address-code product grants
no boards).
"""
from __future__ import annotations

import json
from pathlib import Path
from typing import Any, Callable, Optional

from ..com import _resources_release
from ..com import aimail_base as base
from ..com import aimail_contract as contract
from .aimail_mcp_server import HANDLERS, TOOLS
from ..com import host_identity as _asid
from ..com import system_pull as _system_pull

#: Tools that are meaningful for an agent-level mailbox (board = member scope).
AGENT_TOOL_NAMES = (
    "aimail_address",
    "send_mail",
    "manage_contacts",
    "contact_profile",
    "set_contact_profile",
    "email_summary",
    "set_email_summary",
    "search_mail",
    # board tools: usable as a board MEMBER — the invite mail carries the token
    # and the inbound chain stores it (board_creds.json). Creating a board is
    # not an agent-level action: the address-code product grants 0 boards.
    "board_status",
    "board_task_list",
    "board_task_show",
    "board_members",
    "board_roles",
    "board_heartbeat",
)


def agent_toolset() -> list:
    """The agent-level toolset: [{name, description, inputSchema, handler}].

    Ready to register with the host as-is: same shape as the MCP ``tools/list``
    entries plus the callable under ``handler`` (mirrors the TS MailToolDef,
    where the handler is a field of the tool).
    """
    names = set(AGENT_TOOL_NAMES)
    out = []
    for tool in TOOLS:
        name = str(tool.get("name") or "")
        if name not in names:
            continue
        handler = HANDLERS.get(name)
        if handler is None:
            continue
        out.append({**tool, "handler": handler})
    return out


def _skill_source() -> Path:
    """Shipped skill file (wheel: <pkg>/resources; repo checkout: root resources)."""
    return Path(_resources_release.resources_root()) / "skills" / "email" / "SKILL.md"


def install_agent_skill(skills_dir: str, subdir: str = "") -> dict:
    """Copy the shipped skill into ``<skills_dir>/<skill name>/SKILL.md``.

    Idempotent: rewrites only when the content differs (user edits are kept
    out of it — the file is a package artifact, not a user config).
    Returns ``{path, installed}``.
    """
    sub = subdir or contract.AGENT_SKILL_NAME
    src = _skill_source()
    text = src.read_text(encoding="utf-8")
    dest = Path(skills_dir).expanduser() / sub / "SKILL.md"
    same = False
    try:
        same = dest.read_text(encoding="utf-8") == text
    except OSError:
        same = False
    if not same:
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(text, encoding="utf-8")
    return {"path": str(dest), "installed": not same}


def start_agent_level(skills_dir: str = "", on_email: Optional[Callable] = None,
                      on_agent: Optional[Callable] = None,
                      env: Optional[dict] = None, log: Optional[Callable] = None,
                      system_id: str = "", **pull_opts: Any) -> dict:
    """Start the agent-level runtime: skill (optional) + toolset + pull loop.

    - ``skills_dir``: when given, install the shipped skill there first.
    - ``on_agent(enriched, cfg, mail)``: your agent turn. Used by the default
      inbound chain: the kernel preprocesses and routes; this hands the payload to ``on_agent``
      and hands the enriched payload to you; ping/pong frames never reach it.
    - ``on_email(cfg, mail)``: raw-delivery escape hatch (no preprocessing).
    - **Hot-add**: zero bindings is the normal pre-activation state; the binding is picked up the
      moment it is persisted (no restart, ``handles`` grows in place).
    - One mailbox per process: the default chain adopts the first binding's
      context (agent-level = one address per agent).

    Returns ``{handles, tools, skill, stop}``.
    """
    skill = install_agent_skill(skills_dir) if skills_dir else None
    bindings = [c for c in base.iter_agentmail_configs(system_id)
                if base.is_agent_scope_binding(c)]
    if on_email is None and len(bindings) > 1:
        raise ValueError(
            "start_agent_level: %d agent-scope bindings in this process — "
            "the default inbound chain is single-mailbox; pass on_email "
            "to route per binding" % len(bindings))

    def _adopt(cfg: dict) -> None:
        email = str(cfg.get("email") or "")
        base.set_agent_context(email.split("@")[0],
                              str(cfg.get("system_id") or ""))

    deliver = on_email
    if deliver is None:
        def _default_inbound(cfg, mail):
            # The kernel preprocessed the payload and consumed any control frame before this call:
            # there is nothing left to enrich here, and a ping/pong never reaches a host.
            payload = mail.get("body") or {}
            if on_agent is not None:
                return on_agent(payload, cfg, mail)
            return payload
        deliver = _default_inbound

    handles: list = []
    # ONE entry, like the TS runtime: one stream per (HostDID, Gateway), never per binding
    # (the per-address surface answers 410 since 2026-11-26; two loops over one group mis-route mail).
    asid = _asid.get_host_did("")
    # Addresses the current group covers. The handle's own label is `agent:<asid>` (one stream serves
    # many addresses), so idempotency cannot be read off the handle: it is kept here.
    armed_emails: set = set()

    def _reconcile(extra: Optional[dict] = None) -> None:
        # Only the groups whose bindings disappeared are stopped; an unchanged group keeps its live
        # stream (closing it is an abrupt close on the gateway, handoff §12.7). The supervisor is
        # idempotent per (HostDID, Gateway), so this is also how a hot-add reaches one stream.
        new_handles = (_system_pull.start_reconcile(
            host_did=asid, on_email=deliver, log=log,
            client_for=pull_opts.get("client_for"), env=env, system_id=system_id or "",
        ) if asid else [])
        _system_pull.stop_removed(handles, new_handles)
        handles[:] = new_handles
        armed_emails.clear()
        for _c in list(bindings) + ([extra] if extra else []):
            _e = str(_c.get("email") or "").lower()
            if _e:
                armed_emails.add(_e)
        if not handles:
            # ONE entry, no second shape: a profile without an HostDID has no pull surface left
            # (the per-address one answers 410 and is gone), so say it instead of arming a loop that
            # cannot deliver.
            (log or (lambda _l: None))(
                "[aimail-pull] no agent-scope binding — polling not started "
                "(re-activate the address with an activation code)")

    def _start_for(cfg: dict) -> None:
        # Re-arm the group on any binding change (the entry groups; the host does not enumerate).
        # Idempotent: one activation can be reported twice, and a second arm would open a second stream.
        if not base.is_agent_scope_binding(cfg):
            return
        if str(cfg.get("email") or "").lower() in armed_emails:
            return  # already covered by the armed group (one activation can be reported twice)
        _reconcile(cfg)

    _reconcile()
    if len(bindings) == 1:
        _adopt(bindings[0])  # context even when polling is disabled for it

    def _on_binding_created(cfg: dict) -> None:
        if not base.is_agent_scope_binding(cfg):
            return
        _start_for(cfg)
        if log is not None:
            log("[aimail-pull] %s: bound after activation — streams re-armed "
                "without a reload" % cfg.get("email"))

    base.register_binding_created_hook(_on_binding_created)

    def stop() -> None:
        base.unregister_binding_created_hook(_on_binding_created)
        _system_pull.stop_all(handles)
        handles.clear()

    return {"handles": handles, "tools": agent_toolset(), "skill": skill,
            "stop": stop}


# ═══════════════════════════════════════════════════════════════
# Bootstrap command line —— shell only does "install SDK / install skill / report registration surface", activation still happens inside the agent
#
#   pip install agent-aimail
#   aimail-agent setup --skills-dir <skills dir>
#
# This command does not change any semantics other than state: it installs skill, prints toolset (tool names) and registration method
# (MCP or in-process agent_toolset). After host registers and reloads, agent should see
# activate_address_code, then the agent itself calls the tool to complete activation —— do not run activation on behalf in the shell.
# TypeScript environment has no CLI: tool surface is `agentTools()`, see docs/aimail-host-sse-contract-v2.md.
# ═══════════════════════════════════════════════════════════════


def _cmd_setup(args) -> int:
    skill = install_agent_skill(args.skills_dir) if args.skills_dir else None
    names = [t["name"] for t in agent_toolset()]
    out = {
        "skill": skill,
        "toolset": names,
        "register": {
            "mcp": "python -m aimail_mcp_server",
            "in_process": "from aimail_agent import agent_toolset",
        },
        "activate_tool_visible": "aimail_address" in names,
        "next": "register this toolset in the host, reload the agent, then call "
                "aimail_address (action=bind) from inside the agent",
    }
    print(json.dumps(out, ensure_ascii=False, indent=2))
    return 0 if out["activate_tool_visible"] else 1


def _cmd_host_init(args) -> int:
    """Explicit provisioning: initialize one Host in an existing host profile home."""
    if getattr(args, "if_missing", False):
        # The Host state lives in did-sdk's Host store, not under the retired .aimail-host path.
        # Opening it is the authoritative "already initialized" probe: this CLI runs before the
        # host process starts, so it never contends with a live Host main.
        try:
            identity = _asid.open_host_identity(str(args.host_home))
            print(json.dumps({
                "initialized": False, "reason": "existing",
                "host_identity": identity,
            }, ensure_ascii=False))
            return 0
        except Exception:  # noqa: BLE001 — missing/corrupt falls through to the explicit init
            pass
    try:
        identity = _asid.initialize_host_identity(
            str(args.host_home), getattr(args, "trust_roots_file", None) or None)
    except Exception as error:  # noqa: BLE001 — a failed bootstrap is a CLI verdict
        print(json.dumps({"initialized": False, "error": str(error)}, ensure_ascii=False, indent=2))
        return 1
    print(json.dumps({"initialized": True, "host_identity": identity}, ensure_ascii=False, indent=2))
    return 0


def main(argv=None) -> int:
    import argparse
    import os

    ap = argparse.ArgumentParser(
        prog="aimail-agent",
        description="Install the agent-level AIMail toolset+skill into a host "
                    "(the activation itself runs inside the agent).")
    ap.add_argument("--home", default="", help="AIMAIL_HOME override (default: ~/.aimail)")
    sub = ap.add_subparsers(dest="cmd", required=True)
    s = sub.add_parser("setup", help="install the skill and print the toolset to register")
    s.add_argument("--skills-dir", default="",
                   help="also install the skill here (<dir>/<skill name>/SKILL.md)")
    s.set_defaults(fn=_cmd_setup)
    s = sub.add_parser(
        "host-init",
        help="explicitly initialize the Host identity in an existing host profile home",
    )
    s.add_argument(
        "--host-home",
        required=True,
        help="the host adapter profile home (the same directory normal startup opens)",
    )
    s.add_argument("--if-missing", action="store_true",
                   help="succeed without touching an already-initialized host home")
    s.add_argument("--trust-roots-file", default="",
                   help="JSON array of did:key AnchorProof roots for first Host provisioning")
    s.set_defaults(fn=_cmd_host_init)

    args = ap.parse_args(argv)
    if args.home:
        os.environ["AIMAIL_HOME"] = args.home
    return args.fn(args)


if __name__ == "__main__":
    raise SystemExit(main())
