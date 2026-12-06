#!/usr/bin/env bash
# Thin wrapper — the native (cargo) dev runner lives in docker/dev/start.sh.
set -euo pipefail
exec "$(cd "$(dirname "$0")" && pwd)/docker/dev/start.sh" "$@"
