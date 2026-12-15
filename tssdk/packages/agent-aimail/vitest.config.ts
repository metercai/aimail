import { defineConfig } from 'vitest/config'

// Native activation generates the M3 DID/KeyEncryption material and completes a kernel bind in
// several seconds on debug builds; the default 5s Vitest timeout is too tight for these tests.
export default defineConfig({
  test: {
    testTimeout: 180_000,
    hookTimeout: 180_000,
  },
})
