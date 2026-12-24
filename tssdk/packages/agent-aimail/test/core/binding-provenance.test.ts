/**
 * Binding provenance — the anti-forgery judgement (see src/core/binding-provenance.ts).
 *
 * What this file is really about: a binding file is a CACHE of a capability, not the capability
 * itself. The capability is the agent-scope key the gateway issued when an activation code was
 * consumed, and every pull is authenticated with it — so a hand-written binding file buys
 * nothing: without a real key the gateway answers 401, and with a real key for that address it is
 * exactly what an activation would have granted (the gateway resolves the address from the key, so
 * a forged `email` field fetches nothing).
 *
 * What was missing is the *diagnostic* half: a half-invented file (no HostDID, no expiry, no
 * proof it ever went through activation) armed silently. The activation path now stamps
 * `binding_source` + `activated_at`, and this suite pins both the stamp and the judgement. The
 * judgement is unconditional — there is no switch and no "compat" mode (nothing has shipped yet, so
 * an unstamped binding is hand-written or a writer bug, never a legacy artefact).
 */
import { describe, expect, test } from 'vitest'

import {
  BINDING_SOURCE_ACTIVATION,
  bindingProvenance,
  bindingVerdict,
  isRefusedByGateway,
  refuseBindingAfterGatewayRejection,
  resetGatewayRejections,
} from '../../src/com/binding-provenance.js'
import { HOST_ID, WORKSPACE_BINDING } from '../helpers/anchor.js'

const ACTIVATED = {
  email: 'agent@example.com',
  gateway_url: 'https://gw.test',
  domain: 'example.com',
  system_id: 'sys-1',
  host_did: 'z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1',
  host_id: HOST_ID,
  workspace_binding: WORKSPACE_BINDING,
  mapping_version: 1,
  did_mail: 'did:key:test-mail',
  key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
  agent_id: 'agent',
  binding_source: BINDING_SOURCE_ACTIVATION,
  activated_at: '2026-11-25T10:00:00.000Z',
}

describe('binding provenance', () => {
  test('a binding minted by the activation chain is proven', () => {
    expect(bindingProvenance(ACTIVATED)).toEqual({ ok: true, reason: '' })
  })

  test('no stamp ⇒ not proven (the hand-written case)', () => {
    const { binding_source: _drop, ...handWritten } = ACTIVATED
    const v = bindingProvenance(handWritten)
    expect(v.ok).toBe(false)
    expect(v.reason).toMatch(/no activation stamp/)
  })

  test('a forged/unknown stamp is refused, not trusted', () => {
    const v = bindingProvenance({ ...ACTIVATED, binding_source: 'register-address' })
    expect(v.ok).toBe(false)
    expect(v.reason).toMatch(/unknown binding_source/)
  })

  test('a stamp without a timestamp does not count as proof', () => {
    expect(bindingProvenance({ ...ACTIVATED, activated_at: '' }).ok).toBe(false)
    expect(bindingProvenance({ ...ACTIVATED, activated_at: 'not-a-date' }).ok).toBe(false)
  })

  test('the DID binding fields are required, so a stub cannot pass by adding a stamp', () => {
    for (const field of [
      'email', 'gateway_url', 'domain', 'system_id', 'host_did',
      'host_id', 'workspace_binding', 'did_mail', 'key_agreement_public_key', 'agent_id', 'mapping_version',
    ]) {
      const partial: Record<string, unknown> = { ...ACTIVATED }
      delete partial[field]
      const v = bindingProvenance(partial)
      expect(v.ok, `${field} must be required`).toBe(false)
      expect(v.reason).toContain(field)
    }
  })

  test('the new Host/workspace fields must be valid, not merely present', () => {
    for (const override of [
      { host_id: 'host_ABC' },
      { workspace_binding: 'A'.repeat(64) },
      { mapping_version: 0 },
    ]) {
      const v = bindingProvenance({ ...ACTIVATED, ...override })
      expect(v.ok, JSON.stringify(override)).toBe(false)
      expect(v.reason).toContain(Object.keys(override)[0])
    }
  })

  test('an absent binding is "not proven" rather than a crash', () => {
    expect(bindingProvenance(undefined).ok).toBe(false)
    expect(bindingProvenance(null).ok).toBe(false)
  })

  test('there is no escape hatch: an env variable cannot re-enable an unstamped binding', () => {
    // Guards the removal itself — a future "compat switch" would have to delete this test.
    process.env.AIMAIL_STRICT_BINDING = '0'
    const { binding_source: _drop, ...handWritten } = ACTIVATED
    try {
      expect(bindingProvenance(handWritten).ok).toBe(false)
    } finally {
      delete process.env.AIMAIL_STRICT_BINDING
    }
  })
})

describe('the kernel verdict (the FFI path both SDKs share)', () => {
  test('carries scope, provenance and both admission answers', () => {
    const verdict = bindingVerdict(ACTIVATED, 'z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1', false)
    expect(verdict).not.toBeNull()
    expect(verdict!.v1).toBe(false)
    expect(verdict!.v2).toBe(true)
    expect(verdict!.agent_scope).toBe(true)
    expect(verdict!.provenance).toEqual({ ok: true, reason: '' })
    expect(verdict!.groupable).toEqual({ ok: true, code: '', detail: '' })
    expect(verdict!.armable).toEqual({ ok: true, code: '', detail: '' })
  })

  test('a paused binding is groupable but not armable', () => {
    const verdict = bindingVerdict({ ...ACTIVATED, paused: true }, 'z6MkgBP4vw43KWg2aFubmxLMWojscZguXcyXXPxcD4f8FXv1', false)
    expect(verdict!.groupable.ok).toBe(true)
    expect(verdict!.armable).toEqual({ ok: false, code: 'paused', detail: 'paused' })
  })

  test('refusal tokens are the kernel predicates the adapters report', () => {
    expect(bindingVerdict({ ...ACTIVATED, key_agreement_public_key: '' })!.groupable.code).toBe('not-agent-scope')
    expect(bindingVerdict(ACTIVATED, 'z6Mkp1GM6Cpf7LUSKxSssfGMfX7uENJD3xG6yRS7yKyAQUrS', false)!.groupable.code).toBe('other-host-did')
    expect(bindingVerdict(ACTIVATED, '', true)!.groupable.code).toBe('refused-by-gateway')
    const unproven = bindingVerdict({ ...ACTIVATED, binding_source: '' }, '', false)!
    expect(unproven.groupable.code).toBe('not-provenanced')
    expect(unproven.groupable.detail).toBe(unproven.provenance.reason)
    expect(bindingVerdict(undefined)).toBeNull()
  })
})

describe('gateway verdict (the authority) is reflected into arming', () => {
  test('a key the gateway rejected stops being armable', () => {
    const email = 'agent@example.com'
    expect(isRefusedByGateway(email)).toBe(false)
    refuseBindingAfterGatewayRejection(email)
    expect(isRefusedByGateway(email.toUpperCase())).toBe(true) // case-insensitive
    resetGatewayRejections()
    expect(isRefusedByGateway(email)).toBe(false)
  })

  test('one rejected address does not taint another', () => {
    refuseBindingAfterGatewayRejection('other@example.com')
    expect(isRefusedByGateway('agent@example.com')).toBe(false)
    resetGatewayRejections()
  })
})
