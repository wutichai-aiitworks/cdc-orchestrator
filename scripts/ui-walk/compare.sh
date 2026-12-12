#!/usr/bin/env bash
# Build the native UI at a base ref and from the working tree, serve both on loopback against the
# local orchestrator, walk /pipelines on each back to back, and compare (docs/testing/ui-regression-walk.md).
#
#   scripts/ui-walk/compare.sh [base-ref]        # default HEAD: "did my uncommitted change alter the page?"
#
# Env: ORCH_URL (default http://127.0.0.1:9788), ORCH_TOKEN_FILE (default docker/dev/secrets/dev/orch_api_token),
#      UI_WALK_PIPELINES ("Name A,Name B"; default: chosen automatically), UI_WALK_OUT (default test-results/ui-walk),
#      UI_WALK_ARGS (extra walk.mjs flags, e.g. "--no-write").
# Exit: 0 same, 1 different (or a walk error), 2 setup failure.
set -euo pipefail

ROOT=$(git rev-parse --show-toplevel)
BASE_REF=${1:-HEAD}
OUT=${UI_WALK_OUT:-$ROOT/test-results/ui-walk}
ORCH_URL=${ORCH_URL:-http://127.0.0.1:9788}
TOKEN_FILE=${ORCH_TOKEN_FILE:-$ROOT/docker/dev/secrets/dev/orch_api_token}
UI="$ROOT/cdc-native-ui"

die() { echo "ui-walk: $*" >&2; exit 2; }
[ -r "$TOKEN_FILE" ] || die "token file not readable: $TOKEN_FILE (local stack: docker/dev/secrets.sh)"
curl -fsS -o /dev/null --max-time 5 "$ORCH_URL/health" || die "orchestrator not answering at $ORCH_URL/health (docker/dev/deploy.sh)"
git rev-parse --verify --quiet "$BASE_REF^{commit}" >/dev/null || die "unknown ref: $BASE_REF"
[ -d "$UI/node_modules" ] || die "cdc-native-ui/node_modules missing (npm ci in cdc-native-ui)"

TMP=$(mktemp -d)
PIDS=()
cleanup() {
  for p in "${PIDS[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null || true; done
  git -C "$ROOT" worktree remove --force "$TMP/base" 2>/dev/null || true
  rm -rf "$TMP"
}
trap cleanup EXIT

build() { # <checkout> <log> <copy-to>
  echo "ui-walk: building $(basename "$1") …"
  (cd "$1/cdc-native-ui" && npx nuxt build >"$2" 2>&1) || { tail -20 "$2"; die "build failed ($2)"; }
  cp -R "$1/cdc-native-ui/.output" "$3"
}

git -C "$ROOT" worktree add --detach --quiet "$TMP/base" "$BASE_REF"
ln -s "$UI/node_modules" "$TMP/base/cdc-native-ui/node_modules"
mkdir -p "$OUT"
build "$TMP/base" "$OUT/build-base.log" "$TMP/out-base"
build "$ROOT" "$OUT/build-new.log" "$TMP/out-new"

free_port() { node -e 'const s=require("net").createServer().listen(0,"127.0.0.1",()=>{console.log(s.address().port);s.close()})'; }
serve() { # <output-dir> <port> <log>
  ALLOW_OPEN_AUTH=true AUTH_MODE=none HOST=127.0.0.1 PORT="$2" \
    NUXT_ORCHESTRATOR_URL="$ORCH_URL" NUXT_ORCHESTRATOR_TOKEN="$(cat "$TOKEN_FILE")" \
    node "$1/server/index.mjs" >"$3" 2>&1 &
  PIDS+=($!)
  for _ in $(seq 1 60); do curl -fsS -o /dev/null "http://127.0.0.1:$2/" 2>/dev/null && return 0; sleep 0.5; done
  tail -20 "$3"; die "UI did not start on port $2 ($3)"
}
PORT_BASE=$(free_port); serve "$TMP/out-base" "$PORT_BASE" "$OUT/serve-base.log"
PORT_NEW=$(free_port); serve "$TMP/out-new" "$PORT_NEW" "$OUT/serve-new.log"

# Back to back, so live data (latency, row counts) has the least time to change between runs.
set +e
# shellcheck disable=SC2086
node "$ROOT/scripts/ui-walk/walk.mjs" --url "http://127.0.0.1:$PORT_BASE" --out "$OUT/base.json" ${UI_WALK_ARGS:-}
# shellcheck disable=SC2086
node "$ROOT/scripts/ui-walk/walk.mjs" --url "http://127.0.0.1:$PORT_NEW" --out "$OUT/new.json" ${UI_WALK_ARGS:-}
node "$ROOT/scripts/ui-walk/diff.mjs" "$OUT/base.json" "$OUT/new.json"
status=$?
set -e
echo "ui-walk: base=$BASE_REF, new=working tree; runs in $OUT"
exit $status
