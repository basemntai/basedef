#!/usr/bin/env bash
# Opt-in: a disposable local amd64 Linux Engine with outbound Deadbolt access.
set +x
set -Eeuo pipefail
umask 077
exec </dev/null

fail() { printf 'Deadbolt integration%s: %s\n' "${base:+ ($base)}" "$*" >&2; exit 1; }
: "${BASEDEF_BIN:?set BASEDEF_BIN to the absolute path of a native GNU Debug basedef build}"
: "${DEADBOLT_BIN:?set DEADBOLT_BIN to the absolute path of the verified dev-369 linux-x64-musl binary}"
for bin in "$BASEDEF_BIN" "$DEADBOLT_BIN"; do
    [[ $bin == /* && -f $bin && -x $bin ]] || fail 'both binaries must be absolute paths to executable files'
done
bin=$(realpath "$BASEDEF_BIN")
deadbolt_bin=$(realpath "$DEADBOLT_BIN")
base=deadbolt-$(< /proc/sys/kernel/random/uuid)
prefix=bd-$base
agent=$prefix-agent
sidecar=$prefix-deadbolt
inviter=$prefix-inviter
tag=basedef-agent:$base
label=basedef.base=$base
work=$(mktemp -d /tmp/basedef-deadbolt.XXXXXXXX)
isolated=(env -i "PATH=$PATH" "HOME=$work" DOCKER_HOST=unix:///var/run/docker.sock)
timed() { "${isolated[@]}" timeout -k 5s "$@" 2>/dev/null; }
docker() { timed 30s docker "$@"; }
bd() { local limit=$1; shift; timed "$limit" "$bin" --non-interactive --host dev "$@"; }

owned=0
invite_pid=
cleanup() {
    if [[ -n $invite_pid ]]; then
        kill "$invite_pid" 2>/dev/null || :
        wait "$invite_pid" 2>/dev/null || :
    fi
    if ((owned)); then
        docker ps -aq --filter "label=$label" |
            xargs -r "${isolated[@]}" timeout -k 5s 30s docker rm -f >/dev/null 2>&1 || :
        docker network rm "$prefix-wire" "$prefix" >/dev/null || :
        docker volume rm "$prefix-deadbolt-state" "$prefix-state" >/dev/null || :
        docker image rm "$tag" >/dev/null || :
    fi
    rm -rf -- "$work"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
phase='checking the disposable Docker Engine'
trap 'fail "$phase (line $LINENO)"' ERR
cd "$work"

[[ $(docker version --format '{{.Server.Os}}/{{.Server.Arch}}') == linux/amd64 ]] ||
    fail 'need a disposable Linux amd64 Engine at /var/run/docker.sock'
for name in "$agent" "$prefix-switchboard" "$sidecar" "$inviter" "$prefix" "$prefix-wire" \
    "$prefix-state" "$prefix-deadbolt-state" "$tag"; do
    if docker inspect "$name" >/dev/null; then fail "refusing to reuse $name"; fi
done
owned=1

vault=fixture
reference=deadbolt://$vault/Session/credential
mkdir basedef
cat >basedef/basedef.yml <<EOF
base: $base
hosts: {dev: {address: local}}
services:
  app:
    artifact: nginx:alpine
    hosts: [dev]
    env:
      secret: {SESSION_KEY: "$reference"}
EOF
phase='enrolling the disposable Host'
bd 30s manifest check >/dev/null
bd 180s host bootstrap --offline >/dev/null
container_id() { docker inspect --format '{{.Id}}' "$1"; }
agent_id=$(container_id "$agent")
image=$(docker inspect --format '{{.Image}}' "$agent")

status_is() {
    local status
    status=$(bd 30s secrets status) || fail "$phase: could not query Deadbolt status"
    [[ $status == *"$1"* && $status == *'; 0.0.0-dev-369, daemon protocol 48'* ]] ||
        fail "$phase: unexpected Deadbolt status"
}
phase='provisioning the pinned sidecar (requires access to anoma.ly)'
bd 160s manifest apply >/dev/null
status_is 'Deadbolt running, unpaired'
# Verify the managed download matches the supplied release, not a test image.
docker cp "$sidecar:/deadbolt" - | tar -xOf - | cmp -s "$deadbolt_bin" - ||
    fail 'the managed binary does not match DEADBOLT_BIN'
original_sidecar=$(container_id "$sidecar")

phase='creating the isolated inviter vault'
# No operator home, sockets or credentials are mounted. The test binary is
# read-only and the inviter's entire store is temporary container memory.
# Root without DAC_OVERRIDE cannot execute an operator-owned 0700 binary.
install -m 755 "$deadbolt_bin" "$work/deadbolt"
docker run -d --pull=never --name "$inviter" --label "$label" --network bridge \
    --log-driver none --cap-drop ALL --security-opt no-new-privileges --read-only \
    --tmpfs /vault:mode=0700 --tmpfs /run:mode=0700 --tmpfs /tmp:mode=1777 \
    -e HOME=/vault -e XDG_RUNTIME_DIR=/run -e DEADBOLT_NO_UPDATE_CHECK=1 -e DEADBOLT_NO_UI=1 \
    --mount "type=bind,src=$work/deadbolt,dst=/deadbolt,readonly" \
    --entrypoint /deadbolt "$image" daemon >/dev/null
deadline=$((SECONDS + 30))
until timed 3s docker exec "$inviter" /deadbolt debug daemon status --json >/dev/null; do
    ((SECONDS < deadline)) || fail 'inviter daemon did not become ready'
    sleep 1
done
passphrase=$(openssl rand -hex 32)
value=$(openssl rand -hex 32)
# No pseudo-TTY: init reads one line and prints a recovery kit we discard.
docker exec -i "$inviter" /deadbolt --passphrase-stdin init "$vault" --device-name inviter \
    <<<"$passphrase" >/dev/null
unset passphrase
docker exec -i "$inviter" /deadbolt -v "$vault" new api credential=- --name Session \
    <<<"$value" >/dev/null
version=$(docker exec "$inviter" /deadbolt debug daemon status --json | jq -er .version)

phase='pairing via the public Deadbolt rendezvous and relays'
# With stdout piped, dev-369 emits `Code: ...` without displaying a QR code.
# Keep the inviter connected until the single-use invitation completes.
mkfifo invitation
"${isolated[@]}" timeout -k 5s 400s docker exec "$inviter" /deadbolt -v "$vault" devices add \
    --local 127.0.0.1:0 >invitation 2>/dev/null &
invite_pid=$!
exec 3<invitation
IFS= read -r -t 90 line <&3 || fail "$phase: no text invitation received"
[[ $line == 'Code: '* ]] || fail "$phase: unexpected invitation output"
bd 330s secrets pair-host --inviter-version "$version" <<<"${line#Code: }" >/dev/null
unset line
invite_result=0
wait "$invite_pid" || invite_result=$?
invite_pid=
((invite_result == 0)) || fail "$phase: inviter did not confirm the join"
exec 3<&-

device_id() {
    docker exec "$sidecar" /deadbolt debug daemon status --json |
        jq -er --arg name "$prefix-dev" '.device | select(.this and .name == $name) | .id | strings | select(length > 0)'
}
check_field() {
    local reply actual
    reply=$(bd 30s secrets check) || fail "$phase: secrets check failed"
    [[ $reply == *'secret references resolved'* && $reply != *"$value"* ]] ||
        fail "$phase: unexpected secrets check output"
    actual=$(docker exec "$sidecar" /deadbolt read --no-newline "$reference") ||
        fail "$phase: sidecar could not read the field"
    [[ $actual == "$value" ]] || fail "$phase: unexpected field value"
    status_is 'Deadbolt unlocked, 1/1 vaults available'
}
phase='verifying the paired vault'
check_field
member=$(device_id)
# Recovery must work from the two persistent volumes with the inviter gone.
docker rm -f "$inviter" >/dev/null

phase='restarting the paired sidecar'
docker restart --timeout 5 "$sidecar" >/dev/null
check_field
[[ $(container_id "$sidecar") == "$original_sidecar" && $(device_id) == "$member" ]] ||
    fail "$phase: unexpected container or device identity"

phase='replacing the paired sidecar'
docker rm -f "$sidecar" >/dev/null
bd 160s manifest apply >/dev/null
check_field
[[ $(container_id "$sidecar") != "$original_sidecar" && $(device_id) == "$member" &&
    $(container_id "$agent") == "$agent_id" ]] || fail "$phase: unexpected container or device identity"

printf 'Deadbolt integration passed: paired, read, restarted and replaced without re-pairing.\n'
