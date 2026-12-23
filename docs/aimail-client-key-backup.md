# AIMail Host home snapshots (legacy client-key backup retired)

Status: current operating rule since the HostRuntime migration (2026-12-23, owner decision B1).

The old `AIMAIL-HOST-BACKUP-v1` bundle, the `aimail-client-backup` binary and their
`$AIMAIL_HOME/hosts/<HostID>/` restore path are removed. There is no compatibility shim or
in-place migration for those bundles.

A Host's continuity state is the complete host home:

- `<host_home>/.aimail-host/` — did-sdk HostRuntime state: HostSeed, HostState, HostKeyBinding
  chain, home lock and child-session files;
- the host adapter's own profile data under the same home;
- for container Hosts, the persisted per-instance ID in the host home and the host hardware
  fingerprint deployment input (`/run/aimail-host/hardware-fingerprint`, mounted read-only).

Back up and restore that host home **as one consistent volume snapshot**. A restore that changes
the canonical home or moves the home to different host hardware produces a different HostID and is
not the same Host. Never copy an old `hosts/<HostID>/` directory, `AIMAIL_HOME/hosts` state or an
AIMAIL-HOST-BACKUP-v1 bundle into a new Host.

An optional explicit export/import operator tool may be added later on top of HostRuntime's own
backup/restore API. Until then, the volume snapshot is the supported recovery boundary. After a
Host state loss, a fresh explicit initialization creates a new HostDID and old address bindings do
not become valid automatically.
