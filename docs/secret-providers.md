# Deadbolt details and 1Password Connect

[Docs](README.md) · [Secret sources](secrets.md) · [Host enrollment](hosts.md) · [Recovery](recovery.md)

How can `api` get its session key without putting it on the build or Deploy runner? Give the **agent on `api`** access to a dedicated vault. Deadbolt keeps a synchronized copy there. With 1Password Connect the agent makes HTTPS requests to a server you operate. Neither adapter needs a vault login in the Service.

**First time?** [Set up Deadbolt from your laptop](deadbolt.md). This page covers importing a field from a file, pairing failures and the alternative of 1Password Connect. The examples assume the [example Manifest](examples/basedef.yml) adapted as `basedef/basedef.yml`, with Docker ready on all three Hosts. Keep `services.api.env.clear` and replace `services.api.env.secret` rather than adding a second `secret` key.

## Create a Deadbolt item

For Deadbolt, put this mapping under `services.api.env`:

```yaml
secret:
  SESSION_KEY: deadbolt://prod/Session/credential
```

Use a vault containing only what this Host can be trusted with. **Pairing adds a vault device**, not a grant to read one field. [Create the vault](deadbolt.md#create-the-vault-and-item) or unlock an existing one. Instead of typing the value at the prompt, you can import it from an owner-only file outside the checkout. With `SESSION_KEY_FILE` set to the path, create the `Session` item once:

```sh
deadbolt -v prod new api credential=- --name Session < "$SESSION_KEY_FILE"
```

Use a unique item title or ID and the **exact** field name. `deadbolt://Session/credential` uses the device's default vault; prefer the explicit vault. Encode `/` as `%2F` and `%` as `%25` within names. basedef uses [Deadbolt's text reader](https://github.com/anomalyco/deadbolt/blob/c67d347fd0fee728a179563f541003cfe674fce7/docs/secrets.md), not file injection. `env.files` can write a text field to a file; it can't retrieve a Deadbolt document attachment. An OTP field yields a short-lived code, not its seed or a renewable environment variable.

## Enroll, then pair one Host at a time

Follow [Host preparation](deadbolt.md#prepare-the-host) and [pairing with hidden input](deadbolt.md#pair-the-host) before the first Deploy. In the example, look for `bd-inference-demo-api` in `deadbolt -v prod devices`. A new Host needs its own invitation, not a copy of another Host's state.

Apply provisions a sidecar where an effective reference needs Deadbolt. Setting `secrets.provider: deadbolt` alone doesn't do that. The agent downloads the pinned Linux x86-64 or arm64 archive from `anoma.ly` and verifies its size and SHA-256. A running, unpaired sidecar is expected before the first join.

`basedef --host api secrets check` resolves each distinct effective reference in the **installed** Manifest, including applicable registry, Wire, ingress and log-export credentials. It doesn't print values or test application authentication. Peer counts don't prove the latest change arrived.

### When the first Apply fails

- A new agent saves its first validated Manifest **before** configuring infrastructure. If Wire, ingress or log export immediately needs a Deadbolt field, pair that Host, repeat Apply and check again. A failed batch may have left later Hosts without a Manifest; apply there before pairing.
- A later configuration failure normally leaves the previous Manifest installed. If it has no Deadbolt references, `pair-host` refuses even if a sidecar exists. Stage the workload reference first, pair and check, then switch dependent infrastructure. Don't deploy the workload between these steps.

## Recover a partial join

The inviting device can admit a Host **before** the Host saves the vault. A timeout, protocol error or disconnected terminal doesn't tell you which step finished. Stop issuing codes.

```sh
deadbolt -v prod devices
basedef --host api secrets status
basedef --host api secrets check
```

- **Unlocked and references resolve:** don't pair again. Confirm the intended device and vault, not just the display name or online count.
- **Locked, already initialized or joining another vault:** preserve both volumes. Resolve sync, version or unlock errors first. An existing identity may finish an interrupted join with a fresh code. **Don't remove that identity**: a revoked device can't rejoin the same vault.
- **First pairing only, Host still unpaired:** compare the inviter's device IDs before and after the attempt. If the vault owner confirms a newly admitted ID was abandoned, remove **only that ID** with `deadbolt -v prod devices remove "$abandoned_id"` and check `deadbolt -v prod devices` again. Never infer identity from a duplicate name, "never seen" or offline status. If uncertain, stop. For unknown admissions, treat the vault as exposed and rotate affected secrets.

Match the [running versions](deadbolt.md#pair-the-host), keep the inviter online and use one fresh invitation after cleanup. Never replay the old code or delete state to force a new identity.

## Replace a local Deadbolt workaround

For an **already paired** Host with a locally replaced `/deadbolt` binary in the old managed container, use the published v0.16.3 agent. Don't re-pair. Pause concurrent Deploys and ensure the Host can reach GHCR and `anoma.ly`. Verify the trusted Host, public pins and a recoverable, consistent backup of **both** named volumes: `bd-<base>-state` (including `/state/deadbolt.key`) and `bd-<base>-deadbolt-state` (mounted at `/vault`). Never print the key or copy it to the workstation.

On the target Engine, check only the ownership labels, archive pin and mount names. For Base `inference-demo` on Host `api`:

```sh
docker inspect --format '{{.Name}} {{index .Config.Labels "basedef.host"}} {{index .Config.Labels "basedef.deadbolt.sha256"}} {{range .Mounts}}{{.Name}}:{{.Destination}} {{end}}' \
  bd-inference-demo-agent bd-inference-demo-deadbolt
```

If the sidecar is unmanaged, uses a different volume or was given the new archive label manually, stop and review it separately. Don't relabel or remove it blindly. For the old managed pin, run from the trusted checkout over SSH or local Docker:

```sh
basedef upgrade --version v0.16.3
basedef --host api host upgrade
basedef --host api secrets status
basedef --host api secrets check
```

Agent activation reconciles the installed Manifest. It verifies the new archive **before** replacing the old sidecar and reuses the named volumes. No new Apply, bootstrap or Service Deploy is required. Repeat the narrow inspection and compare the archive label to the [v0.16.3 pins](https://github.com/basemntai/basedef/blob/v0.16.3/src/secrets/deadbolt.rs) for the Engine architecture:

| Linux musl | dev-369 archive SHA-256 |
| --- | --- |
| AMD64 | `e0f0760f4422f09979610f852c82747c0779c32841135fa4158e5b114ff9435a` |
| ARM64 | `51d1b592b115d4a5657054d055ac9aa314ab257208ea902d0a3dfb1ebb5749d7` |

Expect `Deadbolt unlocked`, version `0.0.0-dev-369`, the intended vault available, and `secret references resolved`. If anything differs, stop Deploys and check the upgrade result and both mounts. Restore the matching state pair if needed; never regenerate the unlock key or use `docker rm -v`.

## Use 1Password Connect instead

[Deploy Connect](https://www.1password.dev/connect/get-started) separately. Grant it access to a dedicated `Production` vault. Keep `1password-credentials.json` on the Connect side. Give `api` a separate expiring **read-only Connect token** for that vault, not a personal login. The agent must reach a trusted HTTPS origin directly: no URL credentials, subpath, query, fragment or redirects.

Add this top-level block, substituting your origin:

```yaml
secrets:
  onepassword:
    host: https://connect.example.org
    token: env://OP_CONNECT_TOKEN
```

Replace `secret` and add `files` under `services.api.env`:

```yaml
secret:
  SESSION_KEY: op://Production/API/Sessions/Key
files:
  SIGNING_CERT: op://Production/API/TLS/signing.pem
```

Create item `API` with field `Key` in section `Sessions` and UTF-8 attachment `signing.pem` in `TLS`. The latter becomes `/run/secrets/SIGNING_CERT`, mode `0400`. Set `services.api.user` to the application's numeric UID for a non-root reader.

Supply the exported token from a secure store with tracing off. On **fresh** Hosts, pass it only to `api`:

```sh
basedef manifest check
basedef --host api host bootstrap --env OP_CONNECT_TOKEN
basedef --host inference,db host bootstrap
basedef manifest apply
basedef --host api secrets check
```

Omitting `host` or `token` selects agent variables `OP_CONNECT_HOST` or `OP_CONNECT_TOKEN` respectively. Pass each required name at bootstrap. An explicit token reference accepts only `env://` or an agent-local regular file such as `file:///state/credentials/connect-token`, provisioned separately. The adapter strips trailing CR/LF from the token, not from an attachment.

### Resolve a missing or ambiguous value

`op://Production/API/Key` searches **all** sections, fields and attachments together for the last component. A label and a filename can collide. Add the section or use IDs. Matching within the item ignores ASCII case. Use IDs for names outside ASCII letters, digits, spaces, `-`, `_` and `.`; percent encoding and query options aren't supported. A 26-character alphanumeric vault or item component is treated as an ID. Check token scope, active item state and Connect synchronization. Binary attachments, empty values, NULs and provider responses over 10 MiB fail.

## Rotate without guessing which value is live

1. Keep the old credential accepted during overlap where possible. Update the provider, wait for sync and run `basedef --host api secrets check`. If the reference changed, apply first. For a new Connect token in the environment, schedule [`host bootstrap --replace`](upgrading.md#upgrade-an-enrolled-host) with **all** required `--env` names, then check before [revoking the old token](https://www.1password.dev/connect/manage-connect#revoke-a-token).
2. For a changed application value, recreate its consumers. For example, with approved immutable tag `v42`, run `basedef deploy api -P --version v42`. Restart reuses the old environment and mounts. Rollback also resolves current references; restore the source if the new value is wrong.
3. Check `basedef status api` and a real session operation before retiring the old credential. Retained Releases can still hold copies. On Host retirement, remove its verified device from the trusted Deadbolt device or revoke its Connect token, then rotate values it could read. Removing a reference isn't revocation.
