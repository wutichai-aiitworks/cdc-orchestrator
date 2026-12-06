#!/usr/bin/env bash
# Thin wrapper for docker/dev/deploy.sh:
#   ./redeploy.sh            fast path: rebuild + recreate jdbc-admin, sshtunnel, orchestrator, native UI
#   ./redeploy.sh --full     full build + ordered rollout (Connect, sidecars, agent, overlays too)
#   ./redeploy.sh <args>     anything else is passed to docker/dev/deploy.sh
set -euo pipefail
DEPLOY="$(cd "$(dirname "$0")" && pwd)/docker/dev/deploy.sh"
case "${1:-}" in
  "") exec "$DEPLOY" apps ;;
  --full|--connect) shift; exec "$DEPLOY" up "$@" ;;
  *) exec "$DEPLOY" "$@" ;;
esac
