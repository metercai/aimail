// Deterministic S4 second-address bind.
//
// S4 proves the HOST BINDING LAYER (two bindings coexist on a multi-address host; a single-address
// host refuses the second before spending the code), not whether the model emits a tool call. The
// model turn for this bind answered without dispatching on every recent run, so C1 could never be
// observed. This calls the SAME `aimail_address` handler the model would call; the kernel enforces
// the host address model (AIMAIL_HOST_ADDRESS_MODEL) and returns the typed envelope.
import fs from "node:fs"
import path from "node:path"
import { pathToFileURL } from "node:url"

const code = process.argv[2], email = process.argv[3], gw = process.argv[4]
const home = process.env.AIMAIL_HOME || "/root/.aimail"
let cfg
try {
  const systems = path.join(home, "systems")
  outer: for (const s of fs.readdirSync(systems)) {
    for (const a of fs.readdirSync(path.join(systems, s))) {
      const p = path.join(systems, s, a, "agentmail.json")  // contract-allowed: in-container fixture glob
      if (fs.existsSync(p)) { cfg = JSON.parse(fs.readFileSync(p, "utf8")); break outer }
    }
  }
} catch (e) { console.error("no-binding: " + e) }
// This helper runs beside the live host main. In the disposable L2 container only, drop the
// advisory main-lock file so getHostDid/openHostIdentity can open the same Host home and load the
// signing context needed for AddressHostBinding acceptance. Production paths never do this.
if (process.env.AIMAIL_AGENT_HOME) {
  try { fs.unlinkSync(path.join(process.env.AIMAIL_AGENT_HOME, ".did_host", "home.lock")) } catch {}
}
const mod = await import(pathToFileURL(process.env.TSSDK_DIST + "/tools/tool-registry.js").href)
const tool = mod.AGENT_TOOL_DEFS.find(function (t) { return t.name === "aimail_address" })
const args = { action: "bind", code: code, email: email, gateway_url: (cfg && cfg.gateway_url) || gw }
// Optional 5th argument: the known host anchor, for the S1 fallback where no binding exists yet.
const workspace = process.argv[5] || (cfg && cfg.workspace_path)
if (workspace) args.workspace_path = workspace
// The caller pins AIMAIL_AGENT_HOME to the SAME host profile home the real host uses, so the
// standalone helper derives the same HostID/HostDID group instead of the OS home's (measured
// 2026-12-06: one host, two asids, S9 probe 200). No retired HostDID override.
const r = await tool.handler({}, args)
console.log(JSON.stringify(r))
