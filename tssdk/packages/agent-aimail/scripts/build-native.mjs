#!/usr/bin/env node
/**
 * Put the kernel addon inside the package, once per platform.
 *
 * Why this exists: `npm pack` ships `files` — `dist/**` only — so an installed SDK had no addon at
 * all, and every host container failed with "the aimail kernel addon is not available ... the pull
 * never armed". The loader refused to guess a platform sub-package name (that is §10 D-1), so the
 * package has to carry the binary it was built for.
 *
 * One package per platform: the file name encodes the platform triple, and every host on that
 * platform installs the same tarball and resolves the same file.
 *
 * Source order: an existing `rust/target/release` artifact, then `debug`, then a `cargo build` of
 * the binding. A run that cannot produce one fails here rather than producing a tarball that will
 * fail later in a container with a much worse message.
 */
import { execFileSync } from 'node:child_process'
import { copyFileSync, existsSync, mkdirSync, readdirSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const pkgDir = resolve(dirname(fileURLToPath(import.meta.url)), '..')
const repoRoot = resolve(pkgDir, '../../..')
const targetDir = join(repoRoot, 'rust', 'target')

/** `linux-x64-gnu`, `darwin-arm64`, `win32-x64-msvc` — the triple the file name and the loader share. */
export function platformTriple() {
  const { platform, arch } = process
  if (platform === 'linux') {
    const libc = process.report?.getReport()?.header?.glibcVersionRuntime ? 'gnu' : 'musl'
    return `linux-${arch}-${libc}`
  }
  if (platform === 'darwin') return `darwin-${arch}`
  if (platform === 'win32') return `win32-${arch}-msvc`
  return `${platform}-${arch}`
}

const LIB_NAMES = ['libaimail_node.so', 'libaimail_node.dylib', 'aimail_node.dll']

function candidate(profile) {
  const dir = join(targetDir, profile)
  for (const name of LIB_NAMES) {
    const p = join(dir, name)
    if (existsSync(p)) return p
  }
  return ''
}

function buildDebug() {
  process.stderr.write('[build-native] no cdylib in rust/target — building aimail-node (debug)\n')
  execFileSync('cargo', ['build', '-p', 'aimail-node'], {
    cwd: join(repoRoot, 'rust'),
    stdio: 'inherit',
  })
}

const into = join(pkgDir, 'dist', 'com', 'native')
mkdirSync(into, { recursive: true })
const triple = platformTriple()
const target = join(into, `aimail_node.${triple}.node`)

let source = candidate('release') || candidate('debug')
if (!source) {
  buildDebug()
  source = candidate('debug')
}
if (!source) {
  console.error(
    '[build-native] FAIL: no libaimail_node.{so,dylib,dll} under rust/target.\n' +
      '  A package without the addon cannot arm the pull, and shipping one hides that failure\n' +
      '  until a host container reports "the aimail kernel addon is not available".',
  )
  process.exit(1)
}

copyFileSync(source, target)
const others = readdirSync(into).filter((f) => f.startsWith('aimail_node.') && f !== `aimail_node.${triple}.node`)
if (others.length) {
  console.error(
    `[build-native] FAIL: dist/com/native already holds another platform's addon (${others.join(', ')}).\n` +
      '  One package carries exactly one platform: a tarball with two binaries is a tarball that\n' +
      '  silently ships the wrong one.',
  )
  process.exit(1)
}
process.stdout.write(`[build-native] ${source} -> dist/com/native/aimail_node.${triple}.node\n`)
// Platform packages: each `agent-aimail-<os>-<arch>` ships the same addon under its own `dist/`,
// so an install on that platform gets a binary without the optional dependency guessing. A leg
// that built this triple writes the copy; legs that did not build it (different runner) leave the
// platform package for its own leg's build step.
{
  const platformOf = {
    'linux-x64-gnu': 'linux-x64',
    'linux-arm64-gnu': 'linux-arm64',
    'darwin-arm64': 'darwin-arm64',
    'darwin-x64': 'darwin-x64',
    'win32-x64-msvc': 'win32-x64',
  }[triple]
  if (platformOf) {
    const dest = join(pkgDir, '..', `agent-aimail-${platformOf}`, 'dist', 'com', 'native')
    mkdirSync(dest, { recursive: true })
    copyFileSync(target, join(dest, `aimail_node.${triple}.node`))
    process.stdout.write(`[build-native] ${target} -> ../agent-aimail-${platformOf}/dist/com/native/\n`)
  }
}

