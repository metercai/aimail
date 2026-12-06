/**
 * v1 API signature and the small hash helper its callers share.
 *
 * The signature itself is the kernel's (`aimail-auth`, via `signV1Bytes`); the raw API key still never
 * crosses the wire, and the caller still adds `X-Api-Identity` separately.
 */
import { createHash } from 'node:crypto'

import { kernel } from '../com/native.js'

export function sha256Hex(input: string | Uint8Array): string {
  return createHash('sha256').update(input).digest('hex')
}

/**
 * The v1 signature headers, computed by the kernel.
 *
 * `path` MUST be the exact request target (path + query, URL-encoded) sent on the wire, so the server
 * re-computes the identical base string. `timestampMs` is for tests (a fixed vector); production leaves
 * it out and the kernel uses the wall clock. An empty key yields `null` — the caller then sends no
 * signature headers at all and the gateway decides what that means.
 *
 * S7-L1: this was the third implementation of the same base string (Python, Rust, here), kept in step by
 * a test that spawned Python from TypeScript to diff them. It now calls `signV1Bytes`, which takes the
 * body as **bytes**: a `Uint8Array` passed as a string would be re-encoded, and any non-UTF-8 byte would
 * come back as a replacement character — a different hash and a signature the gateway rejects.
 */
export const computeApiSignature = (
  apiKey: string,
  method: string,
  path: string,
  body: Uint8Array | string = new Uint8Array(0),
  timestampMs?: number,
): { timestamp: string; signature: string } | null => {
  if (!apiKey) return null
  const bytes = typeof body === 'string' ? new TextEncoder().encode(body) : body
  const signed = kernel().signV1Bytes(
    apiKey,
    method,
    path,
    Buffer.from(bytes),
    timestampMs ?? Date.now(),
  )
  return signed ? { timestamp: signed[0]!, signature: signed[1]! } : null
}
