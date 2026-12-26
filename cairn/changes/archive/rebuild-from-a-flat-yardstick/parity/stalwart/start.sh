#!/usr/bin/env bash
# Starts (or reuses) a local Stalwart v0.16 for comparing Himalaya builds:
# one user, every protocol in cleartext on a high host port.
#
#   28080 -> 8080  HTTP: JMAP session (/.well-known/jmap, /jmap/), admin
#   21143 -> 993   IMAP, the implicit TLS listener turned plain
#   21465 -> 465   SMTP submission, the implicit TLS listener turned plain
#   21190 -> 4190  ManageSieve, cleartext (STARTTLS offered)
#
# STALWART_PUBLIC_URL makes the JMAP session name http://localhost:28080
# as apiUrl, so a client needs neither TLS nor a port under 1024.
#
# The HTTP rate limits are raised (100,000 requests a minute): the parity
# runs read the whole server state after each case, past the default 1,000
# authenticated and 100 anonymous requests a minute.
#
# Adapted from io-imap tests/stalwart.sh and .lanes/live/stalwart.sh.
# Idempotent: a running container answering the user's login is reused,
# a stopped one is started, otherwise a fresh one is created and
# provisioned.

set -eu

export DOCKER_HOST="${DOCKER_HOST:-unix:///run/user/1000/docker.sock}"

NAME="himalaya-cmp-stalwart"
IMAGE="stalwartlabs/stalwart:v0.16-alpine"
ADMIN_PASS="test"
USER_NAME="test"
USER_ADDR="test@pimalaya.org"
USER_PASS='P!malaya-test-2026'
HTTP=28080
IMAP=21143
SMTP=21465
SIEVE=21190
DIR="$(cd "$(dirname "$0")" && pwd)"

wait_port() {
    for _ in $(seq 1 60); do
        (echo > "/dev/tcp/127.0.0.1/$1") >/dev/null 2>&1 && return 0
        sleep 1
    done
    echo "port $1 not ready" >&2
    return 1
}

user_ok() {
    curl -fsS -o /dev/null -u "${USER_ADDR}:${USER_PASS}" \
        "http://localhost:${HTTP}/.well-known/jmap" 2>/dev/null
}

ready() {
    echo "stalwart ready: ${USER_ADDR} / ${USER_PASS}," \
        "jmap http://localhost:${HTTP}/.well-known/jmap," \
        "imap 127.0.0.1:${IMAP}, smtp 127.0.0.1:${SMTP}," \
        "sieve 127.0.0.1:${SIEVE}"
}

state=$(docker inspect -f '{{.State.Running}}' "$NAME" 2>/dev/null || echo none)

if [ "$state" = false ]; then
    docker start "$NAME" >/dev/null
    state=true
    wait_port "$IMAP"
fi

if [ "$state" = true ]; then
    for _ in $(seq 1 30); do user_ok && break; sleep 1; done
    if user_ok; then
        ready
        exit 0
    fi
    echo "container $NAME runs but the user cannot log in: recreating" >&2
fi

CONFIG="$DIR/stalwart-config.json"
printf '{"@type":"RocksDb","path":"/var/lib/stalwart/data"}\n' > "$CONFIG"
chmod 644 "$CONFIG"

docker rm -f -v "$NAME" >/dev/null 2>&1 || true
docker run -d --name "$NAME" \
    -e "STALWART_RECOVERY_ADMIN=admin:${ADMIN_PASS}" \
    -e "STALWART_PUBLIC_URL=http://localhost:${HTTP}" \
    -v "${CONFIG}:/etc/stalwart/config.json:ro" \
    -p "${HTTP}:8080" -p "${IMAP}:993" -p "${SMTP}:465" -p "${SIEVE}:4190" \
    "$IMAGE" >/dev/null

jmap() {
    curl -fsS -u "admin:${ADMIN_PASS}" -H 'Content-Type: application/json' \
        -d "$1" "http://localhost:${HTTP}/jmap/"
}

for _ in $(seq 1 60); do
    curl -fsS -o /dev/null -u "admin:${ADMIN_PASS}" \
        "http://localhost:${HTTP}/.well-known/jmap" 2>/dev/null && break
    sleep 1
done

acc=$(curl -fsSL -u "admin:${ADMIN_PASS}" \
    "http://localhost:${HTTP}/.well-known/jmap" | jq -r '.accounts | keys[0]')

listener() {
    jmap "{\"using\":[\"urn:ietf:params:jmap:core\",\"urn:stalwart:jmap\"],
      \"methodCalls\":[[\"x:NetworkListener/query\",
      {\"accountId\":\"$acc\",\"filter\":{\"name\":\"$1\"}},\"0\"]]}" |
        jq -r '.methodResponses[0][1].ids[0]'
}
imaps_id=$(listener imaps)
subs_id=$(listener submissions)

jmap "{\"using\":[\"urn:ietf:params:jmap:core\",\"urn:stalwart:jmap\"],
  \"methodCalls\":[
    [\"x:Domain/set\",{\"accountId\":\"$acc\",\"create\":{\"d1\":{\"name\":\"pimalaya.org\"}}},\"0\"],
    [\"x:Account/set\",{\"accountId\":\"$acc\",\"create\":{\"u1\":{
      \"@type\":\"User\",\"name\":\"${USER_NAME}\",\"domainId\":\"#d1\",
      \"credentials\":{\"0\":{\"@type\":\"Password\",\"secret\":\"${USER_PASS}\"}}}}},\"1\"],
    [\"x:NetworkListener/set\",{\"accountId\":\"$acc\",\"update\":{
      \"$imaps_id\":{\"useTls\":false,\"tlsImplicit\":false},
      \"$subs_id\":{\"useTls\":false,\"tlsImplicit\":false}}},\"2\"],
    [\"x:Imap/set\",{\"accountId\":\"$acc\",\"update\":{
      \"singleton\":{\"allowPlainTextAuth\":true}}},\"3\"],
    [\"x:MtaStageAuth/set\",{\"accountId\":\"$acc\",\"update\":{\"singleton\":{
      \"saslMechanisms\":{\"match\":{\"0\":{\"if\":\"local_port != 25\",
      \"then\":\"[plain, login]\"}},\"else\":\"false\"}}}},\"4\"],
    [\"x:Http/set\",{\"accountId\":\"$acc\",\"update\":{\"singleton\":{
      \"rateLimitAuthenticated\":{\"count\":100000,\"period\":60000},
      \"rateLimitAnonymous\":{\"count\":100000,\"period\":60000}}}},\"5\"]
  ]}" > "$DIR/provision.json"

if ! jq -e '[.methodResponses[] | .[1] | (.created // .updated // {}) | length > 0] | all' \
    "$DIR/provision.json" >/dev/null; then
    echo "provisioning failed, see $DIR/provision.json" >&2
    exit 1
fi

dom=$(jmap "{\"using\":[\"urn:ietf:params:jmap:core\",\"urn:stalwart:jmap\"],
  \"methodCalls\":[[\"x:Domain/query\",{\"accountId\":\"$acc\",
  \"filter\":{\"name\":\"pimalaya.org\"}},\"0\"]]}" |
    jq -r '.methodResponses[0][1].ids[0]')
jmap "{\"using\":[\"urn:ietf:params:jmap:core\",\"urn:stalwart:jmap\"],
  \"methodCalls\":[[\"x:SystemSettings/set\",{\"accountId\":\"$acc\",\"update\":{
  \"singleton\":{\"defaultHostname\":\"stalwart.localhost\",\"defaultDomainId\":\"$dom\"}}},\"0\"]]}" \
    >> "$DIR/provision.json"

# Listener changes apply on socket rebind, at process start.
docker restart "$NAME" >/dev/null
wait_port "$IMAP"
wait_port "$SMTP"
wait_port "$SIEVE"
for _ in $(seq 1 30); do user_ok && break; sleep 1; done
user_ok || { echo "user login failed after restart" >&2; exit 1; }

ready
