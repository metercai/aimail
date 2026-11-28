# scripts/ — release and version tooling

**Division with `tests/`: scripts produce and publish, tests judge.** A script is a step in
shipping (bump, publish); a test is something whose failure must turn a build red. Nothing here
asserts product behaviour, and no harness under `tests/` is allowed to publish, bump a version or
create a tag. See `tests/README.md` for the other side.

Only what the release chain still runs. The CLI installers (`bootstrap.sh`,
`agent-install.sh`) and `release-precheck.sh` were deleted with the CLI: they downloaded or
inspected a `cli-v*` artifact that no longer exists.

| script | called by | what it does |
| --- | --- | --- |
| `publish-npm.sh` | `.github/workflows/publish.yml` (npm job) | publish the workspace packages to npm, idempotent (skips versions already on the registry, prints a per-package summary) |
| `rewrite_ws_deps.py` | `publish-npm.sh` | rewrite `workspace:*` deps into concrete versions before packing |
| `_npmview.sh` | `check-versions.sh` | small wrapper around `npm view` with retries |
| `check-versions.sh` | `.github/workflows/publish.yml` (npm job, step "Version consistency") | pyproject ↔ pysdk ↔ npm package ↔ `.piplug` manifest must agree, and the published state must be readable |
| `bump.sh` | a human, before a release | bump one package's version (npm package or pysdk); ends by re-running `check-versions.sh` |

Every script here is reached from the release chain except `bump.sh`, which is the one manual step
left (versions are bumped by hand, then `publish.yml` does the rest). `what-changed.sh` was deleted
on 2026-11-28: it decided "changed since the last tag" from `ts-agent-aimail-v*` tags, which the
single-package era stopped creating, so its verdict was always "changed (no tag)".

The SDK's own runtime install path is **not** here: a host installs the published package
(`npm i agent-aimail` / `pip install agent-aimail`) or runs the gateway's bootstrap endpoint
`<gateway>/api/v1/agent-setup/bootstrap?shell=sh`. There is no CLI to bootstrap.
