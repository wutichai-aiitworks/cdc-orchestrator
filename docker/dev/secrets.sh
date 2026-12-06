#!/usr/bin/env bash
# Create Docker Compose secrets for the dev environment:
#   secrets/dev/<name>   (names match `secrets:` in docker-compose*.yaml — and production's)
#
#   docker/dev/secrets.sh            create missing files only (idempotent)
#   docker/dev/secrets.sh --fresh    regenerate the GENERATED secrets (asks first)
#
# Kinds (as the deployments repo's cdc-orchestrator/secrets.sh):
#   hex | b64 | mcpkeys  generated here (random); mcpkeys = "ops:read:<hex>" — edit to add clients
#   manual               provided by another system — paste it into the (empty) file yourself
#   optional             may stay empty (the variable is then unset in the container)
#
# Moving from the old layout: a missing file is first filled from the same-named variable in
# the legacy docker/.env (e.g. ORCH_SECRET_KEY → orch_secret_key), so existing encrypted data,
# sessions and tokens keep working. Delete docker/.env once you no longer need it.
#
# orch_secret_key encrypts notification-channel secrets stored in rqlite (ADR 0015) and
# olake_secret_key OLake's stored credentials: --fresh never replaces them unless you confirm
# that separately. Keep them with any rqlite backup.
#
# Permissions: directory 0700, files 0644 (compose bind-mounts them as-is; the containers
# run as non-root users) — as in the deployments repo.
set -euo pipefail
cd "$(dirname "$0")"
SECRETS_DIR="secrets/dev"
LEGACY_ENV="../.env"

FRESH=0
case "${1:-}" in
  --fresh) FRESH=1 ;;
  "") ;;
  *) echo "ERROR: unknown option: $1 (see the header of $0)" >&2; exit 2 ;;
esac

# name|kind — same list as production, without the deploy-notification secrets.
SECRETS=(
  orch_api_token\|hex orch_secret_key\|b64
  orch_jdbc_admin_token\|hex orch_pgcopy_token\|hex orch_redis_shake_token\|hex
  orch_pgloader_token\|hex orch_mongocopy_token\|hex orch_pgdump_token\|hex
  orch_rsync_token\|hex orch_wireguard_token\|hex orch_sshtunnel_token\|hex orch_vectorsync_token\|hex
  admin_password\|hex session_secret\|hex admin_session_secret\|hex
  sso_app_secret\|manual authelia_client_secret\|optional
  mcp_client_keys\|mcpkeys mcp_bearer_token\|optional o2_password\|manual
  olake_admin_password\|hex olake_secret_key\|hex olake_postgres_password\|hex
)
KEEP_STABLE=(orch_secret_key olake_secret_key)

command -v openssl >/dev/null || { echo "ERROR: openssl is required" >&2; exit 1; }
mkdir -p "${SECRETS_DIR}"
chmod 700 secrets "${SECRETS_DIR}"

generated() { case "$1" in hex|b64|mcpkeys) return 0 ;; esac; return 1; }
stable() { local n; for n in "${KEEP_STABLE[@]}"; do [[ "$n" == "$1" ]] && return 0; done; return 1; }
gen() {
  case "$1" in
    hex) openssl rand -hex 24 ;;
    b64) openssl rand -base64 32 ;;
    mcpkeys) printf 'ops:read:%s' "$(openssl rand -hex 24)" ;;
  esac
}
# Value of NAME in the legacy docker/.env (last assignment wins; surrounding quotes dropped).
legacy() {
  [[ -f "$LEGACY_ENV" ]] || return 0
  awk -v k="$1" 'index($0, k "=") == 1 { v = substr($0, length(k) + 2) } END { print v }' "$LEGACY_ENV" \
    | sed -E 's/^"(.*)"$/\1/; s/^'"'"'(.*)'"'"'$/\1/'
}

if (( FRESH )); then
  read -p "Regenerate the generated secrets in ${SECRETS_DIR}? Clients using the old values break. (y/n) " -n 1 -r; echo
  [[ $REPLY =~ ^[Yy]$ ]] || { echo "Aborted."; exit 0; }
  for spec in "${SECRETS[@]}"; do
    name="${spec%%|*}"; kind="${spec#*|}"
    generated "$kind" || continue
    if stable "$name" && [[ -s "${SECRETS_DIR}/$name" ]]; then
      read -p "ALSO replace $name? The data it encrypts becomes UNREADABLE. Type 'replace': " -r
      [[ "$REPLY" == "replace" ]] || continue
    fi
    rm -f "${SECRETS_DIR}/$name"
  done
fi

for spec in "${SECRETS[@]}"; do
  name="${spec%%|*}"; kind="${spec#*|}"; f="${SECRETS_DIR}/${name}"
  upper="$(printf '%s' "$name" | tr '[:lower:]' '[:upper:]')"
  if [[ -s "$f" ]]; then
    echo "keep        $f"
  elif (( ! FRESH )) && [[ -n "$(legacy "$upper")" ]]; then
    (umask 077; printf '%s' "$(legacy "$upper")" > "$f"); echo "imported    $f   (from docker/.env ${upper})"
  elif generated "$kind"; then
    (umask 077; gen "$kind" > "$f"); echo "created     $f"
  elif [[ -e "$f" ]]; then
    echo "empty       $f"
  else
    : > "$f"; echo "placeholder $f"
  fi
  chmod 644 "$f"
done

cat <<EOF
Secrets ready in ${SECRETS_DIR}/ (values not printed — cat the file if needed).
  orch_api_token           Bearer token for host-side API calls (curl, Playwright ORCH_TEST_TOKEN)
  sso_app_secret           needed when AUTH_MODE=sso (gateway app client secret)
  o2_password              cdc-vector → OpenObserve (profile agent); empty = log shipping fails, stack still runs
  admin_password           break-glass / AUTH_MODE=local login for ADMIN_USERNAME
Keep ${SECRETS_DIR}/orch_secret_key with any rqlite backup.
EOF
