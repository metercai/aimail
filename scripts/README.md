# scripts/ — release and version tooling

**Division with `tests/`: scripts produce and publish, tests judge.** A script is a step in
shipping (bump, publish, "what changed since the last tag"); a test is something whose failure
must turn a build red. Nothing here asserts product behaviour, and no harness under `tests/` is
allowed to publish, bump a version or create a tag. See `tests/README.md` for the other side.

Only what the release chain still runs. The CLI installers (`bootstrap.sh`,
`agent-install.sh`) and `release-precheck.sh` were deleted with the CLI: they downloaded or
inspected a `cli-v*` artifact that no longer exists.

| script | called by | what it does |
| --- | --- | --- |
| `publish-npm.sh` | `.github/workflows/publish.yml` (npm job) | publish the workspace packages to npm, idempotent (skips versions already on the registry, prints a per-package summary) |
| `rewrite_ws_deps.py` | `publish-npm.sh` | rewrite `workspace:*` deps into concrete versions before packing |
| `_npmview.sh` | `check-versions.sh` | small wrapper around `npm view` with retries |
| `check-versions.sh` | release flow, `docs/dsh-mail-architecture-v2.md` | compare the versions in `package.json` / `pyproject.toml` with what is published |
| `bump.sh` | `check-versions.sh`, release handoffs | bump the version of every shipped package in one step |
| `what-changed.sh` | `tests/sdk/release/l2-verify-wheel.sh` | list what changed since the last tag (drives the "does this need a release" question) |

The SDK's own runtime install path is **not** here: a host installs the published package
(`npm i agent-aimail` / `pip install agent-aimail`) or runs the gateway's bootstrap endpoint
`<gateway>/api/v1/agent-setup/bootstrap?shell=sh`. There is no CLI to bootstrap.
