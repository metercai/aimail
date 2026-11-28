# contract/ — the naming contract (single source of truth)

Two files, both consumed by gates and by shipped code:

| file | read by | what it pins |
| --- | --- | --- |
| `aimail-contract.json` | `pysdk/aimail_contract.py` (`MANIFEST_REL_PATH`), `tssdk/.../src/core/contract.ts`, `tests/contract/check-contract-single-source.py`, the L2/L3 fixtures | the agent-internal surface: toolset/skill names, the binding file name, the inbound path, address/persona keys |
| `c8-thread-vectors.json` | `tests/sdk/test_c8_thread_parity.py`, `tests/host-acceptance/v2/GATE.md` | the thread-identity vectors (Message-ID / root / references) both SDKs must reproduce |

## Why it is not under `tests/`

The manifest is not a fixture: the two constant modules (Python and TypeScript) must equal it
item by item, and `check-contract-single-source.py` fails the L0 gate when they drift. Keeping
the manifest at the repo root keeps that relationship visible — `pysdk/aimail_contract.py` and
`tssdk/.../core/contract.ts` both point at `contract/aimail-contract.json` in their headers, and
the file is the thing those mirrors mirror.

Rule of thumb:

- A value the SDK and the gateway must agree on → `contract/aimail-contract.json`.
- A literal that only appears in docs (prose examples) → `<!-- contract-allowed: reason -->`
  on the line; the ratchet in `check-contract-single-source.py` counts them and may only go down.
- Anything else → the code that owns it.
