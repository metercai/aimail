"""aimail_base — Runtime: templates, hooks, profile, config, pull settings."""
from __future__ import annotations
import contextlib
import contextvars
import json
import logging
import os
import re
import hashlib
from pathlib import Path
from typing import Optional
from .aimail_contract import POINTER_FILE, BINDING_FILE

# The kernel, through the one module that is allowed to import it (rule F5). Two import shapes because
# this module is used both as `aimail.aimail_base` and, in a source checkout, as plain `aimail_base`
# with `pysdk/aimail` on sys.path — the tests do the latter.
try:  # package context
    from . import _ffi as _ffi
except ImportError:  # checkout context: `pysdk/aimail` is on sys.path
    from ._ffi import _ffi as _ffi


logger = logging.getLogger(__name__)
_TOOLSET = "agentmail"


# ── persona capability switches (shared across agent systems, set by capability when integrating new systems) ────
# True  = supports persona: derived address {role}.{profile}@{domain} preserved + config validation +
#         LLM session pre persona switch (Hermes full capabilities, default value)
# False = does not support persona: role = independent agent, recipient address normalized to base address
#         (OpenClaw etc.: aimail_base imported then set to False by system layer)
# Processing logic framework is consistent; differences are driven only by this switch——read internally by preprocess.
PERSONA_SUPPORTED = True



# ═══════════════════════════════════════════════════════════════
# a2a_board helpers — template filling, role/context utilities
# ═══════════════════════════════════════════════════════════════


def fill_template(text: str, ctx: dict) -> str:
    """Replace {{KEY}} placeholders with values from ctx (keys uppercase)."""
    for key, val in ctx.items():
        text = text.replace("{{" + key + "}}", str(val))
    return text


def _read_role_file(name: str, *, allow_common: bool = False) -> str:
    """Read a2a_board role file — address-level first, then system-level.

    Role names are case-insensitive: the filename is always lowercased
    before lookup, so callers may pass any casing.

    Priority:
    1. ~/.aimail/systems/{sid}/{addr}/role_prompt/{name}.md  (address override)
    2. ~/.aimail/systems/{sid}/board/role_prompt/{name}.md   (system-level)
    3. common.md fallback (system-level dir) — **board channel only**
       (``allow_common=True``, ruling 2026-10-25: the a2a board keeps its
       generic role template when the named role is missing)

    When the named file is missing and common.md is not allowed (channels
    whoami / Role_Calibrator / X-AIMail-Prompt / prompt_rules), logs an
    ERROR (missing name + searched paths) and returns "" — the caller then
    continues the chain without injecting (defect 2, 2026-10-25).
    """
    name = name.lower()
    cfg = _load_profile_config()
    sid = cfg.get("system_id", "default") if cfg else "default"
    addr = _clean_agent_dir_name(cfg.get("email", "")) if cfg and cfg.get("email") else ""
    sys_role_dir = _aimail_system_dir(sid) / "board" / "role_prompt"
    # 1) address-level override
    if addr:
        addr_role_dir = _aimail_system_dir(sid) / addr / "role_prompt"
        p = addr_role_dir / f"{name}.md"
        if p.exists():
            return p.read_text(encoding="utf-8")
    # 2) system-level exact match
    p = sys_role_dir / f"{name}.md"
    if p.exists():
        return p.read_text(encoding="utf-8")
    # 3) common.md — board channel only (ruling 2026-10-25)
    common = sys_role_dir / "common.md"
    if allow_common and common.exists():
        logger.info("[a2a_board] role '%s' not found, using common.md", name)
        return common.read_text(encoding="utf-8")
    searched = [sys_role_dir / f"{name}.md"]
    if addr:
        searched.insert(0, _aimail_system_dir(sid) / addr / "role_prompt" / f"{name}.md")
    if allow_common:
        searched.append(common)
    logger.error(
        "[aimail_gateway] role file missing: '%s' — searched: %s — no injection, chain continues",
        name,
        " | ".join(str(p) for p in searched),
    )
    return ""


# ═══════════════════════════════════════════════════════════
# prompt_rules: customizable relationship between recognition conditions ↔ role files (ruling 2026-09-23)
#   - fields: subject/body/sender/recipient; each field "contains" match (case-insensitive),
#     Multiple keywords within a field = OR, between fields = AND (ruling ①)
#   - name = {index}_{filename}, index 10..99 (ruling ②); actual loading depends on rule["file"]
#     (the owner writes it explicitly on persist; the read side does not derive it from the name)
#   - Storage: prompt_rules key in agentmail.json (only for this agent; ruling ④ key name)
# Single source of truth for prompt-rule validation and matching: every caller uses the functions here.
# ═══════════════════════════════════════════════════════════
PROMPT_RULE_NAME_RE = re.compile(r"^[1-9][0-9]_[a-z0-9_-]{1,64}$")


def prompt_rule_name_ok(name: str) -> bool:
    """name = {10..99 sequence}_{filename}; filename segment 1..64 chars (ruling ② validation)."""
    return bool(PROMPT_RULE_NAME_RE.fullmatch(name or ""))


def read_prompt_rules() -> list:
    """Read agent-level prompt_rules (agentmail.json injected via adapter layer config loader).

    Every item read passes a validity filter (bad items are discarded + WARN —— the delivery chain never fails due to bad rules),
    returns the rule table sorted by name alphabetically (= sequence numeric order, prefix fixed-width).
    """
    cfg = _load_profile_config()
    if not cfg:
        return []
    raw = cfg.get("prompt_rules")
    if raw is None:
        return []
    if not isinstance(raw, list):
        logger.warning("[aimail_gateway] prompt_rules is not a list — ignored")
        return []
    kept = []
    for r in raw:
        if not isinstance(r, dict):
            logger.warning("[aimail_gateway] prompt rule skipped (not an object): %r", r)
            continue
        name = str(r.get("name", ""))
        if not prompt_rule_name_ok(name):
            logger.warning("[aimail_gateway] prompt rule skipped (bad name: %r)", r.get("name"))
            continue
        if r.get("file") is None or not str(r.get("file")).strip():
            logger.warning("[aimail_gateway] prompt rule %s skipped (missing 'file')", name)
            continue
        if r.get("enabled") is False:
            continue
        if not _prompt_rule_has_any_field(r):
            logger.warning("[aimail_gateway] prompt rule %s skipped (no non-empty field)", name)
            continue
        kept.append(r)
    return sorted(kept, key=lambda r: str(r.get("name", "")))


def _prompt_rule_has_any_field(rule: dict) -> bool:
    for key in ("subject", "body", "sender", "recipient"):
        kws = rule.get(key)
        if kws is None:
            continue
        if isinstance(kws, str):
            kws = [kws]
        if isinstance(kws, list) and any(str(k).strip() for k in kws):
            return True
    return False


def prompt_rule_matches(rule: dict, subject: str, body: str,
                        sender: str, recipient: str) -> bool:
    """OR within a field / AND across fields (ruling ①). Absent fields do not participate; empty list = not given; bad type = no match."""
    hay = {
        "subject": (subject or "").lower(),
        "body": (body or "").lower(),
        "sender": (sender or "").lower(),
        "recipient": (recipient or "").lower(),
    }
    for key in ("subject", "body", "sender", "recipient"):
        if key not in rule:
            continue
        kws = rule[key]
        if isinstance(kws, str):
            kws = [kws]
        if not isinstance(kws, list):
            return False
        items = [str(k).strip().lower() for k in kws if str(k).strip()]
        if not items:
            continue
        if not any(kw in hay[key] for kw in items):
            return False
    return True


def _recipients_text(result: dict) -> str:
    rec = result.get("recipients") or {}
    if isinstance(rec, dict):
        parts = list(rec.get("to") or []) + list(rec.get("cc") or [])
        return " ".join(str(p) for p in parts)
    return str(rec)


def header_addrs(header_val: str) -> list:
    """Addresses out of one header value: ``[(name, email), …]``, emails lower-cased.

    The shipped rules, quirks included (a quoted ``"Doe, John" <j@x>`` splits at the comma, a part
    without ``@`` is dropped): the kernel port `aimail-preprocess::headers::addrs` reproduces exactly
    this, and `preprocess_enrich.json` pins both against each other.
    """
    import re as _re
    _name_re = _re.compile(r'^(.+?)\s*<')
    _email_re = _re.compile(r'<([^>]+)>')
    results = []
    for part in header_val.split(','):
        part = part.strip()
        if not part:
            continue
        m = _email_re.search(part)
        if m:
            email = m.group(1).strip().lower()
            nm = _name_re.match(part)
            name = nm.group(1).strip() if nm else email.split('@')[0]
        elif '@' in part:
            email = part.strip().lower()
            name = email.split('@')[0]
        else:
            continue
        results.append((name, email))
    return results


def base_email(email: str, system_name: str = "") -> str:
    """``support.alice@x`` → ``alice@x`` (persona stripped, shared system kept)."""
    _persona, profile, sys_name = parse_aimail_persona(email, system_name)
    domain = email.split('@', 1)[1] if '@' in email else ''
    if sys_name:
        return f"{profile}.{sys_name}@{domain}"
    return f"{profile}@{domain}"


def recipients_block(payload: dict, headers: dict) -> dict:
    """Steps 4–6: ``recipients`` in display form plus the bare lists and the ``sender`` line."""
    text = lambda key: str((headers or {}).get(key) or "").strip()  # noqa: E731
    to_named, cc_named, from_named = header_addrs(text("to")), header_addrs(text("cc")), header_addrs(text("from"))

    def to_list(v):
        if isinstance(v, list):
            return [s.strip() for s in v if s and str(s).strip()]
        if isinstance(v, str):
            return [s.strip() for s in v.split(',') if s.strip()]
        return []

    to_raw, cc_raw = to_list(payload.get("to")), to_list(payload.get("cc"))
    fmt = lambda n, e: f"{n} <{e}>" if n else e  # noqa: E731
    block = {
        "to": [fmt(n, e) for n, e in to_named] if to_named else to_raw,
        "cc": [fmt(n, e) for n, e in cc_named] if cc_named else cc_raw,
        "sender": fmt(*from_named[0]) if from_named else "",
        "to_bare": [e for _, e in to_named] if to_named else [a.lower() for a in to_raw],
        "cc_bare": [e for _, e in cc_named] if cc_named else [a.lower() for a in cc_raw],
    }
    return block


def aimed_facts(agent_email: str, profile: str, system_name: str, block: dict,
                headers: dict, body: str) -> dict:
    """Step 9: was this mail aimed at us (``direct_message``) and does the body name us (``mentioned``)."""
    if not agent_email:
        return {"direct_message": False, "mentioned": False}
    to_bare, cc_bare = block["to_bare"], block["cc_bare"]
    agent_base = base_email(agent_email.lower(), system_name)
    direct = len(to_bare) == 1 and not cc_bare and base_email(to_bare[0], system_name) == agent_base
    agent_local = agent_email.split('@')[0]
    targets = [agent_local] + ([profile] if profile else [])
    for key in ("to", "cc"):
        for name, email in header_addrs(str((headers or {}).get(key) or "").strip()):
            if name and base_email(email, system_name) == agent_base:
                targets.append(name)
                break
    body_lower = (body or "").lower()
    tokens = body_lower.split()
    mentioned = any(
        f"@{t.lower()}" in body_lower or t.lower() in tokens for t in targets if t)
    return {"direct_message": direct, "mentioned": mentioned}


def build_ctx(payload: dict, headers: dict, config: Optional[dict] = None) -> dict:
    """Build template context dict from available data.

    ``config`` is the current agent's loaded config (identity: email/agent_id/
    system_id) — the per-agent anchor the SOUL/skills/toolset providers resolve
    from. SOUL_MD_CONTENT / SKILLS_LIST / TOOLSET_LIST all reflect the host's
    actual state for this agent (host-injected; empty when the host injects
    nothing or the value cannot be determined).
    """
    return {
        "AGENTMAIL_ADDRESS": payload.get("my_aimail_addr", ""),
        "BOARD_ID": payload.get("board_id", ""),
        "BOARD_ROLE": payload.get("board_role", ""),
        "FROM_ROLE": payload.get("from_role", ""),
        "INQUIRY_SENDER": payload.get("from", ""),
        "INQUIRY_SUBJECT": payload.get("subject", ""),
        "SOUL_MD_CONTENT": _read_soul_md(config),
        "SKILLS_LIST": ", ".join(_read_skills(config)),
        "TOOLSET_LIST": _read_toolset(config),
    }


# ── Config helpers ──

def aimail_home() -> Path:
    """Canonical aimail home root (single source of truth).

    Resolves env AIMAIL_HOME to a home-root dir,
    falling back to ~/.aimail. All path constructors (three-layer convergence 2026-09-23:
    systems/{sid}/{addr}/agentmail.log, systems/{sid}/{addr}/mail,
    systems/{sid}/aimail_gateway.json) derive from this so the env var relocates the whole
    tree consistently on Python and TS sides (mirrors TS config.ts AIMAIL_HOME()).
    """
    env = os.environ.get("AIMAIL_HOME", "")
    return Path(env).expanduser() if env else Path.home() / ".aimail"


def _is_safe_system_id(value: Optional[str]) -> bool:
    """A path component safe to place under ``systems/`` (H-05, the kernel's one rule)."""
    return bool(_ffi.is_valid_system_id(str(value or "")))


def _is_safe_email(value: Optional[str]) -> bool:
    """An address safe to clean into a single path component and to identify a binding (H-05)."""
    return bool(_ffi.is_valid_email(str(value or "")))


def _is_safe_client_ref(value: Optional[str]) -> bool:
    """A client reference (``agent_system_id`` / ``X-Aimail-Client-Id``), the kernel's H-05 rule.

    Deliberately wider than ``system_id``: the optional ``did:key:`` prefix and host selector ids are
    valid references, while traversal, separators and whitespace are not.
    """
    return bool(_ffi.is_valid_client_ref(str(value or "")))


def _require_safe_system_id(value: str, *, kind: str = "system_id") -> str:
    v = str(value or "")
    if not _is_safe_system_id(v):
        raise ValueError("invalid %s: refusing an unsafe path component" % kind)
    return v


def _require_safe_email(value: str, *, kind: str = "email") -> str:
    v = str(value or "")
    if not _is_safe_email(v):
        raise ValueError("invalid %s: refusing an unsafe address" % kind)
    return v


def _assert_contained(base: Path, path: Path) -> Path:
    """Reject a path whose resolved form escapes *base* (``..``, absolute join, symlink).

    Returns the original path on success so callers keep the layout spelling they already use.
    """
    root = Path(base).resolve(strict=False)
    try:
        target = Path(path).resolve(strict=False)
    except Exception as exc:  # noqa: BLE001 — an unresolvable path is not safe to use
        raise ValueError("invalid path: cannot resolve under %s" % root) from exc
    if target != root and root not in target.parents:
        raise ValueError("path escapes AIMAIL_HOME: %s" % root)
    return path


def _aimail_system_dir(system_id: str = "") -> Path:
    """Return ~/.aimail/systems/{system_id}/ for config storage.
    
    When system_id is empty, returns ~/.aimail/systems/ itself."""
    base = aimail_home() / "systems"
    if not system_id:
        return base
    sid = _require_safe_system_id(system_id)
    return _assert_contained(aimail_home(), base / sid)


def _gateway_config_path(system_id: str = "") -> Path:
    """Return path to the gateway config file.

    When system_id is provided, returns system-specific path.
    When empty, returns the base ~/.aimail/systems/ level (caller should resolve system_id).

    Canonical name: aimail_gateway.json (2026-09-04, aligned with the gateway
    binary name)."""
    return _aimail_system_dir(system_id) / "aimail_gateway.json"


#: Compatibility name for the system gateway-config path (older callers/audit use this spelling).
_aimail_gateway_config_path = _gateway_config_path


#: Retired credential/endpoint fields that older `aimail_gateway.json` files may still carry.
#: They are ignored on load (and never returned to callers); current DID/binding data is kept.
_LEGACY_GATEWAY_CONFIG_FIELDS = frozenset({
    "admin_key",
    "api_key",
    "product_code",
    "system_key",
    "webhook_host",
    "webhook_url",
    "webhook_secret",
})


#: Environment override the native send path reads to verify recipient KeyEncryption attestations.
ATTESTATION_TRUST_ROOT_ENV = "AIMAIL_ATTESTATION_TRUST_ROOT"


def attestation_trust_root(cfg: Optional[dict] = None) -> str:
    """Pinned chain-owner attestation signer: active config first, then the environment.

    Returned as ``""`` when neither source has one; callers serialize the key anyway so it is
    never silently absent (the kernel then uses its compiled chain-owner default).
    """
    if cfg is None:
        cfg = _load_profile_config() or {}
    root = str((cfg or {}).get("attestation_trust_root") or "").strip()
    if root:
        return root
    return str(os.environ.get(ATTESTATION_TRUST_ROOT_ENV) or "").strip()


def sync_attestation_trust_root(cfg: Optional[dict] = None) -> str:
    """Mirror a config's trust root into the env the native send path reads.

    The kernel's send FFI reads ``AIMAIL_ATTESTATION_TRUST_ROOT``, then falls back to its compiled
    chain-owner root (the ServiceConfig carries the same value for pull/preprocess). Host
    startup/activation paths call this when a binding/config records the field; absent is fine.
    """
    root = ""
    if isinstance(cfg, dict):
        root = str(cfg.get("attestation_trust_root") or "").strip()
    else:
        root = attestation_trust_root()
    if root:
        os.environ[ATTESTATION_TRUST_ROOT_ENV] = root
    return root


def _load_gateway_config(system_id: str = "") -> Optional[dict]:
    """load gateway connection config

    Reads from (in priority order):
    1. Environment variables (AIMAIL_GATEWAY_URL + AIMAIL_DOMAIN/AIMAIL_MANAGER_ADDRESS)
    2. ~/.aimail/systems/{system_id}/aimail_gateway.json (direct, or via the platform adapter's profile-dir resolver -> .agentmail pointer)

    Availability is decided by the current connection facts only (a gateway URL / system config).
    Legacy credential fields in old files are stripped from the returned dict and never influence
    availability or authentication.

    Returns None when nothing is resolvable (unknown system_id and no pointer, or
    an unusable config file) — callers degrade instead of aborting: inbound mail
    is still delivered, only gateway-dependent enrichment (contact profiles,
    attachment download) is skipped. Misconfiguration surfaces at adapter
    registration through `check_profile_pointer()`.
    """
    # Try environment variables first
    gateway_url = os.environ.get("AIMAIL_GATEWAY_URL", "")
    domain = os.environ.get("AIMAIL_DOMAIN", "")
    if gateway_url:
        return {
            "gateway_url": gateway_url,
            "system_id": system_id,
            "domain": domain,
            "manager_address": os.environ.get("AIMAIL_MANAGER_ADDRESS", ""),
        }

    # Try ~/.aimail/systems/{system_id}/aimail_gateway.json
    resolved_sid = system_id
    if not resolved_sid:
        # Resolve from the profile pointer (host profile dir + the contract file name).
        profile_dir = _PROFILE_DIR_RESOLVER() if _PROFILE_DIR_RESOLVER else None
        if profile_dir:
            pointer = Path(profile_dir) / POINTER_FILE
            resolved_sid = (_ffi.pointer_read(str(pointer)) or {}).get("system_id", "")
        if not resolved_sid:
            # Not an "error" but "not installed on this machine / the adapter layer has not injected a
            # pointer": callers (tool paths, platform hooks) all degrade to "no gateway" —— the B1
            # contact profile and attachment download are skipped, the email itself is delivered to the
            # agent as usual. Only a locatable warning is left here; check_profile_pointer() is the
            # startup self-check.
            logger.warning(
                "[aimail_gateway] gateway config unresolvable: no system_id and no "
                "platform .agentmail pointer (profile dir %r) — bind an address with an "
                "activation code (the aimail_address tool writes the pointer); "
                "gateway-dependent enrichment is skipped",
                _PROFILE_DIR_RESOLVER() if _PROFILE_DIR_RESOLVER else None,
            )
            return None

    try:
        gw_path = _gateway_config_path(resolved_sid)
    except ValueError:
        # A pointer/file naming a traversal-shaped system id is not a config location.
        return None
    if gw_path.is_file():
        try:
            cfg = json.loads(gw_path.read_text())
            if isinstance(cfg, dict):
                cfg = {
                    key: value
                    for key, value in cfg.items()
                    if key not in _LEGACY_GATEWAY_CONFIG_FIELDS
                }
                # Connection facts alone decide availability: a gateway URL (plus the separate
                # DID binding for the address) is the current configuration, never a legacy
                # management credential.
                if cfg.get("gateway_url"):
                    sync_attestation_trust_root(cfg)
                    return cfg
        except Exception:
            pass

    return None


# ── Injection point (set by the host plugin layer; Hermes → hermes_plugin/,
#             DeerFlow → deerflow_plugin/) ────────────
# Platform differences (config source/personas/profile directory/board registration) are injected by the adapter layer,
# the common core remains platform-agnostic. Safe defaults (None/empty/no-op) are used when not injected.
# _SOUL/_SKILLS/_TOOLSET_PROVIDER receive the current agent's config (agent identity: email/agent_id/
# system_id), the adaptation layer uses this to resolve the SOUL.md / skills / toolset of "this agent"
# — multi-agent platform different agents have different SOULs. The core only passes identity, does not
# touch the file system. All three reflect the host's actual state: empty when the host injects nothing
# or the value cannot be determined (no fallback to any static constant).
_CONFIG_LOADER = None          # () -> Optional[dict]      agent config loader
_CONFIG_SCOPE = contextvars.ContextVar("aimail_config_scope", default=None)   # dict | None  pinned per call
_CONFIG_RESOLVER = None        # () -> Optional[dict]      per-turn resolver (multiplexed hosts)
_PERSONAS_PROVIDER = None      # () -> dict                personas config
_PROFILE_DIR_RESOLVER = None   # () -> Optional[str]       profile directory (gateway config location)
_SOUL_PROVIDER = None          # (config) -> str           SOUL content (board ctx, resolved by agent identity)
_SKILLS_PROVIDER = None        # (config) -> list[str]     skills list (board ctx, resolved by agent identity)
_TOOLSET_PROVIDER = None       # (config) -> list[str]     toolset names actually registered on the host (board ctx)
_BOARD_GATEWAY_SINK = None     # (board_id, gateway_url) -> None


def _read_soul_md(config: Optional[dict] = None) -> str:
    """SOUL content (injection point, resolved by agent identity). Injected by adapter layer; default empty."""
    if _SOUL_PROVIDER is None:
        return ""
    try:
        return _SOUL_PROVIDER(config) or ""
    except Exception:
        return ""


def _read_skills(config: Optional[dict] = None) -> list:
    """skills list (injection point, resolved by agent identity). Injected by adapter layer; default empty."""
    if _SKILLS_PROVIDER is None:
        return []
    try:
        out = _SKILLS_PROVIDER(config)
        return list(out) if out else []
    except Exception:
        return []


def _read_toolset(config: Optional[dict] = None) -> str:
    """Agent-level tool names actually registered on this host, comma-joined (injection point,
    resolved by agent identity). Injected by the adapter layer from the host's actual state;
    empty when nothing is registered or the state cannot be determined. No fallback to any
    static constant."""
    if _TOOLSET_PROVIDER is None:
        return ""
    try:
        out = _TOOLSET_PROVIDER(config)
        return ", ".join(out) if out else ""
    except Exception:
        return ""


@contextlib.contextmanager
def config_scope(cfg: Optional[dict]):
    """Pin the config for the duration of one call (context-local, never process-wide).

    A multiplexed host has no answer to "the config of this process": a reply belongs to the ADDRESS
    the mail came in on, and concurrent turns must not see each other's binding. A contextvar is the
    only safe carrier — ``_CONFIG_RESOLVER`` asks "which profile is executing", which the gateway's
    reply path does not run inside (measured 2026-11-30: routed profile's reply failed with
    "aimail not configured for this profile" while its inbound worked).
    """
    token = _CONFIG_SCOPE.set(cfg)
    try:
        yield cfg
    finally:
        _CONFIG_SCOPE.reset(token)

def set_config_resolver(resolver) -> None:
    """Install a resolver used when no profile context was set (multiplexed hosts).

    ``_CONFIG_LOADER`` answers "the config of the address this process was activated with"; a
    multiplexed gateway has no such single answer, so the platform injects a resolver that computes it
    per turn (which profile is running → which address it owns). Called on every tool/adapter use.
    """
    global _CONFIG_RESOLVER
    _CONFIG_RESOLVER = resolver


def _load_profile_config() -> Optional[dict]:
    """agent config loader (injection point). Adapter layer injects platform implementation; returns None if not injected
    (preprocess goes to 'not configured' branch).

    Precedence: a config pinned for THIS call (``config_scope``) > the per-turn resolver > the
    process/agent loader. The pinned one wins because it is the only answer that is not a guess:
    the caller knows which address the mail belongs to. A per-turn resolver answers "which profile
    is executing right now", so it must not be permanently shadowed by a process-wide loader left
    behind by an earlier activation.
    """
    scoped = _CONFIG_SCOPE.get()
    if scoped:
        return scoped
    if _CONFIG_RESOLVER is not None:
        try:
            cfg = _CONFIG_RESOLVER()
            if cfg:
                return cfg
        except Exception:  # noqa: BLE001 — a resolver failure is "not configured", never a crash
            cfg = None
    if _CONFIG_LOADER is not None:
        cfg = _CONFIG_LOADER()
        if cfg:
            return cfg
    return None


def get_config_resolver():
    """The installed per-turn resolver (``None`` when no host injected one)."""
    return _CONFIG_RESOLVER


def check_profile_pointer() -> bool:
    """Self-check after the adapter-layer registration injection: whether the .agentmail pointer in the profile dir resolves to a system_id.

    The pointer is part of the platform contract (preprocess B1 step calls gateway config resolution with no args,
    can only rely on it to locate system_id). Returning False does not mean failure, but "not yet installed/not injected on this machine":
    at this time inbound preprocessing degrades (B1 contact profile and attachment download skipped, **email delivered to agent as usual**,
    will not fail entirely), this function also leaves a warn to make the degradation visible, and surfaces the configuration issue to
    the adapter layer startup instead of every email.
    """
    resolver = _PROFILE_DIR_RESOLVER
    profile_dir = None
    if resolver is not None:
        try:
            profile_dir = resolver()
        except Exception:  # noqa: BLE001 — self-check itself never raises
            profile_dir = None
    ok = False
    if profile_dir:
        pointer = Path(profile_dir) / POINTER_FILE
        ok = bool((_ffi.pointer_read(str(pointer)) or {}).get("system_id"))
    if not ok:
        logger.warning(
            "[aimail_gateway] no resolvable .agentmail pointer (profile dir %r) — "
            "this profile has no bound address yet; inbound preprocessing degrades "
            "(no contact profiles / attachment download) until an activation code is consumed",
            profile_dir,
        )
    return ok


def list_personas() -> dict:
    """personas config (injection point). Default empty (no persona config)."""
    if _PERSONAS_PROVIDER is not None:
        return _PERSONAS_PROVIDER()
    return {}


def _register_board_gateway(board_id: str, gateway_url: str) -> None:
    """board gateway registration (injection point). A host plugin may inject a writer that records
    ``profile_cfg``; with no injector this is a no-op."""
    if _BOARD_GATEWAY_SINK is not None:
        _BOARD_GATEWAY_SINK(board_id, gateway_url)


# ── Platform-agnostic agent context (fallback MCP shared, promoted on 2026-08-18) ─────
# The fallback MCP server and each host plugin share the same implementation (single authority): any agent system
# Just drop agentmail.json into the shared layout to reuse it.
_ACTIVE_AGENT_CONFIG: Optional[dict] = None  # Configuration from the most recent set_agent_context


def _scan_systems_for_agent(agent_id: str, system_id: str = "") -> Optional[dict]:
    """Walk systems/{sid}/*/agentmail.json by agentId to find matching configs (platform-agnostic).

    If system_id is omitted, scan all systems/ directories; return agentmail.json content on match.
    """
    base = aimail_home() / "systems"
    if system_id:
        if not _is_safe_system_id(system_id):
            return None
        candidates = [_assert_contained(aimail_home(), base / system_id)]
    else:
        candidates = sorted(p for p in base.iterdir() if p.is_dir()) if base.is_dir() else []
    for sys_dir in candidates:
        if not sys_dir.is_dir():
            continue
        for addr_dir in sorted(sys_dir.iterdir()):
            aj = addr_dir / "agentmail.json"
            if not aj.is_file():
                continue
            try:
                cfg = json.loads(aj.read_text())
                if cfg.get("agent_id") == agent_id:
                    cfg.setdefault("system_id", sys_dir.name)
                    sync_attestation_trust_root(cfg)
                    return cfg
            except Exception:
                continue
    return None


# S7-L2: the lookup is the kernel's (`BindingFile::scan_with_system`, including the directory-derived
# `system_id` and the `_config_path` stamp); the walk over the layout is gone from this module.
def _load_agent_config(agent_id: str, system_id: str = "") -> Optional[dict]:
    if system_id and not _is_safe_system_id(system_id):
        return None
    text = _ffi.find_binding_by_agent_id(str(aimail_home()), str(agent_id or ""), str(system_id or ""))
    if text is None:
        return None
    cfg = json.loads(text)
    if isinstance(cfg, dict):
        sync_attestation_trust_root(cfg)
    return cfg


load_agent_config = _load_agent_config


def save_agent_config(agent_id: str, cfg: dict, system_id: str) -> Path:  # carrier-allowed: delegates binding bytes/modes to the kernel store
    """Atomically write the address binding — the kernel owns the bytes, the path and the modes.

    S7-L2: this used to build the directory, `os.open` a `0600` tmp file, dump JSON and rename. All four
    are `aimail-store::binding`, which is byte-equal to what this function has always written
    (`rust/crates/aimail-store/scripts/compare-binding-bytes.py` compares path, bytes, `0600`/`0700` and a
    read→write round trip). What stays here is the only part that is Python's: the `agent_id` stamp and
    turning the dict into text.
    """
    cfg = dict(cfg)
    if agent_id:
        cfg["agent_id"] = agent_id
    address = str(cfg.get("email", "") or "")
    sid = _require_safe_system_id(system_id)
    address = _require_safe_email(address)
    agent_system_id = str(cfg.get("agent_system_id") or "")
    if agent_system_id:
        if not _is_safe_client_ref(agent_system_id):
            raise ValueError("invalid agent_system_id: refusing an unsafe path component")
    text = json.dumps(cfg, indent=2, ensure_ascii=False)
    path = Path(_ffi.write_binding_json(str(aimail_home()), sid, address, text))
    return _assert_contained(aimail_home(), path)


# ── Semantic thin entry points for binding owners (owner ruling A, 2026-09-28)────────────────────────
# Layering ruling: system-level environment files belong to the environment owner, per-agent binding
# files to the SDK. The retired CLI was the first caller of these thin functions; an owner only triggers
# them and reads the result, while judgment and persistence stay here. All of them go through the
# existing `save_agent_config` above (now the kernel's atomic write, semantics unchanged verbatim).
# Writing conventions: The docstrings of these functions **do not contain** the literal binding file
# name —— the contract literal ratchet is by "file × key" and only allows reduction, not addition; this
# module is already the existing holder of this key, so new code cannot add it.

def update_binding(system_id: str, cfg: dict, updates: dict) -> Path:
    """Field-level update binding content and atomically persist (semantic thin function: merge updates → `save_agent_config`).

    The binding owner only triggers it and reads the result (the retired CLI's `aimail prompt add|rm`
    modified prompt_rules, `aimail address set-manager` modified manager_address); judgment and
    persistence are on the SDK side.
    """
    merged = dict(cfg)
    merged.update(updates or {})
    return save_agent_config(merged.get("agent_id", ""), merged, system_id)


def backfill_binding(cfg: dict, system_id: str) -> Path:
    """Persist the **already calculated full** binding content (pure write-back entry).

    Judgment (which fields to fill, whether the binding needs repair) is handled by upper-layer repair:
    SDK gate `update(action="repair")` self-judges and self-fills; this function is only responsible for
    writing back via `save_agent_config`.
    """
    return save_agent_config(cfg.get("agent_id", ""), cfg, system_id)


def _ensure_private_dir(d: Path, mode: Optional[int]) -> None:
    """Private directory — the kernel creates it `0700` (S7-L2); `mode=None` means "host-owned, leave it"."""
    if mode is None:
        return
    _ffi.ensure_private_dir(str(d))


def atomic_write_private(path: Path, text: str, ensure_dir_mode: Optional[int] = 700) -> None:  # carrier-allowed: delegates mode/rename to the kernel store
    """Atomic write of private content — the kernel owns the mode window and the rename.

    S7-L2: this used to open a `.tmp` at mode 0600, write, then rename, and tighten the parent to
    0700. That is `aimail_store::private` now, for every private file the SDK writes (credentials,
    pointers, mail snapshots, thread summaries) — one implementation of "a private file", so the rule
    cannot drift per call site.

    `ensure_dir_mode=None` stays: host-owned directories must not be re-moded by us, and that choice is
    the caller's, not the kernel's.
    """
    _ffi.write_private_text(str(path), text, bool(ensure_dir_mode))


def append_private(path: Path, text: str, ensure_dir_mode: Optional[int] = 700) -> None:
    """Private log append — the kernel sets the mode at creation (S7-L2)."""
    _ffi.append_private_text(str(path), text, bool(ensure_dir_mode))


def set_agent_context(agent_id: str, system_id: str = "") -> None:
    """Attach current agent's config to public core injection point (platform-agnostic, fallback for MCP service).

    Original OpenClaw version (reads ~/.openclaw/.agentmail pointer + AIMAIL_AGENT_EMAIL) promoted to
    shared implementation: iterates systems/{sid}/*/agentmail.json to match agent_id, upon hit sets
    _CONFIG_LOADER and AIMAIL_AGENT_EMAIL (log location), shared by preprocess and 6 tools.
    Unregistered → RuntimeError (consistent with OpenClaw original semantics).
    """
    global _ACTIVE_AGENT_CONFIG, _CONFIG_LOADER
    if system_id and not _is_safe_system_id(system_id):
        raise RuntimeError("invalid system_id for agent context")
    cfg = _scan_systems_for_agent(agent_id, system_id)
    if cfg is None:
        raise RuntimeError(f"agent '{agent_id}' not registered — run register_agent.py first")
    if not _is_safe_system_id(cfg.get("system_id", system_id)) or not _is_safe_email(cfg.get("email", "")):
        raise RuntimeError("agent binding has an unsafe identity")
    sync_attestation_trust_root(cfg)
    _ACTIVE_AGENT_CONFIG = cfg
    _CONFIG_LOADER = lambda: cfg  # noqa: E731
    if cfg.get("email"):
        os.environ["AIMAIL_AGENT_EMAIL"] = cfg["email"]
    os.environ.setdefault("AIMAIL_AGENT_ID", agent_id)
    os.environ.setdefault("AIMAIL_SYSTEM_ID", cfg.get("system_id", system_id))


def _clean_agent_dir_name(addr: str) -> str:
    """agent address → directory name (H-05, the kernel's `address_dir_name` rule).

    Email addresses are 7-bit ASCII (RFC 5321): every character outside ``[A-Za-z0-9_.-]``
    becomes ``_`` and an empty, ``.`` or ``..`` result falls back to ``unnamed``. The rule (and
    its path traversal guard) lives in the Rust kernel, so Python and TypeScript cannot drift.
    """
    return str(_ffi.address_dir_name(str(addr or "")))


def route_agent_for_email(registry: dict, email: str) -> str:
    """Recipient address → agent_id (exact match + persona prefix stripping: support.alice@… → alice@…).

    Shared for multi-recipient inbound routing (single-inbound multi-outbound platforms like OpenClaw/DeerFlow).
    """
    if email in registry:
        return registry[email]
    local = email.split("@")[0]
    for addr, agent_id in registry.items():
        base_local = addr.split("@")[0]
        if local and local.endswith("." + base_local):
            return agent_id
    return ""


def render_message(payload: dict) -> str:
    """Assemble the enriched AIMail payload into the agent input message.

    Same rendering as the retired v1 Hermes webhook path: an empty template falls
    back to ``json.dumps(payload, indent=2)[:4000]``, keeping the host input shape
    consistent across platforms.
    """
    return json.dumps(payload, indent=2)[:4000]


def _write_pointer(pointer: Path, system_id: str, email: str) -> None:
    """Write the profile pointer (system identity), through the kernel: 0700 parent, 0600, atomic."""
    sid = _require_safe_system_id(system_id)
    addr = _require_safe_email(email)
    _ffi.pointer_write_json(str(pointer), sid, addr)


def _board_creds_path() -> Optional[Path]:
    """Universal per-agent board credential path.

    ~/.aimail/systems/{system_id}/{agent_addr_cleaned}/board_creds.json

    The directory key is the agent's FINAL address (path-unsafe chars
    replaced) — every agent system (Hermes, OpenClaw, ...) follows this
    one convention, so a system's agents never share a creds file.
    """
    try:
        cfg = _load_profile_config()
        if not cfg:
            return None
        sid = cfg.get("system_id", "")
        addr = cfg.get("email", "")
        if not _is_safe_system_id(sid) or not _is_safe_email(addr):
            return None
        return _assert_contained(
            aimail_home(), Path(_ffi.board_creds_path(str(aimail_home()), str(sid), str(addr))))
    except Exception:
        return None


def _store_board_credential(board_id: str, gateway_url: str, token: str) -> None:
    """board credential storage (shared default implementation): writes per-agent board_creds.json.

    Shared by all platforms. Previously a sink injected by the Hermes adapter layer (OpenClaw did not inject → credential
    silently not persisted), now promoted to the shared core as the default implementation, so platforms get persistence without injection.
    """
    try:
        cfg = _load_profile_config() or {}
        sid, addr = cfg.get("system_id", ""), cfg.get("email", "")
        if _is_safe_system_id(sid) and _is_safe_email(addr):
            _ffi.board_upsert_credential(
                str(aimail_home()), str(sid), str(addr), board_id, gateway_url, token
            )
    except Exception:
        pass


def resolve_system_id_for_email(email: str = "") -> str:
    """email → system_id (three-layer convergence layout systems/{sid}/{addr}/… ownership resolution, 2026-09-23).

    Order: 1) Active profile config (when email matches, zero scan)
          2) Scan {home}/systems/*/{cleaned}/agentmail.json landing points (authoritative mapping,
              covers any address, e.g., ping recipients)
    No process pointer fallback: the pointer names the profile's own address, which may be a
    different mailbox under multiplexing. Unknown stays unknown (``_unassigned``).
    Return "" on parse failure —— caller falls back to systems/_unassigned/, keeping the three-layer layout pure
    (never falls back to old top-level logs/ or mail/).
    """
    if email and _is_safe_email(email):
        try:
            cfg = _load_profile_config()
            if (cfg and cfg.get("system_id") and
                    str(cfg.get("email", "")).strip().lower() == email.strip().lower()):
                return str(cfg["system_id"])
        except Exception:
            pass
        cleaned = _clean_agent_dir_name(email)
        try:
            root = aimail_home() / "systems"
            if root.is_dir():
                for d in sorted(root.iterdir()):
                    if d.is_dir() and (d / cleaned / "agentmail.json").is_file():
                        return d.name
        except Exception:
            pass
    return ""


def aimail_log_path(email: str = "") -> Path:
    """Canonical per-agent processing log path (user-mandated 2026-08-16).

    Three-layer convergence (2026-09-23 decision): Each agent's logs land in the agent layer, in the same directory as agentmail.json
    Same directory —— {home}/systems/{system_id}/{cleaned_addr}/agentmail.log;
    No more top-level logs/ (original logs/aimail.{cleaned_addr}.log is deprecated).
    If system_id resolution fails, converge to systems/_unassigned/ (do not use old paths).
    """
    cleaned = _clean_agent_dir_name(email) if email else "default"
    sid = resolve_system_id_for_email(email) or "_unassigned"
    if not _is_safe_system_id(sid):
        sid = "_unassigned"
    return _assert_contained(
        aimail_home(), aimail_home() / "systems" / sid / cleaned / "agentmail.log")


def parse_aimail_persona(email: str, system_name: str = "") -> tuple:
    """Parse persona, profile, and system_name from an aimail address.
    
    Returns (persona, profile_name, sys_name).
    
    Shared domain (three-part: persona.profile.sys_name@domain):
      'support.ql-biopharm.myco@aimail.token.tm'  → ('support', 'ql-biopharm', 'myco')
      'ql-biopharm.myco@aimail.token.tm'           → ('', 'ql-biopharm', 'myco')
      'myco@aimail.token.tm'                       → ('', 'default', 'myco')  ← short form
    
    Non-shared domain (two-part: persona.profile@domain):
      'support.alice@agent.com'  → ('support', 'alice', '')
      'alice@agent.com'          → ('', 'alice', '')
    """
    local = email.split('@')[0] if '@' in email else email
    parts = local.split('.')
    
    # If system_name is known and local part matches → short form (default agent)
    if system_name and len(parts) == 1 and parts[0] == system_name:
        return ('', 'default', system_name)
    
    # Three-part: persona.profile.sys_name@domain
    if system_name and len(parts) >= 2 and parts[-1] == system_name:
        sys_name = parts[-1]
        profile_parts = parts[:-1]
        if len(profile_parts) >= 2:
            return ('.'.join(profile_parts[:-1]), profile_parts[-1], sys_name)
        return ('', profile_parts[0], sys_name)
    
    # Traditional: persona.profile@domain
    if len(parts) >= 2:
        return ('.'.join(parts[:-1]), parts[-1], '')
    return ('', parts[0], '')


# ── Board gateway URL registry ──
_board_gateways: dict = {}

def _extract_board_gateway(payload: dict):
    """Extract board_id and gateway_url from board notification emails."""
    subject = payload.get("subject", "")
    body = payload.get("body", "")
    # The pull body may carry only "sender"; older payloads also carried "from".
    from_addr = payload.get("from") or payload.get("sender") or ""
    if ".a2a@" not in from_addr and not subject.startswith("[A2A]"):
        return
    token_match = re.search(r'Token:\s*(bdt_\S+)', body)
    gw_match = re.search(r'API:\s*(https?://\S+)', body)
    if not gw_match:
        return
    gateway_url = gw_match.group(1).rstrip()
    # B1 (2026-11-03): the board address in the From header is the single
    # board handle. The 20-hex board_id is derived locally —
    # ``sha256(lower(address))[:20]``, byte-identical to the gateway's
    # ``derive_board_id`` (board/models.rs) — so the ``Board ID:`` line the
    # gateway used to print is no longer read. Keying board_creds.json with
    # the derived id matches the gateway's storage layout exactly.
    addr_match = re.search(r'([A-Za-z0-9._\-]+\.a2a@[A-Za-z0-9._\-]+)', from_addr)
    board_email = addr_match.group(1).lower() if addr_match else ""
    if not board_email:
        return
    board_id = hashlib.sha256(board_email.encode("utf-8")).hexdigest()[:20]
    _register_board_gateway(board_id, gateway_url)
    if token_match:
        token = token_match.group(1).rstrip()
        _store_board_credential(board_id, gateway_url, token)

# ═══════════════════════════════════════════════════════════════
# Lifecycle common chain (register/unregister agent address — unified across agent systems,
# shared by Hermes adapter layer and OpenClaw registration scripts, revisions only change here)
# ═══════════════════════════════════════════════════════════════

def email_for_agent(agent_id: str, domain: str, system_name: str = "",
                    default_aliases: tuple = ("default",)) -> str:
    """agent address derivation (cross-system unified rules + pre-registration compliance cleaning).

    1. Default name normalization: **each system's own default agent name** → "agent"
       (Hermes passes ("default",), OpenClaw passes ("main",); they do not replace each other——Hermes's
       "main" profile remains "main", OpenClaw's "default" agent remains "default").
    2. Illegal character cleaning (applies to **original address name** base segment, excluding shared domain system_name identifier):
       - '.' → '_' **strictly unified across all systems** (dot is persona separator reserved slot + gateway dot rule:
         shared exactly 1 dot / non-shared 0 dots, base containing dot must be rejected; unrelated to persona support)
       - Other non atext-no-dot characters → '_' (charset = gateway is_atext_no_dot)
       - If empty after cleaning → fallback to "agent"
    """
    base = "agent" if agent_id in default_aliases else agent_id
    # Strict cleaning: non atext-no-dot characters (including '.') → '_'; empty result fallback to "agent"
    cleaned = re.sub(r"[^A-Za-z0-9!#$%&'*+\-/=?^_`{|}~]", "_", base)
    base = cleaned or "agent"
    if system_name:
        return f"{base}.{system_name}@{domain}"
    return f"{base}@{domain}"


def plan_address_name(requested_name: str, *, agent_id: str, domain: str,
                      system_name: str = "", aliases=(),
                      register_argv=()) -> dict:
    """Single source of truth for "naming" in registration orchestration (owner ruling 2026-10-02 P6-A / C1).

    input = intent + mapping-layer data (the platform registry's typed constants: alias table and
    registration-template argv, supplied by the host); all rules stay in the SDK, the host only
    "gets the plan → executes it":
      1. Validation: requested name must be atext-no-dot (raise ValueError if invalid; the caller presents it);
      2. Alias normalization: platform internal id (openclaw main / hermes default) is not address base name → "agent";
      3. Direct hit determination (F13 root): registration template contains {name}/{email} ⇒ registrar accepts address name → direct target
         (needs_rename=False); otherwise register with platform default name first, must rename after registration to close loop
         (needs_rename=True —— intermediate state leaves orphan rows without local bindings at the gateway);
      4. Email derivation: email_for_agent (single source of truth for rules).
    Returns:
      default_name : platform default base name (after alias normalization)
      target_name  : target base name (requested name normalized, no requested name = default_name)
      reg_as       : base name to use for this registration (reachable ⇒ target_name, otherwise default_name)
      needs_rename : reg_as != target_name ⇒ rename required after registration to close loop
      email        : full address landed for this registration (email_for_agent(reg_as))
      target_email : final target address (email_for_agent(target_name))
    """
    name = requested_name or ""
    # Matches the retired CLI verbatim: fullmatch on the **original request** (including empty string ⇒ invalid), message unchanged
    if not re.fullmatch(r"[A-Za-z0-9!#$%&'*+\-/=?^_`{|}~]+", name):
        raise ValueError(f"illegal address name '{name}': must be atext-no-dot characters (no dot/space/@)")
    als = tuple(aliases or ())
    plat_default = (agent_id or "").strip() or "agent"
    default_name = "agent" if plat_default in als else plat_default
    target_name = ("agent" if name in als else name) if name else default_name
    accepts_target = any(("{email}" in str(x)) or ("{name}" in str(x))
                         for x in (register_argv or ()))
    reg_as = target_name if (accepts_target and name) else default_name
    return {
        "default_name": default_name,
        "target_name": target_name,
        "reg_as": reg_as,
        "needs_rename": reg_as != target_name,
        "email": email_for_agent(reg_as, domain, system_name, default_aliases=()),
        "target_email": email_for_agent(target_name, domain, system_name,
                                        default_aliases=()),
    }


def iter_agentmail_configs(system_id: str = "") -> list:
    """Every agentmail.json binding under systems/<sid>/ (all systems when sid is empty).

    Unreadable/partial files are skipped, never fatal (per-file tolerance).
    """
    base = aimail_home() / "systems"
    if system_id:
        if not _is_safe_system_id(system_id):
            return []
        roots = [_assert_contained(aimail_home(), base / system_id)]
    else:
        try:
            roots = sorted(p for p in base.iterdir() if p.is_dir())
        except Exception:
            roots = []
    out: list = []
    for root in roots:
        try:
            subs = sorted(p for p in root.iterdir() if p.is_dir())
        except Exception:
            continue
        for sub in subs:
            p = sub / "agentmail.json"
            try:
                if not p.is_file():
                    continue
                d = json.loads(p.read_text())
            except Exception:
                continue
            if isinstance(d, dict) and d.get("email"):
                d.setdefault("_config_path", str(p))
                sync_attestation_trust_root(d)
                out.append(d)
    return out


# ═══════════════════════════════════════════════════════════════
# Pull settings and stream/poll mode decisions
# ═══════════════════════════════════════════════════════════════
# The V2 pull entry itself is ``com/system_pull.py``: one stream per (AgentSystemId, Gateway),
# armed by ``aimail_agent.start_agent_level`` and by the host plugins' binding-created hooks.
# What stays here is the shared configuration surface both languages agree on: the env names,
# the numeric bounds, and the pure stream/poll state machine.
#
#   - **Enabled only for agent-level activation artifacts**: the binding's system_id starts with
#     `shared_addr_`. This is a gateway-side fact: address codes can only be redeemed under a
#     `shared_addr_*` host system (a gateway-side guard rejects every other system_id at
#     redemption), while platform registration/product-creation paths **never** produce that
#     prefix.
#   - **No ack on failure / deduplication**: owned by the shared client loop in
#     ``com/system_pull.py`` (an undelivered round is not acked and is re-fetched; the dedup key
#     is the delivery id).
#   - **Configurable**: interval/batch/master switch via env
#     (AIMAIL_PULL / AIMAIL_PULL_INTERVAL_MS / AIMAIL_PULL_LIMIT) or explicit override; see
#     ``resolve_agent_pull_settings``.
#   - **The retired per-address pull entry** (one loop per binding, ``start_polling``) is gone:
#     the gateway answers 410 for the per-address endpoint, so a profile without an
#     AgentSystemId has no pull surface left.

#: System id prefix for address-level activation artifacts (gateway-side fact, see above).
AGENT_SCOPE_SYSTEM_PREFIX = "shared_addr_"

#: Default polling interval (30s) / batch size per round (gateway limit 200, pull_list converges on its own).
DEFAULT_PULL_INTERVAL_MS = 30_000
DEFAULT_PULL_LIMIT = 20

#: Interval lower bound 1s (denser is just hitting the gateway, no business reason) / upper bound 24h.
MIN_PULL_INTERVAL_MS = 1_000
MAX_PULL_INTERVAL_MS = 24 * 3600_000

#: Master switch / interval / batch environment variables (same names as TS poll-entry.ts, for documentation consistency).
PULL_ENABLE_ENV = "AIMAIL_PULL"
PULL_INTERVAL_ENV = "AIMAIL_PULL_INTERVAL_MS"
PULL_LIMIT_ENV = "AIMAIL_PULL_LIMIT"
PULL_MODE_ENV = "AIMAIL_PULL_MODE"

#: Long-pull / push contract (gateway types.rs single source; ratchet-pinned in tests).
#: hold = gateway max hold per long-pull round; client HTTP timeout must exceed it.
PULL_HOLD_MAX_MS = 50_000
PULL_HTTP_TIMEOUT_S = PULL_HOLD_MAX_MS // 1000 + 15  # 65s > 50s hold
PULL_STREAM_READ_TIMEOUT_S = 90  # per-read bound on the SSE socket
PULL_STREAM_PING_TIMEOUT_S = 30  # no frame (incl. ping) within ⇒ stream stalled
PULL_REPROBE_INTERVAL_S = 600  # Poll ⇒ re-probe /stream every 10 min


def _env_flag_off(raw) -> bool:
    """Master switch check: 0/false/off/no (case-insensitive) ⇒ off. Default = on."""
    if raw is None:
        return False
    return str(raw).strip().lower() in ("0", "false", "off", "no")


def parse_pull_mode(raw) -> str:
    """AIMAIL_PULL_MODE ⇒ "auto" (default) / "stream" / "poll". Unknown ⇒ "auto"."""
    if raw is None:
        return "auto"
    v = str(raw).strip().lower()
    if v in ("stream", "poll"):
        return v
    return "auto"


def pull_stream_backoff_secs(streak: int) -> int:
    """Stream re-backoff: 1,2,4,8,16,30 (s). Parity with the TS SDK."""
    if streak <= 0:
        return 0
    return min(1 << min(streak - 1, 5), 30)


def pull_decide_next_mode(override_mode: str, probe, stream_fail_streak: int):
    """Pure state-machine decision (three-client parity; probe ∈ {None, 'ready', 'unavailable'}).

    Returns (mode, delay_s): mode ∈ {"stream", "poll"}.
    - override "poll" ⇒ poll immediately (kill switch)
    - probe ready ⇒ stream now; probe unavailable ⇒ poll (re-probe on schedule)
    - probe None (last probe outcome): override "stream" ⇒ stay stream w/ backoff;
      streak >= 3 ⇒ downgrade to poll; else retry stream w/ backoff
    """
    if override_mode == "poll":
        return ("poll", 0)
    if probe == "ready":
        return ("stream", 0)
    if probe == "unavailable":
        return ("poll", 0)
    if override_mode == "stream":
        return ("stream", pull_stream_backoff_secs(stream_fail_streak))
    if stream_fail_streak >= 3:
        return ("poll", 0)
    return ("stream", pull_stream_backoff_secs(stream_fail_streak))


def _clamp_int(raw, default: int, lo: int, hi: int) -> int:
    """Numeric clamping (same order as TS clampInt: invalid/non-positive ⇒ default; otherwise truncate then clamp to [lo, hi])."""
    try:
        if raw is None or isinstance(raw, bool):
            raise ValueError(raw)
        n = float(str(raw).strip()) if isinstance(raw, str) else float(raw)
    except (TypeError, ValueError):
        return int(default)
    if n != n or n <= 0:  # NaN / non-positive ⇒ default
        return int(default)
    return int(max(lo, min(int(n), hi)))


# ── binding context provider (host seam) ────────────────────────────────────────────
# Contract §7.1 requires every V2 binding to carry the local ``agent_system_id`` and the
# routing space. Those values belong to the HOST (profile home / gateway home), and core
# must not import the host layer — so a host plugin installs a provider here at
# registration time and the activation path reads it. With no provider the fields are
# simply absent, which is exactly the V1 shape.
_BINDING_CONTEXT_PROVIDER = None


def set_binding_context_provider(fn) -> None:
    """Install ``fn() -> {"agent_system_id": str, "workspace_path": str}`` (host plugin)."""
    global _BINDING_CONTEXT_PROVIDER
    _BINDING_CONTEXT_PROVIDER = fn


def get_binding_context() -> dict:
    """Current host context for a new binding (empty when no provider is installed)."""
    fn = _BINDING_CONTEXT_PROVIDER
    if not callable(fn):
        return {}
    try:
        got = fn() or {}
    except Exception as e:  # noqa: BLE001 — activation must not fail on a probe
        logger.warning("[aimail] binding context provider failed: %s", e)
        return {}
    return dict(got) if isinstance(got, dict) else {}


def has_binding_context_provider() -> bool:
    """True when an in-process host installed the first-bind identity seam.

    This is deliberately about the host being present, not about the provider's current
    values: a brand-new mailbox has no binding yet, and the host owns the identity/workspace
    the activation must use. An MCP server process installs no provider and remains
    fail-closed for connection identity (H-08).
    """
    return callable(_BINDING_CONTEXT_PROVIDER)


def _binding_verdict(cfg, agent_system_id: str = "", refused_by_gateway: bool = False):
    """The kernel's admission verdict for one binding, or ``None`` when *cfg* is not a binding.

    The rules (scope, provenance, groupable, armable) live in ``aimail-store::binding``; this is
    only the JSON in/out wrapper, shared by this module and ``binding.py`` so both ask the same
    question. ``refused_by_gateway`` is the adapter process's own fact and is passed in.
    """
    if not isinstance(cfg, dict):
        return None
    try:
        text = json.dumps(cfg, ensure_ascii=False)
    except (TypeError, ValueError):
        return None
    return json.loads(
        _ffi.binding_verdict_json(text, str(agent_system_id or ""), bool(refused_by_gateway)))


def is_v1_agent_scope_binding(cfg) -> bool:
    """V1 predicate: the address was activated under a ``shared_addr_*`` host system.

    That prefix is a gateway-side fact (codes can only be redeemed under such a system),
    so it keeps identifying genuinely V1 artefacts.
    """
    verdict = _binding_verdict(cfg)
    return bool(verdict and verdict.get("v1"))


def is_v2_agent_scope_binding(cfg) -> bool:
    """V2 predicate (contract §5): the binding was activated under an AgentSystemId.

    A V2 address's ``system_id`` is a plain GatewaySystemId (``system-*``), which never
    starts with the V1 prefix — so the V1 predicate alone structurally rejected every V2
    binding and its pull never armed (QA defect B1 on the TS side). The durable fact is
    the presence of ``agent_system_id``.
    """
    verdict = _binding_verdict(cfg)
    return bool(verdict and verdict.get("v2"))


def is_agent_scope_binding(cfg) -> bool:
    """Is this binding inbound material at all — a V1 activation artefact or a V2 binding.

    Callers that need to know WHICH contract a binding follows must ask
    ``is_v2_agent_scope_binding``: aggregation, the AgentSystemId header and the V2 ack
    semantics apply only to V2.
    """
    verdict = _binding_verdict(cfg)
    return bool(verdict and verdict.get("agent_scope"))


def resolve_agent_pull_settings(cfg, env=None, overrides=None) -> dict:
    """Parse whether a binding "should poll / how to poll".

    Priority: explicit override > env > default. ``enabled`` is bound to agent-scope by default as
    true for agent-scope bindings (that is their **only** inbound path), and is never true when there are **no** agent-scope bindings.
    reason ∈ {enabled, no-binding, not-agent-scope, disabled-by-config, paused} (logs and
    unit tests assert on this, same set as TS PullDecisionReason).
    """
    env = os.environ if env is None else env
    ov = overrides or {}
    interval_ms = _clamp_int(
        ov.get("interval_ms", env.get(PULL_INTERVAL_ENV)),
        DEFAULT_PULL_INTERVAL_MS, MIN_PULL_INTERVAL_MS, MAX_PULL_INTERVAL_MS)
    limit = _clamp_int(
        ov.get("limit", env.get(PULL_LIMIT_ENV)), DEFAULT_PULL_LIMIT, 1, 200)
    mode = ov.get("mode") or parse_pull_mode(env.get(PULL_MODE_ENV))
    out = {"enabled": False, "reason": "no-binding",
           "interval_ms": interval_ms, "interval": interval_ms / 1000.0,
           "limit": limit, "mode": mode}
    if not cfg:
        return out
    if not is_agent_scope_binding(cfg):
        out["reason"] = "not-agent-scope"
        return out
    if cfg.get("paused") is True:
        # Local lifecycle switch (address pause): the mailbox stays bound
        # (key intact) but this profile must not poll it — purely local,
        # no cloud involvement.
        out["reason"] = "paused"
        return out
    if ov.get("enabled") is None:
        off = _env_flag_off(env.get(PULL_ENABLE_ENV))
    else:
        off = ov.get("enabled") is False
    if off:
        out["reason"] = "disabled-by-config"
        return out
    out["enabled"] = True
    out["reason"] = "enabled"
    return out


# S7-L2: the scan and the "is this inbound material" predicate are the kernel's
# (`BindingDoc::is_agent_scope`), so the two SDKs cannot disagree about which bindings may arm.
list_agent_scope_bindings = lambda system_id="": json.loads(  # noqa: E731
    _ffi.scan_agent_scope_bindings(str(aimail_home()), str(system_id or "")))


def binding_config_path(cfg):  # carrier-allowed: reads the injected _config_path, computes no path rule
    """On-disk path of the binding — the ``_config_path`` injected when ``iter_agentmail_configs`` reads it in."""
    if not isinstance(cfg, dict):
        return None
    raw = str(cfg.get("_config_path") or "").strip()
    return Path(raw) if raw else None


# S7-L2: the *field policy* ("which keys may a binding file carry") is the binding format, so it lives next
# to the format (`BindingDoc::persistable`). What is left here is one call: build the document the caller
# has, let the kernel drop its bookkeeping and write it `0600`.
def _write_binding_config(path, cfg) -> None:
    _ffi.write_binding_config_json(str(path), json.dumps(dict(cfg or {}), ensure_ascii=False))


write_binding_config = _write_binding_config


# ═══════════════════════════════════════════════════════════════
# Address-level local lifecycle (pause / resume / unbind-archive /
# re-bind restore) — owner rulings 2026-10-27.
#
# Purely local: the cloud key stays `active` the whole time (hash-only
# storage server-side; the plaintext key exists ONLY in this binding
# file). "Unbinding" therefore CANNOT destroy the file — it ARCHIVES
# it (same-directory rename, 0600 preserved) so the key bytes survive
# and a code-less re-bind restores receiving. No gateway call, no new
# endpoint.
# ═══════════════════════════════════════════════════════════════

#: Suffix that archives a binding out of the active scan (D2 ruling).
#: Derived from the contract binding filename, never spelled out alone.
BINDING_ARCHIVED_SUFFIX = ".unbound"


# S7-L2: "same directory, suffix appended" is the layout's rule; the suffix stays this module's constant
# because the reader looks for the same value.
archived_binding_path = lambda path: Path(
    _ffi.archived_binding_path(str(path), BINDING_ARCHIVED_SUFFIX))  # noqa: E731


def binding_alive(cfg) -> dict:
    """Current local state of a binding — the file IS the signal.

    Returns ``{"state", "path", "archived"}`` where state ∈
    {alive, paused, archived, missing}:

    - ``alive`` — the binding file is present (``paused`` flag false/absent).
    - ``paused`` — file present but its ``paused`` flag is true.
    - ``archived`` — file absent, the archived copy (binding file name +
      ``BINDING_ARCHIVED_SUFFIX``) present (unbind performed; key bytes
      still on disk).
    - ``missing`` — neither file present (never activated / destroyed).

    A running pull/stream loop re-checks this on every natural beat
    (poll interval / stream round): archived ⇒ the file is gone ⇒ stop;
    paused ⇒ stop. No cross-process hook is needed — the file itself is
    the single source of truth another process (host or operator) can rename.
    """
    src = cfg if isinstance(cfg, dict) else {}
    p = binding_config_path(src)
    if p is None:
        return {"state": "missing", "path": "", "archived": ""}
    p = Path(p)
    if p.is_file():
        try:
            d = json.loads(p.read_text(encoding="utf-8"))
        except Exception:  # noqa: BLE001 — unreadable ⇒ treat as alive (fail closed to current behaviour)
            d = {}
        if isinstance(d, dict) and d.get("paused") is True:
            return {"state": "paused", "path": str(p),
                    "archived": str(archived_binding_path(p))}
        return {"state": "alive", "path": str(p),
                "archived": str(archived_binding_path(p))}
    a = archived_binding_path(p)
    if a.is_file():
        return {"state": "archived", "path": str(p), "archived": str(a)}
    return {"state": "missing", "path": str(p), "archived": str(a)}


def _binding_email_matches(p, email: str) -> bool:
    """Second-check guard (R2): the file's own ``email`` field must equal the
    requested address before any rename — never archive on path alone."""
    try:
        d = json.loads(p.read_text(encoding="utf-8"))
    except Exception:  # noqa: BLE001
        return False
    return isinstance(d, dict) and str(d.get("email") or "") == email


def archive_binding(cfg, email: str = "") -> dict:
    """Unbind (D2): rename the binding file in place to the archived copy
    (binding file name + ``BINDING_ARCHIVED_SUFFIX``; atomic same-directory
    rename; 0600 preserved).

    The key bytes survive — that is what makes a code-less re-bind
    possible (cloud hash is one-way, the activation code is consumed).
    Refuses (``reason="not-bound"``) when no active file exists; when an
    archive already exists, ``reason="already-archived"`` (idempotent).
    ``email`` given ⇒ the file's own email field must match first (R2).
    No gateway request is made.
    """
    src = cfg if isinstance(cfg, dict) else {}
    p = binding_config_path(src)
    if p is None:
        return {"success": False, "reason": "not-bound",
                "path": "", "archived": ""}
    p = Path(p)
    a = archived_binding_path(p)
    if a.is_file() and not p.is_file():
        return {"success": True, "reason": "already-archived",
                "path": str(p), "archived": str(a)}
    if not p.is_file():
        return {"success": False, "reason": "not-bound",
                "path": str(p), "archived": str(a)}
    if email and not _binding_email_matches(p, email):
        return {"success": False, "reason": "email-mismatch",
                "path": str(p), "archived": str(a)}
    try:
        os.rename(p, a)
    except Exception as e:  # noqa: BLE001
        return {"success": False, "reason": "rename-failed",
                "path": str(p), "archived": str(a),
                "detail": e.__class__.__name__}
    return {"success": True, "reason": "archived",
            "path": str(p), "archived": str(a)}


def restore_binding(cfg, email: str = "") -> dict:
    """Re-bind (D2): rename the archived copy (binding file name +
    ``BINDING_ARCHIVED_SUFFIX``) back to the active binding file and
    clear the ``paused`` flag — 0 gateway calls, cloud key untouched.

    Refuses when no archive exists (``reason="not-archived"``); when the
    binding is already active, ``reason="already-active"`` (idempotent).
    ``email`` given ⇒ the archive's own email field must match first (R2).
    """
    src = cfg if isinstance(cfg, dict) else {}
    p = binding_config_path(src)
    if p is None:
        return {"success": False, "reason": "not-bound",
                "path": "", "archived": ""}
    p = Path(p)
    a = archived_binding_path(p)
    if p.is_file() and not a.is_file():
        return {"success": True, "reason": "already-active",
                "path": str(p), "archived": str(a)}
    if not a.is_file():
        return {"success": False, "reason": "not-archived",
                "path": str(p), "archived": str(a)}
    if email and not _binding_email_matches(a, email):
        return {"success": False, "reason": "email-mismatch",
                "path": str(p), "archived": str(a)}
    try:
        os.rename(a, p)
    except Exception as e:  # noqa: BLE001
        return {"success": False, "reason": "rename-failed",
                "path": str(p), "archived": str(a),
                "detail": e.__class__.__name__}
    # Clear the paused flag so the restored mailbox receives again
    # (pause state never survives an unbind/re-bind cycle).
    try:
        d = json.loads(p.read_text(encoding="utf-8"))
        if isinstance(d, dict) and d.get("paused") is True:
            d.pop("paused", None)
            write_binding_config(p, d)
    except Exception:  # noqa: BLE001 — restore succeeded; a stale paused flag is loud via the pull decision
        pass
    return {"success": True, "reason": "restored",
            "path": str(p), "archived": str(a)}


def set_binding_paused(cfg, paused: bool, email: str = "") -> dict:
    """Pause / resume: flip the local ``paused`` flag (atomic rewrite).

    Purely local — no gateway request, no cloud state change. Reads the
    file FRESH (not the in-memory cfg) so a concurrent writer's fields
    are not clobbered. Idempotent: flipping an already-set state reports
    ``already-paused`` / ``already-active``.
    """
    src = cfg if isinstance(cfg, dict) else {}
    p = binding_config_path(src)
    if p is None:
        return {"success": False, "reason": "not-bound", "path": ""}
    p = Path(p)
    if not p.is_file():
        return {"success": False, "reason": "not-bound", "path": str(p)}
    try:
        d = json.loads(p.read_text(encoding="utf-8"))
    except Exception:  # noqa: BLE001
        return {"success": False, "reason": "unreadable", "path": str(p)}
    if not isinstance(d, dict):
        return {"success": False, "reason": "unreadable", "path": str(p)}
    if email and str(d.get("email") or "") != email:
        return {"success": False, "reason": "email-mismatch", "path": str(p)}
    if paused == (d.get("paused") is True):
        return {"success": True,
                "reason": "already-paused" if paused else "already-active",
                "path": str(p)}
    if paused:
        d["paused"] = True
    else:
        d.pop("paused", None)
    try:
        write_binding_config(p, d)
    except Exception as e:  # noqa: BLE001
        return {"success": False, "reason": "write-failed", "path": str(p),
                "detail": e.__class__.__name__}
    return {"success": True, "reason": "paused" if paused else "resumed",
            "path": str(p)}


def clear_pointer_if_email_match(profile_dir: str, email: str) -> dict:
    """Unbind's pointer half: remove ``{profile}/{POINTER_FILE}`` ONLY when
    the pointer's own email equals the unbound address — another mailbox's
    pointer in this profile is never touched. No gateway request.
    """
    d = str(profile_dir or "").strip()
    if not d:
        return {"cleared": False, "reason": "no-profile"}
    ptr = Path(os.path.expanduser(d)) / POINTER_FILE
    if not ptr.is_file():
        return {"cleared": False, "reason": "absent"}
    try:
        data = json.loads(ptr.read_text(encoding="utf-8"))
    except Exception:  # noqa: BLE001
        return {"cleared": False, "reason": "unreadable"}
    if not isinstance(data, dict) or str(data.get("email") or "") != email:
        return {"cleared": False, "reason": "email-mismatch"}
    try:
        ptr.unlink()
    except Exception:  # noqa: BLE001
        return {"cleared": False, "reason": "unlink-failed"}
    return {"cleared": True, "reason": "cleared", "path": str(ptr)}


def find_binding_by_email(email: str) -> dict:
    """Locate every LOCAL trace of one address: the active binding AND its
    archive (if any). The directory name is the cleaned address (single rule
    shared with the register chain), so no full scan is needed — the
    candidate dir is ``systems/{sid}/{cleaned}`` for each system.

    Email comparison is case-insensitive (the gateway stores the address
    lowercased; the file's own ``email`` field must match — R2 double-check).

    Returns ``{"active": cfg|None, "active_path": str, "archived_path": str}``
    (empty strings when absent). Used by the lifecycle tool to decide the
    bind mode (D3) without guessing.
    """
    if not _is_safe_email(email):
        return {"active": None, "active_path": "", "archived_path": ""}
    base = aimail_home() / "systems"
    cleaned = _clean_agent_dir_name(email)
    want = str(email or "").strip().lower()
    active_cfg, active_path, archived_path = None, "", ""
    try:
        roots = sorted(p for p in base.iterdir() if p.is_dir())
    except Exception:
        roots = []
    for root in roots:
        cand = root / cleaned
        p = cand / BINDING_FILE
        if p.is_file():
            try:
                d = json.loads(p.read_text(encoding="utf-8"))
            except Exception:  # noqa: BLE001
                d = None
            if isinstance(d, dict) and str(d.get("email") or "").lower() == want:
                d["_config_path"] = str(p)
                active_cfg, active_path = d, str(p)
        a = cand / (BINDING_FILE + BINDING_ARCHIVED_SUFFIX)
        if a.is_file() and not archived_path:
            archived_path = str(a)
    return {"active": active_cfg, "active_path": active_path,
            "archived_path": archived_path}


# ── binding-created hook: activate persistence → hot-add pull handle in same process (no restart needed) ──
_BINDING_HOOKS: list = []


def register_binding_created_hook(fn):
    """Register the "new binding persisted" callback; triggered after the activation path saves the binding."""
    _BINDING_HOOKS.append(fn)
    return fn


def unregister_binding_created_hook(fn) -> None:
    try:
        _BINDING_HOOKS.remove(fn)
    except ValueError:
        pass


def on_binding_added(cfg: dict) -> None:
    """One callback for "a binding just appeared": notify the pull runtime.

    Activation used to also install the new binding as the PROCESS-WIDE agent context
    (``set_agent_context`` → ``_CONFIG_LOADER`` + ``AIMAIL_AGENT_EMAIL``). Under a multiplexed
    host that silently re-pointed every later tool call to the just-activated address, so the
    only thing activation does now is fire the pull-stream hooks; per-call identity is resolved
    by each host adapter.
    """
    try:
        _fire_binding_created(dict(cfg))
    except Exception as e:  # noqa: BLE001 — the file state is already correct
        logger.warning("[aimail] binding-created hook failed: %s", e)
    # Not identity: the native send path has no per-call config and reads one env var for the
    # pinned attestation signer. A binding that records it must leave the sender able to verify.
    if isinstance(cfg, dict):
        sync_attestation_trust_root(cfg)


def _fire_binding_created(cfg: dict) -> None:
    for fn in list(_BINDING_HOOKS):
        try:
            fn(dict(cfg))
        except Exception as e:  # noqa: BLE001 — hook failure does not drag down activation itself
            logger.warning("[aimail] binding-created hook failed: %s", e)
