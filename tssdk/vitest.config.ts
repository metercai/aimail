import { defineConfig } from 'vitest/config'

// M3 activation tests generate DID/KeyEncryption material and complete kernel binds; on debug
// builds a test can exceed Vitest's 5s default. The package keeps the same timeout for its own
// `vitest run`; this root config keeps the repository L0 `pnpm test` consistent.
export default defineConfig({
  test: {
    testTimeout: 60_000,
    hookTimeout: 60_000,
    // Several M3 activation tests mutate process.env.HOME/AIMAIL_HOME and chdir for hermetic
    // binds. A file-parallel worker can run another file against those globals; serialize files.
    fileParallelism: false,
  },
})
