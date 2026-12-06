/**
 * contract.ts — AIMail agent-side naming contract (sole copy on the TS side).
 *
 * ⚠ Values come from `./contract-generated.js`, which `cargo xtask gen` writes from
 * `rust/crates/aimail-contract`. Neither side hardcodes them; the L0 gate compares both
 * against the generated shims.
 * This file is **hardcoded constants + gate assertions** (it never reads the manifest at runtime):
 * npm artifacts are self-contained (the files glob does not include the repo root `contract/`), so
 * reading it in a released package would be ENOENT. `tests/L0/contract/check-contract-single-source.py`
 * asserts item by item in the L0 gate that the two are equal (drift turns red with file:line).
 *
 * Boundary (owner ruling 2026-09-27): the legitimate `aimail` surface = product/repo/framework/CLI
 * name + `~/.aimail` + `AIMAIL_*` environment variables — these are **not** internal agent contract
 * names. This module only constrains the agent-internal **naming** surface: skill/toolset
 * registration names and binding/pointer file names.
 *
 * There are NO endpoint constants any more (2026-11-25): the loopback listener was removed because
 * SSE-V2 delivers by pulling the gateway stream. A host that answers on a local port is not "more
 * deliverable" — the delivery model is `docs/aimail-host-sse-contract-v2.md`. The v1 hermes webhook
 * path pair left the same day with its source-patch adapter.
 */

/** Internal agent skill registration name == SKILL.md frontmatter `name:` (directory name is the same). */
export { AGENT_SKILL_NAME } from './contract-generated.js'

/** Internal agent toolset registration name == SKILL.md frontmatter `toolset:`. */
export { AGENT_TOOLSET_NAME } from './contract-generated.js'

/** Binding file name for each address (systems/{sid}/{cleaned_addr}/agentmail.json). */
export { BINDING_FILE } from './contract-generated.js'

/** System pointer file name (e.g., ~/.pi/.agentmail). */
export { POINTER_FILE } from './contract-generated.js'
