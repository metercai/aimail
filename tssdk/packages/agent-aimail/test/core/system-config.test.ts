/**
 * System gateway config reads only expose current connection facts. Legacy credential/endpoint
 * fields on old files are stripped; DID/system fields stay intact.
 */
import { describe, it, expect, beforeEach, afterEach } from 'vitest'
import { promises as fs } from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import { readSystemConfig } from '../../src/com/system-config.js'

let home: string
let prevHome: string | undefined

beforeEach(async () => {
  home = await fs.mkdtemp(path.join(os.tmpdir(), 'aimail-system-config-'))
  prevHome = process.env.AIMAIL_HOME
  process.env.AIMAIL_HOME = home
})

afterEach(async () => {
  if (prevHome === undefined) delete process.env.AIMAIL_HOME
  else process.env.AIMAIL_HOME = prevHome
  await fs.rm(home, { recursive: true, force: true })
})

describe('readSystemConfig', () => {
  it('strips legacy credential/endpoint fields while keeping current DID facts', async () => {
    const sid = 'system-legacy'
    const dir = path.join(home, 'systems', sid)
    await fs.mkdir(dir, { recursive: true })
    await fs.writeFile(
      path.join(dir, 'aimail_gateway.json'),
      JSON.stringify({
        gateway_url: 'http://gateway.test',
        system_id: sid,
        did_mail: 'did:key:current-mail',
        admin_key: 'legacy-admin',
        api_key: 'legacy-api-key',
        system_key: 'legacy-system',
        product_code: 'legacy-product',
        webhook_url: 'http://hook.test/inbound',
        webhook_secret: 'legacy-secret',
        webhook_host: 'hook.test:1234',
      }),
    )

    const cfg = await readSystemConfig(sid)
    expect(cfg.gateway_url).toBe('http://gateway.test')
    expect(cfg.did_mail).toBe('did:key:current-mail')
    for (const legacy of [
      'admin_key', 'api_key', 'system_key', 'product_code',
      'webhook_url', 'webhook_secret', 'webhook_host',
    ]) {
      expect(legacy in cfg).toBe(false)
    }
  })
})
