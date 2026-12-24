/**
 * prompt_rules contract (TS side, isomorphic to pysdk tests/test_prompt_rules.py).
 *
 * Ruling 2026-09-23:
 *   ① Fields = subject/body/sender/recipient inclusion match (case-insensitive);
 *      Multiple keywords within a field = OR, between fields = AND
 *   ② name={10-99 sequence}_{filename}; actual loading depends on rule.file
 *   ③ Chain order is fixed: [WHOAMI] > welcome > board > X-AIMail-Prompt header >
 *      local rules (name alphabetical order, stop at first hit); hit but file missing (including common fallback none)
 *      ⇒ WARN continue; no layer blocks delivery
 *   ④ Key prompt_rules (stored in agentmail.json, only that agent)
 *   ⑦ header is gateway extension point: dual source payload.headers / HTTP header param, case-insensitive
 */
import { beforeAll, beforeEach, afterAll, describe, it, expect, vi } from 'vitest'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import { readPromptRules, promptRuleMatches } from '../../src/com/preprocess.js'
import { cleanAddr } from '../../src/com/config.js'
import type { AgentConfig, InboundPayload } from '../../src/com/types.js'

const SYSTEM_ID = 'system-test'
const AGENT_EMAIL = 'agent1@token.tm'
const FAKE_GATEWAY = 'http://127.0.0.1:9'
const CTX = { systemId: SYSTEM_ID, email: AGENT_EMAIL }

let home: string

async function writeAgentConfig(extra: Record<string, unknown> = {}): Promise<void> {
  const cfg = {
    email: AGENT_EMAIL,
    gateway_url: FAKE_GATEWAY,
    domain: 'token.tm',
    system_id: SYSTEM_ID,
    did_mail: 'did:key:test-mail',
    key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
    ...extra,
  }
  const dir = path.join(home, 'systems', SYSTEM_ID, cleanAddr(AGENT_EMAIL))
  await fs.mkdir(dir, { recursive: true, mode: 0o700 })
  await fs.writeFile(path.join(dir, 'agentmail.json'), JSON.stringify(cfg, null, 2) + '\n', { mode: 0o600 })
}

function mail(over: Partial<InboundPayload>): InboundPayload {
  return {
    mail_id: 'm-1',
    message_id: '<mid-1@token.tm>',
    subject: 'quarterly review',
    body: 'please review the numbers',
    to: [AGENT_EMAIL],
    from: 'boss@corp.com',
    ...over,
  }
}

async function roleDir(): Promise<string> {
  const d = path.join(home, 'systems', SYSTEM_ID, 'board', 'role_prompt')
  await fs.mkdir(d, { recursive: true })
  return d
}

function cfgOf(prompt_rules?: unknown): AgentConfig {
  return {
    email: AGENT_EMAIL,
    gateway_url: FAKE_GATEWAY,
    domain: 'token.tm',
    system_id: SYSTEM_ID,
    did_mail: 'did:key:test-mail',
    key_agreement_public_key: 'BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc',
    ...(prompt_rules !== undefined ? { prompt_rules } : {}),
  } as AgentConfig
}

beforeAll(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-pr-'))
  process.env.AIMAIL_HOME = home
})

beforeEach(async () => {
  await fs.rm(home, { recursive: true, force: true })
  await fs.mkdir(home, { recursive: true })
  process.env.AIMAIL_HOME = home
  await writeAgentConfig()
})

afterAll(async () => {
  vi.unstubAllGlobals()
  await fs.rm(home, { recursive: true, force: true })
  delete process.env.AIMAIL_HOME
})

describe('promptRuleMatches (① field-internal OR / cross-field AND)', () => {
  const rule = { name: '10_a', file: 'a', subject: ['[incident]', '告警'], sender: ['ops@x.com'] }
  it('OR inside a field, case-insensitive, AND across fields', () => {
    expect(promptRuleMatches(rule, '[INCIDENT] cluster down', '', 'ops@x.com', '')).toBe(true)
    expect(promptRuleMatches(rule, '集群有告警', '', 'OPS@X.COM', '')).toBe(true)
    expect(promptRuleMatches(rule, 'plain mail', '', 'ops@x.com', '')).toBe(false)
    expect(promptRuleMatches(rule, '[incident]', '', 'boss@corp.com', '')).toBe(false)
  })
  it('absent field skips; empty list = not given; wrong type = no match', () => {
    expect(promptRuleMatches({ name: '10_a', file: 'a', sender: ['boss@'] } as never, 'anything', '', 'boss@corp.com', '')).toBe(true)
    expect(promptRuleMatches({ name: '10_a', file: 'a', subject: [], sender: ['boss@'] } as never, 'anything', '', 'boss@corp.com', '')).toBe(true)
    expect(promptRuleMatches({ name: '10_a', file: 'a', subject: { k: 1 } } as never, 'x', '', '', '')).toBe(false)
  })
})

describe('readPromptRules (②③ loader filter + name order)', () => {
  it('drops bad items and sorts by name (serial order)', () => {
    const out = readPromptRules(cfgOf([
      { name: '12_incident', file: 'incident', subject: ['x'] },
      { name: '10_audit', file: 'audit', body: ['a'] },
      { name: '09_bad_serial', file: 'bad', subject: ['x'] },
      { name: '13_nofile', subject: ['x'] },
      { name: '14_off', file: 'off', subject: ['x'], enabled: false },
      { name: '15_nofield', file: 'nf' },
      { name: '16_badtype', file: 'bt', subject: 123 },
      'not-an-object',
    ]))
    expect(out.map((r) => r.name)).toEqual(['10_audit', '12_incident'])
  })
  it('missing key / no config → [] (never throws)', () => {
    expect(readPromptRules(cfgOf())).toEqual([])
    expect(readPromptRules(cfgOf(null))).toEqual([])
    expect(readPromptRules(cfgOf('nope'))).toEqual([])
  })
})
