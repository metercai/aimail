/**
 * Host capability declaration (contract §11).
 *
 * The shared SDK serves hosts with different capabilities. Only ONE of them changes
 * behaviour here: whether the host may hold several active addresses.
 *
 * `single` hosts must REFUSE a second address before any gateway call — otherwise the
 * second activation silently replaces (or shadows) the first, consuming a one-time code
 * for a mailbox the host can never serve. Default is `multi` so a host that forgets to
 * declare anything keeps its previous behaviour.
 */
export type AddressModel = 'single' | 'multi'

/**
 * Declared model. Two channels on purpose:
 *  - the setter (host entry calls it at load), and
 *  - `AIMAIL_HOST_ADDRESS_MODEL` in the environment.
 *
 * The environment wins because a bundled host can end up with two copies of this module
 * (one reached from the entry, one from the tool graph); in-memory state then splits and
 * the guard silently stops firing — measured on pi L2 s4, where the second bind went
 * straight to the gateway despite a single-address host already holding an address.
 */
let _model: AddressModel | undefined

export function setAddressModel(model: AddressModel | undefined): void {
  _model = model === 'single' ? 'single' : model === 'multi' ? 'multi' : undefined
}

export function getAddressModel(): AddressModel {
  const env = String(process.env.AIMAIL_HOST_ADDRESS_MODEL ?? '').trim().toLowerCase()
  if (env === 'single' || env === 'multi') return env
  return _model ?? 'multi'
}
