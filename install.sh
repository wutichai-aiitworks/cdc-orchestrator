#!/usr/bin/env bash
# First run of the local dev stack: create missing secrets (imports a legacy docker/.env once),
# then build and roll out. Same as:  docker/dev/secrets.sh && docker/dev/deploy.sh
set -euo pipefail
DEV="$(cd "$(dirname "$0")" && pwd)/docker/dev"
"$DEV/secrets.sh"
exec "$DEV/deploy.sh" "$@"
