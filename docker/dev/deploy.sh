#!/usr/bin/env bash
# Build from source and run the LOCAL DEV CDC stack (docker-compose.yaml in this folder).
# The stack mirrors production (deployments repo: cdc-orchestrator/): same container names,
# same Docker secrets through bin/with-secrets.sh, same env/ + secrets/ layout, same overlays
# (CDC_OVERLAYS) and the same ordered rollout with health gates — so a change that deploys
# cleanly here deploys cleanly there.
#
#   docker/dev/deploy.sh                 build, then roll out in order (compose recreates only
#                                        what changed; rqlite / Redpanda data is kept)
#   docker/dev/deploy.sh apps            fast path: rebuild + recreate jdbc-admin, sshtunnel,
#                                        orchestrator and native UI only (rqlite is never
#                                        recreated); cdc-vectorsync follows VECTORSYNC_ENABLED
#   docker/dev/deploy.sh check           validate only: secrets, compose — no changes
#   docker/dev/deploy.sh down [-v]       stop and remove every container of the stack (all
#                                        profiles and overlays); volumes are kept unless -v
#   docker/dev/deploy.sh <compose args>  pass-through, e.g.  ps | logs -f cdc-orchestrator | up -d cdc-x
#
# Inputs (as the deployments repo):
#   env/dev.env            non-secret settings, committed      (compose --env-file)
#   secrets/dev/<name>     compose file secrets, untracked     (docker/dev/secrets.sh)
#
# Env:
#   SKIP_BUILD=1           reuse the images already built
#   FOLLOW_LOGS=1          tail the orchestrator and UI logs when done
set -euo pipefail

cd "$(dirname "$0")"
DEV_DIR="$(pwd)"
REPO_ROOT="$(cd ../.. && pwd)"

ENV_FILE="env/dev.env"
SECRETS_DIR="secrets/dev"
[[ -f "$ENV_FILE" ]] || { echo "ERROR: $ENV_FILE not found." >&2; exit 1; }
set -a
# shellcheck disable=SC1090
source "$ENV_FILE"
set +a

ACTION="${1:-up}"

log()  { printf '==> %s\n' "$*"; }
warn() { printf 'WARN: %s\n' "$*" >&2; }
die()  { printf 'ERROR: %s\n' "$*" >&2; exit 1; }

# retry <attempts> <sleep-seconds> <command...>
retry() {
  local attempts="$1" pause="$2" n=1
  shift 2
  until "$@"; do
    (( n >= attempts )) && return 1
    warn "'$*' failed (attempt ${n}/${attempts}); retrying in ${pause}s..."
    sleep "${pause}"
    n=$((n + 1))
  done
}

truthy()        { [[ "$(printf %s "${1:-}" | tr '[:upper:]' '[:lower:]')" =~ ^(1|true|yes|on)$ ]]; }
overlay_on()    { [[ ",${CDC_OVERLAYS:-}," == *",$1,"* ]]; }
profile_on()    { [[ ",${COMPOSE_PROFILES:-}," == *",$1,"* ]]; }
vectorsync_on() { truthy "${VECTORSYNC_ENABLED:-}"; }
has_secret()    { [[ -s "${SECRETS_DIR}/$1" ]]; }
CDC_OVERLAYS="${CDC_OVERLAYS// /}"
COMPOSE_PROFILES="${COMPOSE_PROFILES// /}"

# Login-page version, same rule as Woodpecker: a v* tag on HEAD → the tag, otherwise
# <branch-slug>_<short-sha>. An explicit CDC_APP_VERSION wins.
if [[ -z "${CDC_APP_VERSION:-}" ]] && git -C "$REPO_ROOT" rev-parse --git-dir >/dev/null 2>&1; then
  CDC_APP_VERSION="$(git -C "$REPO_ROOT" describe --tags --exact-match --match 'v*' HEAD 2>/dev/null || true)"
  if [[ -z "$CDC_APP_VERSION" ]]; then
    slug="$(git -C "$REPO_ROOT" rev-parse --abbrev-ref HEAD 2>/dev/null | tr '[:upper:]' '[:lower:]' \
      | sed 's#[^a-z0-9_.-]#-#g; s#-\{2,\}#-#g; s#^-##; s#-$##')"
    [[ "$slug" == head ]] && slug=""   # detached HEAD
    CDC_APP_VERSION="${slug:-sha}_$(git -C "$REPO_ROOT" rev-parse --short=7 HEAD)"
  fi
fi
export CDC_APP_VERSION="${CDC_APP_VERSION:-dev}"
# OLake hands this path to the driver containers it launches: it must be absolute.
export OLAKE_DATA_DIR="${OLAKE_DATA_DIR:-${DEV_DIR}/olake-data}"
# Containers of overlays that are switched off are not an error.
export COMPOSE_IGNORE_ORPHANS=1

# Switches become profiles, merged into COMPOSE_PROFILES: a CLI --profile would replace that
# list and silently drop `agent` / `demo`.
FILES=(-f docker-compose.yaml)
PROFILES="${COMPOSE_PROFILES}"
add_profile() { PROFILES="${PROFILES:+${PROFILES},}$1"; }
if overlay_on ops; then FILES+=(-f docker-compose.ops.yaml); fi
if overlay_on olake; then FILES+=(-f docker-compose.olake.yaml); add_profile olake; fi
if vectorsync_on; then
  add_profile vectorsync
  if truthy "${VECTORSYNC_DEMO:-}"; then add_profile vectorsync-demo; fi
fi
compose() { COMPOSE_PROFILES="$PROFILES" docker compose --env-file "$ENV_FILE" "${FILES[@]}" "$@"; }

# ── down / pass-through ───────────────────────────────────────────────────────
case "${ACTION}" in
  up)   # bare "up" = the ordered rollout; "up <args>" (e.g. up -d --no-deps cdc-vector) = compose up
    if (( $# > 1 )); then compose "$@"; exit $?; fi ;;
  apps|check)
    (( $# == 1 )) || die "$ACTION takes no arguments" ;;
  down)
    shift   # extra flags go to compose down, e.g. -v to delete the volumes as well
    log "Stopping and removing the dev stack${1:+ ($*)}..."
    docker compose --env-file "$ENV_FILE" -f docker-compose.yaml -f docker-compose.ops.yaml \
      -f docker-compose.olake.yaml --profile '*' down --remove-orphans "$@"
    echo "✓ Dev stack is down."
    exit 0 ;;
  *) compose "$@"; exit $? ;;
esac

# ── 0. Secrets (same names as production) ─────────────────────────────────────
docker info >/dev/null 2>&1 || die "Docker is not running."

GENERATED=(orch_api_token orch_secret_key orch_jdbc_admin_token orch_pgcopy_token
  orch_redis_shake_token orch_pgloader_token orch_mongocopy_token orch_pgdump_token
  orch_rsync_token orch_wireguard_token orch_sshtunnel_token orch_vectorsync_token
  admin_password session_secret admin_session_secret mcp_client_keys)
MAY_BE_EMPTY=(sso_app_secret authelia_client_secret mcp_bearer_token o2_password)
OLAKE_SECRETS=(olake_admin_password olake_secret_key olake_postgres_password)

missing=()
for n in "${GENERATED[@]}"; do has_secret "$n" || missing+=("$n"); done
for n in "${MAY_BE_EMPTY[@]}"; do [[ -e "${SECRETS_DIR}/$n" ]] || missing+=("$n"); done
if overlay_on olake; then
  for n in "${OLAKE_SECRETS[@]}"; do has_secret "$n" || missing+=("$n (CDC_OVERLAYS=olake)"); done
fi
[[ "${AUTH_MODE:-}" == "sso" ]] && ! has_secret sso_app_secret && missing+=("sso_app_secret (AUTH_MODE=sso)")
if (( ${#missing[@]} )); then
  echo "ERROR: missing/empty secrets in ${SECRETS_DIR}/:" >&2
  printf '         %s\n' "${missing[@]}" >&2
  echo "       run docker/dev/secrets.sh (imports docker/.env if present), then fill provided secrets by hand." >&2
  exit 1
fi
if profile_on agent && ! has_secret o2_password; then
  warn "secrets/dev/o2_password is empty: cdc-vector runs but cannot ship logs to OpenObserve."
fi

# ── 1. Checks ─────────────────────────────────────────────────────────────────
compose config -q || die "docker-compose.yaml does not validate with env/dev.env (see above)."
if [[ "${ACTION}" == "check" ]]; then
  echo "✓ Checks passed (overlays: ${CDC_OVERLAYS:-none}; profiles: ${COMPOSE_PROFILES:-none}; vector sync: $(vectorsync_on && echo on || echo off))."
  exit 0
fi

# ── Helpers ───────────────────────────────────────────────────────────────────
wait_healthy() {  # <timeout-seconds> <container...>
  local timeout=$1; shift
  local name health start=$SECONDS
  for name in "$@"; do
    while :; do
      health="$(docker inspect -f '{{if .State.Health}}{{.State.Health.Status}}{{else}}{{.State.Status}}{{end}}' "$name" 2>/dev/null || echo missing)"
      case "$health" in healthy|running) printf '    %-22s %s\n' "$name" "$health"; break ;; esac
      if (( SECONDS - start > timeout )); then
        printf '    %-22s %s (timeout %ss)\n' "$name" "$health" "$timeout" >&2
        docker logs --tail 40 "$name" 2>&1 | sed 's/^/      | /' >&2 || true
        return 1
      fi
      sleep 3
    done
  done
}
up_group() {  # <timeout> <service...>: start (recreate if changed), then wait healthy
  local timeout=$1; shift
  compose up -d --no-build "$@"
  wait_healthy "$timeout" "$@"
}
remove_if_present() {
  local c
  for c in "$@"; do
    if docker inspect "$c" >/dev/null 2>&1; then docker rm -f "$c" >/dev/null && echo "    removed $c"; fi
  done
}
# AI vector sync (ADR 0018): follow VECTORSYNC_ENABLED both ways, so turning it off really stops it.
apply_vectorsync() {
  if vectorsync_on; then
    log "AI vector sync (VECTORSYNC_ENABLED=true)..."
    local svcs=(cdc-vectorsync)
    truthy "${VECTORSYNC_DEMO:-}" && svcs+=(cdc-pgvector)
    up_group 300 "${svcs[@]}"
  elif docker inspect cdc-vectorsync >/dev/null 2>&1; then
    log "VECTORSYNC_ENABLED is off: removing cdc-vectorsync (its volume and the vectors are kept)..."
    remove_if_present cdc-vectorsync
  fi
}

# ── 2. Build (our images, from source) ────────────────────────────────────────
APPS=(cdc-jdbc-admin cdc-sshtunnel cdc-orchestrator cdc-native-ui)
if [[ "${ACTION}" == "apps" ]]; then
  BUILD=("${APPS[@]}")
else
  BUILD=(cdc-connect "${APPS[@]}" cdc-pgcopydb cdc-wireguard cdc-redisshake cdc-pgloader
    cdc-mongocopy cdc-pgdump cdc-rsync)
  if profile_on agent; then BUILD+=(mcp-cdc); fi
fi
if vectorsync_on; then BUILD+=(cdc-vectorsync); fi

if [[ "${SKIP_BUILD:-0}" == "1" ]]; then
  log "SKIP_BUILD=1: reusing existing images."
else
  # BuildKit re-checks base-image metadata on Docker Hub, so Hub hiccups can fail a build.
  log "Building ${BUILD[*]} (version ${CDC_APP_VERSION})..."
  retry 3 10 compose build "${BUILD[@]}" || die "compose build failed (Docker Hub unreachable? check VPN/network)."
fi

if ! docker network inspect server_zone >/dev/null 2>&1; then
  log "Creating external network server_zone..."
  docker network create server_zone >/dev/null
fi

# ── 3a. Fast path: apps only ──────────────────────────────────────────────────
if [[ "${ACTION}" == "apps" ]]; then
  log "Redeploy: jdbc-admin, sshtunnel, orchestrator, native UI (rqlite, Kafka, Connect, demo DBs untouched)..."
  if ! docker inspect cdc-rqlite >/dev/null 2>&1; then
    compose up -d --no-build cdc-rqlite
  elif [[ "$(docker inspect -f '{{.State.Running}}' cdc-rqlite)" != true ]]; then
    docker start cdc-rqlite >/dev/null
  fi
  wait_healthy 60 cdc-rqlite || die "cdc-rqlite (pipeline config store) is not healthy; nothing was redeployed."
  compose up -d --no-build --no-deps cdc-redis
  compose up -d --no-build --no-deps --force-recreate cdc-jdbc-admin
  # SSH tunnel gateway (ADR 0020): not force-recreated, so open SSH sessions survive a redeploy.
  compose up -d --no-build --no-deps cdc-sshtunnel
  compose up -d --no-build --no-deps --force-recreate cdc-orchestrator
  wait_healthy 180 cdc-orchestrator
  compose up -d --no-build --no-deps --force-recreate cdc-native-ui
  wait_healthy 120 cdc-native-ui
  apply_vectorsync
  echo "✓ Apps redeployed."
  [[ "${FOLLOW_LOGS:-0}" == "1" ]] && compose logs -f cdc-orchestrator cdc-native-ui
  exit 0
fi

# ── 3b. Full rollout, in production's order ───────────────────────────────────
log "Pulling Hub images (only what is missing)..."
retry 3 5 compose pull --ignore-buildable --policy missing --quiet \
  || warn "could not pull from Docker Hub; using locally cached images."

log "Core infra (stateful; recreated only if its config changed)..."
up_group 180 cdc-message cdc-rqlite cdc-redis
EXTRAS=()
if profile_on demo; then EXTRAS+=(cdc-postgres-source cdc-postgres-target); fi
if profile_on lake; then EXTRAS+=(cdc-lake cdc-lake-init); fi
if (( ${#EXTRAS[@]} )); then
  # Not waited on: the demo source restores its dumps on first init (can take minutes).
  log "Dev extras: ${EXTRAS[*]}..."
  compose up -d --no-build "${EXTRAS[@]}"
fi
log "Engine..."
up_group 300 cdc-connect cdc-jdbc-admin
log "Sidecars..."
up_group 180 cdc-wireguard cdc-sshtunnel cdc-pgcopydb cdc-redisshake cdc-pgloader cdc-mongocopy cdc-pgdump cdc-rsync
apply_vectorsync
log "Control plane + UI..."
up_group 180 cdc-orchestrator
up_group 120 cdc-native-ui
if profile_on agent; then
  log "Agent (mcp-cdc, cdc-vector)..."
  up_group 120 mcp-cdc cdc-vector
fi
# Overlays follow CDC_OVERLAYS both ways in dev (containers only; volumes are kept).
if overlay_on ops; then
  log "Overlay ops (ksqlDB, Kafbat UI)..."
  up_group 360 cdc-ksqldb cdc-admin
else
  remove_if_present cdc-ksqldb cdc-admin
fi
if overlay_on olake; then
  log "Overlay olake..."
  mkdir -p "${OLAKE_DATA_DIR}"
  compose up -d --no-build postgresql temporal olake-ui temporal-worker temporal-ui signup-init
  wait_healthy 240 cdc-olake-postgresql cdc-olake-ui
else
  remove_if_present cdc-olake-ui cdc-olake-signup-init cdc-olake-temporal-worker cdc-olake-temporal \
    cdc-olake-temporal-ui cdc-olake-postgresql
fi

health="$(curl -s -o /dev/null -w '%{http_code}' -m 5 "http://127.0.0.1:${CDC_ORCHESTRATOR_PORT:-9788}/health" || true)"
[[ "$health" == "200" ]] || die "orchestrator /health returned '${health}' (docker logs cdc-orchestrator)."

echo ""
echo "✓ Dev stack ready (version ${CDC_APP_VERSION})."
echo "  Orchestrator http://127.0.0.1:${CDC_ORCHESTRATOR_PORT:-9788}  (Bearer: docker/dev/${SECRETS_DIR}/orch_api_token)"
echo "  WebUI        http://127.0.0.1:${CDC_NATIVE_UI_HOST_PORT:-4320}  break-glass http://127.0.0.1:${CDC_NATIVE_UI_ADMIN_PORT:-4321}"
echo "  Connect :${CDC_CONNECT_HOST_PORT:-28083} | Kafka :${CDC_KAFKA_HOST_PORT:-19092} | Schema Registry :${CDC_SCHEMA_REGISTRY_HOST_PORT:-18081} | rqlite :${CDC_RQLITE_HOST_PORT:-14001} | Redis :${CDC_REDIS_HOST_PORT:-26379}  (on ${CDC_HOST_BIND:-127.0.0.1})"
if profile_on demo; then echo "  Demo PG      source :${CDC_POSTGRES_HOST_PORT:-25432}  target :${CDC_POSTGRES_TARGET_HOST_PORT:-25433}  (demo/demo, db demo)"; fi
if profile_on lake; then echo "  Lake MinIO   :${CDC_LAKE_API_PORT:-19000}  console :${CDC_LAKE_CONSOLE_PORT:-19001}"; fi
if profile_on agent; then echo "  MCP          http://${MCP_CDC_BIND:-127.0.0.1}:${MCP_CDC_PORT:-8410}/mcp  (writes=${ALLOW_WRITE_TOOLS:-false})"; fi
if overlay_on ops; then echo "  Kafbat UI    http://127.0.0.1:${CDC_ADMIN_HOST_PORT:-28080}  ksqlDB :${CDC_KSQL_HOST_PORT:-28088}"; fi
if overlay_on olake; then echo "  OLake UI     http://127.0.0.1:${OLAKE_UI_PORT:-8000}  Temporal UI :${TEMPORAL_UI_PORT:-8081}"; fi
echo "  Vector sync: $(vectorsync_on && echo on || echo off)   Add-on: docker/rsync-demo/ (SSH test hosts)"
if [[ "${FOLLOW_LOGS:-0}" == "1" ]]; then
  compose logs -f cdc-orchestrator cdc-native-ui
fi
