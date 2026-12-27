# Getting started

[Docs](README.md) · [Commands](commands.md) · [Manifest](manifest.md)

Start with [Key concepts](key-concepts.md) for the terminology.

After installation, [build and roll back a local website](first-deploy.md), [deploy multiple applications on one Base](multiple-apps.md), or [connect three Hosts using public images](multi-host.md).

## Install basedef

Install **one binary on your workstation or CI runner**. Choose Linux, macOS or Windows on x86-64 or ARM64. Manifest checks and iroh control need no Docker client; remote operator commands need the Docker client and SSH, not a local daemon. The Docker Engine that hosts your Services must run **Linux containers**.

### Linux and macOS

The [shell installer](../install.sh) writes `basedef` to `$HOME/.local/bin`. It uses `curl`, `gzip`, `mktemp` and either `sha256sum` or macOS's `shasum`. It does not modify your shell profile. Add the PATH line to your profile if needed.

```sh
curl -fsSL https://basedef.sh/install.sh | sh
export PATH="$HOME/.local/bin:$PATH"
basedef --version
```

To inspect the script first or choose another location:

```sh
curl -fsSL https://basedef.sh/install.sh -o install.sh
less install.sh
BASEDEF_INSTALL_DIR="$HOME/bin" sh install.sh
```

The script downloads the native binary for your architecture from the [latest stable GitHub Release](https://github.com/basemntai/basedef/releases/latest). To pin a particular release, pass the tag to the installer:

```sh
curl -fsSL https://basedef.sh/install.sh | BASEDEF_VERSION=v0.16.2 sh
```

### Windows

Use Windows PowerShell 5.1 or PowerShell 7. No WSL, Bash, Rust toolchain or separate agent installation is needed. The [PowerShell installer](../install.ps1) detects the machine architecture and installs `basedef.exe` in `%LOCALAPPDATA%\basedef\bin`. The PATH change below lasts for this session. Add that directory to your **user** Path in Environment Variables for future shells.

```powershell
irm https://basedef.sh/install.ps1 | iex
$env:Path = "$env:LOCALAPPDATA\basedef\bin;$env:Path"
basedef --version
```

To inspect the script first and pin a version:

```powershell
Invoke-WebRequest https://basedef.sh/install.ps1 -OutFile install.ps1
Get-Content .\install.ps1
$env:BASEDEF_VERSION = 'v0.16.2'
.\install.ps1
Remove-Item Env:BASEDEF_VERSION
```

Use a local absolute path in `$env:BASEDEF_INSTALL_DIR` for a custom installation. Respect your organization's execution policy. The CLI uses the same arguments on all platforms, but many walkthroughs use shell syntax. In PowerShell, assign variables with `$env:NAME = 'value'`, use a backtick instead of a backslash to continue lines, and use [PowerShell hooks](hooks.md#windows-powershell) for local scripts. Commands passed through `service exec` still run inside the target container.

### Integrity and mirrors

Both installers check the compressed archive's SHA-256 and the binary's reported version before replacing an existing installation. The checksum comes from the same release, so it detects corruption, not a compromised publisher. Releases are not signed with Apple Developer ID or Windows Authenticode. Follow your device's software approval policy. You can also build from source below.

For the installers and [CLI upgrades](upgrading.md#update-the-local-cli), `BASEDEF_DOWNLOAD_BASE` accepts an HTTPS mirror or a local `file:///` URL. Preserve the release layout: `latest/download/VERSION` and `download/v0.16.2/basedef-<target>.gz` with a matching `.gz.sha256`. With `BASEDEF_VERSION` set, no `latest` file is needed. Each gzip archive contains one executable, not a directory or a second helper program. Only use a mirror you trust to supply executable code.

## What goes where

| Machine | Requirements |
| --- | --- |
| Operator | Linux, macOS or Windows, `basedef`, Docker CLI and an SSH client for remote Docker. Git for inferred Release tags. Docker Buildx only if building. |
| Target Host | Linux and Docker Engine API 1.44+ at `/var/run/docker.sock`. `host setup` can install Docker over SSH on [a fresh Linux machine](hosts.md#bootstrap-or-setup). |
| CI runner | `basedef`, the checked-out Manifest and verified public pins. Use a [Deploy key](control-and-ci.md) over iroh or an existing SSH/Docker path. An iroh prebuilt-image Deploy needs no Docker client, SSH key or Wire join. |

Docker Engine and containerd are Host services. Each Base on a Host has **one agent and one stable Switchboard container**, both running the same basedef executable. The agent handles Deploys and health; Switchboard owns private DNS and TCP forwarding. Standard enrollment installs no basedef binary or systemd unit on the target filesystem. The separate [private SSH option](opkssh.md) installs two Host services for access outside Docker. Workloads and optional third-party tools (Caddy or HAProxy, `cloudflared`, Alderson, `wireproxy`, userspace Tailscale and Deadbolt) run in separate containers. Host Tailscale instead requires an existing Host node. A Host name refers to one Engine within a Base. Don't model multiple Hosts against the same Engine. Neither Compose nor Swarm is required.

On macOS or Windows, `address: local` can target Docker Desktop with Linux containers. `docker version --format '{{.Server.Os}}/{{.Server.Arch}}'` must show `linux/amd64` or `linux/arm64`. For a remote Host, install the Docker CLI and OpenSSH client on your workstation; use `address: deploy@server` instead. `host setup --yes` prepares the **remote Linux Host**, never the operator OS.

### Which agent runs on the Host?

Each release includes the CLI binaries and a matching multi-architecture [GHCR image](https://github.com/basemntai/basedef/pkgs/container/basedef). When creating a new agent, the CLI asks the target Docker Engine for its platform and pulls the matching tag, for example `ghcr.io/basemntai/basedef:v0.16.2`. There is no need to run the image yourself or copy the CLI to the Host. Repeating bootstrap without `--replace` reuses the existing agent.

If the pull fails, basedef falls back to its local payload. To skip GHCR entirely for the agent, use `basedef --host dev host bootstrap --offline`. Official macOS and Windows releases contain compressed imports for **both** Linux architectures and stream the matching one to Docker. Linux packages its running executable on matching Hosts. See [offline distribution](upgrading.md#without-a-registry-pull) for a different Linux architecture or a custom build. This doesn't change how applications or proxies are pulled.

## Build the CLI

From a checkout, with a current stable Rust toolchain (edition 2024), a C toolchain and Git:

```sh
git clone https://github.com/basemntai/basedef.git
cd basedef
cargo install --locked --path .
basedef --version
basedef deploy --help
```

Ensure Cargo's bin directory is on `PATH` (normally `$HOME/.cargo/bin`). To run without installing, use `cargo build --locked` and `./target/debug/basedef`. There is no need to publish the agent image to your application registry.

For a self-contained x86-64 Linux binary, install a matching musl C compiler (for example `musl-gcc` from `musl-tools`) and run:

```sh
rustup target add x86_64-unknown-linux-musl
cargo build --locked --release --target x86_64-unknown-linux-musl
./target/x86_64-unknown-linux-musl/release/basedef --version
```

For a custom build, add `--offline` to the `host setup`, `host bootstrap` or `setup` commands below so the Engine doesn't pull a release image. On matching Linux this packages the running executable, including the loader and libraries for a native dynamic development build. From a plain macOS or Windows source build, supply a matching static Linux executable via `BASEDEF_AGENT_BINARY` or [build a bundled CLI](development.md#bundle-offline-bootstrap-on-desktop). Official desktop releases already include those payloads.

## Initialize a project

See [project layout and independent environments](project-layout.md) and [how to update a Base](project.md).

Run `basedef init` from your application repository. It never replaces an existing Manifest. With `basedef -c config/deploy.yml init`, it also creates missing parent directories. Only the Manifest moves; other files are relative to the working directory.

| File | What to do |
| --- | --- |
| `basedef/basedef.yml` | Edit the example Base, SSH address, Artifact, port and readiness path. Keep your application's own Dockerfile. |
| `basedef/secrets` | Optional commented dotenv template, created with mode `0600`. Existing secrets are preserved. |
| `basedef/hooks/*.sample` | Examples for `pre-build`, `pre-deploy` and `post-deploy`. Review before removing the `.sample` suffix to activate a [hook](deployments.md#hooks). |
| `.gitignore`, `.dockerignore` | Exclude dotenv files, `.ssh/`, `*.key`, `*.token`, `basedef/secrets*`, `basedef/logs/` and `basedef/*.cloud-init.sh`. Public Host pins and [public SSH profiles](opkssh.md#developer-login) can go in Git. Docker also excludes `.git` and `basedef/*.ssh.json`. Review custom secret files, nested build contexts and already tracked files separately. |

## Prepare a remote Host

See [Hosts, Sites and SSH](hosts.md) for Docker contexts, SSH aliases, nonstandard ports and targeting a subset of machines.

Want OIDC login and no public SSH listener? [Use opkssh and Pigeons](opkssh.md) over an existing trusted SSH connection, or [generate cloud-init user data](opkssh.md#new-vps-with-cloud-init) before creating the VPS. The optional access services are separate from the containerized agent. The commands below describe the default path without `--opkssh`.

Set `hosts.dev.address` to a trusted SSH destination such as `deploy@server.example.org`, an SSH config alias or `ssh://deploy@server.example.org:2222`. Leave `control.transport` unset so operator commands use the same path. Verify the SSH host fingerprint independently and establish known-host trust before running setup. The operator needs the Docker CLI but not a local daemon to provision a remote Engine.

**Only approve trusted administrators.** `--yes` authorizes package installation and adding the SSH user to the root-equivalent `docker` group when necessary. Use root or an account with non-interactive sudo or doas for that step. Limit the targets with `--host`, `--site` or `--tag`. Omitting selectors targets all Manifest Hosts.

```sh
basedef manifest check
basedef --host dev host setup --yes
```

On a fresh Linux Host, setup detects the package and service managers. See [package sources and prerequisites](hosts.md#bootstrap-or-setup). It reuses a working Engine. If the remote `docker.service` is active but disabled at boot, `host setup --yes` enables it without restarting it. This requires root or non-interactive sudo or doas. A listening `docker.socket` alone can leave all containers offline after reboot until someone runs a Docker command. Use `host bootstrap` instead if you manage startup yourself.

The command does not remove conflicting packages, upgrade a working Engine, configure SSH, apply the Manifest or deploy the app. For an immutable image or a package manager without suitable Docker packages, provision a compatible Engine first. `address: local` only uses an existing Engine selected by the Docker CLI, never a local package manager.

Already have access to Docker? `basedef --host dev host bootstrap` skips package and group setup. Both paths create or start `bd-<base>-agent` and `bd-<base>-switchboard` and save public pins. Repeating setup reuses the agent unless you explicitly request `--replace`. After changing group membership, close any cached SSH master connection if it still has the old permissions.

## First deployment

For a real deployment without a registry account, follow the [private local demo](examples.md#run-a-private-web-server). For a project of your own:

1. Initialize your project as described above.
2. Choose a unique `base`. Replace `hosts.dev.address` with `deploy@server.example.org` or a trusted SSH alias. Keep SSH off the public network where possible. Verify the Docker context and SSH identity before granting Docker access.
3. Set `artifact` to a repository your builder can push to **and** your Hosts can pull from. Have the app bind its container interface, not just loopback. For HTTP readiness, use an unauthenticated path returning 2xx. Omit `ingress` until DNS and access are ready.
4. Run `basedef manifest check`. Check placement and filenames locally with `basedef manifest`. This does not connect, read the operator's dotenv values, issue certificates or test the image.
5. On fresh remote Hosts, prepare Docker with `host setup --yes` first. **Using Deadbolt?** [Apply and pair before deploying](deadbolt.md) instead of running `setup api`. Otherwise, run `basedef setup api` for a Dockerfile build or `basedef setup api -P --version v42` for a tag already in the registry. Do not run both. Top-level `setup` assumes Docker is available and also boots any missing selected accessories. Use the staged sequence below for dependency ordering.
6. Verify `basedef status api`, `basedef service releases api` and `basedef switchboard routes`. Check a real request from a client, not just the process state.

### Staged enrollment for multiple Hosts

Start with the [example Manifest](examples/basedef.yml). Adapt paths and credentials, including the referenced `SESSION_KEY` in `basedef/secrets`. Run from the project root, with the same `-c` and `-d` options on each command if applicable.

```sh
basedef manifest check
basedef host bootstrap
basedef manifest apply
basedef secrets check
basedef accessory boot redis
basedef deploy inference --skip-apply
basedef status inference
basedef deploy api --skip-apply
basedef status
basedef switchboard routes
```

`host bootstrap` creates `bd-<base>-agent`, `bd-<base>-switchboard`, their private state volume, the ordinary `bd-<base>` bridge and the internal `bd-<base>-wire` bridge. Both containers have administrative Docker socket access. Switchboard also gets `NET_ADMIN` in its own network namespace for [private Wire addresses](networking.md#what-runs-on-each-host). Managed Services and accessories join both bridges when created.

Bootstrap writes the two **public** identities for each Host to `basedef/<base>.pins.yml`. Review and commit the pins with the Manifest so other operators and CI can authenticate the same machines. On another laptop, use the same project and [your own authorized SSH/Docker access](access-policy.md); there is no separate operator login to enroll. Add `basedef/secrets*`, `.env` and any custom secret file to both `.gitignore` and `.dockerignore` before building.

The example uses `--skip-apply` because you already applied and checked the configuration. Normally `deploy` applies it once across selected Hosts before the first Release. Enroll all Hosts before applying a multi-Host Wire. `manifest apply` installs the complete approved configuration on selected Hosts and reconciles infrastructure. It does not start a new application Release. For explicit vault references, [pair or provision the adapter](secrets.md) before deploying workloads that depend on it.

## Change or upgrade

| Change | Action |
| --- | --- |
| CLI on this computer | [Preview with `basedef upgrade --check`, then run `basedef upgrade`](upgrading.md#update-the-local-cli). |
| Application code only | `basedef deploy api --skip-apply` to leave settings untouched. Add `-P` for a prebuilt image. |
| Manifest runtime settings or dotenv values | `basedef deploy api` applies and releases `api`. For infrastructure changes without a Release use `basedef manifest apply`. Reboot affected accessories separately. |
| Proxy routes, Callsigns, Wire membership or peer grants | Apply on all affected agents, not just the backend. Recreate callers if their configured addresses changed. Verify actual paths. |
| Agent version only | [Upgrade the existing agent](upgrading.md#upgrade-an-enrolled-host) with `basedef --host api host upgrade`. It keeps state, environment and the separate Switchboard. |
| Enrolled relay settings, agent environment or Host Tailscale address/port binding | `basedef --host api host bootstrap --replace`, including **all** required `--env NAME` options again. Apply reviewed runtime settings separately. |
| CI access via iroh | [Create or revoke a Deploy key](control-and-ci.md#create-list-and-revoke-deploy-keys) with Docker access. No restart or Apply needed. |

Replacement interrupts agent-managed traffic. Preserve the state volume and verify the returned pins. Never replace agents just to add an operator or restart an application. See [operator access](access-policy.md) and [operations](operations.md) before changing a production Host.

## Clean up the local demo

These commands are **only** for the exact `base: demo`, `web`, `dev` configuration in the README. Confirm the Docker context and inspect the resources first. `service remove` permanently removes the Service's local Release history. The remaining commands remove the demo's agent, Switchboard and both bridges; deleting the state volume destroys its enrollment identity.

```sh
docker context show
docker ps -a --filter label=basedef.base=demo
basedef --host dev service remove web --yes
docker stop bd-demo-agent bd-demo-switchboard
docker rm bd-demo-agent bd-demo-switchboard
docker network rm bd-demo-wire
docker network rm bd-demo
docker volume rm bd-demo-state
docker image rm basedef-agent:demo
```

Archive or remove the **demo's** pins after intentionally retiring the Host. Do not delete pins to bypass a mismatch. For production, [retire workloads deliberately](operations.md#move-or-retire-a-workload) and back up persistent data separately.
