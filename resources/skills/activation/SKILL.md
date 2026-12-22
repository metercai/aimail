---
name: agentmail-activation
description: "AIMail address lifecycle: bind the address from an activation prompt, complete identity calibration from the Gateway welcome, and pause, resume or unbind it."
version: 2.0.0
author: MeterCai
license: Apache-2.0
metadata:
  hermes:
    tags: [email, aimail, activation, binding, lifecycle]
    toolset: agentmail # contract-allowed: toolset dependency name
---

# AIMail Address Activation & Lifecycle

Trigger: **`aimail_address`** (the tool name is the trigger phrase)

Use this skill when the user pastes an AIMail activation prompt or asks to
pause/resume/unbind/move an AIMail address. The model invokes `aimail_address`;
that tool name is the skill trigger. This skill is separate from the mail-handling skill (email/) and the board skill (board/).

## 1. Preconditions

This skill starts once `aimail_address` is registered. Installing the plugin is
the activation prompt's job, not this skill's: if the tool is missing, follow
that prompt (it carries the installer), or tell the user the plugin is not
installed yet — then come back here when the tool is available.

On a gateway-platform host (Hermes), enabling the Python plugin only loads its
tools. Inbound mail also requires the host's gateway platform to be enabled
(for Hermes: `platforms.aimail.enabled: true` in the host config) and the
gateway restarted. If `aimail_address` works but no welcome arrives, check that
host-side platform enablement; do not wait indefinitely or claim calibration.

## 2. Bind

From the activation prompt extract:

```text
email
code        (addr-...)
gateway_url
```

Call exactly:

```text
aimail_address(
  action="bind",
  email=<email>,
  code=<code>,
  gateway_url=<gateway_url>
)
```

Do not pass `system_code`, `manager`, `system_name`, `domain`, raw keys, or a
local session id. There is no separate system-onboarding step.

### Result branches

- `success: true` → the Gateway accepted the activation. Wait for the Gateway's
  automatic welcome mail and follow §3. Do not call any welcome tool.
- `success: true, reason: "already_bound"` → local short-circuit; no code was
  used, no key rotated and the binding is unchanged. Do not call any welcome
  tool. If no welcome has arrived, do not claim the address is calibrated.
- `reason: "code_required"` → an archived local binding cannot be restored.
  Ask the manager for a fresh activation code and bind again.
- tool unavailable → see §1; bounded installation, never loop.
- 4xx (expired/used/mismatch) → no retry; ask for a fresh activation code.
- 5xx/connection/timeout → retry once, then report.
- parameter error → re-read the prompt once; then ask the user.
- `success: false` business error → do not install anything; report.

## 3. Identity calibration

The Gateway sends the welcome mail automatically after a first successful new
address activation. The client does **not** request it. The welcome triggers
the RoleCalibrator prompt when it arrives; follow that mail and reply in the
same thread. The welcome body defines:

- persona;
- signature;
- current_time;
- manager approval command (for example `[CMD] approve persona`).

Completion signal: a notification/message titled approximately:

```text
[AIMail] Persona applied
```

Only then is the address calibrated.

Rules:

- do not call `role_calibrator` — that tool/API has been removed;
- wait for the Gateway welcome after activation (or `already_bound`) instead
  of sending your own welcome request;
- do not rewrite the welcome body's persona/signature/time lines;
- reply in the same thread; do not start an unrelated thread;
- if the welcome or `[AIMail] Persona applied` does not arrive, report to the
  user;
- do not claim calibration before the completion signal.

## 4. Lifecycle actions

### pause

```text
aimail_address(action="pause", email=<email>)
```

- stops local delivery/aggregation for that address;
- new mail is not acked;
- gateway credentials are unchanged.

### resume

```text
aimail_address(action="resume", email=<email>)
```

- re-enables delivery;
- drains pending deliveries for the address;
- do not ask for a new activation code.

### unbind

```text
aimail_address(action="unbind", email=<email>)
```

- first releases the address's active workspace binding on the Gateway using
  the owning HostDID; only a Gateway-confirmed release archives locally;
- if release fails (network or 4xx), the local binding is kept and the tool
  returns the error — report it, do not fake a local unbind;
- on success, stops aggregation, archives the local binding/credentials and
  clears the pointer only if it points at this address;
- does not delete the gateway-side address key or EmailBindingVC;
- re-binding requires a new activation code from the manager; an archived
  binding is never a local restore source;
- pending mail is not acked.

### move

```text
aimail_address(action="move", email=<email>, workspace_path=<path>)
```

- refused: the Gateway holds the active AddressWorkspaceBinding and moving a
  mailbox requires an owner unbind followed by re-activation with a new
  address code;
- editing the binding locally would only make the pull fail with a
  workspace-binding mismatch.

Moving to another workspace, Gateway or Host requires unbind + fresh activation;
never copy a binding across instances.

## 5. Error classification

| Result | Action |
|---|---|
| tool unknown/not registered | enable toolset once; retry once |
| 4xx expired/used/mismatch | new code needed; no retry |
| 5xx/connection/timeout | retry once, then stop |
| parameter error | re-read prompt once |
| business `success:false` | report; never install |
| welcome/calibration signal missing | report; never call the removed tool |

## 6. Forbidden

- writing a binding file directly;
- calling the retired `aimail install` CLI (the gateway bootstrap in §1 is the supported installer);
- calling `role_calibrator` or POSTing a client-triggered welcome request;
- passing manager/raw keys;
- using `system_code`;
- looping activation or installation;
- creating a second address on a single-address host;
- restoring an archived binding without a Gateway activation code;
- bypassing the Gateway release on unbind;
- claiming success/calibration without tool/signal evidence.
