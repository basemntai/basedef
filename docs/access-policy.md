# SSH operator access and recovery

[Docs](README.md) · [Access and CI](control-and-ci.md) · [Hosts and SSH](hosts.md) · [Host recovery](recovery.md)

Operators use their existing SSH and Docker access, or the Docker context selected by `address: local`. There is no separate basedef account to create or recover.

## Set up a new laptop

1. Install basedef, the Docker CLI and OpenSSH. Clone the reviewed application repository. It should include the Manifest, any destination overlays and `basedef/<base>.pins.yml`. Run `basedef manifest check` from the project root. You don't need the original laptop, its private keys or an application secrets file to check Status.
2. Check `hosts.<name>.address`. A shared SSH alias lets teammates reach the same Host in different ways without editing the Manifest. For example, for Base `prod`, Host `api`, set `address: bd-prod-api` and choose **one** path on each laptop:
   - **opkssh + Pigeons:** verify the committed `basedef/prod.api.ssh.json` against the trusted issuer and Host. Run [`basedef --host api host access`](opkssh.md#developer-login) and sign in with your own identity. Do not run setup again.
   - **Plain SSH, Tailscale SSH or SSH over WireGuard:** use your normal SSH credentials. Connect your VPN if needed. If the project uses an alias, [configure it in your own OpenSSH config](hosts.md#configure-ssh-on-the-operator) with the correct destination and user. A direct `user@host` address works too. Skip `host access`.
3. Verify the SSH host key independently, then check the account, Docker permissions and enrolled Host. For the shared alias above:

   ```sh
   ssh -o BatchMode=yes -o StrictHostKeyChecking=yes bd-prod-api 'id -un'
   docker --host ssh://bd-prod-api version
   basedef --host api status
   ```

   For `address: local`, use `docker context show` and `docker version` instead of the SSH checks. The current Docker context or `DOCKER_HOST` can still point at a remote Engine.

For operator commands leave `control.transport` and `BASEDEF_DEPLOY_KEY` unset to use SSH. A profile doesn't override the Manifest address. Repository or VPN access alone grants no SSH or Docker rights. The login account needs Docker access, which is root-equivalent. A normal Deploy also needs the secrets referenced by Apply and any build or registry credentials. For a prebuilt image with already approved settings, use [an image-only Deploy](deployments.md#automatic-manifest-apply).

## Recover a lost SSH path

- **SSH works but Docker fails:** check the intended Engine, the user's socket access and Docker startup. Reconnect a cached SSH master after an authorized group change. Don't open the daemon's TCP socket or relax SSH host-key checking.
- **SSH is unavailable:** use your verified provider console or an independent, already authorized management path to restore SSH and Docker access. Keep access to that recovery route while testing a new login. A lost workstation or CI key does not lock out an operator who still has Docker access.
- **Docker works but basedef fails:** check the Base, destination, target Engine, both public pins and the agent and Switchboard containers. Stop on a pin change. Recover the original `bd-<base>-state` when appropriate or verify a planned replacement out of band. Deleting public pins isn't recovery.

## Remove access

Revoke SSH or tunnel access at its source and remove any independent Docker access. End active sessions where needed; removing a login doesn't terminate a connection that's already open. An issued [Wire lease](wire-join.md) can last up to 12 hours. For immediate application-level cutoff, revoke the application's credentials separately.

If a Deploy key is lost or exposed, run `basedef --host api deploy-key revoke ci-api` through the trusted Docker path, with the key variable unset. Repeat for every Host that trusts the key. Revocation denies new key-based RPCs; it doesn't undo accepted work or existing access. Agent operations can change workloads or the Manifest to establish lasting Host access. Treat a Host that trusted a compromised key as potentially compromised: use an independent management path, [follow incident recovery](recovery.md) and rotate exposed application or infrastructure credentials.

## Keep CI access narrow

Docker access is **root-equivalent**. So is a [Deploy key](control-and-ci.md#create-list-and-revoke-deploy-keys) for the Hosts that trust it: despite its name, it can Apply, read logs, exec and roll back. Use distinct keys and enroll only the Hosts a trusted job needs. Host filters narrow installation; a Service name in a workflow does not limit that key's permissions.

Keep registry push, Host pull and application credentials separate. Protect published images and require review before production Deploys. Give observers application monitoring or an approved log sink, not a Docker account or a Deploy key just to read Status.

## Diagnose a refusal

- **SSH or Docker denied:** verify the SSH account, alias, known-host entry and the actual Engine via the checks above.
- **iroh control denied:** check the [CI configuration](ci-recipes.md#diagnose-a-failed-job), selected Hosts, key registration and pinned endpoint. A rejected key never falls back to SSH.
- **Lock already held:** use `basedef --host api lock status` over a trusted operator path. Contact the maintenance owner or wait for the Deploy to finish. Check [what is serving](recovery.md#establish-what-is-serving) before retrying.
