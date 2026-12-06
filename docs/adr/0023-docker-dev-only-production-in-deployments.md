# ADR 0023 — `docker/` is local development; production lives in the deployments repository

Status: Accepted (2026-12-06)
Owner: Wutichai

## Context

Before this decision, `docker/` held two stacks that had drifted apart:

- **The dev stack** was `docker-compose.yaml` plus `docker-compose.sidecars.yaml`. It read one
  gitignored `docker/.env` that mixed settings and secrets, and `install.sh` / `compose.inc.sh`
  generated the tokens into that file.
- **The production stack** was `docker/production/`. It used an env file and Compose `secrets:`,
  pulled pinned images, and was copied by hand to the deployments repository, where a newer
  superset had grown.

So the two stacks used different secret delivery (env vars vs. `/run/secrets`), different
entrypoints, a different rollout order and different profile handling. Some production-only
failures could not be reproduced locally, for example:

- a secret file missing or unreadable by the container's non-root user;
- a sidecar `/health` that requires its token;
- `--profile` replacing `COMPOSE_PROFILES` instead of adding to it.

Two copies of the production stack also meant every change was made twice, or only once.

## Decision

1. **Production is deployed only from the deployments repository** (`cdc-orchestrator/`). That
   folder holds one environment:
   - `env/production.env` (committed, non-secret);
   - `secrets/production/<name>` (Compose secrets, created by `./secrets.sh`);
   - `bin/with-secrets.sh`;
   - `deploy.sh`, which takes no environment argument, deploys when run without arguments, asks
     before `down` and passes other arguments to compose.

   It is the same pattern as the dataservice stack. This repository keeps no production compose
   file, env template or preflight script.
2. **`docker/` is local development only.** The stack is `docker/dev/`, and it mirrors production
   in everything that can break a deploy:
   - project `cdc-stack`, with the same container names and volumes;
   - the same secret names, mounted as Compose secrets and exported by the same
     `bin/with-secrets.sh`, which restates each image's ENTRYPOINT/CMD;
   - the same explicit orchestrator env list, profiles (`agent`, `vectorsync`), overlays
     (`CDC_OVERLAYS=ops,olake`) and rollout order with health waits.
3. **Dev differs on purpose, and only here:**
   - images are built from source (`build:`, tagged `:local`);
   - extra services: demo Postgres (`demo`), MinIO (`lake`) and pgvector (`VECTORSYNC_DEMO`);
   - `APP_MODE=Enhanced` and `ALLOW_WRITE_TOOLS=true`;
   - Vector also taps Kafka to stdout;
   - no timezone bind mounts (Docker Desktop does not share `/usr/share/zoneinfo`);
   - no preflight and no deploy notifications;
   - Redpanda gets less memory.
4. **Settings vs. secrets:**
   - `docker/dev/env/dev.env` is committed and holds no secrets, except the throwaway demo
     database credentials.
   - `docker/dev/secrets.sh` creates the missing secret files, idempotently.
   - On first run, `secrets.sh` imports each value from the legacy `docker/.env`, so
     `orch_secret_key` (ADR 0015), sessions and tokens keep working. `orch_secret_key` and
     `olake_secret_key` are never regenerated without a separate confirmation.
5. **The API token is always on in dev:** `orch_api_token` is generated, so host-side callers
   (curl, Playwright `ORCH_TEST_TOKEN`) send a Bearer token, as in production.
6. **Infra ports bind to `127.0.0.1` in dev**, as in production, through `CDC_HOST_BIND`. Redis
   and rqlite have no auth. The native UI keeps `0.0.0.0` for LAN testing.
7. **Image sources stay in `docker/`** (`Dockerfile`, `connect/`, the sidecar folders), because
   Woodpecker builds those paths (`scripts/ci/images.txt`). The `common` named context in CI
   mirrors `additional_contexts` in `docker/dev/docker-compose.yaml`.
8. **A change to the stack is made in both places:** `docker/dev/` here and the deployments
   repository. This covers new services, secrets, env variables and rollout steps. The two
   compose files should differ only by the dev-only items in point 3.

## Consequences

- A production deploy path can be exercised locally with the real secret delivery and rollout.
- `docker/.env` is no longer read. Delete it after the first `secrets.sh` run has imported it.
- Root `install.sh`, `redeploy.sh` and `start.sh` stay as thin wrappers around `docker/dev/`.
- The old install flags `--demo`, `--mcp`, `--lake` and `--native-ui` are gone. They are now
  settings in `env/dev.env` (`COMPOSE_PROFILES`, `VECTORSYNC_*`, `CDC_OVERLAYS`), and the native
  UI always runs.
- Historical ADRs and plans that name `docker/.env` or `docker/production/` are left as written.

## Rejected

- **Keep `docker/production/` as the source and copy it to the deployments repository.** Two
  copies drift; the deployments copy was already ahead.
- **One compose file for both, with dev overrides in an overlay.** Production must stay
  pull-only and readable without this repository checked out.
- **Keep env-var secrets in dev.** The secret-file path is where production breaks, so dev must
  run it.
