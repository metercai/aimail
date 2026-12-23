#!/usr/bin/env node
/**
 * L2 fixture support: explicitly provision one Host in a host profile home.
 *
 * Normal host startup only opens the Host; the test harness must provide that first
 * explicit initialization. The host's SDK dist is passed in so this helper works before
 * a host process (and its resolver) has started. `--if-missing` makes multi-container
 * journeys idempotent: only the first container touching a persistent home initializes
 * it, while a corrupt/partial state still fails closed in the host's own open call.
 *
 * usage: node host_init.mjs <sdk-dist> <host-home> [--if-missing]
 */
import { existsSync } from 'node:fs'
import { join, resolve } from 'node:path'
import { pathToFileURL } from 'node:url'

function usage() {
  console.error('usage: node host_init.mjs <sdk-dist> <host-home> [--if-missing]')
  process.exit(2)
}

const ifMissing = process.argv.includes('--if-missing')
const positional = process.argv.slice(2).filter((arg) => arg !== '--if-missing')
if (positional.length !== 2) usage()

const dist = resolve(positional[0])
const home = resolve(positional[1])
const state = join(home, '.aimail-host', 'host-state.json')
if (ifMissing && existsSync(state)) {
  console.log(JSON.stringify({ initialized: false, reason: 'existing' }))
  process.exit(0)
}

const modulePath = join(dist, 'com', 'host-identity.js')
if (!existsSync(modulePath)) {
  console.error(`[host_init] SDK dist missing ${modulePath}`)
  process.exit(2)
}
const mod = await import(pathToFileURL(modulePath).href)
const identity = await mod.initializeHostIdentity(home)
console.log(
  JSON.stringify({
    initialized: true,
    host_id: identity.host_id,
    host_did: identity.host_did,
  }),
)
