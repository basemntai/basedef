# Join a Wire from your laptop

[Docs](README.md) · [Wire and Callsigns](networking.md) · [Operator access](access-policy.md) · [CLI reference](commands.md)

Run a database client, browser or local application against the **same TCP names and ports** used by containers. If your API uses `redis://cache.wire:6379`, so can your laptop. No per-Service forwarding command or public database listener is needed.

For both join modes, use the [basedef CLI](getting-started.md#install-basedef), the approved Manifest and verified public pins. Authorize a **12-hour Wire lease** on at least one selected, pinned gateway using your usual SSH/Docker access, `address: local`, or a [Deploy key](control-and-ci.md) trusted there. With remote Docker you need the Docker CLI and SSH, not a local daemon. The worker then connects to the pinned Switchboard over iroh. A new laptop with existing access doesn't need Host re-enrollment.

WireGuard or Tailscale can carry SSH to the Host, but membership in either VPN does not provide `.wire` names or publish container ports. The laptop worker still uses iroh, even if the Hosts use a different Wire transport. With [private iroh](iroh.md#use-your-own-relays), the worker needs DNS and HTTPS access to the configured relays; there is no public fallback.

## Temporary: disconnect with Ctrl-C

From the project directory, as your normal developer account:

```sh
basedef wire join
```

Approve the local network changes. Keep the command running. In a second terminal, using the [example Base](examples/basedef.yml):

```sh
basedef wire status
redis-cli -h cache.wire -p 6379 PING
redis-cli -h cache.db.wire -p 6379 PING
```

Here `db` is a Host. `redis` is the accessory and `cache` is its Callsign. The first Redis command selects a ready placement; the second goes **only** to `db`. Supply your normal application credentials and TLS options. A reachable Redis server may answer `NOAUTH` rather than `PONG` until you authenticate.

Press Ctrl-C in the first terminal to close the connections and remove the mappings. You can also run `basedef wire leave` from another terminal. A temporary join does not install a startup service. The session closes when the lease expires; run `basedef wire join` again with current Host access to renew.

## Persistent: reconnect after restarting

Leave any foreground session for this Base and Wire first. Then run:

```sh
basedef wire join --persist
basedef wire status
```

The command returns after the background worker has connected and published its routes. Closing the terminal doesn't disconnect it. It reconnects after network loss and starts again at boot on Linux and macOS, or at sign-in on Windows, **only while the 12-hour lease is valid**. Rerun `basedef wire join --persist` as your developer account with working SSH/Docker access or a valid Deploy key to renew before or after expiry. Renewal restarts the worker and interrupts active connections. Clients must reconnect; basedef never replays a database write.

```sh
basedef wire leave
```

This stops the local session, removes its managed names and startup registration, and deletes the stored session credential and worker binary. It doesn't change SSH access, the Host, Deploys or database users. If you've moved or deleted the project, use the Base from `wire status`, for example `basedef wire leave --base inference-demo`.

## Named Wires and exact addresses

`--wire` selects a membership, not an address suffix to append to an existing hostname. It defaults to `default`. Use `--host` to choose the **gateway** whose Switchboard makes placement decisions. Otherwise basedef tries selected pinned Hosts; at least one must authorize the lease and be reachable over iroh. The worker uses the connected gateway's directory.

```sh
basedef --host api wire join --wire asia --persist
basedef wire status --wire asia
```

For a PostgreSQL accessory with `callsign: orders`, `port: 5432`, `wires: [asia]` and placement on Host `db`, keep your existing connection string:

```sh
psql 'host=orders.db.asia.wire port=5432 dbname=shop user=developer sslmode=verify-full'
```

This assumes a trusted database CA and a certificate valid for that exact hostname. In a GUI enter the same hostname, port and credentials. Use `orders.asia.wire` instead only when any ready placement is suitable. The gateway can be `api` while the database runs on `db`. It uses the same nearest, same-Site and exact-Host rules and [approved imports](networking.md#connect-two-bases) as workload traffic.

```sh
basedef wire leave --wire asia
```

Multiple Wires can coexist when their names don't conflict. If two Bases both advertise `orders.wire`, leave one before joining the other or give them distinct named Wires. Different names can use the same port, even two databases on `5432`. A management connection to a Host does not make your laptop a server: it can't receive inbound Wire calls or publish a Callsign.

## Give a developer access

1. Give the operator the approved Manifest and `basedef/<base>.pins.yml`, not application secrets or private Host keys. Use the correct [destination](destinations.md) if the project has more than one Base.
2. Verify [existing SSH and Docker access](access-policy.md) to a pinned gateway such as `api`, or use a Deploy key trusted by that gateway. Both are root-equivalent; don't give either to someone who should only have database or application access. There is no Wire invitation or separate account to enroll.
3. Run `basedef --host api wire join` and check a real request. The lease permits **all registered TCP Callsigns on the selected Wire**, including approved imports, but no arbitrary Host ports, IP forwarding, inbound Callsigns or control RPC.

Removing SSH/Docker access or revoking the Deploy key blocks new leases through that path; it doesn't immediately invalidate one already issued. Have the operator run `basedef wire leave` to disconnect now. Otherwise an outstanding lease can last until expiry. Use application authentication to cut off application access independently. Deploy jobs don't acquire a Wire lease unless they explicitly run `wire join`.

## What changes on the laptop

**Use a trusted workstation. Local routes are machine-wide.** Other users and processes on it can connect to the same listeners while joined. Keep database authentication, TLS and application authorization enabled. Don't join a production Wire on a shared runner.

- The CLI gets a fresh credential for the Base, Wire and pinned gateway. The privileged worker uses only that lease to connect outbound to Switchboard over iroh. It does not need SSH, Docker or the Deploy key to reconnect within the lease. There is no UDP VPN or default-route change.
- Each name gets a distinct loopback IP and the original TCP port. basedef adds a marked block to the OS hosts file after binding the listeners. Use the **name**, not the loopback IP. `dig`, DNS-over-HTTPS, remote HTTP proxies, containers and applications with their own resolvers may bypass the laptop's hosts file. Test using the actual client. The container DNS endpoints `dns.wire` and `switchboard.wire` aren't application routes.
- On Linux and macOS, run the CLI as your normal user and let the networking helper elevate via sudo or doas. macOS also needs loopback aliases. On Windows, use an Administrator terminal under the same account. Persistent mode requires systemd or OpenRC on Linux, launchd on macOS, or Task Scheduler on Windows.
- Persistent mode installs a protected copy of the executable and a Wire-only profile, not SSH credentials or a Deploy key. After a planned gateway pin or private relay change, leave and rejoin with the newly verified Manifest and pins.

## Automation and recovery

```sh
basedef --json --host api wire join --persist --yes
basedef --json wire status --base inference-demo
basedef --json wire leave --base inference-demo
```

Use `--jsonl` instead of `--json` for a foreground join. `--yes` approves the local changes; it doesn't bypass Host authorization, pin checks or elevation. Non-interactive elevation needs a working non-interactive administrator path. Don't pass a password or private key on the command line.

- **No Wire pin:** check the destination, selected gateway and verified public pins. The Wire key is distinct from the control endpoint.
- **Denied or unavailable:** verify SSH/Docker access or the Deploy key, the agent and Switchboard builds, the applied Wire and the lease expiry. A receiver needs both a Callsign and a TCP port. Rerun the join if the lease expired. `manifest check` alone can't verify remote access.
- **Name or port conflict:** inspect other sessions and existing local listeners. Don't delete unrelated hosts entries. A listener on all interfaces can prevent binding the original port.
- **Locked system hosts file:** finish the edit or wait for the other writer to release the file. If cleanup failed, run `basedef wire leave --base NAME --wire NAME` before joining again. Don't remove the file or its access controls.
- **Offline or stale:** inspect `wire status`. A persistent worker retries lost connectivity only within its lease. After a hard kill or failed cleanup, run `wire leave --base NAME --wire NAME` with the affected Base and Wire, then join again. Loopback reachability isn't a health check for a remote backend.
