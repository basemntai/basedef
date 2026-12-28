# Upgrade the CLI and Host agents

[Docs](README.md) · [Install](getting-started.md#install-basedef) · [Hosts and SSH](hosts.md) · [Recovery](recovery.md)

`basedef upgrade` updates the CLI on **this computer**. `basedef host upgrade` updates **enrolled agents** to the CLI's version. Neither deploys Services, manages Deploy keys or updates the coding agent's skill.

## Update the local CLI

On Linux, macOS or Windows, run these from any directory. No Manifest, Docker, SSH or Host credentials are needed.

```sh
basedef --version
basedef upgrade --check
basedef upgrade
basedef --version
```

By default, basedef reads the latest stable release tag once and upgrades only if it's newer. `--version v0.16.3` selects an exact release instead and takes precedence over `BASEDEF_VERSION`. An explicit older version is refused. For a deliberate rollback, [install a specific release](#install-a-specific-cli-release) after checking compatibility with your Base.

- **Preview:** `basedef --json upgrade --check` compares versions without fetching the archive or modifying files. Read `results[0].available`; a successful check exits zero whether or not there's an update. Comparing an explicit pin doesn't verify the release exists.
- **Install:** The command replaces the executable you ran, including when invoked through a symlink. It doesn't search `PATH` for other copies or use `BASEDEF_INSTALL_DIR`. Run it as the installation owner. If the directory is read-only or managed by a package manager, use the original installation method.
- **Verification:** It downloads the matching architecture's archive from the release or a [trusted mirror](getting-started.md#integrity-and-mirrors), checks the compressed SHA-256 and runs the staged executable with `--version` before replacement. Failed download, checksum or version checks leave the current executable intact. The checksum detects corruption, not a compromised publisher.
- **Existing sessions:** Running commands and [persistent Wire sessions](wire-join.md) keep using their existing code. To update a persistent client, leave and rejoin with `--persist` when you're ready to interrupt its connections. Update CI pins and checksums separately.

## Migrate legacy Manifests and CI

v0.16 removes `control.policy`. Old controller roles, Deploy tokens and GitHub Actions OIDC tokens no longer authorize basedef commands. Delete the policy from the base Manifest and every destination overlay. This is **old YAML to remove**, not a valid v0.16 example:

```yaml
control:
  policy:
    controllers: []
    github: []
```

Leave `control.transport` unset so operators use Docker over SSH and CI can optionally use pinned iroh. This doesn't change `wire.transport`. For example, a minimal v0.16 Manifest looks like this; keep your existing Base name, placements and other settings when migrating:

```yaml
base: inference-demo
hosts:
  api: {address: deploy@api.ssh.example.org}
services:
  api: {hosts: [api], artifact: registry.example.org/team/api}
```

**Operators:** Pause Deploys. Verify the SSH host key and use an account with Docker access on that Engine; an SSH login alone is not enough. Use `address: local` only to target your current Docker context. Remove `BASEDEF_DEPLOY_TOKEN` and `BASEDEF_GITHUB_AUDIENCE` from operator shells and CI jobs; even empty values are rejected. Leave `BASEDEF_DEPLOY_KEY` unset in the operator shell.

```sh
basedef --host api manifest check
```

Repeat the check with each `-d` overlay. Follow the [agent upgrade procedure](#upgrade-an-enrolled-host) using Docker and both verified Host pins. The upgraded agent ignores policy in its already-installed Manifest; it doesn't convert old grants into keys. No re-enrollment is needed just to remove the policy. After upgrade, apply the reviewed Manifest with `basedef --host api manifest apply`, keeping the same destination and Host selectors throughout.

**CI:** Remove GitHub OIDC token requests and drop `id-token: write` if nothing else uses it. CI can use [its own trusted SSH and Docker access](ci-recipes.md#use-ssh-over-your-own-network), or an operator can [create a Deploy key over Docker](control-and-ci.md#create-list-and-revoke-deploy-keys) on the upgraded Hosts. For the key path, give the runner the v0.16 CLI, reviewed Manifest and verified public Host pins. Inject the reusable private key as `BASEDEF_DEPLOY_KEY` only in the protected Deploy step, never in Git, command-line arguments or logs. The runner needs iroh connectivity but no Docker, SSH or Wire join to run:

```sh
basedef --jsonl --host api deploy api -P --version v42 --skip-apply
```

Use an already-published immutable tag. The key has Host-admin access on every Host that accepts it; `--host` and `--skip-apply` constrain this command, not the key. Bootstrap, agent upgrades and key management still require Docker. If the key is rejected, there is no SSH fallback.

**Deadbolt users:** Check `deadbolt --version` on your workstation and use a dev-channel CLI compatible with basedef's `0.0.0-dev-369` companion pin. See [Replace a local Deadbolt workaround](secret-providers.md#replace-a-local-deadbolt-workaround).

## Inventory the versions

On the operator:

```sh
basedef --version
basedef -d prod manifest check
basedef -d prod status
basedef -d prod lock status
```

On each Docker Engine, use its approved management path to check the running containers. This example uses the `inference-prod` Base from the [production overlay](examples.md#add-a-production-destination):

```sh
docker ps -a --filter label=basedef.base=inference-prod
docker exec bd-inference-prod-agent /basedef --version
docker exec bd-inference-prod-switchboard /basedef --version
```

`basedef host status` reports reachability and workload health, not build versions. Record the CLI and container versions and IDs, public pins, active Releases, persistent data, ingress placement, Docker bindings and all required **names** passed via `--env`. Keep credential values in their approved secret store.

A separate Switchboard can legitimately run an older version than the agent. [Routine agent upgrades](#upgrade-an-enrolled-host) leave it running. Schedule maintenance for a Switchboard replacement. Move traffic to independent placements where possible; another replica on the same Host uses the same Switchboard.

## Install a specific CLI release

For example, to install the released v0.16.3 CLI on Linux or macOS:

```sh
curl -fsSL https://basedef.sh/install.sh | BASEDEF_VERSION=v0.16.3 sh
export PATH="$HOME/.local/bin:$PATH"
basedef --version
```

The installer selects the operator's architecture. **Installing the CLI never upgrades a Host.** New enrollments and upgrades ask each target Engine to pull the corresponding Linux AMD64 or ARM64 image, for example `ghcr.io/basemntai/basedef:v0.16.3`. The tag is the CLI version, not your application's version or `latest`. The CLI checks the executable's reported version before granting it access to the Docker socket. Use only trusted releases.

## Upgrade an enrolled Host

Install the target CLI first. For agent code alone use **`host upgrade`**, not `host bootstrap --replace`. Use a trusted local or SSH Docker path, the current Manifest and both verified Host pins. A Deploy key cannot upgrade Hosts. Back up `bd-<base>-state`, pause Deploys and wait for accepted work to finish.

`host upgrade` swaps only `bd-<base>-agent`. Existing Wire TCP sessions, DNS lookups, new calls, workloads and public proxies stay live. Administrative clients may need to reconnect briefly. Keep a client connection open across the swap and probe fresh connections from a managed caller.

Start with one Host. Use the same destination and filters throughout:

```sh
basedef manifest check
basedef --host api host status
basedef --host api host upgrade
basedef --host api host status
basedef --host api switchboard routes
basedef --host api secrets check
```

For a routine blue-green swap, a temporary helper on the Engine starts `bd-<base>-agent-next` in standby. It checks enrollment, both pinned identities and readiness **before** asking the active agent to stop accepting work. The agent refuses this handoff during a Deploy. The helper keeps the original as `bd-<base>-agent-previous` until it has promoted and verified the new agent. A matching agent image ID skips the swap; offline imports can have a new ID for the same version.

The upgrade preserves the environment, state, bindings and the installed Manifest. It doesn't manage Deploy keys, apply local edits or deploy applications. Verify the agent version and, for a routine swap, the unchanged Switchboard container ID. Test the open session, a fresh Callsign lookup and request, and any public HTTPS route. A route listing alone doesn't prove traffic works. Selected Hosts upgrade sequentially; a failure stops the batch without undoing earlier successes.

**If the upgrade fails**, distinguish the last completed step:

- A rejected standby leaves the original active. If promotion fails, the helper isolates and removes the candidate, restores the original name and reactivates the original.
- If cleanup fails **after verification**, the new agent stays active and the previous one remains inactive. Don't assume an error means the old version is serving.
- If the helper dies, a leftover `-next` or `-previous` container or an inactive `bd-<base>-agent` blocks another upgrade. [Inspect the Host](recovery.md#when-the-agent-itself-is-offline) before proceeding. Don't delete containers by name, start a second active agent or use `--replace` to force a retry.

**To update Switchboard itself**, replace enrolled environment values or change a Host Tailscale binding, schedule `basedef --host api host bootstrap --replace`. This recreates both containers, interrupting private connections. Use trusted Docker access and repeat **every required `--env NAME`** with its value exported, even if unchanged. Verify both pins, versions and traffic. Apply reviewed Manifest changes separately.

**To adopt, change or remove private iroh**, follow the [relay enrollment procedure](iroh.md#enroll-a-base). `host upgrade` preserves the existing relay enrollment and doesn't update a separate Switchboard. Re-enroll affected Hosts with `--replace`, including foreign peers using the relay set, and refresh persistent laptop joins after the gateways are ready.

### Without a registry pull

If GHCR is unavailable, basedef reports the failed pull and uses the running Linux executable or an embedded Linux Docker import on macOS and Windows. To skip the pull, use `--offline`. Choose the relevant command:

```sh
# Existing Host, matching Linux operator or either desktop release
basedef --host api host upgrade --offline

# Linux x86-64 operator targeting an ARM64 Host offline
BASEDEF_AGENT_BINARY=./basedef-arm64 basedef --host inference host bootstrap --offline
```

The override must be an **uncompressed**, verified static Linux binary matching both the target architecture and the CLI version. It bypasses registry pulls even without `--offline`; unset stale overrides when returning to GHCR. Group Hosts by architecture when supplying an override. Official Windows and macOS executables select the correct embedded payload per Engine automatically. A wrong version or platform fails before a running agent is replaced. `--offline` applies to agent distribution only. Docker installation, workloads and configured integrations may still require network access.

## If an upgrade stops halfway

Stop advancing Hosts. Identify which agents were replaced and which are serving. Check identity and application data before trying to restore any agent snapshot. `basedef rollback` rolls back an application image, **not** the agent, Host enrollment, Manifest or Docker networking.

For an incompatible new field, restore a reviewed configuration that the installed agents understand. For a failed replacement, verify access to the same Engine and the original state volume before retrying with an approved binary. If the Host or its identity was lost, follow [recovery](recovery.md) rather than deleting its pin. Finally, update CI version pins and [the optional coding-agent skill](agent-skill.md#update-an-existing-installation) independently.
