import { defineConfig } from 'vitest/config'

// Native activation generates the M3 DID/KeyEncryption material and completes a kernel bind in
// several seconds on debug builds; the default 5s Vitest timeout is too tight for these tests.
export default defineConfig({
  test: {
    testTimeout: 60_000,
    hookTimeout: 60_000,
    // Several M3 activation tests mutate process.env.HOME/AIMAIL_HOME and chdir for hermetic
    // binds. A file-parallel worker can run another file against those globals; serialize files.
    fileParallelism: false,
  },
})
