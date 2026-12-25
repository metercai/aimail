// Deterministic M3 L2 host driver (TypeScript SDK).
//
// One process, one operation, one JSON line on stdout. Every operation calls the SAME handler /
// kernel entry the shipped host plugin calls, with the host's HOME and profile context:
//   send        -> the send_mail tool handler (tool-spec + wrapper + native send)
//   bind        -> the aimail_address bind handler (new address activation)
//   did-request -> the kernel's DID HTTP signature for one request, then the request itself
//
// No model turn is involved: s10/s11/s12 exercise product semantics, not whether a model emitted a
// tool call. Arguments arrive as a JSON file so a body/canary with quotes cannot break shell quoting.
import fs from 'node:fs'
import path from 'node:path'
import { pathToFileURL } from 'node:url'

const mode = process.argv[2]
const argsPath = process.argv[3]
const args = argsPath ? JSON.parse(fs.readFileSync(argsPath, 'utf8')) : {}

function fail(error) {
  console.log(JSON.stringify({ ok: false, error: String(error && error.message ? error.message : error) }))
  process.exit(0)
}

async function importTools(dist) {
  return import(pathToFileURL(path.join(dist, 'tools', 'tool-registry.js')).href)
}

function readBinding(home, email) {
  const systems = path.join(home, 'systems')
  const want = String(email || '').trim().toLowerCase()
  let fallback = null
  try {
    for (const s of fs.readdirSync(systems)) {
      for (const a of fs.readdirSync(path.join(systems, s))) {
        const p = path.join(systems, s, a, 'agentmail.json')  // contract-allowed: in-container fixture glob
        if (!fs.existsSync(p)) continue
        const d = JSON.parse(fs.readFileSync(p, 'utf8'))
        if (want && String(d.email || '').toLowerCase() === want) return { cfg: d, path: p }
        if (!fallback) fallback = { cfg: d, path: p }
      }
    }
  } catch { /* no binding yet */ }
  return want ? null : fallback
}

try {
  process.env.AIMAIL_HOME = args.home || process.env.AIMAIL_HOME || ''
  if (args.dist) process.env.TSSDK_DIST = args.dist
  if (args.host_home) process.env.AIMAIL_AGENT_HOME = args.host_home
  if (args.address_model) process.env.AIMAIL_HOST_ADDRESS_MODEL = args.address_model
  process.chdir(args.cwd || process.cwd())

  if (mode === 'send') {
    const found = readBinding(args.home, args.email)
    if (!found) throw new Error(`no binding for ${args.email} under ${args.home}`)
    const { cfg } = found
    const mod = await importTools(args.dist)
    const def = mod.AGENT_TOOL_DEFS.find((t) => t.name === 'send_mail')
    if (!def) throw new Error('send_mail not in the tool spec')
    const toolArgs = {
      to: args.to,
      subject: args.subject,
      body: args.body,
      security_level: args.security_level || 'plain',
    }
    if (args.cc) toolArgs.cc = args.cc
    if (args.attachment) toolArgs.attachments = [args.attachment]
    const result = await def.handler({ systemId: cfg.system_id, email: cfg.email }, toolArgs)
    console.log(JSON.stringify({ ok: true, result }))
  } else if (mode === 'bind') {
    const mod = await importTools(args.dist)
    const def = mod.AGENT_TOOL_DEFS.find((t) => t.name === 'aimail_address')
    if (!def) throw new Error('aimail_address not in the tool spec')
    // This deterministic driver is a separate process beside the live host main. In the disposable
    // L2 container only, drop the advisory main-lock file so the driver can open the same Host home
    // and obtain its signing context (HostBinding acceptance requires the HostRuntime, not a
    // read-only identity view). Production paths never do this.
    const agentHome = process.env.AIMAIL_AGENT_HOME
    if (agentHome) {
      try { fs.unlinkSync(path.join(agentHome, '.did_host', 'home.lock')) } catch {}
    }
    const toolArgs = {
      action: 'bind',
      code: args.code,
      email: args.email,
      gateway_url: args.gateway,
    }
    if (args.workspace) toolArgs.workspace_path = args.workspace
    const result = await def.handler({}, toolArgs)
    const found = readBinding(args.home, args.email)
    console.log(JSON.stringify({ ok: true, result, binding: found ? found.cfg : null, binding_path: found ? found.path : null }))
  } else if (mode === 'did-request') {
    const native = await import(pathToFileURL(path.join(args.dist, 'com', 'native.js')).href)
    const method = String(args.method || 'GET').toUpperCase()
    const requestBody = args.body === undefined || args.body === null
      ? null
      : Buffer.from(typeof args.body === 'string' ? args.body : JSON.stringify(args.body))
    const headerText = native.kernel().signedHeadersJson(
      String(args.email || ''), '', method, args.path, requestBody, '{}',
    )
    const headers = JSON.parse(headerText)
    const response = await fetch(String(args.gateway).replace(/\/+$/, '') + args.path, {
      method,
      headers,
      ...(requestBody && method !== 'GET' && method !== 'HEAD' ? { body: requestBody } : {}),
    })
    const text = await response.text()
    let body
    try { body = JSON.parse(text) } catch { body = text }
    // The signature itself is not evidence; keep the shape, drop the bearer-like value.
    const summary = {}
    for (const [k, v] of Object.entries(headers)) {
      if (/signature/i.test(k)) summary[k] = '<present>'
      else summary[k] = v
    }
    console.log(JSON.stringify({ ok: true, status: response.status, body, headers: summary }))
  } else {
    throw new Error(`unknown mode ${mode}`)
  }
} catch (error) {
  fail(error)
}
