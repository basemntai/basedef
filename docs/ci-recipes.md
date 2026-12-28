# Build once and deploy from CI without SSH

[Docs](README.md) · [Access and CI](control-and-ci.md) · [SSH access and recovery](access-policy.md) · [Registry access](registry.md)

Use two clean jobs: one pushes an immutable image tag, the other requests a Release over pinned iroh with a **Deploy key**. The Host pulls using its own registry credential. `-P --skip-apply` leaves the installed Manifest and secrets in place, but isn't a permission boundary: the key is Host-admin access. If you prefer ordinary SSH, [bring your own private network path](#use-ssh-over-your-own-network).

If you're replacing an older workflow, [remove its legacy Manifest policy and CI credentials first](upgrading.md#migrate-legacy-manifests-and-ci). This recipe doesn't use GitHub OIDC.

## Prepare the registry and Host

Start with the [example Manifest](examples/basedef.yml). This recipe uses the Base `inference-demo`, an amd64 Host named `api`, and `./api/Dockerfile`. Use a separate registry hostname for `api` so only its Host needs this pull credential. Merge the following into the existing Manifest; retain the rest of the Service configuration and leave `control.transport` unset.

```yaml
services:
  api:
    artifact: api-registry.example.org/team/api
registry:
  server: api-registry.example.org
  username: api-pull
  password: dotenv://API_REGISTRY_PULL
```

1. Restrict `api-push` to publishing this repository and `api-pull` to reading it. Prevent replacing or deleting published commit tags; a SHA used as a tag doesn't make the tag immutable. For [two repositories on one Base](multiple-apps.md#one-repository-or-two), each job should name its Service and use the reviewed complete Manifest. Those names don't limit the key's privileges.
2. As the operator, store `SESSION_KEY` and `API_REGISTRY_PULL` in the private [secrets file](secrets.md), outside Git and build contexts. [Enroll all Hosts](getting-started.md#staged-enrollment-for-multiple-hosts). Wait for active work to finish before applying approved settings. Run `basedef lock status`, `basedef manifest apply` and `basedef --host api secrets check` over your trusted Docker path. `secrets check` verifies references, not registry acceptance. Verify `redis` and `inference` are serving before the first API Deploy.
3. Commit the reviewed Manifest and public `basedef/inference-demo.pins.yml`. Over Docker, [create a Deploy key on `api` only](control-and-ci.md#create-list-and-revoke-deploy-keys) and store its private value in the protected Deploy environment. Don't give it to the publisher. If using [a destination](destinations.md), use the same `-d` option for key creation, Apply and Deploy.

## Publish and deploy with GitHub Actions

Save as `.github/workflows/ship-api.yml`. Create [protected environments](https://docs.github.com/en/actions/reference/workflows-and-actions/deployments-and-environments) `api-publish` and `production`, restricted to `main`. Require independent approval for production. Store `API_PUSH_TOKEN` only in `api-publish` and `BASEDEF_API_DEPLOY_KEY` only in `production`. Protect the workflow, [hooks](hooks.md), Dockerfile and image inputs from untrusted changes.

Use `basedef-x86_64-unknown-linux-musl.gz` from the [v0.16.3 release](https://github.com/basemntai/basedef/releases/tag/v0.16.3) or your trusted HTTPS mirror. Set repository variables `BASEDEF_CLI_URL` to that asset's fixed URL and `BASEDEF_CLI_SHA256` to its independently reviewed lowercase SHA-256 checksum. The workflow fails if they are missing or wrong. The [checkout action](https://github.com/actions/checkout/releases/tag/v7.0.1) is pinned. YAML aliases repeat the checkout and installation on the clean Deploy runner.

```yaml
name: Ship API
on: workflow_dispatch
permissions:
  contents: read
concurrency:
  group: inference-demo-api
  cancel-in-progress: false
env:
  CLI_URL: ${{ vars.BASEDEF_CLI_URL }}
  CLI_SHA256: ${{ vars.BASEDEF_CLI_SHA256 }}
jobs:
  publish:
    if: github.ref == 'refs/heads/main'
    runs-on: ubuntu-latest
    environment: api-publish
    steps:
      - &checkout
        uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1
        with:
          persist-credentials: false
      - &install
        name: Install basedef
        run: |
          cd "$RUNNER_TEMP"
          [[ $CLI_SHA256 =~ ^[0-9a-f]{64}$ ]]
          curl -fsSL --proto '=https' "$CLI_URL" -o basedef.gz
          printf '%s  basedef.gz\n' "$CLI_SHA256" | sha256sum -c -
          mkdir -m 700 bd-bin
          gzip -dc basedef.gz > bd-bin/basedef
          chmod 700 bd-bin/basedef
          echo "$RUNNER_TEMP/bd-bin" >> "$GITHUB_PATH"
      - run: basedef --json manifest check
      - name: Push the commit image
        shell: bash
        env:
          PUSH_TOKEN: ${{ secrets.API_PUSH_TOKEN }}
        run: |
          set +x
          set -euo pipefail
          export DOCKER_CONFIG="$RUNNER_TEMP/api-docker"
          mkdir -m 700 "$DOCKER_CONFIG"
          registry=api-registry.example.org
          printf '%s\n' "${PUSH_TOKEN:?}" | docker login "$registry" -u api-push --password-stdin
          unset PUSH_TOKEN
          trap 'docker logout "$registry"' EXIT
          basedef build push api --version "$GITHUB_SHA"
  deploy:
    needs: publish
    runs-on: ubuntu-latest
    environment: production
    steps:
      - *checkout
      - *install
      - name: Deploy the approved commit
        env:
          BASEDEF_DEPLOY_KEY: ${{ secrets.BASEDEF_API_DEPLOY_KEY }}
        run: |
          set +x
          : "${BASEDEF_DEPLOY_KEY:?missing production Deploy key}"
          basedef --jsonl --host api deploy api -P --version "$GITHUB_SHA" --skip-apply
```

`build push` uses Buildx and the builder's Docker authentication; it never pulls on a Host. `-P` skips both build and push but still runs Deploy hooks. The job receives Host-admin access through the key, so never run untrusted code there, print its environment or share its workspace with the publisher. Review the registry digest before approval.

Keep `cancel-in-progress: false` to avoid canceling a live rollout. Repository concurrency serializes matching runs; [automatic Host locks](deployments.md#automatic-deploy-locks) protect the rollout against other clients too. If a Deploy fails, inspect the active Release before rerunning only the failed job. Don't overwrite the published tag.

For digest-based promotion, have an operator review the digest, pin `services.api.artifact` to `repository@sha256:…` and Apply it. Use the same Manifest on the runner and run `basedef --host api deploy api -P --skip-apply` without `--version`. Use a taggable repository in the build job. The digest specifies the chosen image; it does not limit operations available to the Deploy key.

## Use the key on another CI system

Provide the reusable private value through the runner's protected secret facility as `BASEDEF_DEPLOY_KEY`, and the reviewed builder's commit tag as `APPROVED_SHA`. The job needs the matching CLI, Manifest and verified pins, not an SSH key, Docker client or Wire join.

```sh
set +x
set -eu
: "${BASEDEF_DEPLOY_KEY:?missing Deploy key}"
basedef manifest check
basedef --jsonl --host api deploy api -P --version "${APPROVED_SHA:?}" --skip-apply
```

Use a different Deploy key for each trust domain; register it only on the Hosts the job needs. Rotate it through [SSH/Docker key management](control-and-ci.md#create-list-and-revoke-deploy-keys), not inside the job.

## Use SSH over your own network

On an isolated trusted runner, connect to your existing WireGuard network or tailnet. You can provision ephemeral peers and limit their ACLs or firewall rules to the target SSH address. Configure an approved SSH identity and verified `known_hosts` entry; the SSH account must be authorized for Docker. Use the corresponding `hosts.api.address` (for example, `api-ci`) with `control.transport` unset. Do not supply a Deploy key on this path.

```sh
docker --host ssh://api-ci version
basedef --jsonl --host api deploy api -P --version "${APPROVED_SHA:?}" --skip-apply
```

A tunnel transports SSH; it doesn't confer Docker access or set up `.wire` names. Keep public SSH closed if it isn't needed. Tear down the runner's temporary SSH credentials and tunnel after the job. Neither the tunnel nor the key path changes `wire.transport`.

## Preview the exact job

Use the job's selectors and exact image tag for a local plan:

```sh
basedef --json --host api deploy api -P --version "$APPROVED_SHA" --skip-apply --dry-run
```

Require `ok: true`, the expected Base, repository, version and targets, and `apply_hosts: []`. A plan proves neither access nor image availability. Use `--jsonl` without `--dry-run` for the authorized rollout. Keep stderr separate and retain the exit status and final result. Don't retry an interrupted job without checking what is already serving.

## Verify from a separate operator

Check with a trusted operator's SSH/Docker path, without the Deploy key in that shell:

```sh
basedef --host api status api
basedef --host api service releases api
```

Compare the Release tag with the approved SHA and check healthy replica counts. The recorded Docker image ID isn't necessarily the registry manifest digest. Test an actual client request. A Deploy key can also read Status, but the Deploy job doesn't need to run a Wire join to verify it.

## Diagnose a failed job

- **Control denied:** check the trusted key on every selected Host using `deploy-key list` over Docker. Confirm the Base, destination, public control pin and current agent build. Check iroh relay connectivity. Explicit `local`, `ssh` or `tailscale` with a key is an error; there is no fallback from iroh to SSH.
- **SSH or Docker denied:** verify tunnel connectivity separately, then the pinned SSH host, account and Docker permissions. Never change trust settings just to make a failed job pass.
- **Deploy lock refused or lost:** check `basedef --host api lock status` and [inspect each target](recovery.md#establish-what-is-serving). Don't add manual lock commands to routine Deploy jobs.
- **Pull or rollout failure:** check the installed repository, tag, platform and Host pull credential. An operator can use `basedef --host api build pull api --version "$APPROVED_SHA"` to test a pull without activation. A disconnect or failed hook doesn't undo accepted work. See [partial rollout recovery](operations.md#recover-a-partial-rollout).
