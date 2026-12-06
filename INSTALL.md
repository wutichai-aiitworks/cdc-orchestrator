# Install — hyper-cdc-orchestrator (complete Docker Compose package)

Single-host CDC stack: **Redpanda + Debezium Connect + ksqlDB + Kafbat + Redis + Orchestrator**.

| Ready? | Answer |
|--------|--------|
| Control plane ready to use? | **Yes** for single-host Docker (`APP_MODE=Enhanced` / `Maintenance`, or hardened with `APP_MODE=Production`) |
| Needs Kafka Connect stack? | **Yes** — this compose file starts it |
| Multi-tenant / multi-node? | **No** (out of scope) |

## What you get

| Container | Role | Host port (default) |
|-----------|------|---------------------|
| `cdc-message` | Redpanda (Kafka API + Schema Registry + `rpk`) | `19092` / SR `18081` |
| `cdc-connect` | Debezium Kafka Connect (Avro default) | `28083` |
| `cdc-ksqldb` | ksqlDB (Avro + Schema Registry) | `28088` |
| `cdc-admin` | Kafbat UI | `28080` |
| `cdc-native-ui` *(optional)* | Level-3 native web UI | `4320` |
| `cdc-redis` | Redis | `26379` |
| `cdc-rqlite` | rqlite config store (pipelines, drafts, rules) | `14001` |
| `hyper-cdc-orchestrator` | CDC control plane API | `127.0.0.1:9788` |
| `cdc-vector` *(optional)* | Vector consumer | — |
| `cdc-postgres-source` *(optional)* | Demo Postgres source (`demo` / bookings dump) | `25432` |
| `cdc-postgres-target` *(optional)* | Demo Postgres target (`demo` / empty) | `25433` |
| `cdc-lake` *(optional)* | MinIO object storage for `source_to_lake` | `19000` / console `19001` |
| `mcp-cdc` *(optional)* | MCP agent gateway | `127.0.0.1:8410` |

Compose project name is **`cdc-stack`** (required for orchestrator engine lifecycle).

## Where the Docker files live

Everything Docker-only sits under `docker/`, and that folder is **local development only**.
Production is deployed from the deployments repository (`cdc-orchestrator/`), pull-only from
Woodpecker images — see ADR 0023.

| Path | Role |
|------|------|
| `docker/dev/docker-compose.yaml` | The dev stack (production shape + `build:` + demo/lake/pgvector services) |
| `docker/dev/docker-compose.ops.yaml`, `.olake.yaml` | Overlays, switched by `CDC_OVERLAYS` (`ops` = ksqlDB + Kafbat, `olake`) |
| `docker/dev/env/dev.env` | Non-secret settings — committed, passed as `--env-file` |
| `docker/dev/secrets/dev/<name>` | Compose secret files — untracked, created by `docker/dev/secrets.sh` |
| `docker/dev/bin/with-secrets.sh` | Exports `/run/secrets/*` as env, then execs the image's command (same as production) |
| `docker/dev/deploy.sh` | Build + ordered rollout; `apps`, `check`, `down`, or any compose command |
| `docker/dev/config/`, `docker/dev/init/` | Vector config; demo Postgres bootstrap (`/docker-entrypoint-initdb.d`) |
| `docker/dev/start.sh` | Native cargo run against the stack's infra (`./start.sh`) |
| `docker/Dockerfile`, `docker/connect/`, `docker/<sidecar>/` | Image sources (CI builds the same paths) |
| `kafka-connect-jdbc/` | Vendored Confluent JDBC source fork (10.9.7 + Oracle timezone patch); compiled by the Connect image |

`./install.sh`, `./redeploy.sh` and `./start.sh` at the root are thin wrappers. `.env_local` at
the repo root is used only by local cargo runs.

See [`docker/README.md`](docker/README.md) for the full layout and what dev keeps identical to production.

## Serialization (Avro default)

CDC source and JDBC sink connectors use **Avro** (`io.confluent.connect.avro.AvroConverter`) with Redpanda Schema Registry at `http://cdc-message:8081` (host `http://127.0.0.1:18081`). Connect is a custom image (`docker/connect/Dockerfile`) that adds the Confluent Avro converter to Debezium 2.7.

Existing pipelines keep their previous converter until you **Enable / Start / Restart** them so reconcile can rewrite connector config.

## ksqlDB

`cdc-ksqldb` listens on host `28088`. The native UI **KSQL DB** page talks to it through the orchestrator (`ORCH_KSQL_URL=http://cdc-ksqldb:8088`). The feature is **off by default** (`ORCH_KSQL_ENABLED=false`): the API refuses KSQL calls and the UI hides the page. Set `ORCH_KSQL_ENABLED=true` and restart the orchestrator to turn it on (ksqlDB and Kafbat run only with `CDC_OVERLAYS=ops`). Default value format is **Avro**. Example:

```sql
-- After a pipeline is running with Avro (Enable / Start / Restart)
CREATE STREAM cdc_raw WITH (KAFKA_TOPIC='demo.bookings.airplanes_data', VALUE_FORMAT='AVRO');
SELECT * FROM cdc_raw EMIT CHANGES LIMIT 10;
```

Existing JSON connectors need a restart before Avro `CREATE STREAM` can infer columns from Schema Registry. `PRINT 'topic' FROM BEGINNING LIMIT 1;` works on any topic.

## Prerequisites

- Docker Engine 24+ with Compose v2
- ~4 GB RAM free for the full stack
- Ports free: `9788`, `28083`, `28080`, `19092`, Schema Registry `18081`, ksqlDB `28088`, rqlite `14001` (and optional native UI `4320` + break-glass admin `127.0.0.1:4321`, demo Postgres source `25432` / target `25433`, MCP `8410`)

## Quick install

```bash
cd cdc-orchestrator
./install.sh        # docker/dev/secrets.sh (creates missing secrets), then docker/dev/deploy.sh
```

`secrets.sh` generates every token and key into `docker/dev/secrets/dev/`. Fill the ones
provided by other systems by hand: `sso_app_secret` (for `AUTH_MODE=sso`) and `o2_password`
(cdc-vector → OpenObserve, profile `agent`). The orchestrator API then requires
`docker/dev/secrets/dev/orch_api_token` as a Bearer token.

Options are settings in `docker/dev/env/dev.env`; change one, then run `docker/dev/deploy.sh` again:

| Want | Set |
|------|-----|
| Demo Postgres source + target | `COMPOSE_PROFILES` contains `demo` (default) |
| MinIO datalake warehouse (Iceberg/Parquet landing) | add `lake` to `COMPOSE_PROFILES` |
| MCP gateway + Vector log shipping | add `agent` to `COMPOSE_PROFILES` (default) |
| AI vector sync | `VECTORSYNC_ENABLED=true` (`VECTORSYNC_DEMO`, `VECTORSYNC_DOCLING`) |
| ksqlDB + Kafbat | `CDC_OVERLAYS=ops` |
| OLake | `CDC_OVERLAYS=olake` (or `ops,olake`) |

Create a lake pipeline after the stack is up (`pattern=source_to_lake`, endpoint `http://cdc-lake:9000`, bucket `lake`). See [compendium Ch.12](docs/architecture/hyper-cdc-orchestrator-design.html#datalake).

## Day-to-day

```bash
./redeploy.sh                     # rebuild + recreate jdbc-admin, sshtunnel, orchestrator, UI
docker/dev/deploy.sh              # full build + ordered rollout
docker/dev/deploy.sh check        # secrets + compose config, no changes
docker/dev/deploy.sh logs -f cdc-orchestrator   # any other argument goes to docker compose
```

## Verify

```bash
curl -s http://127.0.0.1:9788/health
curl -s http://127.0.0.1:28083/ | head
TOKEN="$(cat docker/dev/secrets/dev/orch_api_token)"
curl -s -H "Authorization: Bearer $TOKEN" http://127.0.0.1:9788/cdc/capability

ORCH_BASE_URL=http://127.0.0.1:9788 ORCH_API_TOKEN="$TOKEN" ./scripts/soak-test.sh
```

## Wire WebUI

The compose stack wires `cdc-native-ui` for you (`ORCHESTRATOR_URL=http://cdc-orchestrator:9788`,
token from the `orch_api_token` secret). For a UI run outside compose:

```bash
ORCHESTRATOR_URL=http://127.0.0.1:9788
ORCHESTRATOR_TOKEN="$(cat docker/dev/secrets/dev/orch_api_token)"
```

Open CDC WebUI → **CDC** nav.

## Wire MCP (Cursor / agents, no WebUI)

Uses in-tree `mcp/`. Local prompting needs writes:

`docker/dev/env/dev.env` already sets `COMPOSE_PROFILES=agent,demo` and `ALLOW_WRITE_TOOLS=true`
(production: `false`).

Add to `~/.cursor/mcp.json` or project `.cursor/mcp.json`:

```json
{
  "mcpServers": {
    "hyper-cdc": {
      "url": "http://127.0.0.1:8410/mcp",
      "headers": {
        "Authorization": "Bearer change-me-mcp-cdc-token-min24chars"
      }
    }
  }
}
```

Use the value of `docker/dev/secrets/dev/mcp_bearer_token` (or a key from `mcp_client_keys`). Full guide: [compendium Ch.15](docs/architecture/hyper-cdc-orchestrator-design.html#mcp).

Then prompt: CDC status, captured tables, topic records, or “create a pipeline for schema bookings and start it.”


## Level 2: fork Kafbat for custom UX

Use your own Kafbat fork image for `cdc-admin`:

```bash
# docker/dev/env/dev.env (with CDC_OVERLAYS=ops)
CDC_ADMIN_IMAGE=ghcr.io/<your-org>/kafka-ui:ux-v1
```

Deploy / refresh, then check the running image:

```bash
docker/dev/deploy.sh
docker inspect -f '{{.Config.Image}}' cdc-admin
```

Full fork workflow: [compendium Ch.14](docs/architecture/hyper-cdc-orchestrator-design.html#webui)

## Production (single host)

Production is not deployed from this repository. Use the deployments repository
(`cdc-orchestrator/`): `env/production.env` for settings, `./secrets.sh` for the
`secrets/production/` files, then `./deploy.sh` (pull-only, digest-pinned Woodpecker images,
ordered rollout with health gates, rollback). It runs with `APP_MODE=Production`, which requires
the API token and rqlite persistence. See ADR 0023 and
[compendium Ch.18](docs/architecture/hyper-cdc-orchestrator-design.html#security).

## Demo source → target (optional)

Profile `demo` starts two Postgres `demo` databases (user/password `demo` / `demo`). Source loads `samples/demo-{3m,6m,1y,2y}.sql.gz` (default `3m`). Target is an empty `demo` database for CDC to fill.

| Role | In-compose hostname | Host (from laptop) |
|------|---------------------|--------------------|
| Source | `cdc-postgres-source:5432` / db `demo` | `127.0.0.1:25432` |
| Target | `cdc-postgres-target:5432` / db `demo` | `127.0.0.1:25433` |

Pick a dump size in `docker/dev/env/dev.env` **before the first start** (init runs only on an empty volume):

```bash
CDC_DEMO_DUMP_SIZE=3m   # or 6m, 1y, 2y
```

To reload the **source** dump after a previous demo volume:

```bash
docker/dev/deploy.sh rm -sf cdc-postgres-source
docker volume rm cdc-stack_cdc-postgres-data
docker/dev/deploy.sh up -d cdc-postgres-source
```

Source connector:

```bash
curl -s -X POST http://127.0.0.1:28083/connectors \
  -H 'Content-Type: application/json' \
  -d '{
    "name": "demo-bookings",
    "config": {
      "connector.class": "io.debezium.connector.postgresql.PostgresConnector",
      "database.hostname": "cdc-postgres-source",
      "database.port": "5432",
      "database.user": "demo",
      "database.password": "demo",
      "database.dbname": "demo",
      "topic.prefix": "demo",
      "schema.include.list": "bookings",
      "plugin.name": "pgoutput",
      "publication.name": "dbz_publication",
      "slot.name": "debezium_demo"
    }
  }'
```

JDBC sink (writes `demo.bookings.*` into the target):

```bash
curl -s -X POST http://127.0.0.1:28083/connectors \
  -H 'Content-Type: application/json' \
  -d '{
    "name": "demo-bookings-sink",
    "config": {
      "connector.class": "io.debezium.connector.jdbc.JdbcSinkConnector",
      "tasks.max": "1",
      "topics.regex": "demo\\.bookings\\..*",
      "connection.url": "jdbc:postgresql://cdc-postgres-target:5432/demo?currentSchema=bookings",
      "connection.username": "demo",
      "connection.password": "demo",
      "insert.mode": "upsert",
      "delete.enabled": "true",
      "primary.key.mode": "record_key",
      "schema.evolution": "basic"
    }
  }'
```

Or use the native UI wizard / orchestrator connector templates (`postgres-source`, `jdbc-sink`).

## Stop / reset

```bash
docker/dev/deploy.sh down          # remove every container; volumes stay
# wipe volumes too (destroys Kafka/Redis/rqlite/Postgres data)
docker/dev/deploy.sh down -v
```

## Troubleshooting

| Symptom | Check |
|---------|--------|
| Orchestrator unhealthy | `docker/dev/deploy.sh logs cdc-orchestrator` |
| Connect 502 from API | `docker/dev/deploy.sh logs cdc-connect`; wait for health |
| Engine status empty | Confirm project name `cdc-stack` and container names |
| 401 from the API | Send `Authorization: Bearer $(cat docker/dev/secrets/dev/orch_api_token)` |
| Container exits at start | `docker/dev/deploy.sh check` — a missing secret file stops compose |
| MCP build fails | Confirm `mcp/` is present, or drop `agent` from `COMPOSE_PROFILES` |
