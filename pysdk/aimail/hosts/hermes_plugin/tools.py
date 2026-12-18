# -*- coding: utf-8 -*-
"""Tool registration for the Hermes plugin (contract §14).

The tool surface is the shared JSON spec (``pysdk/aimail/tool-spec.json`` via
``aimail_agent.agent_toolset()``) — never a second hand-written list, so the MCP surface,
the hermes schemas and this registry cannot drift.

Host call convention: Hermes dispatches ``handler(**arguments)``. The shared handlers take
one ``dict`` (they are the same functions the MCP server exposes), so this module adapts
the two shapes in one place instead of forking the implementations.
"""
from __future__ import annotations

import inspect
import json
from typing import Any, Callable, Dict, List, Optional

#: The toolset name comes from the contract constant — a literal here would be a second
#: source of truth for a name the host looks up by string.
def _toolset_name() -> str:
    from aimail.com import aimail_contract as _contract

    return str(getattr(_contract, "AGENT_TOOLSET_NAME", "") or "")


def _emit(result: Any) -> Any:
    """Return what the host accepts: a JSON string (measured: dicts are rejected).

    Hermes answers a plugin tool whose handler returns a plain dict with
    ``tool_result_contract / unsupported result type: dict``. The shared handlers all
    return dicts (MCP shape), so the projection to text happens here — one place, every
    tool, and the model still sees the same JSON it would over MCP.
    """
    if isinstance(result, str):
        return result
    try:
        return json.dumps(result, ensure_ascii=False, default=str)
    except Exception:  # noqa: BLE001 — never lose the call over serialization
        return str(result)


def _adapt(handler: Callable[..., Any], tool_name: str = "") -> Callable[..., Any]:
    """Bridge the host call convention to the shared ``handler(args_dict)`` shape.

    Measured 2026-11-23: Hermes dispatches a plugin tool as ``handler(args_dict)``
    POSITIONALLY (a keyword-only wrapper raised "takes 0 positional arguments but 1 was
    given" and every tool call failed). Accept both shapes — one positional mapping, a
    single ``args``/``arguments``/``input`` keyword, or plain keywords — so the same
    registration works on hosts that pass either way.
    """

    def _payload(args: tuple, kwargs: dict) -> dict:
        if len(args) == 1 and isinstance(args[0], dict) and not kwargs:
            return dict(args[0])
        if not args and len(kwargs) == 1:
            key = next(iter(kwargs))
            if key in ("args", "arguments", "input") and isinstance(kwargs[key], dict):
                return dict(kwargs[key])
        if args:
            return args[0] if isinstance(args[0], dict) else {"args": list(args)}
        return dict(kwargs)

    def call(*args: Any, **kwargs: Any) -> Any:
        from aimail.com import aimail_base as _base

        payload = _payload(args, kwargs)
        # Per-call host identity: the installed per-turn resolver answers "which profile is
        # executing right now". We call it directly (not _load_profile_config) so a process-wide
        # loader can never shadow the resolver. No identity ⇒ fail closed.
        resolver = _base.get_config_resolver()
        cfg = None
        if resolver is not None:
            try:
                cfg = resolver()
            except Exception:  # noqa: BLE001 — resolution failure is "no identity"
                cfg = None
        if not cfg:
            action = str(payload.get("action") or "").strip().lower()
            # Binding a brand-new address is the one lifecycle step that has no binding yet; its
            # host identity (profile directory) comes from the binding-context provider, not cfg.
            if tool_name == "aimail_address" and action in ("", "bind"):
                return _emit(handler(payload))
            return _emit({"ok": False, "error": "aimail identity unresolved for this profile"})
        with _base.config_scope(cfg):
            return _emit(handler(payload))

    call.__name__ = getattr(handler, "__name__", "aimail_tool")
    call.__doc__ = getattr(handler, "__doc__", None)
    return call


def tool_specs() -> List[Dict[str, Any]]:
    """Normalised specs for the host: ``{name, description, schema, handler}``."""
    from aimail.tools import aimail_agent as _agent

    out: List[Dict[str, Any]] = []
    for tool in _agent.agent_toolset():
        name = str(tool.get("name") or "")
        handler = tool.get("handler")
        if not name or not callable(handler):
            continue
        schema = tool.get("inputSchema") or tool.get("schema") or {"type": "object"}
        out.append({
            "name": name,
            "description": str(tool.get("description") or ""),
            "schema": {"name": name, "description": str(tool.get("description") or ""),
                       "parameters": schema},
            "handler": _adapt(handler, name),
            "is_async": inspect.iscoroutinefunction(handler),
        })
    return out


def register_tools(ctx: Any, *, toolset: Optional[str] = None,
                   log: Optional[Callable[[str], None]] = None) -> List[str]:
    """Register every shared tool through the host's public API. Returns the names."""
    log = log or (lambda line: None)
    group = toolset or _toolset_name()
    registered: List[str] = []
    for spec in tool_specs():
        try:
            register = getattr(ctx, "register_tool", None)
            if register is not None:
                register(name=spec["name"], toolset=group, schema=spec["schema"],
                         handler=spec["handler"], description=spec["description"],
                         is_async=spec["is_async"])
            else:
                from tools.registry import registry  # hermes' global tool registry
                registry.register(name=spec["name"], toolset=group, schema=spec["schema"],
                                  handler=spec["handler"], description=spec["description"],
                                  is_async=spec["is_async"])
            registered.append(spec["name"])
        except Exception as e:  # noqa: BLE001 — one tool must not stop the rest
            log("[aimail-hermes] tool %s not registered: %s: %s"
                % (spec["name"], type(e).__name__, e))
    log("[aimail-hermes] mail tools: %d (toolset=%s)" % (len(registered), group))
    return registered
