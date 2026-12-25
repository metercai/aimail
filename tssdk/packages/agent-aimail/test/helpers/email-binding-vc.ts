/**
 * Test-only EmailBindingVC fixture.
 *
 * The TS integration suites run against a fake gateway, but the kernel now verifies the
 * EmailBindingVC proof and its anchor status before it will sign mail. This helper builds the
 * same bytes the did-sdk issuer would: BLAKE2b-256 over the proof-less VC, an
 * `IssuedVc-v1` Ed25519 signature, and a did:key issuer. It is never imported by
 * production code.
 */
import { generateKeyPairSync, randomBytes, sign, type KeyObject } from 'node:crypto'

const MASK = 0xffffffffffffffffn
const IV = [
  0x6a09e667f3bcc908n, 0xbb67ae8584caa73bn, 0x3c6ef372fe94f82bn, 0xa54ff53a5f1d36f1n,
  0x510e527fade682d1n, 0x9b05688c2b3e6c1fn, 0x1f83d9abfb41bd6bn, 0x5be0cd19137e2179n,
] as const
const SIGMA = [
  [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
  [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
  [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
  [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
  [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
  [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
  [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
  [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
  [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
  [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
  [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
  [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
] as const

const B58 = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz'

function read64(bytes: Uint8Array, offset: number): bigint {
  let value = 0n
  for (let i = 7; i >= 0; i -= 1) value = (value << 8n) | BigInt(bytes[offset + i]!)
  return value
}

function write64(bytes: Uint8Array, offset: number, value: bigint): void {
  for (let i = 0; i < 8; i += 1) {
    bytes[offset + i] = Number((value >> BigInt(8 * i)) & 0xffn)
  }
}

function rotr(value: bigint, bits: number): bigint {
  return ((value >> BigInt(bits)) | (value << BigInt(64 - bits))) & MASK
}

function mix(
  v: bigint[], a: number, b: number, c: number, d: number, x: bigint, y: bigint,
): void {
  v[a] = (v[a]! + v[b]! + x) & MASK
  v[d] = rotr(v[d]! ^ v[a]!, 32)
  v[c] = (v[c]! + v[d]!) & MASK
  v[b] = rotr(v[b]! ^ v[c]!, 24)
  v[a] = (v[a]! + v[b]! + y) & MASK
  v[d] = rotr(v[d]! ^ v[a]!, 16)
  v[c] = (v[c]! + v[d]!) & MASK
  v[b] = rotr(v[b]! ^ v[c]!, 63)
}

function compress(
  h: bigint[], block: Uint8Array, offset: number, counter: bigint, last: boolean,
): void {
  const m: bigint[] = []
  for (let i = 0; i < 16; i += 1) m.push(read64(block, offset + i * 8))
  const v = [...h, ...IV]
  v[12] = (v[12]! ^ (counter & MASK)) & MASK
  v[13] = (v[13]! ^ ((counter >> 64n) & MASK)) & MASK
  if (last) v[14] = (v[14]! ^ MASK) & MASK
  for (let round = 0; round < 12; round += 1) {
    const s = SIGMA[round]!
    mix(v, 0, 4, 8, 12, m[s[0]]!, m[s[1]]!)
    mix(v, 1, 5, 9, 13, m[s[2]]!, m[s[3]]!)
    mix(v, 2, 6, 10, 14, m[s[4]]!, m[s[5]]!)
    mix(v, 3, 7, 11, 15, m[s[6]]!, m[s[7]]!)
    mix(v, 0, 5, 10, 15, m[s[8]]!, m[s[9]]!)
    mix(v, 1, 6, 11, 12, m[s[10]]!, m[s[11]]!)
    mix(v, 2, 7, 8, 13, m[s[12]]!, m[s[13]]!)
    mix(v, 3, 4, 9, 14, m[s[14]]!, m[s[15]]!)
  }
  for (let i = 0; i < 8; i += 1) h[i] = (h[i]! ^ v[i]! ^ v[i + 8]!) & MASK
}

/** BLAKE2b-256 (unkeyed), matching did-sdk's `blake2b256`. */
export function blake2b256(data: Uint8Array): Buffer {
  const h = [...IV]
  h[0] = (h[0]! ^ 0x01010020n) & MASK
  let counter = 0n
  let offset = 0
  while (data.length - offset > 128) {
    counter += 128n
    compress(h, data, offset, counter, false)
    offset += 128
  }
  const block = new Uint8Array(128)
  block.set(data.subarray(offset))
  counter += BigInt(data.length - offset)
  compress(h, block, 0, counter, true)
  const out = Buffer.alloc(32)
  for (let i = 0; i < 4; i += 1) write64(out, i * 8, h[i]!)
  return out
}

function base58Encode(bytes: Uint8Array): string {
  let zeros = 0
  while (zeros < bytes.length && bytes[zeros] === 0) zeros += 1
  let value = 0n
  for (const byte of bytes) value = (value << 8n) | BigInt(byte)
  let text = ''
  while (value > 0n) {
    text = B58[Number(value % 58n)]! + text
    value /= 58n
  }
  return '1'.repeat(zeros) + text
}

export interface TestKey {
  did: string
  privateKey: KeyObject
}

/** A fresh did:key Ed25519 identity. */
export function generateTestKey(): TestKey {
  const { privateKey, publicKey } = generateKeyPairSync('ed25519')
  const jwk = publicKey.export({ format: 'jwk' })
  const raw = Buffer.from(jwk.x!, 'base64url')
  const did = `did:key:z${base58Encode(Buffer.concat([Buffer.from([0xed, 0x01]), raw]))}`
  return { did, privateKey }
}

/** Lowercase canonical form used by `email_binding_preimage` for these fixtures. */
export function anchorPayloadHash(
  did: string, email: string, issuerDid: string, keyAgreementPublicKey: string,
): string {
  const preimage = Buffer.from(
    `EmailBinding-v2\n${did}\n${email.trim().toLowerCase()}\n${issuerDid}\n${keyAgreementPublicKey}\n`,
    'utf-8',
  )
  return `blake2b:${blake2b256(preimage).toString('hex')}`
}

interface EmailBindingVcInput {
  subjectDid: string
  email: string
  anchorId: string
  issuer: TestKey
  /** HostID of the address's subject Host, binding the VC to the activated Host. */
  subjectHost: string
}

/**
 * Build a proof-bearing EmailBindingVC for the fake gateway's activation response.
 *
 * The field order is the serialization order did-sdk uses for its signing input. The AIMail
 * workspace enables serde_json's preserve_order feature, so a parsed Value keeps this order.
 */
export function makeEmailBindingVc(input: EmailBindingVcInput): Record<string, unknown> {
  const issuanceDate = new Date(Date.now() - 1000).toISOString().replace(/\.\d{3}Z$/, 'Z')
  // The fake gateway has no separate Host runtime, so its issuer key doubles as the issuer
  // HostDID. The address's real HostID (subjectHost) comes from the kernel's initialized Host.
  const issuerHost = {
    host_id: `host_${'a'.repeat(64)}`,
    host_did: input.issuer.did,
    host_key_binding_hash: `blake2b:${'b'.repeat(64)}`,
    generation: 1,
  }
  const unsigned: Record<string, unknown> = {
    '@context': ['https://www.w3.org/ns/credentials/v2'],
    id: 'urn:uuid:test-email-binding',
    type: ['VerifiableCredential', 'EmailBindingVC'],
    issuer: input.issuer.did,
    issuanceDate,
    credentialSubject: {
      id: input.subjectDid,
      did: input.subjectDid,
      email: input.email,
      profile: 'credential.email-binding-vc/v1',
      issuer_host: issuerHost,
      subject_host: input.subjectHost,
      issuer_did: input.issuer.did,
    },
    credentialStatus: {
      id: `chain:${input.anchorId}`,
      type: 'AnchorStatus',
      anchorId: input.anchorId,
    },
  }
  const hash = blake2b256(Buffer.from(JSON.stringify(unsigned), 'utf-8')).toString('hex')
  const signingInput = `IssuedVc-v1\n${input.issuer.did}\n${input.subjectDid}\nEmailBindingVC\n${hash}`
  const signature = sign(null, Buffer.from(signingInput, 'utf-8'), input.issuer.privateKey)
  const issuedAt = Math.floor(Date.now() / 1000)
  const nonce = randomBytes(32).toString('hex')
  const hostProfile = 'host.execution-proof/v2'
  const hostPurpose = 'credential.email-binding-vc.issue'
  const payloadHash = `blake2b:${blake2b256(Buffer.from(signingInput, 'utf-8')).toString('hex')}`
  const hostSigningInput =
    `HostExecutionProof-v1\n${hostProfile}\n${hostPurpose}\n${payloadHash}\n` +
    `${issuerHost.host_id}\n${issuerHost.host_did}\n${issuerHost.host_key_binding_hash}\n` +
    `${issuerHost.generation}\n${issuedAt}\n${nonce}`
  const hostSignature = sign(null, Buffer.from(hostSigningInput, 'utf-8'), input.issuer.privateKey)
  return {
    ...unsigned,
    proof: {
      type: 'Ed25519Signature2020',
      created: issuedAt,
      verificationMethod: `${input.issuer.did}#key-1`,
      jws: base58Encode(signature),
    },
    host_proof: {
      profile: hostProfile,
      purpose: hostPurpose,
      payload_hash: payloadHash,
      host_id: issuerHost.host_id,
      host_did: issuerHost.host_did,
      host_key_binding_hash: issuerHost.host_key_binding_hash,
      generation: issuerHost.generation,
      issued_at: issuedAt,
      nonce,
      signature: Array.from(hostSignature),
    },
  }
}

/** Sorted-key canonical JSON, matching did-sdk's `keyvault_core::sd::canonical_json`. */
function canonicalJson(value: unknown): string {
  if (value === null || typeof value !== 'object') return JSON.stringify(value)
  if (Array.isArray(value)) return `[${value.map(canonicalJson).join(',')}]`
  const record = value as Record<string, unknown>
  return `{${Object.keys(record).sort().map((key) => `${JSON.stringify(key)}:${canonicalJson(record[key])}`).join(',')}}`
}

/** The anchor body served by the fake gateway's `/api/v1/did/anchor/:id` endpoint. */
export function anchorJson(
  anchorId: string, subjectDid: string, email: string, issuerDid: string,
  keyAgreementPublicKey: string, issuer: TestKey,
): string {
  const value = email.trim().toLowerCase()
  const subject = { kind: 'Email', value }
  const publicPayload = { did: subjectDid, keyAgreementPublicKey }
  const payloadHash = anchorPayloadHash(subjectDid, email, issuerDid, keyAgreementPublicKey)
  const hostId = `host_${'a'.repeat(64)}`
  const hostKeyBindingHash = `blake2b:${'b'.repeat(64)}`
  const issuerHost = {
    host_id: hostId,
    host_did: issuer.did,
    host_key_binding_hash: hostKeyBindingHash,
    generation: 1,
  }
  const claims = {
    anchor_type: { kind: 'EmailBinding' },
    issuer_did: issuerDid,
    payload_hash: payloadHash,
    subject,
    subject_host: hostId,
    service_id: null,
    delegated_by_did: null,
    public_payload: publicPayload,
    issuer_host: issuerHost,
  }
  const evidenceInput = Buffer.from(
    `AnchorHostEvidence-v1\nanchor.email-binding/v2\n${canonicalJson(claims)}\n`,
    'utf-8',
  )
  const proofPayloadHash = `blake2b:${blake2b256(evidenceInput).toString('hex')}`
  const issuedAt = Math.floor(Date.now() / 1000)
  const nonce = randomBytes(32).toString('hex')
  const proofInput = Buffer.from(
    `HostExecutionProof-v1\nhost.execution-proof/v2\nanchor.email-binding.issue\n` +
      `${proofPayloadHash}\n${hostId}\n${issuer.did}\n${hostKeyBindingHash}\n1\n` +
      `${issuedAt}\n${nonce}`,
    'utf-8',
  )
  return JSON.stringify({
    anchor_id: anchorId,
    anchor_type: { kind: 'EmailBinding' },
    submitter_id: 1,
    issuer_did: issuerDid,
    delegated_by_did: null,
    created_at: 1,
    subject,
    profile: 'anchor.email-binding/v2',
    public_payload: publicPayload,
    payload_hash: payloadHash,
    revoked: false,
    valid_until: 0,
    subject_host: hostId,
    issuer_host: issuerHost,
    issuer_host_proof: {
      profile: 'host.execution-proof/v2',
      purpose: 'anchor.email-binding.issue',
      payload_hash: proofPayloadHash,
      host_id: hostId,
      host_did: issuer.did,
      host_key_binding_hash: hostKeyBindingHash,
      generation: 1,
      issued_at: issuedAt,
      nonce,
      signature: Array.from(sign(null, proofInput, issuer.privateKey)),
    },
  })
}

/** A G8-style AttestedAnchor response signed by the test trust root. */
export function attestedAnchor(
  anchorId: string, subjectDid: string, email: string, issuerDid: string,
  keyAgreementPublicKey: string, nonce: string, trustRoot: TestKey, issuer: TestKey,
): Record<string, unknown> {
  const attestedAt = Math.floor(Date.now() / 1000)
  const body = anchorJson(anchorId, subjectDid, email, issuerDid, keyAgreementPublicKey, issuer)
  const signature = sign(
    null,
    Buffer.from(`AnchorProof-v1\n${nonce}\n${attestedAt}\n${body}`, 'utf-8'),
    trustRoot.privateKey,
  )
  return {
    anchor_json: body,
    proof: {
      version: 1,
      nonce,
      attested_at: attestedAt,
      signer: trustRoot.did,
      signature: signature.toString('hex'),
    },
  }
}
