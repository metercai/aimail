#!/usr/bin/env node
/**
 * agent-aimail host-init — explicit first-enable Host provisioning.
 *
 * This is the host-adapter setup command that a host-native install/setup invokes after the
 * package is installed. Normal host startup only opens an existing Host; it never initializes.
 * The command calls did-sdk's initializeHostIdentity with the host adapter's profile home.
 *
 * usage: agent-aimail-host-init --host-home <host-profile-home> [--if-missing]
 *        [--trust-roots-file <json>]
 */
import { existsSync } from 'node:fs'
import { join, resolve } from 'node:path'

function usage() {
  console.error('usage: agent-aimail-host-init --host-home <host-profile-home> [--if-missing] [--trust-roots-file <json>]')
  process.exit(2)
}

const args = process.argv.slice(2)
let hostHome = ''
let ifMissing = false
let trustRootsFile = ''
for (let i = 0; i < args.length; i += 1) {
  const arg = args[i]
  if (arg === '--if-missing') ifMissing = true
  else if (arg === '--host-home') {
    hostHome = args[i + 1] ?? ''
    i += 1
  } else if (arg === '--trust-roots-file') {
    trustRootsFile = args[i + 1] ?? ''
    i += 1
  } else usage()
}
if (!hostHome.trim()) usage()
const home = resolve(hostHome)
const mod = await import(new URL('../dist/com/host-identity.js', import.meta.url).href)
if (ifMissing) {
  // The Host state lives in did-sdk's Host store, not under the retired .aimail-host path.
  // Opening it is the authoritative "already initialized" probe here: this CLI runs before the
  // host process starts, so it never contends with a live Host main.
  try {
    const identity = await mod.openHostIdentity(home)
    console.log(JSON.stringify({
      initialized: false,
      reason: 'existing',
      host_id: identity.host_id,
      host_did: identity.host_did,
    }))
    process.exit(0)
  } catch {
    // Missing/invalid state? Fall through to the explicit initialize call, which reports the
    // authoritative failure for a corrupt Host.
  }
}
try {
  const identity = await mod.initializeHostIdentity(home, trustRootsFile || undefined)
  console.log(JSON.stringify({
    initialized: true,
    host_id: identity.host_id,
    host_did: identity.host_did,
  }))
} catch (error) {
  console.error(JSON.stringify({
    initialized: false,
    error: error instanceof Error ? error.message : String(error),
  }))
  process.exit(1)
}
