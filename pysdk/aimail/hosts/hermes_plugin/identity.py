# -*- coding: utf-8 -*-
"""Host-instance-scoped Host identity + profile-scoped workspace for the Hermes plugin.

One Hermes gateway instance is one **Host**. Its Host home is the gateway's own root (the
historical ``machine_home`` name means that root, not the OS machine): independent gateways
started under different roots derive different HostIDs. All profiles served by one gateway share
that HostID and the current HostDID (``agent_system_id``), so multiplexing keeps one aggregate
stream per gateway instead of fragmenting it per profile. The *workspace* is still the profile
home: ``workspace_path`` in a binding is that directory, and lifecycle ownership requires the
caller's current workspace to match it. That per-workspace check (plus the strict per-address
binding) is what isolates profiles in a multiplexed Host.

The resolver is installed from the gateway root so every later call inside this process agrees,
even if a host code path asks without passing the context.

Resolution order is deliberate: the plugin context first (the host's own answer),
environment second (single-profile launches and fixtures), OS home last.
"""
from __future__ import annotations

import os
from typing import Any, Optional

from aimail.com.aimail_contract import BINDING_FILE as _BINDING_FILE
from aimail.com import agent_system_id as _asid

#: Env fallbacks. Called only when the plugin context cannot answer.
ENV_PROFILE_HOME = ("HERMES_PROFILE_DIR", "HERMES_HOME")


def _ctx_manager_home(ctx: Any) -> str:
    """The plugin manager's immutable home (the CALLING profile), if the host exposes it.

    Read defensively: a host upgrade that renames this private seam must degrade to the
    env/home fallbacks instead of breaking plugin load.
    """
    manager = getattr(ctx, "_manager", None)
    home = getattr(manager, "home_path", None)
    return str(home or "").strip()


def resolve_agent_home(ctx: Any = None, explicit: str = "") -> str:
    """Profile home for this plugin instance, in host-first order."""
    for candidate in (explicit, _ctx_manager_home(ctx)):
        if candidate:
            return candidate
    for name in ENV_PROFILE_HOME:
        value = str(os.environ.get(name) or "").strip()
        if value:
            return value
    return os.path.expanduser("~")


def machine_home(ctx: Any = None) -> str:
    """The gateway-instance home (historical name) — stable across every profile.

    Hermes lays a named profile at ``<root>/profiles/<name>`` (``hermes_cli.profiles.get_profile_dir``),
    so the root is the application home for "one Host/agent system per gateway". It is not an
    OS-machine identifier: a second gateway under another root gets its own Host. A per-profile id
    made each profile its own agent system, which is what forced one stream per profile (see
    docs/qa/HERMES-MULTIPLEX-INVESTIGATION-2026-11-29.md).

    Order: explicit override (fixtures/tests) → host API → the profile home (single-profile installs,
    where the two coincide anyway).
    """
    explicit = str(os.environ.get("AIMAIL_MACHINE_HOME") or "").strip()
    if explicit:
        return explicit
    try:
        from hermes_constants import get_default_hermes_root  # type: ignore

        root = str(get_default_hermes_root() or "").strip()
        if root:
            return root
    except Exception:  # noqa: BLE001 — a host without the seam still works (single profile)
        pass
    return resolve_agent_home(ctx)


def owner_gateway_config(ctx: Any = None) -> dict:
    """``gateway:`` of the OWNER (default) profile's config — where routing lives.

    ``multiplex_profiles`` and ``profile_routes`` are owner keys (hermes_cli/profile_channels.py); a
    secondary profile's config does not carry them. Read defensively: a missing/odd file means "no
    multiplex, no routes", never an exception on the delivery path.
    """
    path = os.path.join(machine_home(ctx), "config.yaml")
    try:
        try:
            import yaml  # type: ignore
        except ImportError:  # the host vendors its own: hermes_cli/config.py does `import hermes_yaml as yaml`
            import hermes_yaml as yaml  # type: ignore
        with open(path, encoding="utf-8") as fh:
            doc = yaml.safe_load(fh) or {}
    except Exception:  # noqa: BLE001
        return {}
    if not isinstance(doc, dict):
        return {}
    gw = doc.get("gateway")
    if isinstance(gw, dict):
        return gw
    # Tolerate a flat config (older/hand-written): the keys at the top level.
    return {k: v for k, v in doc.items()
            if k in ("multiplex_profiles", "profile_routes", "auto_multiplex_migration")}


def multiplexed(ctx: Any = None) -> bool:
    """True when this gateway serves several profiles (one stream, routed per event)."""
    return bool(owner_gateway_config(ctx).get("multiplex_profiles"))


def route_profile(address: str, ctx: Any = None) -> str:
    """Which PROFILE executes this address's mail (``gateway.profile_routes``).

    The gateway routes inbound events by user_id/chat_id/thread_id (§ docs above); the mailbox address
    is what we put in ``user_id``, so an address-keyed route is exactly "this mailbox lives in that
    workspace". No match ⇒ ``default``.
    """
    addr = str(address or "").strip().lower()
    if not addr:
        return "default"
    routes = owner_gateway_config(ctx).get("profile_routes") or []
    best, best_spec = "default", -1
    for r in routes if isinstance(routes, list) else []:
        if not isinstance(r, dict) or r.get("enabled") is False:
            continue
        platform = str(r.get("platform") or "").strip().lower()
        if platform and platform != "aimail":
            continue
        uid = str(r.get("user_id") or "").strip().lower()
        if not uid or uid != addr:
            continue
        # Only address-keyed routes are meaningful here (specificity 16); a broader chat/thread rule
        # says nothing about which workspace owns the mailbox.
        if 16 > best_spec:
            best, best_spec = str(r.get("profile") or "default").strip() or "default", 16
    return best


def profile_home(name: str, ctx: Any = None) -> str:
    """Home of a profile name — the workspace (= anchor) its turns run in."""
    prof = str(name or "").strip()
    if not prof or prof == "default":
        return machine_home(ctx)
    try:
        from hermes_cli.profiles import get_profile_dir  # type: ignore

        return str(get_profile_dir(prof))
    except Exception:  # noqa: BLE001 — the documented layout, when the host API is unavailable
        return os.path.join(machine_home(ctx), "profiles", prof)


def agent_system_id(ctx: Any = None, explicit_home: str = "") -> str:
    """AgentSystemId of THIS machine (contract §5) — one id per gateway, not per profile.

    ``explicit_home`` is accepted for callers that still pass a profile home; it is ignored on purpose:
    deriving from a profile would give every profile its own agent system and its own stream, which the
    multiplexed gateway does not need (routes re-home events instead).
    """
    home = machine_home(ctx)
    # Install the resolver so every later call inside this process agrees, even if a
    # host code path asks without passing the context.
    _asid.set_agent_home_resolver(lambda: home)
    return _asid.get_agent_system_id(home)


def host_id(ctx: Any = None, explicit_home: str = "") -> str:
    """Stable HostID for this Hermes gateway instance's home."""
    return _asid.get_host_id(machine_home(ctx))


def workspace_path(ctx: Any = None, explicit_home: str = "") -> str:
    """The space a binding routes into — the profile home (contract §11.2)."""
    return resolve_agent_home(ctx, explicit_home)


def profile_name(ctx: Any = None) -> str:
    """Best-effort profile label for logs only (never a routing key)."""
    name = str(getattr(ctx, "profile_name", "") or "").strip()
    if name:
        return name
    return os.path.basename(resolve_agent_home(ctx)) or "default"


def plugin_id(ctx: Any = None) -> str:
    """The host's plugin identity (used in audit lines, never for authorization)."""
    return str(getattr(ctx, "plugin_id", "") or "aimail").strip() or "aimail"


def get_config(ctx: Any, key: str, default: Optional[Any] = None) -> Any:
    """Read a plugin setting through the host, never from ``os.environ``.

    Under multiplexing ``os.environ`` belongs to the launch profile, so a raw read would
    hand profile A's setting to profile B (R3 in the refactor plan).
    """
    getter = getattr(ctx, "get_config", None)
    if callable(getter):
        try:
            value = getter(key, default)
            if value is not None:
                return value
        except Exception:  # noqa: BLE001 — a broken config read must not break loading
            pass
    return default

def current_profile_home() -> str:
    """The profile home of the RUNNING turn (context-local), not of this process.

    The multiplexed gateway serves every profile from one process and enters a profile scope per
    turn (`_profile_runtime_scope`), publishing the home through a contextvar
    (`hermes_constants.get_hermes_home_override`). Reading it here is what lets one plugin instance
    resolve "my address" for whichever workspace is executing.
    """
    try:
        from hermes_constants import get_hermes_home_override  # type: ignore

        override = str(get_hermes_home_override() or "").strip()
        if override:
            return override
    except Exception:  # noqa: BLE001
        pass
    return resolve_agent_home()


def current_profile_name() -> str:
    """Name of the running profile (``default`` when the home is the machine root)."""
    home = os.path.normpath(current_profile_home())
    root = os.path.normpath(machine_home())
    if home == root:
        return "default"
    marker = os.path.join(root, "profiles") + os.sep
    if home.startswith(marker):
        return os.path.basename(home)
    # Anything else is not a served profile (an OS home in a fixture, a stale env) — treat it as the
    # default profile rather than inventing a name from a directory we do not control.
    return "default"


def binding_for_profile(profile: str) -> Optional[dict]:
    """The binding this profile owns by ROUTE — the address a turn in it may send as.

    With one agent system (B) the bindings live in the shared AIMAIL_HOME while a turn runs in a
    profile's own scope, where no pointer exists. ``gateway.profile_routes`` names the owner, so the
    binding whose route target is this profile is exactly "my address".
    """
    import glob
    import json

    from aimail.com.aimail_base import aimail_home  # type: ignore

    want = str(profile or "default").strip() or "default"
    matches: list = []
    for path in sorted(glob.glob(str(aimail_home() / "systems" / "*" / "*" / _BINDING_FILE))):
        try:
            with open(path, encoding="utf-8") as fh:
                cfg = json.load(fh)
        except Exception:  # noqa: BLE001
            continue
        if not isinstance(cfg, dict) or not cfg.get("email"):
            continue
        if route_profile(str(cfg["email"])) == want:
            matches.append(cfg)
    # A profile that owns more than one routed address has no single "my address": refuse to
    # pick the first by directory order (that is the cross-mailbox defect H-08 describes).
    if len(matches) != 1:
        return None
    cfg = matches[0]
    cfg.setdefault("_config_path", "")
    return cfg


def config_for_email_and_system(email: str, system_id: str) -> Optional[dict]:
    """Exact binding lookup by (email, system_id) — never a sorted first match.

    A pointer names both facts; the binding must agree on both. The lookup is pinned to the
    system directory the pointer named, so another system's same-named agent cannot be picked.
    """
    from aimail.com import aimail_base as _base  # type: ignore

    want_email = str(email or "").strip().lower()
    want_sid = str(system_id or "").strip()
    if not _base._is_safe_email(want_email) or not _base._is_safe_system_id(want_sid):
        return None
    # Explicit (email, system_id) lookup first — the pointer names both facts; a binding whose
    # agent_id is the full address must match without scanning/sorting.
    cfg = _base.load_agent_config(want_email, want_sid)
    if isinstance(cfg, dict) and str(cfg.get("email") or "").strip().lower() == want_email:
        return cfg
    for cfg in _base.iter_agentmail_configs(want_sid):
        if str(cfg.get("email") or "").strip().lower() == want_email:
            return cfg
    # Compatibility with bindings whose agent_id is the address local part: the kernel matches
    # by agent_id, so the parameters are (agent_id, system_id) — the exact email check above
    # remains the authority, this only tolerates an old `agent_id` spelling.
    local = want_email.split("@", 1)[0]
    cfg = _base.load_agent_config(local, want_sid)
    if isinstance(cfg, dict) and str(cfg.get("email") or "").strip().lower() == want_email:
        return cfg
    return None


def mail_dir_for(address: str) -> Any:
    """Per-address mail leaf (where the thread/anchor records live), keyed by the ADDRESS.

    ``aimail_log_path`` resolves the system id again, and a routed turn can resolve it differently from
    the transport profile's turn — the anchor record would then land in a different directory, the
    previous edge would look absent, and the move would silently look like a brand-new thread
    (measured 2026-11-29: `moved: false`). The binding's own directory is the stable answer.
    """
    import glob

    from aimail.com.aimail_base import (aimail_home, aimail_log_path,
                                        _is_safe_email, _clean_agent_dir_name)  # type: ignore

    if not _is_safe_email(address):
        return aimail_log_path("").parent / "mail"

    cleaned = _clean_agent_dir_name(str(address or ""))
    if cleaned:
        for path in sorted(glob.glob(str(aimail_home() / "systems" / "*" / cleaned / _BINDING_FILE))):
            return os.path.join(os.path.dirname(path), "mail")
            return os.path.join(os.path.dirname(path), "mail")
    return aimail_log_path(address).parent / "mail"

def config_for_address(address: str) -> Optional[dict]:
    """The binding of ONE address (exact match), independent of routing and of the running profile.

    The reply path names the mailbox it answers, so nothing has to be inferred: this is the config
    ``send_mail`` must use, even though the call does not run inside a profile scope.
    """
    import glob
    import json

    from aimail.com.aimail_base import aimail_home, _is_safe_email  # type: ignore

    want = str(address or "").strip().lower()
    if not want or not _is_safe_email(want):
        return None
    for path in sorted(glob.glob(str(aimail_home() / "systems" / "*" / "*" / _BINDING_FILE))):
        try:
            with open(path, encoding="utf-8") as fh:
                cfg = json.load(fh)
        except Exception:  # noqa: BLE001
            continue
        if isinstance(cfg, dict) and str(cfg.get("email") or "").lower() == want:
            return cfg
    return None
