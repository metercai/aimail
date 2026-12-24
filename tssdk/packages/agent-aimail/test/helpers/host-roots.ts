import * as fs from 'node:fs'
import * as path from 'node:path'

/** A syntactically valid Ed25519 did:key root for tests that do not verify an AnchorProof. */
export const TEST_TRUST_ROOT_DID =
  'did:key:z6MktULudTtAsAhRegYPiZ6631RV3viv12qd4GQF8z1xB22S'

/**
 * Write did-sdk's explicit File first-provisioning source for a test Host.
 *
 * After `initializeHostIdentity(profile, file)` the Host state contains its signed trust-roots
 * document; later reads only use that store document.
 */
export function writeTrustRootsFile(hostHome: string, roots: string[] = [TEST_TRUST_ROOT_DID]): string {
  const file = path.join(hostHome, 'trust-roots.json')
  fs.writeFileSync(file, JSON.stringify(roots))
  return file
}
