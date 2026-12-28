# Access and CI

[Docs](README.md) · [SSH access and recovery](access-policy.md) · [CI recipes](ci-recipes.md) · [Secret sources](secrets.md)

Operators normally use Docker over SSH or their current Docker context. A trusted CI runner can use the same path, or authenticate to the pinned agent over iroh with a reusable **Deploy key**. Basedef doesn't need a hosted identity provider for either path. For older Manifests and credentials, see [the v0.16 migration](upgrading.md#migrate-legacy-manifests-and-ci).

## Control paths

| `control.transport` | How commands reach the Host |
| --- | --- |
| Omitted | `BASEDEF_DEPLOY_KEY` selects pinned iroh. Without it, `address: local` uses the current Docker context; any other address is SSH. |
| `iroh` | Pinned iroh control. Ordinary agent commands require `BASEDEF_DEPLOY_KEY`. Remove this setting to use the default operator path. |
| `local` | Docker CLI on the current context. Requires `address: local`. |
| `ssh` | Docker over SSH to `hosts.<name>.address`. Requires a non-local address. |
| `tailscale` | The same Docker-over-SSH path, using an SSH destination on your existing tailnet. Doesn't join the tailnet or use native Tailscale RPC. |

Explicit `local`, `ssh` and `tailscale` don't accept `BASEDEF_DEPLOY_KEY`. A bad or rejected key never falls back to Docker. Bootstrap, Host upgrades and Deploy-key management use existing Docker access by `address`, even if the project's transport is `iroh`. Unset the key before these operations. Top-level `setup` also applies and deploys, so use it with the default or explicit Docker transport.

`wire.transport` is separate. Neither SSH nor iroh control automatically joins a Wire. You don't need a Wire join to Deploy. For [pinning and routing a laptop session](wire-join.md), authorize a separate, bounded Wire lease.

### Bootstrap with Tailscale, then deploy over iroh

Set `hosts.api.address` to a verified SSH destination on your tailnet, such as `deploy@api`. Leave `control.transport` unset. Bootstrap through that Docker-over-SSH path and verify both public pins. The operator keeps using SSH; a runner with the Deploy key and the reviewed Manifest and pins connects over iroh without joining the tailnet. With [private iroh](iroh.md#use-your-own-relays), allow DNS and HTTPS to the configured relays on both sides; there is no public relay or discovery fallback.

Public ingress and DNS are independent of both paths. Configure DNS yourself or opt into [Cloudflare address management](cloudflare.md#manage-public-dns-automatically). Host address discovery runs on the ingress agent, not the CI runner.

## Enrollment and operator access

Bootstrap installs the agent and Switchboard and records their public identities. It doesn't create an operator identity. Anyone with authorized Docker access to the Engine can manage the Base there. Operators need their own SSH and Docker access, not a key from the person who enrolled the Host.

Keep `basedef/<base>.pins.yml` with the reviewed Manifest for the intended destination. `endpoint` authenticates iroh control; `wire` authenticates the Switchboard. Explicit `hosts.<name>.endpoint` and `wire.peers.<name>` entries take precedence. Stop on a mismatch. Verify the target Engine and restore the original state or verify a planned identity change out of band.

For a [cross-Base Wire](networking.md#connect-two-bases), exchange only the relevant Hosts' public `wire` pins. Both operators must approve the imports and exports. Wire exports authorize application traffic, not control RPC.

## Create, list and revoke Deploy keys

On a trusted operator machine with working Docker access and **both verified public pins** for each selected Host, run:

```sh
set +x
set -eu
unset BASEDEF_DEPLOY_KEY
umask 077
key_file=$(mktemp "${TMPDIR:-/tmp}/basedef-ci-api.XXXXXXXX")
basedef --host api deploy-key create ci-api > "$key_file"
basedef --host api deploy-key list
```

`create` generates one private key, installs its **public** half on each selected Host without restarting anything, and prints the private value once. Use a lowercase DNS label like `ci-api`. Names are per Host; existing names aren't overwritten. `--host`, `--site` and `--tag` limit which Hosts trust the key. If registration fails, check each selected Host with `deploy-key list` before retrying. Transfer the private value to the runner's protected secret store through its UI or stdin, then remove the temporary copy. Never put the value in command-line arguments, logs or Git.

To remove a key from a Host, use `basedef --host api deploy-key revoke ci-api` over Docker, with `BASEDEF_DEPLOY_KEY` unset. Repeat on every Host where it was installed. For a planned rotation, create a distinct name and switch the job before revoking the old key. `list` shows names and public keys, never the private value. Revocation denies new key-based RPCs, not work already accepted or a Wire lease already issued.

**Treat the private key as Host-admin access.** It can call agent operations such as Apply, Status, logs, exec, rollback, locks, `--local-image` and explicit `wire join`. The CLI requires Docker for Deploy-key management, bootstrap and Host upgrades, but root-equivalent workload or Manifest changes can establish lasting Host access. Neither a Service selector nor `--skip-apply` restricts what the key can do. Enroll it only where the job needs it and keep it out of builders, untrusted pull requests and shared shells.

## Deploy a prebuilt image

Provide `BASEDEF_DEPLOY_KEY` securely to the step that needs agent access. With the reviewed Manifest and public pins, the job can run this without Docker or SSH:

```sh
basedef --jsonl --host api deploy api -P --version v42 --skip-apply
```

A normal `deploy` **applies the Manifest first**, on either control path. Use `--skip-apply` explicitly for image-only jobs. `-P` skips build and push, not Apply. The Host uses its installed settings and its own registry pull credentials. An Apply failure aborts the rollout; no fallback uses the previous settings. The iroh control connection is temporary and doesn't start a Wire session.

### GitHub Actions without SSH keys

Use the [worked publish-and-Deploy workflow](ci-recipes.md#publish-and-deploy-with-github-actions), or inject the same kind of protected key on your own runner. Keep the image-push credential, Deploy key, Host pull credential and application secrets separate. Protect the workflow and hooks as well as the branch and environment. Anyone who can change the Deploy job or use its key can run commands on the enrolled Hosts.

## Run CI over SSH instead

Use an isolated runner with ordinary OpenSSH and the Docker client. Supply a trusted SSH identity and pinned known-host entry. If the Engine is private, establish your own WireGuard or Tailscale path first, for example with a short-lived runner credential and firewall rules that allow only SSH to the intended Host. VPN membership is not SSH or Docker authorization. Use the Manifest's SSH address with `control.transport` unset and no Deploy key in the environment. This path also has Host-admin access; see [the runner recipe](ci-recipes.md#use-ssh-over-your-own-network).
