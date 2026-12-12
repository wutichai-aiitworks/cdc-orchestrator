# hyper-cdc-orchestrator

Unified Rust CDC control plane for the Debezium/Kafka Connect stack. Powers `hyper-dataservice-webui` (`/cdc/*`) and the in-tree MCP gateway (`mcp/`).

## Is it ready to use?

**Yes for single-host Docker** (dev immediately; production after `APP_MODE=Production` + soak test; `APP_MODE=Maintenance|Enhanced` marks other releases with a corner ribbon).

Not for multi-tenant or multi-node HA.

## Complete install (Docker Compose)

One command starts Redpanda, Debezium Connect, Kafbat, Redis, and the orchestrator:

```bash
./install.sh          # creates docker/dev/secrets/dev/*, then builds and starts the dev stack
# settings: docker/dev/env/dev.env (profiles agent/demo/lake, vector sync, overlays ops/olake)
```

**[`docker/`](docker)** is local development only: `docker/dev/` holds the stack in the
production shape (env file + Compose secrets + the same rollout) with images built from source.
Production is deployed from the deployments repository (pull-only Woodpecker images; ADR 0023).
For ad-hoc compose commands use `docker/dev/deploy.sh <args>` (e.g. `ps`, `logs -f cdc-orchestrator`).

Full guide: **[INSTALL.md](INSTALL.md)**  
Production hardening: **[compendium Ch.18](docs/architecture/hyper-cdc-orchestrator-design.html#security)**

| Endpoint | URL |
|----------|-----|
| Orchestrator health | http://127.0.0.1:9788/health |
| Connect REST | http://127.0.0.1:28083/ |
| Kafbat UI *(`CDC_OVERLAYS=ops`)* | http://127.0.0.1:28080 |
| Native Level-3 UI | http://127.0.0.1:4320 |
| Demo Postgres source *(profile `demo`)* | `127.0.0.1:25432` (`cdc-postgres-source:5432`) |
| Demo Postgres target *(profile `demo`)* | `127.0.0.1:25433` (`cdc-postgres-target:5432`) |
| Capability | http://127.0.0.1:9788/cdc/capability |
| MCP gateway *(profile `agent`)* | http://127.0.0.1:8410/mcp |

### Level 2: Forked Kafbat UX

`cdc-admin` can run your own Kafbat fork image without compose edits:

```bash
# docker/dev/env/dev.env (Kafbat runs with CDC_OVERLAYS=ops)
CDC_ADMIN_IMAGE=ghcr.io/<your-org>/kafka-ui:ux-v1
```

Then redeploy:

```bash
docker/dev/deploy.sh
```

Detailed workflow: [compendium Ch.14](docs/architecture/hyper-cdc-orchestrator-design.html#webui)

## Scope

- Engine lifecycle: `up`, `down`, `restart` (Docker API)
- Kafka Connect connector CRUD + task restart
- CDC **profiles** (including drafts) persisted in rqlite, with Connect reconcile
- Kafka topics / consumer groups / lag (Redpanda `rpk`)
- Docker log snapshot + SSE, Connect loggers
- Alert rules (rqlite), in-memory history, WebSocket fan-out, webhooks
- Prometheus `/cdc/metrics`
- Kafka-native Transform → Filter → Enrich pipeline runtime with batched gRPC functions,
  DataService mapper enrichment, bounded retries, DLQ, and replay by consumer group

## API

- Canonical OpenAPI: [`docs/openapi.yaml`](docs/openapi.yaml)
- Bundled OpenAPI JSON: [`docs/openapi.json`](docs/openapi.json)
- Native Scalar reference: `http://127.0.0.1:4320/api-docs` when the `native-ui` profile is enabled
- Prefer **`/cdc/*`** for all new clients

## Level 3 Native WebUI

- **Design compendium — every document in one file, with diagrams:**
  [`docs/architecture/hyper-cdc-orchestrator-design.html`](docs/architecture/hyper-cdc-orchestrator-design.html)
- Native CDC UI (`cdc-native-ui` service): [`cdc-native-ui/`](cdc-native-ui)
- Legacy/shared Nuxt workspace: [`kafbat-webui/`](kafbat-webui)
- Milestone plan, cutover checklist, and Level-2 Kafbat fork workflow:
  compendium [Ch.14](docs/architecture/hyper-cdc-orchestrator-design.html#webui)
- Production readiness assessment: compendium [Ch.21](docs/architecture/hyper-cdc-orchestrator-design.html#readiness)
- Native UI architecture and operational flows: compendium
  [Ch.3](docs/architecture/hyper-cdc-orchestrator-design.html#context) and
  [Ch.9](docs/architecture/hyper-cdc-orchestrator-design.html#observability)
- API contracts and request/response examples: compendium
  [Ch.13](docs/architecture/hyper-cdc-orchestrator-design.html#http-api)
- Kafka-native function runtime and six-phase acceptance plan: compendium
  [Ch.10](docs/architecture/hyper-cdc-orchestrator-design.html#function-runtime)
- Function authoring, testing, FaaS packaging, and release methodology: compendium
  [Ch.11](docs/architecture/hyper-cdc-orchestrator-design.html#function-methodology)
- CI: `.woodpecker/main-ci.yml` is the only workflow — rust + webui checks, then
  Sonar and multi-arch publish of the four images on push / `v*` tag

## Kafka-native function runtime

The processor is a separate data-plane binary; the orchestrator remains the control plane.

```bash
# Remote Transform / Filter / Enrich FaaS
cargo run --example sample_function

# All-gRPC Transform → Filter → Enrich sample
export CDC_BOOTSTRAP_SERVERS=127.0.0.1:19092
cargo run --bin cdc-processor -- examples/customer-pipeline-faas.json

# Processor: raw Kafka topic → stages → trusted topic / DLQ
export CDC_BOOTSTRAP_SERVERS=127.0.0.1:9092
export DATA_SERVICE_API_KEY='replace-me'
cargo run --bin cdc-processor -- examples/customer-pipeline.json
```

- Protobuf contract: [`proto/cdc_function.proto`](proto/cdc_function.proto)
- Pipeline sample: [`examples/customer-pipeline.json`](examples/customer-pipeline.json)
- Standalone FaaS image: [`examples/Dockerfile.sample-function`](examples/Dockerfile.sample-function)
- FaaS Compose demo: [`examples/docker-compose.faas.yml`](examples/docker-compose.faas.yml)
- DataService mapper sample:
  [`examples/customer-enrichment-mapper.json`](examples/customer-enrichment-mapper.json)
- Configuration API: `/cdc/processing-pipelines`
- Native WebUI stage editor: `/processing`

The current store for processing-pipeline definitions is in-memory. Persistent definitions,
supervised deployment/replay jobs, mTLS, autoscaling, and canary rollout are explicit production
acceptance work documented in the runtime guide.

## Testing

### Local pre-build (`testops.sh`)

Same checks as the Woodpecker `test` workflow.

```bash
./testops.sh
RUN_SMOKE=1 ./testops.sh
RUN_SMOKE=1 SMOKE_BASE_URL=http://127.0.0.1:9788 ./testops.sh
```

`./testops.sh` runs `cargo fmt --check`, `cargo test --locked`, and `cargo clippy -D warnings` for the root crate and `mcp/`. `RUN_SMOKE=1` needs the orchestrator up and checks `GET /health`.

### Local SonarQube (`sonar.sh`)

```bash
export SONAR_LOCAL_TOKEN=squ_...
./sonar.sh
ALL_ISSUES=1 ./sonar.sh
```

Starts the shared local server on port 9900 when needed (`scripts/sonar-local-up.sh`) and analyses as `hyper-cdc-orchestrator-local`, so the CI project is left alone. CI scans `hyper-cdc-orchestrator` on push.

The scan covers the Rust crates and the Nuxt UI (`cdc-native-ui`). Before scanning, `sonar.sh` runs the UI
unit tests with coverage (`npm run test:unit:coverage` → `coverage/lcov.info`) and `nuxt prepare`, because
the UI tsconfig extends `.nuxt/tsconfig.json`. UI coverage is measured on `cdc-native-ui/utils/**`; pages,
components, composables and the Nitro server are excluded from coverage. They are checked by typecheck,
build and the UI walk instead.

**New-code baseline.** Sonar runs with SCM off (`sonar.scm.disabled=true`), so it cannot date lines.
When a directory joins `sonar.sources`, all of its existing issues count as new and the gate fails.
After the first scan that includes it, pin the baseline, then rescan:

```bash
SONAR_HOST_URL=http://localhost:9900 scripts/sonar-baseline.sh hyper-cdc-orchestrator-local
```

The CI project needs the same step once, with a token that has Administer on that project:
`SONAR_HOST_URL=<ci-sonar> SONAR_TOKEN=... scripts/sonar-baseline.sh hyper-cdc-orchestrator`.

**Recorded UI debt (2026-12-12, 622 issues, 0 vulnerabilities).** The main rules are:
- `Web:S6853` (162): label not associated with its control;
- `typescript:S3358` (128): nested ternary;
- S4624 (42): nested template literal;
- `Web:S6819` (39): use a native element instead of a role;
- S3776 (29): cognitive complexity;
- S1128 (22): unused import.

Fix them as you touch a file. `// NOSONAR(<rule>): <reason>` is used only for intended in-network
defaults or example values, such as `http://cdc-lake:9000`.

## Soak test

```bash
export ORCH_BASE_URL=http://127.0.0.1:9788
export ORCH_API_TOKEN='your-token'   # if set
./scripts/soak-test.sh
```

## Docker Compose test (recommended)

Compose reads **`docker/dev/env/dev.env`** and the secrets in `docker/dev/secrets/dev/`, not
`.env_local`. The root `.env_local` is cargo-only — `./start.sh` layers it on top of both.

Stop any local `./start.sh` first (it previously bound 4320), then:

```bash
./install.sh
```

Equivalent:

```bash
docker/dev/deploy.sh
```

Your Kafka/Connect stack is already on the compose host ports, so this mainly builds and starts `hyper-cdc-orchestrator` and `cdc-native-ui`.

| Endpoint | URL |
|----------|-----|
| Orchestrator | http://127.0.0.1:9788/health |
| Native UI (cdc-native-ui) | http://127.0.0.1:4320 |
| Connect REST | http://127.0.0.1:28083 |
| Kafbat UI *(`CDC_OVERLAYS=ops`)* | http://127.0.0.1:28080 |
| Kafka (Redpanda) | 127.0.0.1:19092 |
| MCP gateway *(profile `agent`)* | http://127.0.0.1:8410/mcp |

```bash
docker/dev/deploy.sh logs -f cdc-orchestrator cdc-native-ui
docker/dev/deploy.sh down     # stop; add -v to wipe volumes
```

## Local cargo + kafbat-webui (optional)

Use this only when iterating on Rust/Nuxt without rebuilding images. Do not run cargo `start.sh` while Compose native UI is on **4320**. Connect stays on **28083**.

`.env_local` files are per developer and gitignored. Create them from the examples and fill in the blank secrets:

```bash
cp .env.example .env_local                              # root (cargo orchestrator)
cp mcp/.env.example mcp/.env_local                      # mcp/ (same MCP_BEARER_TOKEN as the root)
cp cdc-native-ui/.env.example cdc-native-ui/.env_local  # native UI
```

```bash
./start.sh --build .env_local
cd cdc-native-ui && ./start.sh --build .env_local
```

## Guardrails

- Compose project name must be `cdc-stack`
- Managed containers: `cdc-message`, `cdc-admin`, `cdc-connect`, `cdc-redis`, `cdc-vector`
- Mutating routes emit audit logs with `audit_id`
- Profile GET responses redact secrets (`***`)
