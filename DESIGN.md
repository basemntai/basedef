# basedef — operating guide and design

> This is the original design record. It includes alternatives and proposed
> features. Use the [operator documentation](docs/README.md) and
> [CLI reference](docs/commands.md) for the behavior available today.

## Running basedef

The command examples here describe the Rust implementation. The Kamal parity
table further down is a design comparison, not a list of shipped commands.

The native CLI runs on Linux, macOS and Windows. Build with `cargo build --release`. For a static distribution use
`cargo build --release --target x86_64-unknown-linux-musl` with the Rust musl
target and matching C toolchain installed. Install the resulting `basedef`
binary on the operator machine, not on every Host. Bootstrap pulls the matching
GHCR image for the Engine platform. Official Windows and macOS executables embed
both Linux payloads for `--offline`, without installing a second executable.
For Linux cross-architecture offline deployment, set
`BASEDEF_AGENT_BINARY` to the matching static Linux build for the target architecture.
A native Linux development build can package its own loader and shared libraries.

A Host needs Linux and Docker Engine (API 1.44 or later), and the operator needs
Docker CLI access for bootstrap and normal operator commands. `address: local`
uses the current Docker context. A remote `address: deploy@api` uses Docker
over SSH; that account must be able to use Docker. Existing private SSH routes
and aliases work without opening public port 22. Docker access, including the
agent's socket, is root-equivalent.

```sh
basedef init                          # create basedef/basedef.yml; edit before deploying
basedef manifest check
basedef setup                         # enroll, apply, boot missing accessories, build + deploy
basedef deploy api                    # apply, build, push, pull, health gate, switch
basedef build push api --version v42  # alternatively build separately
basedef deploy api -P --version v42   # no local build or push
basedef service releases api
basedef rollback --service api        # use previous retained image ID
basedef logs api -f --lines 100 --grep error
basedef status
basedef callsign api
basedef switchboard routes
```

The default Manifest path is `basedef/basedef.yml`; `-c` overrides it. `-d prod`
merges `basedef/basedef.prod.yml` recursively (lists replace, not append). Give each
destination its own Base name. Filter operations by `--host`, `--site` or
`--tag`. Run from the project root. Command aliases are argument lists, not
shell strings. `--local-image` skips pulling too, using an image already on
the selected Hosts. Without an explicit Release tag, builds use Git HEAD
with a random suffix for dirty worktrees. For split jobs, use the same
explicit tag in both or a pinned prebuilt reference.

For separate enrollment, use `basedef host bootstrap`, then **commit the
public pins** in `basedef/<base>.pins.yml` and run `basedef manifest apply`.
Do not commit private keys or other credentials. The agent persists its identity,
approved Manifest and journal in the `bd-<base>-state` Docker volume. Use
`manifest apply` for infrastructure-only changes. Every `deploy` applies
once by default, including in CI. Use `--skip-apply` to retain installed
settings. Routine code-only updates use `host upgrade`. For enrolled environment
changes or [Switchboard updates](docs/upgrading.md#upgrade-an-enrolled-host), plan
`host bootstrap --replace` and repeat all required `--env NAME` arguments.
It replaces the agent and Switchboard, interrupting Wire traffic while keeping
Host state and pins. Do not delete the volume to fix a key mismatch. Verify
the Host out of band.

### HTTPS and Cloudflare

**Caddy is the default.** Set `ingress.proxy: haproxy` to use HAProxy instead.
Both use the same routes, Wire backends, TLS options and Cloudflare settings.
No `ingress` block means no public proxy. To switch, change `proxy` and run
`basedef manifest apply`. Only one proxy can bind TCP 443 at a time; switching
can interrupt traffic while the new proxy starts and obtains certificates.
If activation fails, basedef restarts the previous proxy. Ordinary Deploys
reload the selected proxy in place.

| Public path | Origin | Certificate validation |
|---|---|---|
| DNS directly to one ingress Host | Proxy, TCP 443 | Let's Encrypt TLS-ALPN-01 on 443; no port 80 |
| Custom certificate on one or more ingress Hosts | Proxy, TCP 443 | Operator-supplied PEM chain and key; no ACME challenge |
| Cloudflare proxied DNS (orange cloud) | Proxy, TCP 443 | Let's Encrypt DNS-01 or custom PEM; Cloudflare Full (strict) verifies the origin |
| Cloudflare Tunnel | cloudflared to private proxy on loopback | Cloudflare edge TLS and encrypted outbound tunnel; no public Host listener |

For an orange-cloud origin, keep the proxied record pointing at the ingress
Host. No Cloudflare Origin CA certificate, port 80 or temporary grey-cloud
switch is needed. Configure **Full (strict)** for the zone and **Always Use
HTTPS** at the edge. Flexible mode sends HTTP to the origin and will not
work. An optional `set_strict: true` explicitly authorizes changing the
**entire zone** after installing the certificate. Check other origins first.
The default is read-only verification; per-hostname Cloudflare rules may
override the zone setting and must also use secure origin TLS.

```yaml
base: production
hosts:
  api: {address: deploy@api-1}
services:
  api:
    artifact: ghcr.io/example/api
    hosts: [api]
    port: 3000
    replicas: 2
    health: {path: /health, timeout: 30}
ingress:
  proxy: caddy  # default; change to haproxy to opt in
  hosts: [api]
  routes:
    api.example.com: api
  tls:
    email: ops@example.com
    cloudflare:
      zone_id: 0123456789abcdef0123456789abcdef
      token: env://CF_API_TOKEN
      proxied: true
      set_strict: false
```

Give the token **DNS Edit** and **Zone Settings Read** for that zone only
(**Zone Settings Edit** for `set_strict`). Supply the value to the ingress
agent, not the Service: `basedef setup --env CF_API_TOKEN` with the variable
already exported, or use a Deadbolt reference. Never put the value in YAML.
The agent needs access again at renewal time. Certificates and account keys
persist across restarts. `basedef ingress sync` reconciles on demand;
`basedef ingress logs -f` streams the active proxy's logs. Do not target a production
orange-cloud hostname with a staging certificate.

For direct access, omit `tls.cloudflare`. DNS must point at the Host and
TCP 443 must reach the proxy, including any published IPv6 record. Use
`tls.staging: true` for issuance tests; staging chains are not publicly
trusted. For DNS-01 on an unproxied record set `proxied: false`.

Caddy handles direct TLS-ALPN-01 issuance and renewal itself with Let's
Encrypt as the only issuer. Back up the `bd-<base>-caddy-production` Docker
volume separately from the agent state. Staging uses a separate volume.
HAProxy uses the agent for TLS-ALPN-01. Switching engines in direct mode
can require new issuance. Both use the agent's shared DNS-01 certificate
cache and renewal flow for Cloudflare, without a Caddy plugin or DNS token
in the proxy. On upgrade, Manifests without `proxy` select Caddy.

**Bring your own certificate.** As in [Kamal](https://kamal-deploy.org/docs/configuration/proxy/#custom-ssl-certificate),
supply both PEMs through secrets. Replace the automatic `tls` settings with:

```yaml
ingress:
  hosts: [api]
  routes: {api.example.com: api}
  tls:
    certificate_pem: deadbolt://production/origin/fullchain
    private_key_pem: deadbolt://production/origin/private_key
```

Use a leaf-first PEM chain and matching unencrypted PEM private key. The same
secret reference schemes work here as for Services, including `env://` and
`file://` on the ingress agent. Never put the PEM values in the Manifest.
Every route must be covered by the certificate's DNS names; wildcard SANs
and additional names are allowed. Clients must trust the issuer.

Omit `email`, `staging` and `tunnel`. For orange-cloud origins, keep the
`tls.cloudflare` block with `proxied: true` to restrict access to Cloudflare
and verify Full (strict). Custom certificates need no DNS Edit permission
unless the agent is also managing public addresses.
Cloudflare Origin CA certificates are intended for proxied traffic, not
direct browser access.

Run `basedef manifest apply` to change references. You manage renewal:
replace both secrets and run `basedef ingress sync` to reload the proxy.
An invalid pair fails the sync without replacing the active certificate.
Remove both references to return to automatic issuance.

For a remotely managed Tunnel, replace the entire `tls` section with
`ingress.tunnel: env://TUNNEL_TOKEN` (a sibling of `routes`). Configure the
published hostname's service in Cloudflare as `http://127.0.0.1:8080`,
preserving Host. cloudflared shares the proxy's network namespace. Permit
outbound TCP and UDP 7844. The application port is never published.

See [Let's Encrypt challenges](https://letsencrypt.org/docs/challenge-types/),
[Cloudflare Full (strict)](https://developers.cloudflare.com/ssl/origin-configuration/ssl-modes/full-strict/)
and [Tunnel firewall requirements](https://developers.cloudflare.com/cloudflare-one/networks/connectors/cloudflare-tunnel/configure-tunnels/tunnel-with-firewall/).

### Control credentials and secrets

For CI without SSH, an operator uses existing Docker access and verified pins
to run `basedef --host api deploy-key create ci-api`. This installs the public
key on the selected Host without a restart and prints the private value once.
Pass it securely as `BASEDEF_DEPLOY_KEY` to a trusted runner, with the
approved Manifest and verified pins. For an image-only release use
`basedef --host api deploy api -P --version "$IMAGE_TAG" --skip-apply`.
A Deploy key is reusable and root-equivalent on each Host that accepts it,
not a Service-scoped permission. Keep it out of builds, untrusted jobs,
command logs and artifacts. Alternatively, bring up your own private
Tailscale or WireGuard connection and use ordinary authenticated SSH and
Docker in CI. Network membership alone confers no Docker access.

A builder still needs separate registry push access. Push only from protected
workflows: a principal able to replace application code can access the secrets
that application is allowed to read.

**There is no default secret manager.** Omit `secrets` entirely if you don't
need one. To use a plain dotenv file, create `basedef/secrets` in the project
root and list only the keys a Service needs:

```dotenv
DATABASE_URL=postgres://db.internal/app
APP_TOKEN='a value with spaces'
```

```yaml
env:
  secret:
    - DATABASE_URL
    - API_KEY:APP_TOKEN
```

`API_KEY:APP_TOKEN` sets `API_KEY` from the file's `APP_TOKEN`. This list
also works under `services.<name>.env` and `accessories.<name>.env`.
Top-level `env` applies to Services, not accessories. Alternatively, use an
existing file and mix adapters with the mapping form:

```yaml
secrets:
  env_file: .env
services:
  api:
    hosts: [api]
    artifact: ghcr.io/example/api
    env:
      secret:
        API_KEY: dotenv://APP_TOKEN
        DATABASE_URL: op://production/db/url
      files:
        SIGNING_KEY: deadbolt://production/app/key
```

`secrets.env_file` selects exactly that file, relative to the working
directory or absolute. Without it, named file references read
`basedef/secrets-common` first, then `basedef/secrets`. With `-d prod`,
`basedef/secrets.prod` replaces `basedef/secrets`. Later entries win.
The CLI uses dotenv syntax, not shell execution. Single-quote literal `$`
characters. Keep the files private and exclude them from **both** Git and
Docker build contexts (`.gitignore` and `.dockerignore`).

`setup`, `manifest apply` and an operator `deploy` read only when file keys are
requested. They reject missing or empty keys before contacting Hosts, and
send only each Host's effective keys over the authorized control path.
Each agent keeps a separate mode `0600` plaintext snapshot in its state
volume, not in the Manifest. Protect this volume like the original file.
To rotate, update the file, run `basedef manifest apply`, then `basedef deploy`.
A prebuilt CI rollout with `--skip-apply` uses the installed snapshot and
needs no local application secrets file.
`basedef secrets check` checks the values installed on the selected Hosts.

**Adapters.** `deadbolt://` and `op://` choose Deadbolt and 1Password Connect
explicitly; `env://NAME` reads the agent's environment, and `file:///path`
reads a file inside the agent. Other managers can export a dotenv file or
populate an agent variable or file. `secret://` is only valid when you
explicitly set `secrets.provider` to `deadbolt` or `1password`.

For a new Deadbolt vault, configure a `deadbolt://` reference or select
`secrets.provider: deadbolt`, then use `basedef secrets init production` with
Deadbolt on the operator machine. After Host bootstrap and Manifest application,
use `deadbolt -v production devices add` on the trusted device and supply the
short-lived code to `basedef secrets pair-host --host api` on stdin.
`basedef secrets status` and `basedef secrets check` never display values.
Rotate on the trusted device, allow peer sync, then Deploy again. A Docker
restart alone does **not** replace a container's environment. Enroll only
Hosts that may read the entire vault, and remove retired devices and rotate
any exposed credentials. Protect and back up the agent state volume: it
contains the unattended unlock key.

Use `env.secret` for environment variables, `env.files` for files under
`/run/secrets` (numeric `user` for non-root Services). The `secrets.onepassword`
block takes `host` (HTTPS) and `token` (`env://` or `file://`). Registry pulls use `registry.server`,
`registry.username` and `registry.password` (a reference) only for that
registry. Authenticate the operator's builder separately with `docker login`
or `basedef registry login` with an `env://` or `dotenv://` reference.

## Design

basedef is a standalone deployment tool for running containerized services on
hosts. It started from frustrations with Kamal (host-to-host networking
requiring Tailscale, closed ports, etc.) and is now being designed **from the
ground up** rather than as a Kamal extension.

## Vocabulary

These terms are used consistently for basedef concepts:

| Concept | Term | Meaning |
|---|---|---|
| Infrastructure environment | **Base** | Your entire infrastructure deployment |
| Physical server | **Host** | A machine running basedef |
| Logical grouping | **Site** | A location or provider grouping |
| Private network | **Wire** | The private connectivity layer |
| Application | **Service** | An application you deploy |
| Deployment | **Deploy** | Release a service onto hosts |
| Configuration | **Manifest** | Desired state for infrastructure |
| Service identity | **Callsign** | Stable identity for every Service instead of relying on IP addresses |
| Service discovery & routing | **Switchboard** | The communications directory and routing control plane |
| Container image | **Artifact** | A built image ready for deployments |
| Release | **Release** | A version of a service |
| Health monitoring | **Status** | Host and service health |

## Goals and constraints

- **Single static Rust binary**, lightweight and easy to install.
- **Host prerequisites: Linux + Docker**, with an existing SSH path for
  remote operators. basedef's agent and helpers run as containers, not as
  mandatory Host services.
- **Vanilla Docker only (Kamal-style):** plain Docker Engine primitives —
  containers, user-defined networks, volumes/bind mounts, labels, env files,
  logs, Status checks, restart policies. **No Docker Compose, no Swarm, no
  Kubernetes, no external orchestrator.** Basedef drives the Docker Engine API
  directly and implements all Deploy/rollout/routing logic in its own Rust
  code; companion containers are standard images it starts and manages
  (proxy, cloudflared, Tailscale, Deadbolt sidecar).
- **Operator control**: Docker locally or over the Host's existing SSH path.
  No separate basedef user enrollment.
- **Optional CI over pinned iroh**: reusable Deploy keys authorize basedef
  operations on the Hosts that accept them, without requiring SSH on the
  runner or a public control listener. Bootstrap, upgrade and key management
  stay on the Docker path.
- Keep normal Docker networking for Service containers (same-host container-to-
  container communication on a project Docker network, like Kamal).
- **Wire** between Hosts over a configurable transport:
  - `iroh`
  - `wireguard`
  - `tailscale` — with a choice of containerized userspace Tailscale or the
    Host's existing Tailscale.
- **Callsigns and Switchboard**: Services and accessories opt into receiving
  Wire traffic with an explicit Callsign and port. A stable Switchboard container
  resolves names and routes connections across agent upgrades.
- **Closed ports by default**: the only public listener is the reverse proxy
  on 443 (when proxy ingress is used). With Cloudflare Tunnel ingress, no
  inbound ports are open at all.
- **Public ingress**: Caddy or HAProxy with automatic Let's Encrypt or supplied
  certificates (direct or behind Cloudflare), or a private proxy behind `cloudflared`.
- **Rolling Deploys with Status gates**, draining old instances, and load
  balancing across multiple Service instances.
- **Optional dedicated upstream load balancer** that terminates TLS and routes
  across Hosts over the Wire.
- **No default secret manager**. Choose a plain env file, agent environment,
  agent files, Deadbolt (Anomaly), or 1Password Connect per reference.
- **Kamal feature parity**: adopt Kamal's proven concepts, YAML configuration
  style, command families, logs, and operational workflows (roles/tags,
  destinations, accessories, env/secrets, builders, proxy semantics, hooks,
  boot strategies, locking, rollback, pruning) wherever they fit the
  constraints above. Intentional differences only where basedef's model
  requires them (Docker-only Hosts, pluggable ingress/Wire, closed ports).
- Existing Host Tailscale used for SSH/admin stays independent and untouched.

## Architecture overview

A **Manifest** describes a **Base**: its **Sites**, **Hosts**, **Services**,
accessories, ingress, **Wire**, and secrets configuration. One Rust binary runs
as the operator CLI (on a laptop or CI) and as an agent container on each
**Host**. The agent drives Docker, manages Service containers, ingress
containers, Wire transport, **Callsign** registration with **Switchboard**, and
secret injection.

```mermaid
flowchart TB
  subgraph OP["Operator / CI / Developer"]
    CLI["basedef CLI<br/>laptop or CI runner<br/>Manifest, public pins, Docker access or Deploy key"]
    MAN["Manifest (YAML)<br/>Base: Sites, Hosts, Services,<br/>Accessories, Ingress, Wire, Secrets, Control"]
    BUILD["Artifact build<br/>local or remote builder"]
    REG["Registry<br/>Artifacts"]
    ENV["Optional dotenv file"]
    DEVDB["Optional Deadbolt developer device<br/>vault on laptop or app"]
  end

  subgraph NET["Public network"]
    USERS["Internet clients"]
    CF["Cloudflare edge<br/>TLS termination, optional Access"]
  end

  subgraph BASE["Base: entire infrastructure deployment"]
    SW["Switchboard<br/>communications directory and routing control plane<br/>Callsigns, endpoints, routes<br/>CLI: basedef switchboard routes / basedef callsign api"]
    LB["Optional upstream LB Host(s)<br/>Caddy or HAProxy<br/>TLS termination, health-checked pool<br/>HA pair / cloudflared replicas"]

    subgraph SITE1["Site: cloud-region-a"]
      subgraph H1["Linux Host: api-1<br/>Docker Engine only"]
        AG1["basedef agent container<br/>Docker Engine API, rollout,<br/>Status, logs, local router"]
        ING1["Caddy or HAProxy<br/>TLS on 443 or private behind cloudflared"]
        ACME["Let's Encrypt<br/>TLS-ALPN-01 or Cloudflare DNS-01"]
        SVC1["Service container: api<br/>Callsign: api"]
        SEC1["Optional Deadbolt sidecar<br/>synced vault copy"]
        WIRE1["Wire endpoint<br/>iroh / wireguard / tailscale"]
      end
      subgraph H2["Linux Host: inference-1<br/>Docker Engine only"]
        AG2["basedef agent container"]
        SVC2["Service container: inference<br/>Callsign: inference"]
        SEC2["Optional Deadbolt sidecar"]
        WIRE2["Wire endpoint"]
      end
    end

    subgraph SITE2["Site: home"]
      subgraph H3["Linux Host: redis-1<br/>Docker Engine only"]
        AG3["basedef agent container"]
        SVC3["Accessory container: redis<br/>Callsign: redis"]
        SEC3["Optional Deadbolt sidecar"]
        WIRE3["Wire endpoint"]
      end
    end
  end

  subgraph EXT["External infrastructure"]
    RELAY["iroh relays / Tailscale DERP<br/>NAT traversal fallback"]
    BLIND["Optional Deadbolt blind HTTP remote<br/>S3 / R2 / WebDAV"]
    EXT_SEC["Optional 1Password Connect"]
  end

  %% Build and control plane
  CLI --> MAN
  CLI -->|"basedef build push"| BUILD
  BUILD --> REG
  CLI <-->|"Docker locally or over SSH<br/>or pinned iroh with Deploy key"| AG1
  CLI -.->|"control"| AG2
  CLI -.->|"control"| AG3
  REG -.->|"pull Artifact on Deploy"| AG1
  REG -.->|"pull"| AG2
  REG -.->|"pull"| AG3

  %% Public ingress
  USERS -->|"HTTPS :443"| ING1
  USERS -->|"HTTPS"| CF
  CF -->|"orange cloud: Full strict HTTPS"| ING1
  CF -->|"outbound-only tunnel, no inbound ports"| ING1
  ACME -->|"issue and renew"| ING1
  USERS -.->|"HTTPS :443, optional LB mode"| LB
  CF -.->|"tunnel on LB Host, optional"| LB
  ING1 -->|"Docker network upstream pool"| SVC1
  LB -.->|"Wire upstream pool"| WIRE1
  LB -.->|"Wire upstream pool"| WIRE2
  SW -.->|"Callsign routes and backend pools"| ING1
  SW -.->|"routes"| LB

  %% Switchboard, agents, and Docker
  AG1 <-->|"register Callsigns/endpoints, apply routes"| SW
  AG2 <-->|"register / apply"| SW
  AG3 <-->|"register / apply"| SW
  CLI -.->|"basedef switchboard routes"| SW
  AG1 -->|"Docker Engine API"| SVC1
  AG2 --> SVC2
  AG3 --> SVC3
  AG1 -->|"manages"| ING1
  AG1 --- WIRE1
  AG2 --- WIRE2
  AG3 --- WIRE3

  %% Wire traffic (Service-to-Service)
  SVC1 <-->|"Callsign dial / receive"| WIRE1
  SVC2 <-->|"Callsign dial / receive"| WIRE2
  SVC3 <-->|"Callsign dial / receive"| WIRE3
  WIRE1 <-->|"Wire tunnel: Service traffic"| WIRE2
  WIRE1 <-->|"Wire tunnel: Service traffic"| WIRE3
  WIRE2 <-->|"Wire tunnel: Service traffic"| WIRE3
  WIRE1 -.->|"NAT traversal / relay fallback"| RELAY

  %% Opt-in secret sources
  ENV -.->|"selected values during Apply"| CLI
  DEVDB <-->|"pair / P2P vault sync over iroh"| SEC1
  DEVDB <-->|"pair / sync"| SEC2
  DEVDB <-->|"pair / sync"| SEC3
  SEC1 <-->|"Deadbolt device sync"| SEC2
  DEVDB -.->|"optional store-and-forward"| BLIND
  SEC1 -.->|"optional sync"| BLIND
  SEC1 -->|"resolve at Deploy<br/>Docker Env or read-only volume"| SVC1
  SEC2 --> SVC2
  SEC3 --> SVC3
  EXT_SEC -.->|"HTTPS lookup"| AG1
```

The diagram shows the planes: control (CLI/CI to Host agents), build/registry
(Artifacts to Hosts), public ingress (443 or Cloudflare Tunnel), Wire
(Service-to-Service traffic), Switchboard (Callsign directory/routes), secrets
(env files and optional adapters), and ops (logs/Status).

## Binary, Base, Host, and Site model

- One **native Rust executable per platform**. Static Linux builds support these roles:
  - `basedef` — operator CLI on the workstation/CI: reads the Manifest,
    contacts the agent through Docker locally or over SSH, or through pinned
    iroh with a Deploy key. Orchestrates Deploys without Compose or Swarm.
  - `basedef agent` — runs as a container on each Host with
    `--restart unless-stopped`, owns control, health and Deploy state.
  - `basedef internal-switchboard` — keeps DNS and Wire connections live in
    a separate container while the agent is upgraded.
- Bootstrap pulls the CLI-matched multi-platform agent. Without a registry,
  upload the binary and create a minimal image with Docker image import.
- Both components use the Docker socket and project networks. Switchboard
  owns the private bridge and any Host Tailscale port binding. Mounting
  `/var/run/docker.sock` is root-equivalent on the Host — accepted tradeoff.
- The agent is not a Host-level daemon. Remote Docker commands, including
  bootstrap, upgrades and key management, use the existing SSH path.
- A **Site** is a logical grouping of Hosts by location or provider; a Base
  can contain multiple Sites. Sites inform placement/grouping and future
  locality-aware behavior; exact Manifest schema TBD.

### Control transport and CI authentication

- **Docker for operators:** without a Deploy key, use the current Docker
  context for `address: local`, or Docker over SSH to the remote `address`.
  SSH host-key verification and Docker permissions are the authorization
  boundary. A separate operator identity or enrollment is not required.
- **Pinned iroh for CI:** `BASEDEF_DEPLOY_KEY` selects iroh when
  `control.transport` is omitted or explicitly `iroh`. For regular commands,
  explicit `iroh` requires the key. Forced `local`, `ssh` or `tailscale`
  cannot use it. A denial does not trigger a fallback to Docker or SSH.
  Deploy keys authorize basedef operations including Apply, locks, logs,
  exec, rollback and local-image releases. They do not replace Docker access
  for `setup`, `host setup`, `host bootstrap`, `host upgrade` or key management.
  That separation is not a sandbox: Apply can make lasting changes on a Host.
- **Key lifecycle:** an existing Docker operator installs the public half
  using `deploy-key create NAME`, and can inspect names or remove access with
  `deploy-key list` and `deploy-key revoke NAME`. A key is trusted only on
  the Hosts that accept it. Revocation denies new access there; it does not
  undo changes or cancel issued Wire leases.
- **Independent Wire:** `wire join` and `wire join --persist` obtain a 12-hour
  Wire-only credential via authorized Docker or Deploy-key access to a pinned
  gateway. They then connect directly to the pinned gateway over iroh for
  TCP Callsigns on the selected Wire, including imports, not arbitrary
  forwarding. A normal `deploy` does not join any Wire. Host control pins,
  Host Wire pins, Deploy keys and vault keys are separate.
- **Runner-managed private access:** CI can instead establish its own
  Tailscale or WireGuard route with ephemeral credentials and use authorized
  SSH and Docker. basedef does not vend or join that network for CI. To keep
  basedef iroh traffic off public discovery and relays, opt into
  [private iroh relays](docs/iroh.md#use-your-own-relays).

Pull-based reconciliation from the registry remains a possible design
alternative, not a supported way to Deploy.

## Agent responsibilities

- Parse the Manifest; manage Service/Host placement.
- Service container lifecycle: start new container, wait for **Status**, switch
  upstream on the ingress/router, drain and stop the old container.
- Watch Docker for project containers and identify the live Status-healthy
  instance by labels, so rolling Deploys work — including multiple Service
  instances.
- Register Service **Callsigns**/endpoints with **Switchboard**, apply
  Switchboard routes, and maintain the stable local upstream router that
  ingress containers point at.
- Manage **Wire** transport endpoints/sidecars and Wire forwarding.
- Resolve secrets and inject them into containers at Deploy time.
- Never publish Service container ports to the Host.

## Kamal feature parity

Kamal has already solved most deploy ergonomics. Basedef adopts Kamal's
concepts, YAML Manifest style, command structure, and operational workflows
wherever they do not conflict with basedef's constraints (Docker-only Hosts,
pluggable ingress/Wire, closed ports). Parity is a target built in stages, not
necessarily all in the first milestone.

| Area | Kamal concepts to carry over | basedef mapping |
|---|---|---|
| Config & topology | YAML deploy config, destinations (`-d`) with merged files, `servers` roles + Host tags, `primary_role`, `allow_empty_roles`, `x-` extension sections/YAML anchors, labels, volumes | YAML Manifest with destination overlays; **Sites** group **Hosts**; **Services** carry stable **Callsigns**; roles/tags where useful; add basedef `ingress`/`wire`/`secrets` blocks. Exact schema TBD. |
| Env & secrets | `env.clear` / `env.secret`, destination files, aliases, secret helpers | Named dotenv keys or explicit adapter references. No shell evaluation or required vault. |
| Accessories | Standalone side services (Redis/DB): separate lifecycle, files/directories/volumes, port/network/labels/options/env/cmd, optional proxy | First-class accessories with the same lifecycle and commands; Redis in the example is an accessory. Same no-zero-downtime caveat. |
| Build & registry | `builder` local/remote, arch, context/dockerfile, cache, buildpacks; `registry` login/push/pull, local registry, cloud registry auth; Release tags from git SHA (+ dirty); single `deploy` = build + push + pull + deploy, `--skip-push`/`-P` = pull + deploy | Equivalent build/push/pull of **Artifacts** + registry auth, multi-arch, remote builder, and single-command / split-stage Deploy flow; initial builds may assume a prebuilt Artifact, but parity is the goal. |
| Deploy lifecycle | `init`, `setup`, `deploy`, `redeploy`, `rollback [VERSION]`, `details`, `audit`, `config`, `remove`; deploy lock; health checks; readiness/deploy/drain/stop timeouts; boot `limit`/`wait`/`parallel_roles`; asset bridging; retain containers + prune; error pages | Mirror commands and semantics: **Status**-gated rolling boot, upstream switch, drain, rollback to a Release, prune, lock, audit. Boot throttling and asset/error-page handling are parity goals. |
| Proxy semantics | Host/hosts routing, automatic Let's Encrypt, forwarded headers, health checks, request logs, maintenance mode, shared proxy | Caddy or HAProxy routes public hostnames to healthy Service replicas, directly or behind Cloudflare. |
| Runtime ops | `app`, `accessory`, `proxy`, `server`, `registry`, `lock`, `secrets`, `build`, `prune` command families; exec/shell, containers/images, version, stale containers, live/maintenance | Same command families adapted to basedef vocabulary (`service`, `host`, `ingress`); familiar flags and output. |
| Logs & observability | `logs` for app/accessory/proxy/server with follow/timestamps/since/lines/grep; Docker logging driver/options (root or role); deploy output to file or OTel; audit log | Dedicated log viewer requirements below; same logging driver config and deploy-log output options. |
| Hooks | Local scripts (`.kamal/hooks`) at docker-setup, pre-connect, pre-build, pre-deploy, post-deploy, pre/post-app-boot, pre/post-proxy-reboot, post-app-remove; `KAMAL_*` env; failure aborts | Same hook points with `BASEDEF_*` env and configurable output/verbosity. `docker-setup` is adapted: Hosts already have Docker, so it is not used to install Docker. |
| SSH & concurrency | `ssh` user/port/proxy/jump/proxy_command/keys/config; SSHKit concurrency settings; boot limits | Same SSH configuration support (jump hosts, key data, config files) and Deploy concurrency throttling. |
| CLI ergonomics | Command aliases in YAML, `config` dump, `docs`, `version`, destination flag | Same aliases/destination flag; `manifest`/`details`/`status`/`audit` inspection commands. |

### Intentional differences from Kamal

- `host bootstrap` uses an existing Docker Engine and does not install Host
  packages. Optional `host setup` can prepare a supported Linux Host over
  SSH with explicit authorization.
- The selected proxy replaces kamal-proxy and stays in front of Services even with
  Cloudflare Tunnel.
- Closed-ports posture by default; Service containers never publish Host ports.
- **Wire**, **Callsigns**, and **Switchboard** are built in
  (Iroh/WireGuard/Tailscale, stable Service identities, routing control
  plane); Tailscale is not required for Service-to-Service traffic.
- Host Tailscale is optional; containerized Tailscale is the default Tailscale
  mode.
- Env-file keys are installed at admin Apply, including automatic Apply. Host-side
  adapters can be mixed with them without selecting a global provider.

## CLI command surface (Kamal-inspired)

Use `basedef --help` and each command's `--help` for the implemented surface.
`basedef host bootstrap` enrolls without deploying, `basedef manifest apply`
changes desired state, and `basedef setup` combines enrollment with the
initial Deploy. Non-interactive `basedef service exec api COMMAND ...` runs
on the first replica per selected Host. `basedef lock acquire` pauses
mutations on selected Hosts until `basedef lock release`. `basedef audit`
shows their event journals. `boot.limit` controls parallel Hosts and
`boot.wait` pauses between batches. A failed batch stops subsequent batches;
it does not undo successful Deploys on other Hosts.

## Build and Deploy workflow

Adopt Kamal's push-from-anywhere model:

-- Everything is driven by the basedef binary, repo Manifest and chosen secret
  sources. No hosted authentication is required. The same command works from
  a laptop or trusted CI runner with operator Docker access or a Deploy key.
  Registry push and pull credentials are separate.
- **`basedef deploy` (single command, default):**
  1. Determine the Release tag (Kamal parity: git SHA, dirty suffix when the
     worktree is uncommitted, explicit override).
  2. Build the **Artifact** (local or remote builder, target arch,
     Dockerfile/context, cache controls; `--no-cache`).
  3. Push the Artifact to the configured registry (server/credentials from
     Manifest/secrets).
  4. Pull the Artifact on target Hosts, create the **Release**, and Deploy via
     Status-gated rolling rollout.
- **`basedef deploy --skip-push` / `-P`:** skip Artifact build and push, pull
  the already-pushed Artifact tag on Hosts, and Deploy. Enables separate build
  and Deploy stages and redeploying an existing Release. The tag must be
  deterministic (same repo commit) or passed explicitly so build and Deploy
  reference the same Artifact.
- **Split-stage commands:**
  - `basedef build push` — build and push only (e.g., CI build job).
  - `basedef build deliver` — build, push, and pull onto Hosts (no Deploy).
  - `basedef build pull` — pull the Artifact onto Hosts only.
  - `basedef build dev` — build into the local image store (Kamal parity).
- Example pipelines:
  - Single job: `basedef deploy`
  - Split jobs: build job runs `basedef build push`; Deploy job runs
    `basedef deploy --skip-push` (gating Deploy with environment approvals).
- Registry auth via `basedef registry login`/Manifest/secrets; Hosts must pull
  the Artifact before the container starts.

## Logs and Status observability

"Easily viewable logs" is an explicit requirement:

- Component log commands: `basedef service logs`, `basedef accessory logs`,
  `basedef ingress logs` / proxy logs, `basedef host logs`.
- Follow/streaming (`-f`), timestamps, `--since`, `--lines`, `--grep`;
  multi-Host output prefixed by Host/Service so interleaved lines are
  attributable; consistent output across roles/Hosts.
- **Status** command(s): Host and Service health overview (`basedef status`),
  container status/health via `details`/`containers`, Status-gated rollout
  visibility.
- Container logging driver config at root or per-role (e.g. `json-file` with
  `max-size`), same as Kamal.
- Deploy logs streamed to console, optionally written to files or shipped via
  OpenTelemetry (`output.file`, `output.otel` parity); per-command/per-Deploy
  log files and audit log on Hosts (`basedef audit`).
- Proxy request logs with selectable request/response headers.

## Public ingress

### Modes

- **Upstream-only**: set `ingress.upstream_only: true` to reserve ingress Hosts
  for agent, Switchboard and proxy only. HAProxy balances one private listener per remote
  Host. Each listener reaches only that pinned iroh peer; the receiving agent
  chooses a ready replica. See the [Manifest](docs/examples/upstream.yml).
- **Optional public DNS**: `ingress.tls.cloudflare.manage_dns` publishes
  address records for activated routes. Each ingress Host owns only tagged
  records for its enrolled identity. Discover public egress IPv4 by default
  or select `public_ips` on the Host. Never use the SSH address as an origin.
  No implicit adoption, record deletion or change to zone SSL settings.
- **Reverse proxy**: Caddy (default) or HAProxy publishes only TCP 443. Service
  containers publish nothing; the proxy reaches them over the Docker network or Wire.
- **Cloudflare Tunnel**: `cloudflared` container establishes outbound
  connections to Cloudflare (QUIC UDP 7844, fallback HTTP/2 TCP 7844). Zero
  inbound ports are open. HTTP(S) public hostnames map to the local proxy.
- The **reverse proxy stays in the path even with cloudflared**, bound to a
  private/loopback interface instead of public 443. cloudflared is not a
  backend load balancer: one hostname maps to one local service URL, replicas
  are failover (geographically closest connector, retry on failure) without
  traffic steering or upstream Status checks. The proxy supplies backend
  pools, Status checks, load balancing, and draining, and gives cloudflared a
  stable local target whose config does not change per Deploy.
- Since the proxy stays in front, ingress config is the same across modes
  except the listen address.

### TLS and origin

- Proxy mode: the selected proxy terminates TLS. Let's Encrypt certificates
  renew automatically unless the operator provides a PEM chain and key.
- Cloudflare Tunnel mode: Cloudflare edge terminates client TLS; cloudflared →
  private proxy → containers over HTTP.
- Origin traffic inside the Wire is encrypted by the Wire transport; plain
  HTTP to Service containers is acceptable unless end-to-end TLS/mTLS is
  wanted.
- Proxy should pass `X-Forwarded-For` / `X-Forwarded-Proto` (or PROXY
  protocol); Services trust only the proxy.

### Upstream load balancer topology (optional)

- Dedicated ingress Host(s) terminate TLS (or sit behind cloudflared) and
  hold a Status-checked upstream pool spanning Service containers on multiple
  Hosts, routed over the **Wire**.
- Over WireGuard/Tailscale (L3): LB dials container/Host Wire IPs directly.
- Over Iroh (no L3): LB Host runs a basedef agent exposing local forwarder
  addresses per backend instance; LB upstreams point there; agent opens Iroh
  streams. Adds a userspace hop on the LB Host.
- Ingress Hosts must be provisioned/HA'd (two Hosts, cloudflared replicas for
  failover, or Cloudflare Load Balancing for real cross-origin steering).
- Internal-only Services with multiple replicas need equivalent Status-aware
  selection (agent/router/Switchboard) — design TBD.

### Firewall posture

| Config | Inbound public | Outbound needs |
|---|---|---|
| Tunnel ingress | deny all | TCP and UDP 7844 (cloudflared), Wire transport |
| Caddy or HAProxy, direct or orange cloud | TCP 443 | ACME, Cloudflare API if configured, Wire transport |
| internal-only Base | deny all | Wire transport |
| SSH/admin | admin overlay interface only (`tailscale0`) | — |

- Default-deny inbound on public interfaces, allow established/related.
- Mirror rules in cloud security groups, including IPv6.
- Never publish Service container ports. Publishing only the proxy's 443
  avoids Docker's iptables DNAT bypassing Host firewalls.
- Wire/Service listeners bind only Wire interfaces/local Docker networks, never
  public interfaces.

## Wire, Callsigns, and Switchboard (private networking, identity, routing)

### Callsigns, addressing, and Switchboard

- A **Callsign** is explicit. Without `callsign` and `port` a workload can
  initiate connections on its Wires, but cannot receive Wire traffic.
- `cache.wire` selects the nearest healthy placement. `cache.db.wire`
  selects the `db` Host only. Named Wires use `cache.asia.wire` and
  `cache.db.asia.wire`. No generated or bare aliases.
- **Switchboard** runs in each agent, not on a central server. DNS and
  TCP routing check membership. See [networking](docs/networking.md) for
  isolated Wires and explicit cross-Base iroh imports and exports.

### Wire transports

The agent provides private DNS and a virtual address per route on an internal
Wire bridge. It chooses a healthy replica for each new TCP connection.
Services can share a port without running a container per Callsign.
The ingress pool uses local replicas directly and a private forwarding socket
per remote Host. Backend HTTP probes cross the Wire to test the real origin.
Traffic within a Host does not need a VPN. Cross-Host choices:

- `wire.transport: iroh` (default) opens authenticated streams between pinned
  endpoint identities, with direct connectivity and relay fallback. Control
  credentials are independent from these Wire identities.
- `wire.transport: wireguard` uses a userspace wireproxy container. Set
  `wire.wireguard.hosts.<host>` with `address`, `private_key` (reference),
  `public_key` and `endpoint` (reachable UDP host:port). This mode **publishes
  UDP**. For no inbound ports configure `wire.wireguard.hub` with `public_key`
  and `endpoint`, omit Host endpoints, and provision that external router
  separately with forwarding for the Hosts' /32s.
- `wire.transport: tailscale` with `wire.tailscale.mode: userspace` runs an
  independent official Tailscale container, with `auth_key` as a secret
  reference and persistent state. Use MagicDNS or `addresses` keyed by Host.
  `mode: host` uses an existing tailnet: provide the Hosts' Tailscale IPv4
  `addresses` and omit `auth_key`. Docker binds the agent peer port to the
  specified tailnet address. basedef does not reconfigure Tailscale. Permit the
  configured TCP port (default `16421`) in tailnet policy.

WireGuard and Tailscale routes additionally authenticate the peer's Wire
identity with mutual TLS. No control or service listener is published for
these transports apart from the explicit WireGuard UDP exception.

## Secrets management

### Goals and model

The Manifest contains references, not secret values. At container creation
the agent resolves explicit adapters or reads the approved env-file snapshot.
A prebuilt CI job with `--skip-apply` uses installed references and does not
need the vault or local application secret files. Application code and
anyone with Docker access or a Deploy key can still access credentials
available to the application. A Deploy key is not a secrets boundary.

### How secrets reach containers (Kamal comparison)

Kamal (verified in Kamal 2 source):

- Resolves secrets locally from `.kamal/secrets-common` +
  `.kamal/secrets[.<destination>]` (dotenv with inline command substitution;
  optional vault/1Password helpers populate these files). Keys listed under
  `env.secret` are rendered into an env file; `env.clear` values are passed as
  plain `--env KEY=VALUE` flags (not treated as secrets).
- At app/accessory boot, the rendered secret env file (`KEY=VALUE` lines) is
  uploaded over SSH to the Host with mode `0600` under the app env directory
  (`.kamal/apps/<service-and-destination>/env/{roles,accessories}/<name>.env`),
  then `docker run` is invoked with `--env-file <that path>`. The container
  receives ordinary environment variables; the env file is overwritten on each
  boot and old containers keep their own env.
- It is **not** Docker secrets. Standalone Docker has no `docker secret`
  object (Swarm-only; Compose secrets are bind-mounted files). Basedef does not
  use Compose or Swarm; it manages plain Docker containers and any mounted
  secret files itself. Secret values live in the 0600 Host env file and inside
  the container environment, visible to Host/container users with access and
  through Docker inspect / process environment.

basedef resolves references on the Host, then passes environment values
directly to the Docker Engine create API, not through CLI arguments or an
intermediate env file. Docker users can still inspect them. A dedicated
Release volume contains file secrets and is attached read-only. The volume
is removed when the Release is pruned. Apps are responsible for not logging
secret values.

### Deadbolt adapter (optional)

How Deadbolt works (from its docs/source):

- Local-first password manager in Rust. Each device has its own keys and
  joins a vault by pairing; devices sync encrypted vault frames directly over
  iroh (peer push sync), optionally via a blind HTTP remote (S3/R2/WebDAV).
  No central server.
- Headless CLI/daemon available (static musl build runs on servers). The
  daemon resolves references via `deadbolt run`, `inject`, `read`;
  references look like `deadbolt://[vault/]item/field`. The store stays locked
  until unlocked; `DEADBOLT_PASSPHRASE` supports scripted unlock. While
  unlocked, any same-user process can read values (Deadbolt threat model).
- Deadbolt is currently alpha (no stable release); integration must pin
  versions and keep the provider abstraction swappable.

Envisioned workflow (the developer-store-pulled-to-Hosts model):

1. **Create:** developer creates a Deadbolt vault on their machine (Deadbolt
   app/CLI, or wrapped by `basedef secrets init`). The Manifest references
   secrets like `deadbolt://myvault/myapp/db_password`.
2. **Add Host:** the new Host joins the vault as a new Deadbolt device.
   Basedef orchestrates pairing: an existing device generates a one-time
   pairing code (5-minute expiry) via `deadbolt devices add`; the Host's
   Deadbolt sidecar runs `deadbolt join <code>` and sets its own device
   passphrase; the vault syncs to the Host over iroh. Host Deadbolt state
   lives in a persistent volume. Basedef verifies all Manifest references
   exist on the Host before Deploy.
3. **Update:** a write on any device (developer machine/app or another Host)
   pushes frames to reachable peers automatically over iroh; offline Hosts
   catch up on reconnect/startup (optional blind HTTP remote adds
   store-and-forward). Every Host's vault copy updates automatically without a
   central server: yes, this matches the intended model.
4. **Deploy:** each Host resolves its references via the local Deadbolt
   sidecar and creates containers with new environment or file values.

Operational requirements and tradeoffs:

- Only Hosts using Deadbolt need its basedef-managed container sidecar
  with a persistent volume; outbound only (iroh/relay), no open ports. Basedef
  binary and Deadbolt integration communicate via daemon socket/CLI — exact
  mechanism TBD.
- **Unattended unlock:** after a Host reboot/daemon restart the vault must be
  unlocked to resolve secrets (and use its keys). Options: store the Host's
  Deadbolt passphrase in a 0600 host file/docker secret and auto-unlock at
  start, or require manual unlock before Deploy. Storing the passphrase
  weakens at-rest protection to that of any injected secret on the Host;
  choose explicitly and document.
- **Hosts are vault members:** compromise of one Host exposes the vault data
  it holds. Decommissioning a Host must remove its Deadbolt device (Deadbolt
  rotates to a clean epoch so future writes are unreadable to it) and rotate
  credentials that were on that Host. Removal does not erase secrets already
  read.
- Sync is asynchronous: a Host may briefly lag; Deploy preflight should
  confirm the daemon is running, unlocked (where needed), and has the required
  references. Offline Hosts catch up later.
- Pairing is explicit and short-lived; `host add`/`secrets` flows should
  prompt/display the pairing step rather than silently auto-joining.
- Optional blind HTTP remote (S3/R2/WebDAV) can be supported for
  store-and-forward when Hosts/laptops are not simultaneously online.

## Multi-Host Manifest

```yaml
base: myapp
sites:
  cloud: {provider: hetzner, region: fsn1}
  home: {}
hosts:
  api-1: {site: cloud, address: deploy@api-1}
  inference-1: {site: cloud, address: deploy@inference-1, tags: [compute]}
  redis-1: {site: home, address: deploy@redis-1}
services:
  api:
    hosts: [api-1]
    artifact: registry.example.com/myapp-api
    port: 3000
    env:
      clear:
        INFERENCE_URL: http://inference.wire:8000
        REDIS_URL: redis://redis.wire:6379
      secret:
        SESSION_SECRET: deadbolt://production/api/session
  inference:
    hosts: [inference-1]
    artifact: registry.example.com/myapp-inference
    callsign: inference
    builder: {context: ./inference}
    port: 8000
accessories:
  redis:
    artifact: redis:7-alpine
    hosts: [redis-1]
    callsign: redis
    port: 6379
    volumes: [redis-data:/data]
ingress:
  hosts: [api-1]
  routes: {api.example.com: api}
  tunnel: deadbolt://production/tunnel/token
wire:
  transport: iroh
```

Bootstrap all Hosts before applying the Manifest. Pair each Deadbolt device
that needs credentials. Boot Redis with `basedef accessory boot redis`.
Deploy inference before the API if API readiness depends on it. A dedicated
load balancer can be a separate Host listed only under `ingress.hosts`.

## Decisions made

- Build basedef from the ground up as a standalone deploy tool, not as a Kamal
  extension/plugin.
- Vocabulary fixed: Base, Host, Site, Wire, Service, Deploy, Manifest,
  Switchboard, Callsign, Artifact, Release, Status.
- Services explicitly opt into a stable Callsign identity; Switchboard is the
  communications directory, service discovery, and routing control plane.
- Rust single static binary; CLI and agent are the same binary.
- Hosts are Linux machines running Docker. Remote operator access uses SSH;
  companion services (proxy, cloudflared, Tailscale container, Deadbolt
  sidecar) run as plain Docker containers.
- Vanilla Docker only: no Docker Compose, no Swarm, no Kubernetes, no external
  orchestrator; basedef implements all Deploy/rollout/routing code in its own
  Rust binary using plain Docker Engine primitives.
- Operator control uses Docker locally or over SSH. CI can use the same path
  or opt into reusable Deploy keys for pinned iroh control without SSH.
- One Wire transport selected per Base from iroh / wireguard / tailscale;
  Tailscale additionally selectable as userspace container or Host Tailscale.
- One ingress proxy per Base: Caddy by default, HAProxy by explicit selection.
  Both support direct HTTPS, Cloudflare proxy and private Cloudflare Tunnel.
- Closed-ports posture by default; Service containers never publish Host ports.
- No embedded Tailscale in Rust; Host Tailscale only as explicit opt-in mode.
- No default provider. Dotenv files, local environment and file references,
  Deadbolt and 1Password Connect are opt-in.
- YAML Manifest and Kamal-style command families, logs, and operational
  concepts are feature-parity goals, implemented in stages.
- Accessories are first-class for supporting services like Redis.
- Deploy works from laptop or CI with one command (`deploy` = build + push +
  deploy) or split stages (`build push` + `deploy --skip-push`/`-P`).

## Open questions / TBD

- Manifest file paths/naming and exact YAML schema (destination overlays,
  sites/hosts/services, control/ingress/wire/secrets blocks, roles/tags,
  secret file layout).
- Control RPC protocol versioning and streaming ergonomics, including PTY
  handling.
- Switchboard implementation (directory storage/protocol, routing table
  format/ownership, DNS mechanism for Service names inside containers,
  internal domain suffix).
- Callsign lifecycle: assignment/defaulting, uniqueness, immutability,
  per-Service vs per-instance scoping, how callers reference Callsigns
  (bare name vs domain suffix), and `basedef callsign` command semantics.
- Secret handling details: Host-side Deadbolt integration mechanism
  (CLI/daemon socket/container), unattended unlock strategy and threat model,
  secret injection format (env-file vs mounted files), update rollout
  semantics (next Deploy only vs opt-in auto-restart), connector list and
  credential UX, Deadbolt alpha version pinning, vault/field mapping syntax.
- Implementation order and v1 cut for Kamal-parity features (builders,
  registry, hooks, aliases, asset bridging, error pages, rollback/prune,
  secrets helpers).
- Image/Artifact version/tag rules for split build/Deploy (git SHA + dirty
  suffix vs explicit version/tag flag) and CI credential handling.
- Status check configuration semantics and drain timing per proxy/ingress.
- Agent container privilege details (Host networking conditions, docker.sock
  acceptance).
- Whether exposed Services can mix public ingress modes per Service, or
  ingress is Base-wide.
- Upstream LB placement/HA config, and whether Cloudflare Load Balancing
  integration is in scope.
- Internal Service load balancing for multi-replica internal Services.
- UDP requirements for internal traffic (affects Iroh backend).
- WireGuard hub/relay config model for Hosts without reachable UDP.
- Exact behavior of rolling Deploys with multiple instances, Status gating,
  and connection draining per transport/ingress.
- Whether multiple Bases/Services can share one Host ingress/proxy like
  kamal-proxy does, and how hostnames/routes are namespaced.
- Log UX details: unified cross-component log command vs per-component,
  multi-Host prefixing/tailing, rotation/retention defaults.
- Hook naming/env details and how `docker-setup` maps to a `host-setup`-style
  hook given Docker is a prerequisite.
