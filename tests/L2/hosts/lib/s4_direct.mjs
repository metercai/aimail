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
const mod = await import(pathToFileURL(process.env.TSSDK_DIST + "/tools/tool-registry.js").href)
const tool = mod.AGENT_TOOL_DEFS.find(function (t) { return t.name === "aimail_address" })
const args = { action: "bind", code: code, email: email, gateway_url: (cfg && cfg.gateway_url) || gw }
if (cfg && cfg.workspace_path) args.workspace_path = cfg.workspace_path
// A standalone helper process would otherwise derive the AgentSystemId from the OS home and write a
// DIFFERENT group for the second address (measured 2026-12-06: one host, two asids, S9 probe 200).
// The first binding's id is the gateway-registered group; pin the second address to it.
if (cfg && cfg.agent_system_id) process.env.AIMAIL_AGENT_SYSTEM_ID = cfg.agent_system_id
const r = await tool.handler({}, args)
console.log(JSON.stringify(r))
