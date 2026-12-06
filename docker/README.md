# docker/ — local development

Everything here is for building and running Hyper CDC on a developer machine. Production is
deployed from the **deployments** repository (`cdc-orchestrator/`: pull-only, Woodpecker images,
digest-pinned), not from this folder.

| Path | What | Start |
|---|---|---|
| `dev/` | The stack, in the production shape: `cdc-message` (Redpanda), `cdc-connect`, `cdc-jdbc-admin`, `cdc-rqlite`, `cdc-redis`, `cdc-orchestrator`, `cdc-native-ui`, the sidecars, `mcp-cdc` + `cdc-vector` (profile `agent`), `cdc-vectorsync` (`VECTORSYNC_ENABLED`), plus dev-only demo databases, lake and pgvector store | `docker/dev/deploy.sh` |
| `rsync-demo/` | Optional: two throwaway SSH hosts for testing File sync (own project `cdc-rsync-demo`) | see [File sync sidecar](#file-sync-sidecar-cdc-rsync) |
| `Dockerfile`, `connect/`, `jdbc-admin/`, `pgcopydb/`, `pgdump/`, `pgloader/`, `mongocopy/`, `redisshake/`, `rsync/`, `sshtunnel/`, `wireguard/`, `vectorsync/`, `sidecar_common/` | Image sources. Woodpecker builds the same paths (`scripts/ci/images.txt`); the orchestrator and Connect use the **repo root** as build context | — |

The dev stack keeps settings and secrets the way the deployments repo does:

```
dev/env/dev.env           non-secret settings — committed      (compose --env-file)
dev/secrets/dev/<name>    Compose secret files — untracked      (dev/secrets.sh)
dev/secrets.sh            creates missing secrets; --fresh regenerates the generated ones
dev/bin/with-secrets.sh   /run/secrets/* → env, then exec       (same script as production)
dev/docker-compose.yaml   the stack; docker-compose.ops.yaml / .olake.yaml are overlays (CDC_OVERLAYS)
dev/config/vector.toml    dev Vector config (also tails Kafka to stdout — never in production)
dev/init/                 demo Postgres bootstrap (/docker-entrypoint-initdb.d)
dev/start.sh              native (cargo) orchestrator against the stack's infra (./start.sh)
```

First run on a machine: `docker/dev/secrets.sh` (fill `sso_app_secret` and, for log shipping,
`o2_password` by hand), then `docker/dev/deploy.sh`. `./install.sh` at the repo root does both.
Coming from the old layout, `secrets.sh` imports each secret once from the legacy `docker/.env`
(`ORCH_SECRET_KEY`, `SSO_APP_SECRET`, `SESSION_SECRET`, …) so stored data stays readable; delete
`docker/.env` afterwards.

## Same as production

`dev/` keeps what can break a production deploy identical to the deployments repo:

- **Project and container names** — `cdc-stack`; the orchestrator finds its containers by label and name.
- **Secrets path** — the same secret names, mounted as Docker secrets and exported by
  `bin/with-secrets.sh`; compose restates each image's ENTRYPOINT/CMD after the shim, exactly as
  production does. Sidecar healthchecks send their token (their `/health` requires it).
- **Settings** — the orchestrator gets an explicit env list (no `env_file`); infra ports bind to
  `CDC_HOST_BIND` (loopback); json-file log rotation.
- **Profiles and overlays** — `agent` (mcp-cdc, cdc-vector); `VECTORSYNC_ENABLED` → profile
  `vectorsync`; `CDC_OVERLAYS=ops,olake`.
- **Rollout** — infra → Connect + jdbc-admin → sidecars → vector sync → orchestrator → UI →
  agent → overlays, each group waited healthy.

Dev-only on purpose: images are built from source (`build:`, tagged `:local`), demo Postgres
source/target (profile `demo`), MinIO lake (profile `lake`) and pgvector store (`VECTORSYNC_DEMO`),
`APP_MODE=Enhanced`, `ALLOW_WRITE_TOOLS=true`, the Kafka stdout tap in Vector, no timezone bind
mounts (Docker Desktop does not share `/usr/share/zoneinfo`).

```bash
docker/dev/deploy.sh             # build + ordered rollout (recreates only what changed)
docker/dev/deploy.sh apps        # fast: rebuild + recreate jdbc-admin, sshtunnel, orchestrator, UI (./redeploy.sh)
docker/dev/deploy.sh check       # secrets + compose — no changes
SKIP_BUILD=1 docker/dev/deploy.sh
docker/dev/deploy.sh down        # remove every container; volumes (rqlite, Kafka, demo DBs) are kept
docker/dev/deploy.sh ps          # any other argument is passed to docker compose
docker/dev/secrets.sh            # create missing secrets (idempotent)
```

The API requires `secrets/dev/orch_api_token` as a Bearer token, as in production:

```bash
TOKEN="$(cat docker/dev/secrets/dev/orch_api_token)"
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:9788/cdc/pipelines
ORCH_TEST_TOKEN="$TOKEN" npm run test:api
```

Switches (in `dev/env/dev.env`, then `docker/dev/deploy.sh`): `VECTORSYNC_ENABLED` /
`VECTORSYNC_DEMO` / `VECTORSYNC_DOCLING` (ADR 0018), `COMPOSE_PROFILES` (`agent`, `demo`, `lake`),
`CDC_OVERLAYS` (`ops`, `olake`). Turning a switch off removes its containers; volumes stay.

Rebuild just the Connect image (compiles `kafka-connect-jdbc/` from this repo):

```bash
docker/dev/deploy.sh build cdc-connect && docker/dev/deploy.sh up -d --no-deps cdc-connect
```

## Oracle change-log table (`HYPER_CDC_CHANGE_LOG`)

```sql
DROP TABLE HYPER_CDC_CHANGE_LOG;

CREATE TABLE HYPER_CDC_CHANGE_LOG (
    id            NUMBER(19,0)   NOT NULL,
    source_schema VARCHAR2(128)  NOT NULL,
    source_table  VARCHAR2(128)  NOT NULL,
    op            CHAR(1)        NOT NULL,
    pk            CLOB,
    row_data      CLOB,
    changed_at    TIMESTAMP      DEFAULT SYSTIMESTAMP NOT NULL,
    CONSTRAINT pk_hyper_cdc_change_log PRIMARY KEY (id)
);


DROP SEQUENCE HYPER_CDC_CHANGE_LOG_SEQ;

CREATE SEQUENCE HYPER_CDC_CHANGE_LOG_SEQ
    START WITH 1
    INCREMENT BY 1
    NOCACHE
    NOCYCLE;

CREATE OR REPLACE TRIGGER HYPER_CDC_CHANGE_LOG_BI
BEFORE INSERT ON HYPER_CDC_CHANGE_LOG
FOR EACH ROW
BEGIN
    SELECT HYPER_CDC_CHANGE_LOG_SEQ.NEXTVAL
    INTO :NEW.id
    FROM DUAL;
END;

ALTER TABLE HYPER_CDC_CHANGE_LOG MODIFY (id NUMBER(19,0));
```

## Postgres dump sidecar (`cdc-pgdump`)

Runs `pg_dump` (and `pg_restore` for mode `dump_restore`) against profile connections. Orchestrator
routes: `/cdc/pgdump/*` (profiles, `run`, jobs, logs, stop, `GET jobs/{id}/file`, `DELETE jobs/{id}`);
UI page `/pgdump`.

- **Client version:** `pg_dump` must be ≥ every source server's major. Build arg `PG_MAJOR`
  (`CDC_PGDUMP_PG_MAJOR`, default 18) picks the `postgres:<major>` base; a newer client dumps older
  servers back to 9.2.
- **Secrets:** passwords go into a per-job `0600` `.pgpass` (exact `host:port:*:user` lines), deleted
  when the job ends and on sidecar start. They never appear in argv, `job.json`, or logs.
- **Files:** volume `cdc-pgdump-data`; removed `PGDUMP_RETENTION_HOURS` (72) after the job finishes,
  or via `DELETE /cdc/pgdump/jobs/{id}`. Start is refused below `PGDUMP_MIN_FREE_MB` (1024).
- **Limits:** `PGDUMP_MAX_CONCURRENT` (2) jobs; one active job per profile; `PGDUMP_TIMEOUT_SECONDS`
  (0 = none).
- **dump_restore:** archive is always `-Fc` and kept after the restore (downloadable). When the
  profile uses `include_tables`, schemas listed in the archive TOC are created on the target first
  (`pg_dump --table` omits `CREATE SCHEMA`). `pg_restore` errors that it skips past end as
  `completed_with_errors` with `errors_ignored`, `first_error`, and a hint; set
  `restore_exit_on_error` to fail fast instead.
- **SFTP destinations** (`destinations[]` on a profile, max 5; UI "Store on SFTP servers"): after the
  dump, the file is uploaded to each server as `<file>.part`, size-checked, renamed atomically, and a
  `<file>.sha256` is written (`sha256sum -c` compatible). `remote_dir` is created if missing (relative
  = under the SFTP user's home). Auth is `key` (OpenSSH/PEM private key, optional passphrase) or
  `password`; secrets are redacted in API responses, kept when the editor sends `********` back, and
  never written to the sidecar disk. Pin `host_key_fingerprint` (`SHA256:…`, from
  `ssh-keyscan <host> | ssh-keygen -lf -`); a mismatch aborts that upload. Unpinned uploads report the
  observed fingerprint so it can be pinned. The local copy is removed once every upload succeeds unless
  `options.keep_local`; any failed upload makes the job `completed_with_errors` and keeps the file.
  The sidecar must reach each SFTP host on its port (default 22); `PGDUMP_SFTP_TIMEOUT_SECONDS` (30)
  bounds connect/auth.
- **Tests:** `cd docker/pgdump && python3 -m unittest -v` (also part of `npm run check`).

## File sync sidecar (`cdc-rsync`)

Copies a directory from one SSH host to another (Ubuntu, other Linux, macOS) with rsync. Orchestrator
routes: `/cdc/rsync/*` (profiles, `run`, `run?dry_run=true`, jobs, logs, stop, `test-connection`,
`test-route`, `staging`); UI page `/rsync` ("File sync"). Decisions: `docs/adr/0007-rsync-file-sync-sidecar.md`.

- **Route (`options.transport`):** `auto` (default) checks per run whether the source can log in to the
  target; if so the run is **direct** (sidecar → `ssh` source → rsync on the source pushes to the target),
  else **relay** (pull source → `cdc-rsync-data`, push → target) and the job records `transport_reason`.
  `direct` fails instead of relaying; `relay` always relays.
- **Keys:** direct mode forwards only the target key, from a per-job `ssh-agent`, and never writes it
  on the source, so a **password target always relays**. Keys may be encrypted (passphrase). The source
  needs an `ssh` client and agent forwarding allowed (`AllowAgentForwarding yes`, the default).
- **Target address from the source:** `target.reach_host` / `reach_port` when the source must use
  another name or LAN address than the sidecar (the pinned host key still applies).
- **Host keys:** pin `host_key_fingerprint` (`SHA256:…`, `ssh-keyscan -p 22 host | ssh-keygen -lf -`) on
  each host; unpinned runs and tests report the key for one-click pinning.
- **macOS:** rsync is auto-detected (Homebrew `/opt/homebrew/bin/rsync` or `/usr/local/bin/rsync` first).
  The built-in openrsync / 2.6.9 works without live progress, ACLs or xattrs; `brew install rsync` is
  recommended. Enable Remote Login on the Mac. `rsync_path` overrides detection.
- **Paths:** source trailing `/` copies the contents, without it the folder itself; the target path
  is a directory and is created if missing; relative paths start in the login's home.
- **Safety:** `delete` (mirror) is off by default; `max_delete` stops a run after N deletions (exit 25,
  `completed_with_errors`). Preview (`dry_run`) lists creates/updates/deletes without writing.
- **Relay copies:** one per profile in `cdc-rsync-data`, kept so the next relay run only moves changes
  (`discard_staging` removes it each run); unused copies expire after `RSYNC_STAGING_RETENTION_DAYS` (14);
  deleting the profile removes it. Relay runs refuse to start below `RSYNC_MIN_FREE_MB` (1024).
- **Limits:** `RSYNC_MAX_CONCURRENT` (2); one active run per profile; `RSYNC_TIMEOUT_SECONDS` (0 = none);
  job records kept `RSYNC_RETENTION_HOURS` (168).
- **Tests:** `cd docker/rsync && python3 -m unittest -v` (also part of `npm run check`).

### Demo hosts for testing

`rsync-demo/docker-compose.yaml` starts two throwaway Ubuntu 24.04 SSH hosts on `server_zone`
(own compose project `cdc-rsync-demo`, so `down -v` never touches `cdc-stack`):

```bash
docker compose -f docker/rsync-demo/docker-compose.yaml up -d --build
docker compose -f docker/rsync-demo/docker-compose.yaml down -v      # remove hosts and their data
```

| Host (from `cdc-rsync`) | From the Mac | Path | Key |
|---|---|---|---|
| `cdc-rsync-source:22` | `localhost:2221` | `data/` (sample files, spaces, symlink, 5 MB blob, `*.tmp`) | `rsync-demo/demo-host/keys/source_ed25519` |
| `cdc-rsync-target:22` | `localhost:2222` | any, e.g. `backup` (starts empty) | `rsync-demo/demo-host/keys/target_ed25519` |

User `syncuser`; password login is also on (`RSYNC_DEMO_PASSWORD`, default `sync-demo`). Keys are
created on first start (gitignored). Key → key runs go **direct**; a password target goes **relay**.
Host keys are per container, so pins change when the containers are recreated.

## Copy & Sync sidecars (`cdc-pgcopydb`, `cdc-pgloader`, `cdc-mongocopy`, `cdc-redisshake`)

Shared behaviour lives in `sidecar_common/` (decisions: `docs/adr/0006-copy-sync-sidecars.md`):

- **One job per run.** Each run gets its own id and records `profile_id`; the UI shows run history.
  The newest `*_RETAIN_RUNS` runs (10; Redis: `REDIS_SHAKE_RETAIN_JOBS`, 15) per transfer are kept.
  A transfer has at most one active run (409 → 400 in the API).
- **Test connection** (`POST /v1/test-connection`, API `/cdc/<tool>/test-connection`) runs inside the
  sidecar, so it proves the network path and login a run will use.
- **Secrets** never reach argv, `job.json` or logs: pgcopydb uses a per-run 0600 `.pgpass`; pgloader's
  load file, mongocopy's `--config` files and RedisShake's `shake.toml` are 0600 and deleted when the
  run ends (mongocopy also deletes the dump archive).
- **pgcopydb image** is `postgres:<CDC_PGCOPY_PG_MAJOR>` (default 18) + pgcopydb from the PostgreSQL
  apt repo. Its pg_dump must be ≥ every source server (it was `dimitri/pgcopydb:latest`, a PG 16 client).
  pgcopydb cannot parse column comments in some schemas: turn on "Leave out comments" if a run fails
  with "Failed to parse Archive TOC comment".
- **Build** needs the shared context: `docker compose build cdc-pgcopydb` (compose passes it), or
  `docker build --build-context common=docker/sidecar_common docker/pgcopydb`.
- **Tests:** `npm run test:sidecars` (part of `npm run check`) runs every sidecar's unittest suite.
