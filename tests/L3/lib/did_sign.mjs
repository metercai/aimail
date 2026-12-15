#!/usr/bin/env node
// L3: obtain AIMail-HttpSig-v1 headers from the installed Node SDK addon (no local HMAC).
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { pathToFileURL } from 'node:url'

function gap(message) {
  console.error(`GAP: ${message}`)
  process.exit(2)
}

const argv = process.argv.slice(2)
const opts = {}
for (let i = 0; i < argv.length; i += 2) {
  const name = argv[i]
  const value = argv[i + 1]
  if (!name?.startsWith('--') || value === undefined) gap(`bad argument list near ${name ?? '<end>'}`)
  opts[name.slice(2)] = value
}
for (const name of ['sdk-root', 'home', 'identity', 'method', 'path']) {
  if (!opts[name]) gap(`missing --${name}`)
}

process.env.AIMAIL_HOME = opts.home
let body
try {
  body = readFileSync(0)
} catch (error) {
  gap(`cannot read request body: ${error?.message ?? error}`)
}

try {
  const native = await import(
    pathToFileURL(join(opts['sdk-root'], 'dist', 'com', 'native.js')).href
  )
  const kernel = native.kernel()
  const raw = kernel.signedHeadersJson(
    opts.identity,
    '',
    opts.method,
    opts.path,
    body.length ? body : null,
    '{}',
  )
  const headers = JSON.parse(raw)
  if (!headers || typeof headers !== 'object' || Array.isArray(headers) || !Object.keys(headers).length) {
    gap('the installed Node SDK returned no DID signature headers (local api-access key unavailable?)')
  }
  process.stdout.write(JSON.stringify(headers))
} catch (error) {
  gap(`the installed Node SDK could not sign with the local DID: ${error?.message ?? error}`)
}
