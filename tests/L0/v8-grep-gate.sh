#!/usr/bin/env bash
# v8 retirement grep gate.
#
# Forbidden names are the identity-era APIs retired by the did-sdk v8 remediation:
# old attestation trust roots, old Host state paths, old did_api/KeyEncryption anchors,
# SelfIdentity/ActorContext, and the old HostDID key namespace. They must not exist in
# runtime, test, build or configuration inputs.
#
# Markdown documentation and tests/evidence are prose/historical snapshots, not executable
# or configurable inputs. The current contracts carry explicit v8 supersession notices.
set -euo pipefail

if [ "$#" -eq 0 ]; then
  set -- "$(git rev-parse --show-toplevel)"
fi

pattern='attestation_trust_root|AIMAIL_ATTESTATION_TRUST_ROOT|\.aimail-host|did_api_anchor_id|key-encryption|KeyEncryption|SelfIdentity|ActorContext|verify_actor_context|KeyNamespace::HostDid|did_api'
status=0
for root in "$@"; do
  root="$(cd "$root" && pwd)"
  echo "[v8-grep-gate] $root"
  hits="$(git -C "$root" grep -nEI \
    -- "$pattern" -- . \
    ':!docs/**' ':!tests/evidence/**' ':!*.md' ':!tests/L0/v8-grep-gate.sh' || true)"
  if [ -n "$hits" ]; then
    echo "$hits" | head -80
    echo "[v8-grep-gate] FAIL: forbidden retired names in runtime/test/config inputs" >&2
    status=1
  else
    echo "[v8-grep-gate] clean"
  fi
done
exit "$status"
