# @aimail/desktop-plugin — AIMail as a PI-Desktop plugin

The multi-address (`M`) face of AIMail: each thread lands in the session the host already owns.

## Receiving (H-07 scheme A)

The plugin does not run a JavaScript `GET /pending` / ack loop. Its only egress is
`pi.net.fetch`; a native **broker pull service** in the bundled SDK runs the kernel's
`PullService` in a worker thread, and `pi.net.fetch` only moves one complete HTTP
request/response. The kernel still owns:

- sealed-envelope opening and DID verification;
- the anchor/recipient/paused/unbound routing decisions;
- preprocessing (meta, attachments, contacts, thread routing);
- the ack decision, after the host reports that the delivery landed.

The broker path is fixed to `mode: 'poll'` (a whole-response broker cannot carry SSE).
Audit events from the kernel are drained into the service log, so an auth refusal, a
verification drop or a host delivery refusal is visible without parsing a `pending` answer.

## Build and smoke

```bash
pnpm install                                  # once, at tssdk/
pnpm --filter @aimail/desktop-plugin build    # → packages/aimail-desktop-plugin/dist/
node packages/aimail-desktop-plugin/scripts/smoke.mjs
```

`build` produces `main.js` (bundled CommonJS), `manifest.json`, a `package.json` marker so
Node reads the bundle as CJS, and `native/aimail_node.node` — the kernel addon for the build
platform. The addon is what runs the pull loop and signs gateway requests without relying on
an installed `node_modules`. The artifact is therefore platform-specific
(`<id>-<version>-<platform>.piplug`).

`smoke` loads the built bundle into plain Node with a fake `pi`: it starts the kernel broker
path, answers the first poll with 401, and asserts the fatal stop is visible while no session
read/write and no ack occur. It does not replace host permissions/sandbox/service supervision,
and it does not replace the real-gateway L2 runs.

## Packaging belongs to QA

The installable artifact and the pipeline that builds it are owned by 质检. This package
guarantees the input directory (`dist/`) plus the constraints below, verified against the host
source so they do not have to be re-derived:

| Constraint | Value / rule | Source |
|---|---|---|
| Archive | zip, **store only** (method 0); any other method is rejected | `crates/host-core` `extract_zip_bytes`; PI-Desktop ADR 0007 |
| Layout | `manifest.json` at the archive root, beside `main.js` | ADR 0007 |
| Caps | ≤ 2000 files, ≤ 50 MiB, no symlinks | `plugin-devkit/src/walk.ts` |
| Never ship | `.git/`, `node_modules/`, `.env*`, `.npmrc`, `*.pem`, `*.key` | same |
| Integrity | sha256 over the archive bytes | `plugin-devkit/src/pack.ts` |
| Directory to pack | `packages/aimail-desktop-plugin/dist/` (build output only) | this package |
| Version | `manifest.version` must equal `package.json` version — the build refuses otherwise | this package |

Release check: the bundled native addon defaults to the SDK's compiled chain-owner attestation
root. `publish.yml` runs `python3 attestation-root.py check-release` before bumping/tagging. While
`PRODUCTION_ATTESTATION_TRUST_ROOT` is empty (chain-owner not finalized), the step warns and the
artifact uses the current test-environment key; it does not block the release. Once the production
`did:key` is available, set it with `python3 attestation-root.py set <did:key>` and commit the
source constant.

## Host contract this plugin relies on

| Need | Host API | Permission |
|---|---|---|
| move one kernel HTTP request | `pi.net.fetch` (whole response; poll fixed) | `net.fetch`, `net.anyHost` |
| find the thread's session | `pi.session.list` | `session.read.own` |
| deliver into a session | `pi.session.appendMessage` | `session.update.all` |
| allocate a session for a new thread | `pi.session.import` (no `session.create` exists) | `session.import` |
| stay resident | `contributes.services` | `background.service` |

The delivery and routing rules — including "never acknowledge a mail the host did not accept"
— live in `agent-aimail/desktop` and are covered by `packages/agent-aimail/test/desktop/`.
Contract §11.5 records the one deliberate compromise: a session allocated by `import` is
`originKind: "imported"`, and its title carries the thread root because the host exposes no
thread index.

## Known limits

- A user who renames an imported session detaches it from its thread; the next mail of that
  thread starts a new session (no host API maps a title back).
- Direct-reply routing (contract §9 step 3) needs the outbound index, which the agent-side
  face owns. Without it a mail whose parent was ours still lands in the thread's session,
  never in a stranger's.
- Agent auth is DID-only. The plugin requires `address` and `agentSystemId`; it signs with the
  address binding under the local AIMail home (`~/.aimail` by default) through the bundled
  native addon. There is no agent API-key fallback; management API-key HMAC remains a separate
  gateway surface and is never used by this plugin.
- Attachment bodies are requested with `responseType: 'base64'`; JSON legs are moved as
  text. If the host's `pi.net.fetch` cannot return base64, attachment transfer fails closed
  instead of corrupting a binary attachment.
- The `.piplug` carries the addon for the platform it was built for; installing a Linux artifact
  on macOS/windows is not supported. Real PI-Desktop installation (permissions/sandbox/service
  supervision) still needs the host gate.
