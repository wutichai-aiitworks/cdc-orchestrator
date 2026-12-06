#!/bin/sh
# Export each Docker secret in /run/secrets as an environment variable named
# after its file (the compose `target:`), then exec the real command.
#
# For images that only read env vars and have no *_FILE support (orchestrator,
# native UI, mcp-cdc, jdbc-admin, the sidecars, Vector, OLake). Empty files are
# skipped, so optional secrets (e.g. Authelia client secret) behave like an unset
# variable. Values exist only in this process tree — not in `docker inspect`,
# `docker compose config` or `docker exec` sessions.
#
# Same script as the deployments repo (cdc-orchestrator/bin/, dataservice/bin/), so dev
# exercises the production secrets path.
#
# Usage (compose):  entrypoint: ["/bin/sh", "/opt/with-secrets.sh", <original command...>]
set -eu

for f in /run/secrets/*; do
  [ -s "$f" ] || continue
  name=$(basename "$f")
  case "$name" in
    *[!A-Za-z0-9_]* | [0-9]*) echo "with-secrets: skip invalid name '$name'" >&2; continue ;;
  esac
  value=$(cat "$f")
  export "$name=$value"
done

exec "$@"
