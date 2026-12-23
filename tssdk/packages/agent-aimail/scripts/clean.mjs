#!/usr/bin/env node
/**
 * Remove the generated package output before compiling.
 *
 * `tsc -b` only adds/updates files; it never deletes modules that were removed from
 * `src/`. Without this step a build started from an older tree keeps stale files in
 * `dist/`, and `npm pack` ships them because `files` includes the whole directory.
 * The retired Host identity module (`com/agent-system-id.*`, which read
 * AIMAIL_HARDWARE_FINGERPRINT) was exactly such a file. Start every build from an
 * empty output directory so removed code cannot leak back into the package.
 */
import { rmSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const pkgDir = resolve(dirname(fileURLToPath(import.meta.url)), '..')
rmSync(join(pkgDir, 'dist'), { recursive: true, force: true })
