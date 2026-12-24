import { defineConfig } from 'vitest/config'

// M3 activation tests generate DID/key-agreement material and complete kernel binds; on debug
// builds a test can exceed Vitest's 5s default. The package keeps the same timeout for its own
// `vitest run`; this root config keeps the repository L0 `pnpm test` consistent.
export default defineConfig({
  test: {
    testTimeout: 180_000,
    hookTimeout: 180_000,
  },
})
