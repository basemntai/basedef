# Key concepts

[Docs](README.md) · [CLI quick reference](quick-reference.md) · [Manifest reference](manifest.md) · [Architecture](architecture.md)

An API calls an inference server and reads from Redis. Each runs on a different machine. In the [example Manifest](examples/basedef.yml), **one Base** manages all three machines and **one Wire** connects the applications privately. The API uses names instead of server IPs.

## Bases, Hosts and Sites

```mermaid
flowchart TD
  subgraph Demo[Base: inference-demo]
    A[API on Host api] -->|inference.wire:8000| I[Model on Host inference]
    A -->|cache.wire:6379| R[Redis on Host db]
  end
```

A **Base** is an infrastructure environment, named by `base` in the Manifest. The API and inference server can have separate repositories and release schedules while sharing `inference-demo`. Use [separate Bases](multiple-apps.md#when-to-split-wires-or-bases) for environments you administer independently, such as staging and production.

A **Host** is one Linux machine running Docker. Its name is the key under `hosts`, such as `db`. Its `address` selects an SSH destination for operator commands, or `local` for the Engine selected by the Docker CLI. Applications don't need that address.

A **Site** groups Hosts by location or provider. Here `api` and `db` belong to `cloud`, while `inference` belongs to `lab`. A Site helps select nearby routes. It doesn't decide where containers run. A **Host tag** is another way to filter machines, such as `--tag compute`. [Hosts, Sites and tags](hosts.md)

## Services and accessories

A **workload** is either a Service or an accessory. Use its Manifest key in CLI commands.

- A **Service** is an application or worker you deploy independently. `basedef deploy api` releases the API without releasing `inference`.
- An **accessory** is a dependency you manage separately, such as `redis` or PostgreSQL. Deploying the API leaves Redis running. Use [persistent storage and backups](accessories.md) for data you need to keep.
- **Placement** is the list of Hosts assigned to a workload. A **replica** is one running copy. A Service with `replicas: 2` on two Hosts runs four containers in total. [Service placement](services.md)

In `basedef --host api status api`, the first `api` selects a machine. The second selects an application. The names can differ, as in `basedef --host db status redis`.

## Wires and Callsigns

A **Wire** is a private network for discovering workloads and connecting to their TCP ports. Every Base has a `default` Wire. Workloads join it unless you specify a different `wires` list. A workload can join several Wires.

A **Callsign** is the stable name you give a receiver. The Redis accessory has `callsign: cache` and `port: 6379`. The API uses `redis://cache.wire:6379` even if Redis gets a new container IP. A caller that only makes outbound connections doesn't need a Callsign.

The **transport** carries traffic between Hosts. `wire.transport` selects iroh, WireGuard or Tailscale. It is independent of `control.transport`, which determines how the CLI sends commands to agents.

## Switchboard and routes

**Switchboard** is the private DNS directory and TCP router. Each Host runs its own Switchboard for the Base. A **route** tells it which workload and port a name reaches. There's no central router or separate container per name.

For the example API's connection to Redis:

1. The API looks up `cache.wire` using Switchboard on Host `api`.
2. For a new connection, Switchboard prefers a ready replica on the same Host, then the same Site, then another eligible Host. Here Redis runs only on `db`.
3. The two Switchboards forward TCP traffic to Redis on port `6379`. Redis doesn't need a public port.

Use `cache.db.wire:6379` to require Host `db` with no fallback. On a [named Wire](networking.md#join-one-or-more-wires) called `asia`, the equivalent addresses are `cache.asia.wire:6379` and `cache.db.asia.wire:6379`.

Matching Wire names don't connect separate Bases. To [connect two Bases](networking.md#connect-two-bases), both operators must trust the peer Hosts over iroh on a named Wire. An **export** offers a Callsign to a peer. An **import** makes that remote Callsign and port available locally.

## Ingress and public traffic

**Ingress** maps a public hostname to a Service. For example, you could publish `api.example.org` through a **reverse proxy** (Caddy or HAProxy) and keep inference and Redis private. A **load balancer** distributes requests across ready replicas. A dedicated proxy Host can reach those replicas over the Wire. [Ingress options](ingress.md) · [Load balancing](load-balancers.md)

## Manifest, enrollment and Apply

The **Manifest** is the YAML file describing the desired Base, normally `basedef/basedef.yml`. A **destination** such as `-d prod` merges a [configuration overlay](destinations.md). It selects a different Base only if the resulting `base` changes.

- **Enrollment** establishes the Host's public identities. `host bootstrap` installs the **agent** and Switchboard on a Docker-ready Host. The agent manages Docker containers, health checks, Releases and ingress. Switchboard handles private traffic. Enrollment doesn't register operator accounts.
- **Apply** installs reviewed settings on selected Hosts. Editing YAML alone changes nothing live. `manifest apply` can change routes but doesn't create an application Release or manage SSH access or Deploy keys.
- A **secret reference** names a source, such as `dotenv://SESSION_KEY`. Keep the value outside the Manifest. [Secret sources](secrets.md)

## Artifacts, Deploys and Releases

An **Artifact** is a Docker image. A **builder** produces it, and a **registry** stores it under a repository name. An image tag such as `api-v43` selects a version. A digest identifies exact image content.

A **Deploy** is the operation that rolls out an Artifact. A **Release** is the resulting version of a workload on a Host, including the actual image and containers.

```sh
basedef deploy api -P --version api-v43 --skip-apply
```

Here `-P` skips building and pushing because the image already exists. `--skip-apply` keeps the installed settings. Without these flags, a normal operator Deploy applies the Manifest, builds and pushes the image, then rolls it out. [Deploy workflow](deployments.md)

- A **hook** runs a script on the operator's machine or CI runner during a build or Deploy. A **Deploy lock** prevents overlapping rollouts on the same Host in the same Base.
- A **health check** tests whether a replica is ready to serve. **Status** reports Host reachability, the active Release and ready replica counts. `healthy 2/2` means both expected replicas on that Host are ready.
- A **rollback** returns a workload to a retained image. It doesn't restore an old database or old secrets. [Health and recovery](health.md)

## SSH, Deploy keys and pins

**Operator access** comes from existing SSH and Docker permissions, or access to the current Docker context for `address: local`. A **Deploy key** authenticates CI to the agent over iroh. It authorizes the agent's operations on the Hosts that trust it, not just Deploys. Neither path grants application credentials. [Control and CI](control-and-ci.md)

A **pin** verifies the Host's identity. `basedef/<base>.pins.yml` records separate public keys for control and Wire traffic. A copy of the pins or project does not authorize access.

When an operator [joins from a laptop](wire-join.md), the selected Host's Switchboard acts as the **gateway**. A 12-hour lease lets the laptop connect to the same TCP Callsigns as containers on that Wire. Wire access doesn't replace database credentials or protect against direct access over a shared Docker bridge.
