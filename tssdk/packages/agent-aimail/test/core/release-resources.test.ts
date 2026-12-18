import { describe, expect, test, beforeAll, afterAll } from 'vitest'
import * as fs from 'node:fs'
import * as os from 'node:os'
import * as path from 'node:path'
import { releaseResources, releaseAllSystems, AIMAIL_HOME } from '../../src/com/index.js'

/** Board layout expected by the preprocess chain after release. */
const EXPECTED_DIRS = ['role_prompt']   // 2026-09-25: zh/soul dirs removed (no consumer)
const EXPECTED_COUNT = {
  role_prompt: 6, // incl. role_calibrator
}

let tmpHome: string
let sdkBoard: string

beforeAll(() => {
  tmpHome = fs.mkdtempSync(path.join(os.tmpdir(), 'aimail-rel-'))
  process.env.AIMAIL_HOME = tmpHome
  // fake SDK resources (mirrors the shipped resources/board layout)
  sdkBoard = path.join(tmpHome, 'sdk-resources', 'board')
  const perDir: Record<string, number> = { role_prompt: 6 }
  for (const [sub, n] of Object.entries(perDir)) {
    const d = path.join(sdkBoard, sub)
    fs.mkdirSync(d, { recursive: true })
    for (let i = 0; i < n; i++) {
      fs.writeFileSync(path.join(d, i === 0 && sub === 'role_prompt' ? 'role_calibrator.md' : `file${i}.md`), `# ${sub} ${i}`)
    }
  }
})

afterAll(() => {
  fs.rmSync(tmpHome, { recursive: true, force: true })
  delete process.env.AIMAIL_HOME
})

describe('releaseResources', () => {
  test('releases the board role-prompt dir into the system config dir', () => {
    const r = releaseResources({ systemId: 'sys-a', boardRoot: sdkBoard })
    expect(r.copied).toBeGreaterThanOrEqual(6)
    expect(fs.existsSync(path.join(AIMAIL_HOME(), 'systems', 'sys-a', 'board'))).toBe(true)
    for (const d of EXPECTED_DIRS) {
      const dir = path.join(AIMAIL_HOME(), 'systems', 'sys-a', 'board', d)
      // The release manifest (`.aimail-resources.json`) lives in the same directory, as in
      // the Python implementation; count the shipped markdown resources.
      expect(fs.readdirSync(dir).filter((name) => name.endsWith('.md')).length)
        .toBe(EXPECTED_COUNT[d as keyof typeof EXPECTED_COUNT])
      expect(fs.existsSync(path.join(dir, '.aimail-resources.json'))).toBe(true)
    }
    // en default dir holds role_calibrator
    expect(fs.existsSync(path.join(AIMAIL_HOME(), 'systems', 'sys-a', 'board', 'role_prompt', 'role_calibrator.md'))).toBe(true)
  })

  test('idempotent: second release copies nothing (keeps user mtimes)', () => {
    releaseResources({ systemId: 'sys-a', boardRoot: sdkBoard })
    const r2 = releaseResources({ systemId: 'sys-a', boardRoot: sdkBoard })
    expect(r2.copied).toBe(0)
  })

  test('never overwrites a user-personalized (newer) file', () => {
    const dst = path.join(AIMAIL_HOME(), 'systems', 'sys-a', 'board', 'role_prompt', 'file0.md')
    const personalized = '# personalized by user\n'
    fs.writeFileSync(dst, personalized)
    // bump mtime into the future
    const t = Date.now() / 1000 + 60
    fs.utimesSync(dst, t, t)
    releaseResources({ systemId: 'sys-a', boardRoot: sdkBoard })
    expect(fs.readFileSync(dst, 'utf8')).toBe(personalized)
  })

  test('releaseAllSystems covers every existing system dir', () => {
    fs.mkdirSync(path.join(AIMAIL_HOME(), 'systems', 'sys-b'), { recursive: true })
    const results = releaseAllSystems(sdkBoard)
    const sids = results.map((r) => path.basename(path.dirname(r.boardDir)))
    expect(sids).toContain('sys-b')
    expect(sids).toContain('sys-a')
  })
})

describe('releaseResources content manifest (H-10)', () => {
  function boardWith(name: string, text: string): string {
    const root = path.join(tmpHome, `sdk-${name}`, 'board')
    fs.mkdirSync(path.join(root, 'role_prompt'), { recursive: true })
    fs.writeFileSync(path.join(root, 'role_prompt', 'common.md'), text)
    return root
  }

  test('upgrades when the SDK source changes and the user did not edit the file', () => {
    const board = boardWith('upgrade', 'v1\n')
    const r1 = releaseResources({ systemId: 'sys-upgrade', boardRoot: board })
    expect(r1.copied).toBe(1)
    fs.writeFileSync(path.join(board, 'role_prompt', 'common.md'), 'v2\n')
    const r2 = releaseResources({ systemId: 'sys-upgrade', boardRoot: board })
    expect(r2.updated).toBe(1)
    expect(r2.copied).toBe(0)
    const dst = path.join(AIMAIL_HOME(), 'systems', 'sys-upgrade', 'board', 'role_prompt', 'common.md')
    expect(fs.readFileSync(dst, 'utf8')).toBe('v2\n')
  })

  test('upgrades even when the shipped source mtime is older than the installed target', () => {
    const board = boardWith('mtime', 'v1\n')
    releaseResources({ systemId: 'sys-mtime', boardRoot: board })
    const dst = path.join(AIMAIL_HOME(), 'systems', 'sys-mtime', 'board', 'role_prompt', 'common.md')
    const future = Date.now() / 1000 + 600
    fs.utimesSync(dst, future, future)
    fs.writeFileSync(path.join(board, 'role_prompt', 'common.md'), 'v2\n')
    const old = Date.now() / 1000 - 600
    fs.utimesSync(path.join(board, 'role_prompt', 'common.md'), old, old)
    const r = releaseResources({ systemId: 'sys-mtime', boardRoot: board })
    expect(r.updated).toBe(1)
    expect(fs.readFileSync(dst, 'utf8')).toBe('v2\n')
  })

  test('never overwrites a user-edited file even when the shipped source is newer', () => {
    const board = boardWith('personalized', 'v1\n')
    releaseResources({ systemId: 'sys-personalized', boardRoot: board })
    const dst = path.join(AIMAIL_HOME(), 'systems', 'sys-personalized', 'board', 'role_prompt', 'common.md')
    fs.writeFileSync(dst, '# my own prompt\n')
    const src = path.join(board, 'role_prompt', 'common.md')
    fs.writeFileSync(src, 'v2\n')
    const future = Date.now() / 1000 + 600
    fs.utimesSync(src, future, future)
    const r = releaseResources({ systemId: 'sys-personalized', boardRoot: board })
    expect(r.updated).toBe(0)
    expect(r.skipped).toBe(1)
    expect(fs.readFileSync(dst, 'utf8')).toBe('# my own prompt\n')
  })

  test('backfills the manifest for an identical pre-manifest install so the next upgrade applies', () => {
    const board = boardWith('backfill', 'v1\n')
    const dir = path.join(AIMAIL_HOME(), 'systems', 'sys-backfill', 'board', 'role_prompt')
    fs.mkdirSync(dir, { recursive: true })
    const dst = path.join(dir, 'common.md')
    fs.writeFileSync(dst, 'v1\n')

    const r1 = releaseResources({ systemId: 'sys-backfill', boardRoot: board })
    expect(r1).toMatchObject({ copied: 0, updated: 0, skipped: 1 })
    const manifest = JSON.parse(
      fs.readFileSync(path.join(dir, '.aimail-resources.json'), 'utf8'),
    ) as Record<string, string>
    expect(manifest['common.md']).toHaveLength(64)

    fs.writeFileSync(path.join(board, 'role_prompt', 'common.md'), 'v2\n')
    const r2 = releaseResources({ systemId: 'sys-backfill', boardRoot: board })
    expect(r2.updated).toBe(1)
    expect(fs.readFileSync(dst, 'utf8')).toBe('v2\n')
  })
})
