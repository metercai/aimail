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
| `publish-npm.sh` | `.github/workflows/publish.yml` (npm job) | publish the workspace packages to npm, idempotent (skips versions already on the registry, prints a per-package summary). Carries its own `rewrite_ws_deps` helper (rewrites `workspace:` specs to concrete ranges, for the package manifest and for every bundled copy) |
| `check-versions.sh` | `.github/workflows/publish.yml` (npm job, step "Version consistency") | pyproject ↔ pysdk ↔ npm package ↔ `.piplug` manifest must agree, and the published state must be readable. Carries its own `npm_version` helper (E404 = not published vs any other error = query failed) |
| — | — | **version bumps are not a script any more**: they are a `bump` input on the `publish.yml` dispatch (none|patch|minor|major). The `version` job bumps each selected artifact from its own current version, commits, tags, and every later job releases that commit. `bump.sh` was deleted 2026-11-28. |

Both scripts are reached from the release chain; nothing here is a manual step any more.

Why these two are files and not YAML steps: `.github/workflows/` holds orchestration only — GitHub
runs nothing else there, so a `.sh` next to the workflows is a file nobody executes. Logic lives in
`scripts/`, is runnable locally (`bash scripts/check-versions.sh`), and the workflow just calls it.

Four files were folded into their only caller on 2026-11-28 rather than kept as "shared" helpers —
each had exactly one consumer, so the separate file was indirection, not reuse:
`what-changed.sh` (deleted: it decided "changed since the last tag" from `ts-agent-aimail-v*` tags,
which the single-package era stopped creating, so it always answered "changed (no tag)"),
`_npmview.sh` → `npm_version()` inside `check-versions.sh`, and
`rewrite_ws_deps.py` → `rewrite_ws_deps()` inside `publish-npm.sh`, `bump.sh` → the `bump` input of
the release dispatch.

The SDK's own runtime install path is **not** here: a host installs the published package
(`npm i agent-aimail` / `pip install agent-aimail`) or runs the gateway's bootstrap endpoint
`<gateway>/api/v1/agent-setup/bootstrap?shell=sh`. There is no CLI to bootstrap.
