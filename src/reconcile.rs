//! Compile CDC profiles into Debezium Kafka Connect connector configs and reconcile lifecycle.

use std::collections::HashMap;

use reqwest::Method;
use serde_json::{json, Value};
use uuid::Uuid;

use crate::error::AppError;
use crate::models::{
    CdcProfile, HistoryItem, ProfilePattern, ProfileStatus, SchemaSelectionMode, SinkErrorPolicy,
    StreamPlatform, TableSelectionMode,
};
use crate::AppState;
use chrono::Utc;
use tracing::info;

pub fn connector_name_for(profile: &CdcProfile) -> String {
    if let Some(ref n) = profile.connector_name {
        if !n.trim().is_empty() {
            return n.clone();
        }
    }
    format!("cdc-{}", slug(&profile.name))
}

pub fn sink_connector_name_for(profile: &CdcProfile) -> String {
    if let Some(ref n) = profile.sink_connector_name {
        if !n.trim().is_empty() {
            return n.clone();
        }
    }
    format!("{}-sink", connector_name_for(profile))
}

/// Connectors left behind by earlier trigger experiments. They are not created
/// by current reconcile, so start/stop must delete them or a failed leftover
/// task keeps showing up next to the live pipeline.
pub fn leftover_connector_names(profile: &CdcProfile) -> Vec<String> {
    let base = connector_name_for(profile);
    vec![
        format!("{base}-changelog-src"),
        format!("{base}-initial-load"),
        format!("{base}-join-src"),
        format!("{base}-join-sink"),
    ]
}

pub(crate) fn slug(value: &str) -> String {
    value
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect::<String>()
        .trim_matches('-')
        .to_string()
}

pub(crate) fn topic_prefix_for(profile: &CdcProfile) -> String {
    profile
        .name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect::<String>()
        .to_ascii_lowercase()
}

/// Logical replication slot a Postgres source connector uses (`connection.slot` wins).
pub(crate) fn postgres_slot_name(profile: &CdcProfile) -> String {
    profile
        .source
        .connection
        .get("slot")
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("cdc_{}", topic_prefix_for(profile).replace('-', "_")))
}

pub(crate) fn apply_avro_converters(cfg: &mut HashMap<String, String>, schema_registry_url: &str) {
    let registry = schema_registry_url.trim();
    cfg.insert(
        "key.converter".into(),
        "io.confluent.connect.avro.AvroConverter".into(),
    );
    cfg.insert(
        "value.converter".into(),
        "io.confluent.connect.avro.AvroConverter".into(),
    );
    cfg.insert("key.converter.schema.registry.url".into(), registry.into());
    cfg.insert(
        "value.converter.schema.registry.url".into(),
        registry.into(),
    );
    cfg.insert("key.converter.auto.register.schemas".into(), "true".into());
    cfg.insert(
        "value.converter.auto.register.schemas".into(),
        "true".into(),
    );
    cfg.insert(
        "key.converter.enhanced.avro.schema.support".into(),
        "true".into(),
    );
    cfg.insert(
        "value.converter.enhanced.avro.schema.support".into(),
        "true".into(),
    );
}

pub(crate) fn apply_topic_creation_defaults(cfg: &mut HashMap<String, String>) {
    cfg.insert(
        "topic.creation.default.replication.factor".into(),
        "1".into(),
    );
    cfg.insert("topic.creation.default.partitions".into(), "1".into());
    cfg.insert(
        "topic.creation.default.cleanup.policy".into(),
        "delete".into(),
    );
    cfg.insert(
        "topic.creation.default.retention.ms".into(),
        "604800000".into(),
    );
    cfg.insert(
        "topic.creation.default.segment.bytes".into(),
        "134217728".into(),
    );
}

pub(crate) fn apply_sink_error_policy(cfg: &mut HashMap<String, String>, profile: &CdcProfile) {
    let use_dlq = profile.effective_sink_error_policy() == SinkErrorPolicy::Dlq;
    if !use_dlq {
        return;
    }

    cfg.insert("errors.tolerance".into(), "all".into());
    cfg.insert(
        "errors.deadletterqueue.topic.name".into(),
        format!("{}-dlq", sink_connector_name_for(profile)),
    );
    cfg.insert(
        "errors.deadletterqueue.topic.replication.factor".into(),
        "1".into(),
    );
    cfg.insert(
        "errors.deadletterqueue.context.headers.enable".into(),
        "true".into(),
    );
    cfg.insert("errors.retry.timeout".into(), "60000".into());
    cfg.insert("errors.retry.delay.max.ms".into(), "5000".into());
}

fn schema_registry_url(state: &AppState) -> String {
    state
        .config
        .schema_registry_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("http://cdc-message:8081")
        .to_string()
}

pub fn build_debezium_config(
    profile: &CdcProfile,
    schema_registry_url: &str,
) -> Result<HashMap<String, String>, AppError> {
    let src = &profile.source;
    let db_type = src.source_type.trim().to_ascii_lowercase();
    let host = req(&src.connection, "host")?;
    let port = req(&src.connection, "port")?;
    let database = req(&src.connection, "database")?;
    let username = req(&src.connection, "username")?;
    let password = req(&src.connection, "password")?;
    let server_name = topic_prefix_for(profile);

    let mut cfg = HashMap::new();
    let connector_class = match db_type.as_str() {
        "postgres" | "postgresql" => "io.debezium.connector.postgresql.PostgresConnector",
        "mysql" | "mariadb" => "io.debezium.connector.mysql.MySqlConnector",
        "sqlserver" => "io.debezium.connector.sqlserver.SqlServerConnector",
        "oracle" => "io.debezium.connector.oracle.OracleConnector",
        other => {
            return Err(AppError::BadRequest(format!(
                "unsupported source_type for Debezium: {other}"
            )));
        }
    };
    cfg.insert("connector.class".into(), connector_class.into());
    cfg.insert("tasks.max".into(), "1".into());
    cfg.insert("database.hostname".into(), host.into());
    cfg.insert("database.port".into(), port.into());
    cfg.insert("database.user".into(), username.into());
    cfg.insert("database.password".into(), password.into());
    cfg.insert("topic.prefix".into(), server_name.clone());
    cfg.insert(
        "snapshot.mode".into(),
        crate::start_position::snapshot_mode(src).into(),
    );
    if let Some(marker) = crate::start_position::marker(&src.start_position) {
        cfg.insert(crate::start_position::MARKER_KEY.into(), marker);
    }

    apply_debezium_dialect(&mut cfg, profile, &db_type, database, &server_name);
    apply_debezium_transforms(&mut cfg, profile);

    if profile.pattern == ProfilePattern::SourceToStream {
        let _platform = profile.stream_platform.unwrap_or(StreamPlatform::Redpanda);
        let _ = _platform;
    }

    apply_topic_creation_defaults(&mut cfg);
    apply_avro_converters(&mut cfg, schema_registry_url);
    Ok(cfg)
}

fn apply_debezium_dialect(
    cfg: &mut HashMap<String, String>,
    profile: &CdcProfile,
    db_type: &str,
    database: &str,
    server_name: &str,
) {
    match db_type {
        "postgres" | "postgresql" => apply_postgres_debezium(cfg, profile, database, server_name),
        "mysql" | "mariadb" => {
            cfg.insert("database.include.list".into(), database.into());
            insert_table_include(cfg, profile);
            cfg.insert(
                "database.server.id".into(),
                format!("{}", (Uuid::new_v4().as_u128() % 1_000_000) + 1),
            );
        }
        "sqlserver" => {
            cfg.insert("database.names".into(), database.into());
            insert_table_include(cfg, profile);
        }
        "oracle" => {
            cfg.insert("database.dbname".into(), database.into());
            insert_table_include(cfg, profile);
        }
        _ => {}
    }
}

fn apply_postgres_debezium(
    cfg: &mut HashMap<String, String>,
    profile: &CdcProfile,
    database: &str,
    server_name: &str,
) {
    let src = &profile.source;
    cfg.insert("database.dbname".into(), database.into());
    cfg.insert(
        "plugin.name".into(),
        src.connection
            .get("plugin")
            .cloned()
            .unwrap_or_else(|| "pgoutput".into()),
    );
    cfg.insert(
        "publication.name".into(),
        src.connection
            .get("publication")
            .cloned()
            .unwrap_or_else(|| "dbz_publication".into()),
    );
    let _ = server_name;
    cfg.insert("slot.name".into(), postgres_slot_name(profile));
    cfg.insert("publication.autocreate.mode".into(), "disabled".into());
    if src.schema_mode == SchemaSelectionMode::SpecificSchemas && !src.schemas.is_empty() {
        cfg.insert("schema.include.list".into(), src.schemas.join(","));
    }
    insert_table_include(cfg, profile);
    include_heartbeat(cfg, profile);
    // Explicit overrides only; `reconcile_start` re-applies with catalog-derived keys.
    let _ = apply_message_key_columns(cfg, profile, &HashMap::new());
}

/// Set Debezium `message.key.columns` for source tables without a PRIMARY KEY.
///
/// Without it Debezium emits a null record key and the `record_key` JDBC sink
/// fails the whole task ("primary key mode 'record_key' cannot have null schema").
/// `source.connection.message_key_columns` (Debezium syntax,
/// `schema.table:c1,c2;...`) wins per table; other keyless tables get the key
/// derived from the catalog. A Source→Target pipeline with a keyless table and
/// no derivable key is refused up front instead of crashing the sink later.
pub(crate) fn apply_message_key_columns(
    cfg: &mut HashMap<String, String>,
    profile: &CdcProfile,
    keyless: &HashMap<(String, String), crate::connector_catalog::KeylessTable>,
) -> Result<(), AppError> {
    let (mut entries, overridden) = message_key_overrides(profile);
    let mut missing = Vec::new();
    for ((schema, table), facts) in keyless_candidates(profile, keyless) {
        let qualified = format!("{schema}.{table}");
        if overridden.contains(&qualified.to_ascii_lowercase()) {
            continue;
        }
        let key = facts.derived_key();
        if key.is_empty() {
            missing.push(qualified);
        } else {
            entries.push(format!(
                "{}\\.{}:{}",
                regex_escape(schema),
                regex_escape(table),
                key.join(",")
            ));
        }
    }

    if !missing.is_empty() && profile.pattern == ProfilePattern::SourceToTarget {
        return Err(AppError::BadRequest(format!(
            "source table(s) without a primary key or usable unique key: {}. \
             Add a PRIMARY KEY on the source, or set source connection \
             `message_key_columns` (e.g. `schema.table:col1,col2`).",
            missing.join(", ")
        )));
    }
    if entries.is_empty() {
        cfg.remove("message.key.columns");
    } else {
        cfg.insert("message.key.columns".into(), entries.join(";"));
    }
    Ok(())
}

/// Entries from `source.connection.message_key_columns`, and the tables they cover
/// (lowercase `schema.table`).
fn message_key_overrides(profile: &CdcProfile) -> (Vec<String>, Vec<String>) {
    let mut entries = Vec::new();
    let mut overridden = Vec::new();
    let raw = profile.source.connection.get("message_key_columns");
    for entry in raw
        .into_iter()
        .flat_map(|r| r.split(';'))
        .map(str::trim)
        .filter(|e| !e.is_empty())
    {
        if let Some((table, _)) = entry.split_once(':') {
            overridden.push(table.trim().replace("\\.", ".").to_ascii_lowercase());
        }
        entries.push(entry.to_string());
    }
    (entries, overridden)
}

/// Keyless tables this profile captures, sorted by (schema, table).
fn keyless_candidates<'a>(
    profile: &CdcProfile,
    keyless: &'a HashMap<(String, String), crate::connector_catalog::KeylessTable>,
) -> Vec<(
    &'a (String, String),
    &'a crate::connector_catalog::KeylessTable,
)> {
    let src = &profile.source;
    let lower =
        |v: &[String]| -> Vec<String> { v.iter().map(|t| t.trim().to_ascii_lowercase()).collect() };
    let include = lower(&source_table_include_list(profile));
    let schemas = if src.schema_mode == SchemaSelectionMode::SpecificSchemas {
        lower(&src.schemas)
    } else {
        Vec::new()
    };
    let mut candidates: Vec<_> = keyless
        .iter()
        .filter(|((schema, table), _)| {
            if !include.is_empty() {
                include.contains(&format!("{schema}.{table}").to_ascii_lowercase())
            } else {
                schemas.is_empty() || schemas.contains(&schema.to_ascii_lowercase())
            }
        })
        .collect();
    candidates.sort_by(|a, b| a.0.cmp(b.0));
    candidates
}

/// The latency probe's heartbeat table (ADR 0016) is captured like any other table: add it to
/// explicit schema / table include lists. Without include lists everything is captured.
fn include_heartbeat(cfg: &mut HashMap<String, String>, profile: &CdcProfile) {
    if !heartbeat_on(profile) {
        return;
    }
    for (key, item) in [
        ("schema.include.list", crate::latency::probe::SCHEMA),
        ("table.include.list", crate::latency::probe::QUALIFIED),
    ] {
        if let Some(list) = cfg.get_mut(key) {
            if !list.split(',').any(|v| v.trim() == item) {
                list.push(',');
                list.push_str(item);
            }
        }
    }
}

pub(crate) fn heartbeat_on(profile: &CdcProfile) -> bool {
    profile.latency_probe.enabled && crate::latency::probe::unsupported_reason(profile).is_none()
}

fn insert_table_include(cfg: &mut HashMap<String, String>, profile: &CdcProfile) {
    let tables = source_table_include_list(profile);
    if !tables.is_empty() {
        cfg.insert("table.include.list".into(), tables.join(","));
    }
}

fn apply_debezium_transforms(cfg: &mut HashMap<String, String>, profile: &CdcProfile) {
    let enabled: Vec<_> = profile
        .flow
        .transforms
        .iter()
        .filter(|t| t.enabled)
        .collect();
    if enabled.is_empty() {
        return;
    }
    let names: Vec<String> = enabled.iter().map(|t| sanitize_smt_name(&t.name)).collect();
    cfg.insert("transforms".into(), names.join(","));
    for t in enabled {
        let alias = sanitize_smt_name(&t.name);
        cfg.insert(format!("transforms.{alias}.type"), smt_class_for(&t.name));
        for (k, v) in &t.config {
            cfg.insert(format!("transforms.{alias}.{k}"), v.clone());
        }
    }
}

fn resync_history_detail(snapshot: Option<&[(String, i64)]>, cleared: &[String]) -> String {
    match snapshot {
        Some(copied) => {
            let snap = crate::postgres_trigger_cdc::snapshot_history_detail(copied);
            if cleared.is_empty() {
                snap
            } else {
                format!(
                    "Cleared {} target table(s) ({}); {snap}",
                    cleared.len(),
                    cleared.join(", ")
                )
            }
        }
        None if cleared.is_empty() => {
            "Source offsets reset; pipeline replaying from the start".to_string()
        }
        None => format!(
            "Cleared {} target table(s) and reset source offsets: {}",
            cleared.len(),
            cleared.join(", ")
        ),
    }
}

pub fn build_jdbc_sink_config(
    profile: &CdcProfile,
    schema_registry_url: &str,
) -> Result<HashMap<String, String>, AppError> {
    let target = profile.target.as_ref().ok_or_else(|| {
        AppError::BadRequest("target is required for source_to_target sink".into())
    })?;
    let host = req(&target.connection, "host")?;
    let port = req(&target.connection, "port")?;
    let database = req(&target.connection, "database")?;
    let username = req(&target.connection, "username")?;
    let password = req(&target.connection, "password")?;
    let db_type = target.target_type.trim().to_ascii_lowercase();
    let prefix = topic_prefix_for(profile);

    let jdbc_url = match db_type.as_str() {
        "postgres" | "postgresql" => {
            let schema = jdbc_target_schema(profile);
            format!("jdbc:postgresql://{host}:{port}/{database}?currentSchema={schema}")
        }
        "mysql" | "mariadb" => format!("jdbc:mysql://{host}:{port}/{database}"),
        "sqlserver" => format!("jdbc:sqlserver://{host}:{port};databaseName={database}"),
        "oracle" => format!("jdbc:oracle:thin:@//{host}:{port}/{database}"),
        other => {
            return Err(AppError::BadRequest(format!(
                "unsupported target_type for JDBC sink: {other}"
            )));
        }
    };

    let mut cfg = HashMap::new();
    cfg.insert(
        "connector.class".into(),
        "io.debezium.connector.jdbc.JdbcSinkConnector".into(),
    );
    cfg.insert("tasks.max".into(), "1".into());
    let mut capture_tables = source_table_include_list(profile);
    if !capture_tables.is_empty() && heartbeat_on(profile) {
        capture_tables.push(crate::latency::probe::QUALIFIED.to_string());
    }
    let topics_regex = if !capture_tables.is_empty() {
        let parts: Vec<String> = capture_tables.iter().map(|t| regex_escape(t)).collect();
        format!("{prefix}\\.({})", parts.join("|"))
    } else {
        // `routes` in the demo dump has no PK; record_key sink cannot consume it.
        format!("{prefix}\\.(?!.*\\.routes$).*")
    };
    cfg.insert("topics.regex".into(), topics_regex);
    cfg.insert("connection.url".into(), jdbc_url);
    cfg.insert("connection.username".into(), username.into());
    cfg.insert("connection.password".into(), password.into());
    cfg.insert("insert.mode".into(), "upsert".into());
    cfg.insert("delete.enabled".into(), "true".into());
    cfg.insert("primary.key.mode".into(), "record_key".into());
    cfg.insert("schema.evolution".into(), "basic".into());
    cfg.insert("quote.identifiers".into(), "true".into());
    cfg.insert(
        "table.name.format".into(),
        sink_table_name_format(&db_type, jdbc_target_schema(profile))?,
    );
    // Native Postgres `point` is mapped to PostGIS ST_GeomFromWKB; skip it so
    // auto-create works on stock postgres:17 (no PostGIS on arm64).
    cfg.insert("field.exclude.list".into(), "coordinates".into());
    apply_sink_mapping_transforms(&mut cfg, profile);
    apply_sink_error_policy(&mut cfg, profile);
    apply_avro_converters(&mut cfg, schema_registry_url);
    Ok(cfg)
}

fn sanitize_smt_name(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect()
}

pub(crate) fn source_table_include_list(profile: &CdcProfile) -> Vec<String> {
    if !profile.source.tables.is_empty()
        || profile.source.table_mode == TableSelectionMode::SpecificTables
    {
        if !profile.source.tables.is_empty() {
            return profile.source.tables.clone();
        }
        return profile
            .flow
            .mappings
            .iter()
            .map(|m| m.source_qualified())
            .filter(|t| !t.is_empty())
            .collect();
    }
    Vec::new()
}

/// `table.name.format` for a Debezium JDBC sink writing into `schema` (B-01).
///
/// On Postgres the table is always schema-qualified. Debezium 2.7 parses a one-part
/// name as `TableId(null, null, table)` and looks it up through JDBC metadata with no
/// schema filter, so `currentSchema` alone did not stop it from upserting into a
/// same-named table in another schema (and it never created the mapped one). A
/// two-part name parses as `(schema, table)` because Postgres supports schemas.
/// `currentSchema` stays on the URL: `connector_meta` reads the target schema from it.
///
/// Other targets keep `${topic}`; their schema/catalog semantics differ (MySQL's
/// "schema" is the database) and B-01 was reproduced on Postgres only.
pub(crate) fn sink_table_name_format(db_type: &str, schema: &str) -> Result<String, AppError> {
    match db_type {
        "postgres" | "postgresql" => {
            let schema = schema.trim();
            // Debezium splits the format on '.', and a quoted part would be re-quoted.
            if schema.is_empty() || schema.contains('.') || schema.contains('"') {
                return Err(AppError::BadRequest(format!(
                    "target schema '{schema}' cannot be used by the JDBC sink: \
                     it must be non-empty and contain no '.' or '\"'"
                )));
            }
            Ok(format!("{schema}.${{topic}}"))
        }
        _ => Ok("${topic}".into()),
    }
}

/// Create the sink's Postgres target schema if it is missing (B-01).
///
/// With a schema-qualified `table.name.format`, Debezium's auto-create runs
/// `CREATE TABLE "schema"."table"` and fails when the schema does not exist. Existence
/// is checked first, so a login without `CREATE` on the database works whenever the
/// schema is already there. Trigger capture is skipped: its sink writes the
/// `hyper_cdc` inbox, which `install_target_apply` creates.
pub(crate) async fn ensure_target_schema(profile: &CdcProfile) -> Result<(), AppError> {
    if profile.pattern != ProfilePattern::SourceToTarget
        || profile.source.capture_mode == crate::models::CaptureMode::Trigger
    {
        return Ok(());
    }
    let Some(target) = profile.target.as_ref() else {
        return Ok(());
    };
    if !matches!(
        target.target_type.trim().to_ascii_lowercase().as_str(),
        "postgres" | "postgresql"
    ) {
        return Ok(());
    }
    let schema = jdbc_target_schema(profile).to_string();
    let insight = crate::connector_catalog::insight_from_connection("postgres", &target.connection);
    let client = crate::connector_catalog::postgres_client(&insight).await?;
    let exists = client
        .query_opt("SELECT 1 FROM pg_namespace WHERE nspname = $1", &[&schema])
        .await
        .map_err(|e| {
            AppError::BadRequest(format!(
                "could not check target schema \"{schema}\": {}",
                crate::connector_catalog::postgres_ddl_detail(&e)
            ))
        })?
        .is_some();
    if exists {
        return Ok(());
    }
    client
        .batch_execute(&format!(
            "CREATE SCHEMA IF NOT EXISTS {}",
            quote_pg_ident(&schema)
        ))
        .await
        .map_err(|e| {
            AppError::BadRequest(format!(
                "target schema \"{schema}\" does not exist and could not be created: {}. \
                 Create it on the target, or grant CREATE on the database to the sink login.",
                crate::connector_catalog::postgres_ddl_detail(&e)
            ))
        })?;
    info!(profile = %profile.name, schema = %schema, "created missing target schema for sink");
    Ok(())
}

/// Postgres double-quoted identifier (embedded quotes doubled).
fn quote_pg_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

pub(crate) fn jdbc_target_schema(profile: &CdcProfile) -> &str {
    profile
        .flow
        .mappings
        .iter()
        .map(|m| m.target_schema.trim())
        .find(|s| !s.is_empty())
        .or_else(|| {
            profile
                .source
                .schemas
                .first()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("public")
}

fn regex_escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        if matches!(
            c,
            '.' | '+' | '*' | '?' | '^' | '$' | '(' | ')' | '[' | ']' | '{' | '}' | '|' | '\\'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn apply_sink_mapping_transforms(cfg: &mut HashMap<String, String>, profile: &CdcProfile) {
    apply_sink_transforms(cfg, profile, true);
}

/// `TopicNameMatches` pattern that selects one mapped table's capture topic.
///
/// The topic shape depends on the capture engine, the same split as
/// `profile_table_status::capture_topic`:
/// - Debezium (Logical / SyncOnce): `{prefix}.{schema}.{table}` → match schema + table;
/// - JDBC source (Trigger / Incremental, table mode or per-table query mode):
///   `{prefix}.{TABLE}` with no schema segment → match the table name alone.
///
/// Emitting the Debezium shape for a JDBC pipeline never matched, so the rename SMT
/// was skipped, the fallback `route` SMT produced the raw source name and the sink
/// auto-created a second table (e.g. `"PAT_CARMODEL"` beside the mapped
/// `pat_carmodel`). The JDBC form is case-insensitive because dialects differ in how
/// they case the table name in the topic.
pub(crate) fn sink_topic_predicate(
    profile: &CdcProfile,
    mapping: &crate::models::TableMapping,
) -> String {
    use crate::models::CaptureMode;
    let table = regex_escape(mapping.source_table.trim());
    let schema = mapping.source_schema.trim();
    match profile.source.capture_mode {
        CaptureMode::Logical | CaptureMode::SyncOnce if !schema.is_empty() => {
            format!(r".*{}\.{table}$", regex_escape(schema))
        }
        CaptureMode::Logical | CaptureMode::SyncOnce => format!(r".*\.{table}$"),
        CaptureMode::Trigger | CaptureMode::Incremental => format!(r"(?i).*\.{table}$"),
    }
}

/// SMT chain for the JDBC sink. Debezium envelopes need `unwrap`; JDBC source
/// records are already flat, so incremental capture passes `unwrap=false`.
pub(crate) fn apply_sink_transforms(
    cfg: &mut HashMap<String, String>,
    profile: &CdcProfile,
    unwrap: bool,
) {
    let remaps: Vec<_> = profile
        .flow
        .mappings
        .iter()
        .filter(|m| m.is_remap())
        .collect();

    let mut transform_names = Vec::new();
    if unwrap {
        transform_names.push("unwrap".to_string());
    }
    let mut predicate_names = Vec::new();

    for (i, mapping) in remaps.iter().enumerate() {
        let pred = format!("p{i}");
        let route = format!("map{i}");
        predicate_names.push(pred.clone());

        let pattern = sink_topic_predicate(profile, mapping);
        cfg.insert(
            format!("predicates.{pred}.type"),
            "org.apache.kafka.connect.transforms.predicates.TopicNameMatches".into(),
        );
        cfg.insert(format!("predicates.{pred}.pattern"), pattern);

        cfg.insert(
            format!("transforms.{route}.type"),
            "org.apache.kafka.connect.transforms.RegexRouter".into(),
        );
        cfg.insert(format!("transforms.{route}.regex"), ".*".into());
        cfg.insert(
            format!("transforms.{route}.replacement"),
            mapping.target_table.trim().into(),
        );
        cfg.insert(format!("transforms.{route}.predicate"), pred.clone());
        transform_names.push(route);

        if !mapping.columns.is_empty() {
            let rename = format!("cols{i}");
            let include: Vec<String> = mapping
                .columns
                .iter()
                .map(|c| c.source.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let renames: Vec<String> = mapping
                .columns
                .iter()
                .filter(|c| {
                    !c.source.trim().is_empty()
                        && !c.target.trim().is_empty()
                        && c.source.trim() != c.target.trim()
                })
                .map(|c| format!("{}:{}", c.source.trim(), c.target.trim()))
                .collect();
            cfg.insert(
                format!("transforms.{rename}.type"),
                "org.apache.kafka.connect.transforms.ReplaceField$Value".into(),
            );
            cfg.insert(format!("transforms.{rename}.include"), include.join(","));
            if !renames.is_empty() {
                cfg.insert(format!("transforms.{rename}.renames"), renames.join(","));
            }
            cfg.insert(format!("transforms.{rename}.predicate"), pred);
            transform_names.push(rename);
        }
    }

    transform_names.push("route".to_string());
    cfg.insert("transforms".into(), transform_names.join(","));
    if !predicate_names.is_empty() {
        cfg.insert("predicates".into(), predicate_names.join(","));
    }
    if unwrap {
        cfg.insert(
            "transforms.unwrap.type".into(),
            "io.debezium.transforms.ExtractNewRecordState".into(),
        );
        cfg.insert("transforms.unwrap.drop.tombstones".into(), "false".into());
        cfg.insert(
            "transforms.unwrap.delete.handling.mode".into(),
            "rewrite".into(),
        );
    }
    cfg.insert(
        "transforms.route.type".into(),
        "org.apache.kafka.connect.transforms.RegexRouter".into(),
    );
    cfg.insert("transforms.route.regex".into(), ".*\\.([^.]+)$".into());
    cfg.insert("transforms.route.replacement".into(), "$1".into());
}

fn smt_class_for(name: &str) -> String {
    let n = name.to_ascii_lowercase();
    if n.contains("mask") || n.contains("pii") {
        "org.apache.kafka.connect.transforms.ReplaceField$Value".into()
    } else if n.contains("route") {
        "org.apache.kafka.connect.transforms.RegexRouter".into()
    } else {
        "org.apache.kafka.connect.transforms.ExtractField$Value".into()
    }
}

fn req<'a>(m: &'a HashMap<String, String>, key: &str) -> Result<&'a str, AppError> {
    m.get(key)
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AppError::BadRequest(format!("missing connection field: {key}")))
}

pub async fn connect_request(
    state: &AppState,
    method: Method,
    path: &str,
    payload: Option<Value>,
) -> Result<Value, AppError> {
    let url = format!(
        "{}{}",
        state.config.connect_base_url.trim_end_matches('/'),
        path
    );
    let mut req = state.http.request(method, &url);
    if let Some(p) = payload {
        req = req.json(&p);
    }
    let res = req
        .send()
        .await
        .map_err(|e| AppError::Upstream(format!("connect request failed: {e}")))?;
    let status = res.status();
    let bytes = res
        .bytes()
        .await
        .map_err(|e| AppError::Upstream(format!("connect response read failed: {e}")))?;
    if !status.is_success() {
        return Err(AppError::Upstream(format!(
            "connect returned {status}: {}",
            String::from_utf8_lossy(&bytes)
        )));
    }
    if bytes.is_empty() {
        return Ok(json!({ "status": "ok" }));
    }
    serde_json::from_slice(&bytes)
        .map_err(|e| AppError::Upstream(format!("invalid connect json: {e}")))
}

async fn connector_exists(state: &AppState, name: &str) -> Result<bool, AppError> {
    let url = format!(
        "{}/connectors/{}",
        state.config.connect_base_url.trim_end_matches('/'),
        urlencoding::encode(name)
    );
    let res = state
        .http
        .get(&url)
        .send()
        .await
        .map_err(|e| AppError::Upstream(format!("connect probe failed: {e}")))?;
    Ok(res.status().is_success())
}

/// Create-or-update a connector with `PUT /connectors/{name}/config`.
///
/// Kafka Connect treats that PUT as an upsert (201 on create, 200 on update), so there is
/// no exists-probe followed by `POST /connectors` — a window in which a second Start saw
/// "no connector", posted too, and failed with 409 "Connector … already exists".
async fn upsert_connector(
    state: &AppState,
    name: &str,
    config: &HashMap<String, String>,
) -> Result<(), AppError> {
    connect_request(
        state,
        Method::PUT,
        &format!("/connectors/{}/config", urlencoding::encode(name)),
        Some(serde_json::to_value(config).unwrap()),
    )
    .await?;
    Ok(())
}

/// Pre-create the capture topics a Start is about to produce into.
///
/// Topics normally appear when the source writes its first record. Until then the
/// `topics.regex` sink has nothing to subscribe to and the Tables panel reports
/// "topic not found", which reads like a failure on a pipeline that started seconds
/// ago. Creating them up front (same settings as `topic.creation.default.*`) makes the
/// sink attach immediately and the panel show 0 messages instead. Best effort: the
/// connector's own topic creation still covers anything this misses.
async fn ensure_capture_topics(state: &AppState, profile: &CdcProfile) {
    for topic in crate::profile_table_status::capture_topics(profile) {
        if let Err(e) = crate::kafka_topics::ensure_topic(state, &topic).await {
            tracing::warn!(topic = %topic, error = %e, "could not pre-create capture topic");
        }
    }
}

async fn pause_connector(state: &AppState, name: &str) -> Result<(), AppError> {
    connect_request(
        state,
        Method::PUT,
        &format!("/connectors/{}/pause", urlencoding::encode(name)),
        None,
    )
    .await?;
    Ok(())
}

async fn resume_connector(state: &AppState, name: &str) -> Result<(), AppError> {
    connect_request(
        state,
        Method::PUT,
        &format!("/connectors/{}/resume", urlencoding::encode(name)),
        None,
    )
    .await?;
    Ok(())
}

/// Start must leave a connector RUNNING. A config PUT does not change Connect's target
/// state, so a connector paused by Stop stayed PAUSED after Start, and a FAILED task is
/// only retried when its config changes. Resume (no-op when running), then restart just
/// the failed tasks. Best effort: a rebalance can answer 409 right after a config PUT;
/// the table status then reports the connector instead of a silent "syncing".
async fn ensure_running(state: &AppState, name: &str) {
    if let Err(e) = resume_connector(state, name).await {
        tracing::warn!(connector = %name, error = %e, "resume after start failed");
    }
    let path = format!(
        "/connectors/{}/restart?includeTasks=true&onlyFailed=true",
        urlencoding::encode(name)
    );
    if let Err(e) = connect_request(state, Method::POST, &path, None).await {
        tracing::warn!(connector = %name, error = %e, "restart of failed tasks after start failed");
    }
}

/// Why the offsets stored for an existing source connector cannot carry over to `new`.
async fn existing_offsets_incompatible(
    state: &AppState,
    name: &str,
    new: &HashMap<String, String>,
) -> Option<String> {
    let path = format!("/connectors/{}/config", urlencoding::encode(name));
    let old: HashMap<String, String> = match connect_request(state, Method::GET, &path, None).await
    {
        Ok(v) => serde_json::from_value(v).ok()?,
        Err(_) => return None, // not created yet: nothing stored
    };
    offsets_incompatible_reason(&old, new)
}

/// Pure rule behind [`existing_offsets_incompatible`].
fn offsets_incompatible_reason(
    old: &HashMap<String, String>,
    new: &HashMap<String, String>,
) -> Option<String> {
    fn get<'a>(m: &'a HashMap<String, String>, k: &str) -> &'a str {
        m.get(k).map(String::as_str).unwrap_or("")
    }
    if get(old, "connector.class") != get(new, "connector.class") {
        return Some("capture connector type changed".into());
    }
    // A snapshot-only run stores "snapshot done" without ever streaming; a streaming
    // mode would resume after it and silently miss every change made since.
    if get(old, "snapshot.mode") == "initial_only" && get(new, "snapshot.mode") != "initial_only" {
        return Some("switched from Sync once to ongoing capture".into());
    }
    // Stored offsets belong to the old start position; keeping them would ignore the new one.
    let marker = crate::start_position::MARKER_KEY;
    if get(old, marker) != get(new, marker) {
        return Some("start position changed".into());
    }
    None
}

/// Create (or re-config) a STOPPED source connector, write its offset, then run it.
///
/// Kafka Connect only accepts `PATCH /offsets` on a STOPPED connector (KIP-875); a new
/// connector is created straight into STOPPED (KIP-980) so it never reads from the
/// wrong place first.
async fn start_connector_at(
    state: &AppState,
    name: &str,
    config: &HashMap<String, String>,
    offsets: &Value,
) -> Result<(), AppError> {
    if connector_exists(state, name).await? {
        halt_connector(state, name).await?;
        wait_for_stopped(state, name).await?;
        upsert_connector(state, name, config).await?;
    } else {
        connect_request(
            state,
            Method::POST,
            "/connectors",
            Some(json!({ "name": name, "config": config, "initial_state": "STOPPED" })),
        )
        .await?;
        wait_for_stopped(state, name).await?;
    }
    connect_request(
        state,
        Method::PATCH,
        &format!("/connectors/{}/offsets", urlencoding::encode(name)),
        Some(offsets.clone()),
    )
    .await?;
    resume_connector(state, name).await
}

/// Offset body that seeds `profile`'s source connector at `pos`.
fn seed_offsets(profile: &CdcProfile, pos: &crate::models::LogPosition) -> Result<Value, AppError> {
    let dialect = crate::start_position::Dialect::of(&profile.source.source_type)
        .ok_or_else(|| AppError::BadRequest("unsupported source for a start position".into()))?;
    let database = req(&profile.source.connection, "database")?;
    crate::start_position::offset_body(dialect, &topic_prefix_for(profile), database, pos)
}

async fn cleanup_leftover_connectors(state: &AppState, profile: &CdcProfile) {
    for leftover in leftover_connector_names(profile) {
        if let Err(err) = stop_connector(state, &leftover, true).await {
            tracing::warn!(connector = %leftover, error = %err, "failed to delete leftover connector");
        }
    }
}

/// Extra per-table source connectors (`{primary}-poll-*`) that currently exist in Connect.
///
/// Read from Connect rather than derived from the profile, so connectors left behind by a
/// table whose strategy changed are still paused, stopped and removed with the pipeline.
async fn existing_poll_connectors(state: &AppState, profile: &CdcProfile) -> Vec<String> {
    let prefix = crate::incremental_cdc::poll_connector_prefix(&connector_name_for(profile));
    match connect_request(state, Method::GET, "/connectors", None).await {
        Ok(Value::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_str())
            .filter(|name| name.starts_with(&prefix))
            .map(str::to_string)
            .collect(),
        Ok(_) => Vec::new(),
        Err(e) => {
            tracing::warn!(error = %e, "could not list per-table poll connectors");
            Vec::new()
        }
    }
}

async fn stop_connector(state: &AppState, name: &str, delete: bool) -> Result<(), AppError> {
    if !connector_exists(state, name).await? {
        return Ok(());
    }
    if delete {
        connect_request(
            state,
            Method::DELETE,
            &format!("/connectors/{}", urlencoding::encode(name)),
            None,
        )
        .await?;
    } else {
        let _ = pause_connector(state, name).await;
    }
    Ok(())
}

/// Resolve source columns for incremental capture, but only when the connector actually
/// needs them to rename fields. Sources whose case already matches the target skip the
/// catalog round-trip entirely.
async fn incremental_source_columns(
    profile: &CdcProfile,
) -> Result<HashMap<String, Vec<String>>, AppError> {
    if !crate::incremental_cdc::needs_lowercase_fields(profile) {
        return Ok(HashMap::new());
    }
    let vendor = crate::trigger_cdc::Vendor::parse(&profile.source.source_type)?;
    let tables = crate::postgres_trigger_cdc::parse_qualified_tables(profile)?;
    crate::trigger_cdc::preview_columns(vendor, &profile.source.connection, &tables).await
}

pub async fn reconcile_start(state: &AppState, profile: &mut CdcProfile) -> Result<(), AppError> {
    if profile.pattern == ProfilePattern::SourceToOlake {
        return Err(AppError::BadRequest(
            "Analytics-first (OLake) cannot start yet. Save a draft; the OLake stack is Phase 3."
                .into(),
        ));
    }
    // SSH connection method (ADR 0020): make sure each tunnelled side's forward exists on the
    // gateway (and the stored host/port point at it) before Connect gets the config.
    crate::ssh_tunnel::materialize_conn(
        state,
        &profile.source.source_type.clone(),
        &mut profile.source.connection,
    )
    .await?;
    if let Some(t) = profile.target.as_mut() {
        let kind = t.target_type.clone();
        crate::ssh_tunnel::materialize_conn(state, &kind, &mut t.connection).await?;
    }
    let registry = schema_registry_url(state);
    let name = connector_name_for(profile);
    let sources = plan_source_connectors(profile, &name, &registry).await?;
    cleanup_leftover_connectors(state, profile).await;
    delete_stale_poll_connectors(state, profile, &sources).await;
    let seeded_position = profile.source.capture_mode == crate::models::CaptureMode::Logical
        && profile.source.start_position.is_seeded();
    for (source_name, config) in &sources {
        // A seeded start position (earliest retained / custom) applies to the primary connector.
        let seeded = seeded_position && *source_name == name;
        start_source(state, profile, source_name, config, seeded).await?;
    }
    profile.connector_name = Some(name.clone());
    ensure_capture_topics(state, profile).await;

    // Trigger capture lands in hyper_cdc.inbox on the Postgres target; install the
    // inbox + apply trigger before the sink starts so changes reach the real tables.
    if profile.source.capture_mode == crate::models::CaptureMode::Trigger
        && profile.pattern == ProfilePattern::SourceToTarget
    {
        crate::postgres_trigger_cdc::install_target_apply(profile).await?;
    }

    if profile.has_managed_sink() {
        let sink_name = sink_connector_name_for(profile);
        let sink_config = build_managed_sink_config(profile, &registry)?;
        ensure_target_schema(profile).await?;
        upsert_connector(state, &sink_name, &sink_config).await?;
        ensure_running(state, &sink_name).await;
        profile.sink_connector_name = Some(sink_name);
    }

    profile.status = ProfileStatus::Running;
    profile.last_error = None;
    profile.updated_at = Utc::now();
    profile.push_history(HistoryItem {
        timestamp: Utc::now(),
        level: "info".to_string(),
        event: "profile_started".to_string(),
        detail: "CDC pipeline reconciled and running".to_string(),
    });
    Ok(())
}

/// Source connectors to run: incremental pipelines may need one per rolling-window /
/// full-copy table on top of the table-mode watermark connector; the first one keeps `name`.
async fn plan_source_connectors(
    profile: &CdcProfile,
    name: &str,
    registry: &str,
) -> Result<Vec<(String, HashMap<String, String>)>, AppError> {
    Ok(match profile.source.capture_mode {
        crate::models::CaptureMode::Trigger => vec![(
            name.to_string(),
            crate::postgres_trigger_cdc::build_jdbc_source_config(profile, registry)?,
        )],
        crate::models::CaptureMode::Incremental => {
            let columns = incremental_source_columns(profile).await?;
            crate::incremental_cdc::source_connector_plan(profile, name, registry, &columns)?
                .into_iter()
                .map(|spec| (spec.name, spec.config))
                .collect()
        }
        _ => vec![(
            name.to_string(),
            debezium_source_config(profile, name, registry).await?,
        )],
    })
}

/// Debezium config; Postgres sources also get `message.key.columns` for keyless tables.
async fn debezium_source_config(
    profile: &CdcProfile,
    name: &str,
    registry: &str,
) -> Result<HashMap<String, String>, AppError> {
    let mut cfg = build_debezium_config(profile, registry)?;
    let source_type = profile.source.source_type.trim().to_ascii_lowercase();
    if !matches!(source_type.as_str(), "postgres" | "postgresql") {
        return Ok(cfg);
    }
    let insight =
        crate::connector_catalog::insight_from_connection("postgres", &profile.source.connection);
    // Best effort: if the orchestrator can't reach the source, start with
    // explicit overrides only (Connect may still reach it on its network).
    let keyless = match crate::connector_catalog::postgres_client(&insight).await {
        Ok(client) => crate::connector_catalog::postgres_keyless_tables(&client).await,
        Err(e) => Err(e),
    };
    match keyless {
        Ok(keyless) => apply_message_key_columns(&mut cfg, profile, &keyless)?,
        Err(err) => tracing::warn!(
            connector = %name,
            error = %err,
            "could not read source keys; keyless tables will emit null record keys"
        ),
    }
    Ok(cfg)
}

async fn delete_stale_poll_connectors(
    state: &AppState,
    profile: &CdcProfile,
    sources: &[(String, HashMap<String, String>)],
) {
    for stale in existing_poll_connectors(state, profile).await {
        if sources.iter().any(|(n, _)| *n == stale) {
            continue;
        }
        if let Err(err) = stop_connector(state, &stale, true).await {
            tracing::warn!(connector = %stale, error = %err, "failed to delete stale poll connector");
        }
    }
}

/// Upserts and runs one source connector. `seeded`: the profile's seeded start position
/// applies to it, once: when the connector has no offsets yet, or its offsets came from
/// another position.
async fn start_source(
    state: &AppState,
    profile: &mut CdcProfile,
    source_name: &str,
    config: &HashMap<String, String>,
    seeded: bool,
) -> Result<(), AppError> {
    let fresh = seeded && !connector_exists(state, source_name).await?;
    let reset = existing_offsets_incompatible(state, source_name, config).await;
    if seeded && (fresh || reset.is_some()) {
        return start_source_seeded(state, profile, source_name, config, reset).await;
    }
    if let Some(reason) = reset {
        // Stored offsets would make the new connector skip rows (e.g. Sync once →
        // Change capture: Debezium sees a finished snapshot and streams only from
        // now, losing everything written in between). Reset so it snapshots again;
        // the sink upserts by key, so re-sent rows do not duplicate.
        clear_offsets(state, source_name).await?;
        profile.push_history(HistoryItem {
            timestamp: Utc::now(),
            level: "warn".to_string(),
            event: "source_offsets_reset".to_string(),
            detail: format!(
                "{reason}: cleared stored offsets of {source_name}; a full snapshot runs before streaming"
            ),
        });
    }
    upsert_connector(state, source_name, config).await?;
    ensure_running(state, source_name).await;
    Ok(())
}

async fn start_source_seeded(
    state: &AppState,
    profile: &mut CdcProfile,
    source_name: &str,
    config: &HashMap<String, String>,
    reset: Option<String>,
) -> Result<(), AppError> {
    let pos = crate::start_position::resolve(profile, &profile.source.start_position)
        .await?
        .ok_or_else(|| AppError::Internal("seeded start position resolved to none".into()))?;
    let offsets = seed_offsets(profile, &pos)?;
    if reset.is_some() {
        clear_offsets(state, source_name).await?;
    }
    start_connector_at(state, source_name, config, &offsets).await?;
    let why = reset.map(|r| format!("{r}: ")).unwrap_or_default();
    profile.push_history(HistoryItem {
        timestamp: Utc::now(),
        level: "info".to_string(),
        event: "source_position_seeded".to_string(),
        detail: format!(
            "{why}{source_name} starts at {} (no row copy)",
            serde_json::to_string(&pos).unwrap_or_default()
        ),
    });
    Ok(())
}

/// Stops the connector and deletes its stored offsets.
async fn clear_offsets(state: &AppState, name: &str) -> Result<(), AppError> {
    halt_connector(state, name).await?;
    wait_for_stopped(state, name).await?;
    reset_connector_offsets(state, name).await
}

pub async fn reconcile_pause(state: &AppState, profile: &mut CdcProfile) -> Result<(), AppError> {
    let name = connector_name_for(profile);
    pause_connector(state, &name).await?;
    for extra in existing_poll_connectors(state, profile).await {
        let _ = pause_connector(state, &extra).await;
    }
    profile.connector_name = Some(name);
    if profile.has_managed_sink() {
        let sink_name = sink_connector_name_for(profile);
        let _ = pause_connector(state, &sink_name).await;
        profile.sink_connector_name = Some(sink_name);
    }
    profile.status = ProfileStatus::Paused;
    profile.updated_at = Utc::now();
    profile.push_history(HistoryItem {
        timestamp: Utc::now(),
        level: "info".to_string(),
        event: "profile_paused".to_string(),
        detail: "CDC pipeline paused".to_string(),
    });
    Ok(())
}

pub async fn reconcile_resume(state: &AppState, profile: &mut CdcProfile) -> Result<(), AppError> {
    let name = connector_name_for(profile);
    resume_connector(state, &name).await?;
    for extra in existing_poll_connectors(state, profile).await {
        let _ = resume_connector(state, &extra).await;
    }
    profile.connector_name = Some(name);
    if profile.has_managed_sink() {
        let sink_name = sink_connector_name_for(profile);
        let _ = resume_connector(state, &sink_name).await;
        profile.sink_connector_name = Some(sink_name);
    }
    profile.status = ProfileStatus::Running;
    profile.updated_at = Utc::now();
    profile.push_history(HistoryItem {
        timestamp: Utc::now(),
        level: "info".to_string(),
        event: "profile_resumed".to_string(),
        detail: "CDC pipeline resumed".to_string(),
    });
    Ok(())
}

pub async fn reconcile_restart(state: &AppState, profile: &mut CdcProfile) -> Result<(), AppError> {
    // Re-apply generated config so a restart picks up include-list / converter
    // changes instead of bouncing a stale connector.
    cleanup_leftover_connectors(state, profile).await;
    reconcile_start(state, profile).await?;
    if let Some(last) = profile.history.last_mut() {
        if last.event == "profile_started" {
            last.event = "profile_restarted".into();
            last.detail = "CDC pipeline reconciled and restarted".into();
        }
    }
    Ok(())
}

/// Deletes every Kafka Connect connector of a pipeline that is being deleted (source, per-table
/// poll connectors, leftovers, sink) — always delete, never pause, whatever
/// ORCH_STOP_DELETES_CONNECTOR says (that switch is for Stop). Returns the names removed.
pub async fn reconcile_teardown(
    state: &AppState,
    profile: &CdcProfile,
) -> Result<Vec<String>, AppError> {
    let mut removed = Vec::new();
    cleanup_leftover_connectors(state, profile).await;
    for extra in existing_poll_connectors(state, profile).await {
        if connector_exists(state, &extra).await.unwrap_or(false) {
            stop_connector(state, &extra, true).await?;
            removed.push(extra);
        }
    }
    let mut names = vec![connector_name_for(profile)];
    if let Some(n) = &profile.connector_name {
        names.push(n.clone());
    }
    if profile.has_managed_sink() {
        names.push(sink_connector_name_for(profile));
    }
    if let Some(n) = &profile.sink_connector_name {
        names.push(n.clone());
    }
    names.sort();
    names.dedup();
    for name in names {
        if connector_exists(state, &name).await? {
            stop_connector(state, &name, true).await?;
            removed.push(name);
        }
    }
    Ok(removed)
}

pub async fn reconcile_stop(state: &AppState, profile: &mut CdcProfile) -> Result<(), AppError> {
    let name = connector_name_for(profile);
    let delete = state.config.stop_deletes_connector;
    cleanup_leftover_connectors(state, profile).await;
    stop_connector(state, &name, delete).await?;
    for extra in existing_poll_connectors(state, profile).await {
        if let Err(err) = stop_connector(state, &extra, delete).await {
            tracing::warn!(connector = %extra, error = %err, "failed to stop poll connector");
        }
    }
    profile.connector_name = Some(name);
    if profile.has_managed_sink() {
        let sink_name = sink_connector_name_for(profile);
        let _ = stop_connector(state, &sink_name, delete).await;
        profile.sink_connector_name = Some(sink_name);
    }
    profile.status = ProfileStatus::Stopped;
    profile.updated_at = Utc::now();
    profile.push_history(HistoryItem {
        timestamp: Utc::now(),
        level: "info".to_string(),
        event: "profile_stopped".to_string(),
        detail: "CDC pipeline stopped".to_string(),
    });
    Ok(())
}

/// `PUT /connectors/{name}/stop`.
///
/// Distinct from pause: Kafka Connect only releases a connector's stored offsets while
/// it is STOPPED, so a paused connector cannot be reset.
async fn halt_connector(state: &AppState, name: &str) -> Result<(), AppError> {
    connect_request(
        state,
        Method::PUT,
        &format!("/connectors/{}/stop", urlencoding::encode(name)),
        None,
    )
    .await?;
    Ok(())
}

/// `GET /connectors/{name}/status` → the connector state (`RUNNING`, `STOPPED`, …).
///
/// `Ok(None)` when Connect answers 404: a connector that was just created (or just
/// re-targeted) has its config committed before any worker writes a status record, so
/// "No status found" is a normal, short-lived state rather than an error.
async fn connector_state(state: &AppState, name: &str) -> Result<Option<String>, AppError> {
    let url = format!(
        "{}/connectors/{}/status",
        state.config.connect_base_url.trim_end_matches('/'),
        urlencoding::encode(name)
    );
    let res = state
        .http
        .get(&url)
        .send()
        .await
        .map_err(|e| AppError::Upstream(format!("connect request failed: {e}")))?;
    let status = res.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let bytes = res
        .bytes()
        .await
        .map_err(|e| AppError::Upstream(format!("connect response read failed: {e}")))?;
    if !status.is_success() {
        return Err(AppError::Upstream(format!(
            "connect returned {status}: {}",
            String::from_utf8_lossy(&bytes)
        )));
    }
    let body: Value = serde_json::from_slice(&bytes)
        .map_err(|e| AppError::Upstream(format!("invalid connect json: {e}")))?;
    Ok(body
        .get("connector")
        .and_then(|c| c.get("state"))
        .and_then(|s| s.as_str())
        .map(str::to_string))
}

async fn wait_for_stopped(state: &AppState, name: &str) -> Result<(), AppError> {
    let mut last_state: Option<String> = None;
    for _ in 0..40 {
        last_state = connector_state(state, name).await?;
        if last_state.as_deref() == Some("STOPPED") {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    let seen = last_state.unwrap_or_else(|| "no status reported by Connect".to_string());
    Err(AppError::Upstream(format!(
        "connector '{name}' did not reach STOPPED within 20s (last state: {seen}); aborted before touching offsets"
    )))
}

async fn reset_connector_offsets(state: &AppState, name: &str) -> Result<(), AppError> {
    connect_request(
        state,
        Method::DELETE,
        &format!("/connectors/{}/offsets", urlencoding::encode(name)),
        None,
    )
    .await?;
    Ok(())
}

/// Empty the profile's target tables so a replay lands in a clean target.
///
/// Every table is truncated in a single statement so that foreign keys among them do
/// not block the operation. Returns the qualified names that were cleared.
async fn truncate_target_tables(profile: &CdcProfile) -> Result<Vec<String>, AppError> {
    let target = profile
        .target
        .as_ref()
        .ok_or_else(|| AppError::BadRequest("pipeline has no target to clear".into()))?;
    if !matches!(
        target.target_type.trim().to_ascii_lowercase().as_str(),
        "postgres" | "postgresql"
    ) {
        return Err(AppError::BadRequest(format!(
            "clearing the target is only supported for PostgreSQL targets, not '{}'",
            target.target_type
        )));
    }
    let tables = crate::postgres_trigger_cdc::parse_qualified_tables(profile)?;
    if tables.is_empty() {
        return Ok(Vec::new());
    }
    let mut quoted = Vec::new();
    let mut names = Vec::new();
    for table in &tables {
        quoted.push(format!(
            "{}.{}",
            crate::postgres_trigger_cdc::quote_ident(&table.target_schema)?,
            crate::postgres_trigger_cdc::quote_ident(&table.target_table)?
        ));
        names.push(format!("{}.{}", table.target_schema, table.target_table));
    }
    let insight = crate::connector_catalog::insight_from_connection("postgres", &target.connection);
    let client = crate::connector_catalog::postgres_client(&insight).await?;
    client
        .batch_execute(&format!("TRUNCATE TABLE {}", quoted.join(", ")))
        .await
        .map_err(|e| {
            AppError::BadRequest(format!(
                "failed to clear target tables ({}): {}",
                names.join(", "),
                crate::connector_catalog::postgres_ddl_detail(&e)
            ))
        })?;
    Ok(names)
}

/// Replay the whole pipeline from the start of the source.
///
/// Emptying the target is invisible to the source connector, which tracks its own
/// position in the *source* database and will happily report "nothing new" against an
/// empty target. A resync therefore stops both connectors, clears that stored position,
/// and lets the source republish every row.
///
/// Trigger capture is different: the JDBC source only tails the changelog, so
/// resetting offsets just replays leftover change events. A trigger resync copies
/// the live source tables into the target and leaves the changelog offset where it
/// is so stale events cannot overwrite that snapshot.
fn table_snapshot_resync_path(profile: &CdcProfile, row_limit: Option<u64>) -> bool {
    if profile.pattern != ProfilePattern::SourceToTarget {
        return false;
    }
    match profile.source.capture_mode {
        crate::models::CaptureMode::Trigger => true,
        crate::models::CaptureMode::Incremental => row_limit.is_some(),
        _ => false,
    }
}

fn require_row_limit_for_profile(
    profile: &CdcProfile,
    row_limit: Option<u64>,
) -> Result<(), AppError> {
    if row_limit.is_none() {
        return Ok(());
    }
    if profile.pattern != ProfilePattern::SourceToTarget {
        return Err(AppError::BadRequest(
            "row_limit applies only to database replica (source_to_target) pipelines".into(),
        ));
    }
    if !matches!(
        profile.source.capture_mode,
        crate::models::CaptureMode::Trigger | crate::models::CaptureMode::Incremental
    ) {
        return Err(AppError::BadRequest(
            "row_limit applies only to trigger or incremental replica pipelines (live table snapshot copy)".into(),
        ));
    }
    Ok(())
}

/// (cleared target tables, rows copied per table) from a live table snapshot.
type SnapshotOutcome = (Vec<String>, Vec<(String, i64)>);

/// Halt connectors, optionally truncate targets, copy live source rows, then resume them
/// when `resume_after` (resync). The test initial sync leaves them STOPPED for teardown.
/// Does not reset Kafka Connect offsets (safe after Start or for resync).
async fn resume_snapshot_connectors(
    state: &AppState,
    source_name: &str,
    sink_name: Option<&str>,
    extras: &[String],
    snapshot_result: &Result<SnapshotOutcome, AppError>,
) -> Result<(), AppError> {
    if let Err(e) = resume_halted_connectors(state, source_name, sink_name).await {
        if snapshot_result.is_ok() {
            return Err(e);
        }
        tracing::warn!(error = %e, "failed to resume connectors after failed table snapshot");
    }
    for extra in extras {
        if let Err(e) = resume_connector(state, extra).await {
            if snapshot_result.is_ok() {
                return Err(e);
            }
            tracing::warn!(connector = %extra, error = %e, "failed to resume poll connector");
        }
    }
    Ok(())
}

async fn run_trigger_table_snapshot(
    state: &AppState,
    profile: &CdcProfile,
    clear_target: bool,
    row_limit: Option<u64>,
    resume_after: bool,
) -> Result<SnapshotOutcome, AppError> {
    let source_name = connector_name_for(profile);
    let sink_name = if profile.has_managed_sink() {
        Some(sink_connector_name_for(profile))
    } else {
        None
    };
    if let Some(sink) = sink_name.as_deref() {
        halt_connector(state, sink).await?;
    }
    halt_connector(state, &source_name).await?;
    let extras = existing_poll_connectors(state, profile).await;
    for extra in &extras {
        halt_connector(state, extra).await?;
    }
    wait_for_stopped(state, &source_name).await?;

    let snapshot_result: Result<SnapshotOutcome, AppError> = async {
        let cleared = if clear_target {
            truncate_target_tables(profile).await?
        } else {
            Vec::new()
        };
        let copied =
            crate::postgres_trigger_cdc::snapshot_source_tables(profile, !clear_target, row_limit)
                .await?;
        Ok((cleared, copied))
    }
    .await;

    if !resume_after {
        return snapshot_result;
    }
    resume_snapshot_connectors(
        state,
        &source_name,
        sink_name.as_deref(),
        &extras,
        &snapshot_result,
    )
    .await?;
    snapshot_result
}

async fn resume_halted_connectors(
    state: &AppState,
    source_name: &str,
    sink_name: Option<&str>,
) -> Result<(), AppError> {
    resume_connector(state, source_name).await?;
    if let Some(sink) = sink_name {
        resume_connector(state, sink).await?;
    }
    Ok(())
}

/// Test initial sync: verify connectivity and configuration, then stop.
///
/// Starts the pipeline (Connect accepts the config and reaches source/target), copies up to
/// `row_limit` rows per table into the target (read, write, mapping, permissions), then tears
/// the connectors down — offsets reset first so a later production Start begins clean, then
/// deleted. The profile ends `Stopped`; this is never a production sync. Teardown also runs
/// when any step fails, so a failed test never leaves a pipeline running.
pub async fn reconcile_start_with_test_sync(
    state: &AppState,
    profile: &mut CdcProfile,
    action: &str,
    clear_target: bool,
    row_limit: Option<u64>,
) -> Result<(), AppError> {
    require_row_limit_for_profile(profile, row_limit)?;
    let Some(limit) = row_limit else {
        return Err(AppError::BadRequest(
            "test initial sync requires row_limit".into(),
        ));
    };
    if !matches!(action, "start" | "restart") {
        return Err(AppError::BadRequest(format!(
            "test initial sync is not supported for action '{action}'"
        )));
    }

    let outcome: Result<SnapshotOutcome, AppError> = async {
        match action {
            "start" => reconcile_start(state, profile).await?,
            _ => reconcile_restart(state, profile).await?,
        }
        run_trigger_table_snapshot(state, profile, clear_target, Some(limit), false).await
    }
    .await;

    let teardown = teardown_test_connectors(state, profile).await;
    profile.connector_name = None;
    profile.sink_connector_name = None;
    profile.updated_at = Utc::now();

    let (cleared, copied) = match outcome {
        Ok(result) => result,
        Err(e) => {
            if let Err(t) = teardown {
                tracing::warn!(error = %t, "test initial sync teardown failed after error");
            }
            profile.status = ProfileStatus::Stopped;
            profile.push_history(HistoryItem {
                timestamp: Utc::now(),
                level: "error".to_string(),
                event: "profile_test_initial_sync_failed".to_string(),
                detail: format!(
                    "Test initial sync failed; connectors removed, nothing left running. {}",
                    e.to_string_message()
                ),
            });
            return Err(e);
        }
    };
    teardown?;

    profile.push_history(HistoryItem {
        timestamp: Utc::now(),
        level: "info".to_string(),
        event: "profile_test_initial_sync".to_string(),
        detail: test_sync_history_detail(limit, &copied, &cleared),
    });
    profile.status = ProfileStatus::Stopped;
    profile.last_error = None;
    Ok(())
}

/// Remove the connectors a test run created: stop, reset source offsets, delete.
async fn teardown_test_connectors(state: &AppState, profile: &CdcProfile) -> Result<(), AppError> {
    let source_name = connector_name_for(profile);
    let mut first_error = None;
    if profile.has_managed_sink() {
        let sink = sink_connector_name_for(profile);
        if let Err(e) = stop_connector(state, &sink, true).await {
            first_error.get_or_insert(e);
        }
    }
    if connector_exists(state, &source_name).await? {
        let _ = halt_connector(state, &source_name).await;
        let reset = async {
            wait_for_stopped(state, &source_name).await?;
            reset_connector_offsets(state, &source_name).await
        }
        .await;
        if let Err(e) = reset {
            first_error.get_or_insert(e);
        }
        if let Err(e) = stop_connector(state, &source_name, true).await {
            first_error.get_or_insert(e);
        }
    }
    // Rolling-window / full-copy connectors run in bulk mode and keep no offsets: delete.
    for extra in existing_poll_connectors(state, profile).await {
        if let Err(e) = stop_connector(state, &extra, true).await {
            first_error.get_or_insert(e);
        }
    }
    first_error.map_or(Ok(()), Err)
}

fn test_sync_history_detail(limit: u64, copied: &[(String, i64)], cleared: &[String]) -> String {
    let total: i64 = copied.iter().map(|(_, n)| n).sum();
    let tables = copied
        .iter()
        .map(|(t, n)| format!("{t}={n}"))
        .collect::<Vec<_>>()
        .join(", ");
    let cleared = if cleared.is_empty() {
        String::new()
    } else {
        format!(" Cleared {} target table(s) first.", cleared.len())
    };
    format!(
        "Test initial sync passed (row_limit={limit}): copied {total} row(s) across {} table(s) [{tables}].{cleared} \
         Pipeline stopped and connectors removed — not a production sync. Use Start or Resync to run it.",
        copied.len()
    )
}

/// Restart pipelines marked autostart after orchestrator boot (docker redeploy, crash, etc.).
pub async fn reconcile_autostart_profiles(state: &AppState) {
    let Ok(profiles) = state.profiles.list().await else {
        tracing::warn!("autostart skipped: could not list profiles");
        return;
    };
    for mut profile in profiles {
        if !profile.autostart || !profile.enabled {
            continue;
        }
        if !matches!(
            profile.status,
            ProfileStatus::Running | ProfileStatus::Failed
        ) {
            continue;
        }
        if profile.pattern == ProfilePattern::SourceToOlake {
            continue;
        }
        let name = profile.name.clone();
        match reconcile_start(state, &mut profile).await {
            Ok(()) => {
                profile.push_history(HistoryItem {
                    timestamp: Utc::now(),
                    level: "info".to_string(),
                    event: "profile_autostarted".to_string(),
                    detail: "Pipeline reconciled on orchestrator startup".to_string(),
                });
                if let Err(e) = state.profiles.upsert(&profile).await {
                    tracing::warn!(profile = %name, error = %e, "autostart upsert failed");
                } else {
                    info!(profile = %name, "autostart reconciled pipeline");
                }
            }
            Err(e) => {
                tracing::warn!(profile = %name, error = %e, "autostart reconcile failed");
                profile.last_error = Some(e.to_string_message());
                profile.status = ProfileStatus::Failed;
                let _ = state.profiles.upsert(&profile).await;
            }
        }
    }
}

/// Refuse to empty the target of a pipeline that polls any table with a rolling window.
///
/// A rolling window only ever re-reads recent rows, so after `TRUNCATE` every older row
/// (for example legacy rows with no `UPDATE_DATE`) would stay missing until someone runs
/// an initial load. Fail loudly instead of silently shrinking the replica — this also
/// covers the scheduled full refresh, which always clears the target.
fn guard_clear_target_for_rolling_window(
    profile: &CdcProfile,
    clear_target: bool,
) -> Result<(), AppError> {
    if clear_target && crate::incremental_cdc::has_rolling_window_tables(profile) {
        return Err(AppError::BadRequest(
            "clear_target is not allowed on a pipeline with rolling-window tables: the window \
             re-reads only recent rows, so older rows would stay missing. Resync without \
             clearing, or use Initial load (streaming) to rebuild the target."
                .into(),
        ));
    }
    Ok(())
}

pub async fn reconcile_resync(
    state: &AppState,
    profile: &mut CdcProfile,
    clear_target: bool,
    row_limit: Option<u64>,
) -> Result<(), AppError> {
    let source_name = connector_name_for(profile);
    if profile.source.capture_mode == crate::models::CaptureMode::Logical
        && profile.source.start_position != crate::models::StartPosition::SnapshotThenStream
    {
        // Resync means "copy everything again", which this pipeline's snapshot.mode
        // (no_data / recovery) never does. Reposition, or switch the start position.
        return Err(AppError::BadRequest(
            "this pipeline starts from a log position without copying rows, so resync cannot replay it; \
             use Reposition to move it, or set start_position to snapshot_then_stream and Start"
                .into(),
        ));
    }
    require_row_limit_for_profile(profile, row_limit)?;
    guard_clear_target_for_rolling_window(profile, clear_target)?;
    if !connector_exists(state, &source_name).await? {
        return resync_fresh_start(state, profile, clear_target, row_limit).await;
    }
    if table_snapshot_resync_path(profile, row_limit) {
        let (cleared, copied) =
            run_trigger_table_snapshot(state, profile, clear_target, row_limit, true).await?;
        profile.connector_name = Some(source_name.clone());
        if profile.has_managed_sink() {
            profile.sink_connector_name = Some(sink_connector_name_for(profile));
        }
        profile.status = ProfileStatus::Running;
        profile.updated_at = Utc::now();
        profile.last_error = None;
        profile.push_history(HistoryItem {
            timestamp: Utc::now(),
            level: "info".to_string(),
            event: "profile_resynced".to_string(),
            detail: resync_history_detail(Some(&copied), &cleared),
        });
        return Ok(());
    }

    if let Some(sink) = profile
        .has_managed_sink()
        .then(|| sink_connector_name_for(profile))
    {
        halt_connector(state, &sink).await?;
    }
    halt_connector(state, &source_name).await?;
    let extras = existing_poll_connectors(state, profile).await;
    for extra in &extras {
        halt_connector(state, extra).await?;
    }
    wait_for_stopped(state, &source_name).await?;
    let cleared = if clear_target {
        truncate_target_tables(profile).await?
    } else {
        Vec::new()
    };
    reset_connector_offsets(state, &source_name).await?;
    resume_connector(state, &source_name).await?;
    // Bulk-mode poll connectors keep no offsets; resuming makes them re-read their window.
    for extra in &extras {
        resume_connector(state, extra).await?;
    }
    if profile.has_managed_sink() {
        let sink = sink_connector_name_for(profile);
        let _ = resume_connector(state, &sink).await;
        profile.sink_connector_name = Some(sink);
    }
    profile.connector_name = Some(source_name);
    profile.status = ProfileStatus::Running;
    profile.updated_at = Utc::now();
    profile.last_error = None;
    profile.push_history(HistoryItem {
        timestamp: Utc::now(),
        level: "info".to_string(),
        event: "profile_resynced".to_string(),
        detail: resync_history_detail(None, &cleared),
    });
    Ok(())
}

/// Resync of a pipeline whose connectors do not exist: never started, or removed by a
/// test initial sync (or a Stop configured to delete).
///
/// There are no offsets to reset — brand-new connectors already read every row on their
/// first poll / snapshot — so this is "clear the target if asked, then Start". Refusing
/// with "start the pipeline before resyncing" used to leave a fresh pipeline with no
/// working button: Start was the only way forward and a resync from the UI just failed.
async fn resync_fresh_start(
    state: &AppState,
    profile: &mut CdcProfile,
    clear_target: bool,
    row_limit: Option<u64>,
) -> Result<(), AppError> {
    let cleared = if clear_target {
        truncate_target_tables(profile).await?
    } else {
        Vec::new()
    };
    reconcile_start(state, profile).await?;
    // Trigger capture and capped runs copy the live tables directly, as a normal resync.
    let copied = if table_snapshot_resync_path(profile, row_limit) {
        let (_, copied) =
            run_trigger_table_snapshot(state, profile, false, row_limit, true).await?;
        Some(copied)
    } else {
        None
    };
    profile.status = ProfileStatus::Running;
    profile.updated_at = Utc::now();
    profile.last_error = None;
    let detail = match copied.as_deref() {
        Some(copied) => resync_history_detail(Some(copied), &cleared),
        None if cleared.is_empty() => {
            "Pipeline had not started yet: connectors created, full read from the source running"
                .to_string()
        }
        None => format!(
            "Cleared {} target table(s) ({}); pipeline had not started yet: connectors created, full read from the source running",
            cleared.len(),
            cleared.join(", ")
        ),
    };
    profile.push_history(HistoryItem {
        timestamp: Utc::now(),
        level: "info".to_string(),
        event: "profile_resynced".to_string(),
        detail,
    });
    Ok(())
}

/// How often a `topics.regex` sink re-reads topic metadata (ms).
///
/// The sink starts in the same Start call as the source, before the source has created
/// any capture topic. A regex consumer only notices new matching topics on a metadata
/// refresh — `metadata.max.age.ms`, 5 min by default — so a finished snapshot could sit in
/// Kafka for up to five minutes with the target still empty. Connect ≥ 3.0 allows this
/// per-connector override by default (`connector.client.config.override.policy=All`).
const SINK_METADATA_MAX_AGE_MS: &str = "10000";

fn build_managed_sink_config(
    profile: &CdcProfile,
    schema_registry_url: &str,
) -> Result<HashMap<String, String>, AppError> {
    let mut cfg = build_managed_sink_config_inner(profile, schema_registry_url)?;
    if cfg.contains_key("topics.regex") {
        cfg.entry("consumer.override.metadata.max.age.ms".into())
            .or_insert_with(|| SINK_METADATA_MAX_AGE_MS.into());
    }
    Ok(cfg)
}

fn build_managed_sink_config_inner(
    profile: &CdcProfile,
    schema_registry_url: &str,
) -> Result<HashMap<String, String>, AppError> {
    match profile.pattern {
        ProfilePattern::SourceToTarget
            if profile.source.capture_mode == crate::models::CaptureMode::Trigger =>
        {
            crate::postgres_trigger_cdc::build_trigger_sink_config(profile, schema_registry_url)
        }
        ProfilePattern::SourceToTarget
            if profile.source.capture_mode == crate::models::CaptureMode::Incremental =>
        {
            crate::incremental_cdc::build_incremental_sink_config(profile, schema_registry_url)
        }
        ProfilePattern::SourceToTarget => build_jdbc_sink_config(profile, schema_registry_url),
        ProfilePattern::SourceToLake => {
            crate::lake::build_lake_sink_config(profile, schema_registry_url)
        }
        ProfilePattern::SourceToStream => Err(AppError::BadRequest(
            "source_to_stream pipelines do not manage a sink connector".into(),
        )),
        ProfilePattern::SourceToOlake => Err(AppError::BadRequest(
            "source_to_olake pipelines do not manage a Kafka Connect sink".into(),
        )),
    }
}

/// Move a running log-based pipeline to another source position (ADR 0014).
///
/// Halts sink and source, optionally empties the target, replaces the source offset and
/// resumes. Forward leaves a gap in the target; backward replays changes, which the
/// upserting sink absorbs. Returns the position the source now resumes from.
pub async fn reconcile_reposition(
    state: &AppState,
    profile: &mut CdcProfile,
    target: crate::models::StartPosition,
    clear_target: bool,
) -> Result<crate::models::LogPosition, AppError> {
    use crate::models::StartPosition;
    if profile.source.capture_mode != crate::models::CaptureMode::Logical {
        return Err(AppError::BadRequest(
            "reposition applies only to log-based capture (capture_mode=logical)".into(),
        ));
    }
    let mut next_source = profile.source.clone();
    next_source.start_position = target.clone();
    crate::start_position::validate_static(&next_source)?;
    let name = connector_name_for(profile);
    if !connector_exists(state, &name).await? {
        return Err(AppError::BadRequest(
            "the pipeline has no source connector yet; set start_position and Start instead".into(),
        ));
    }
    let pos = match &target {
        StartPosition::SnapshotThenStream => {
            return Err(AppError::BadRequest(
                "snapshot_then_stream copies rows again: use Resync for that".into(),
            ))
        }
        StartPosition::Latest => crate::start_position::current_source_position(profile).await?,
        seeded => crate::start_position::resolve(profile, seeded)
            .await?
            .ok_or_else(|| AppError::Internal("start position resolved to none".into()))?,
    };
    let offsets = seed_offsets(profile, &pos)?;

    // Keep everything Start configured; only the snapshot mode and marker follow the
    // new position, so a later Start sees matching offsets and leaves them alone.
    let path = format!("/connectors/{}/config", urlencoding::encode(&name));
    let mut config: HashMap<String, String> =
        serde_json::from_value(connect_request(state, Method::GET, &path, None).await?)
            .map_err(|e| AppError::Upstream(format!("invalid connector config: {e}")))?;
    config.insert(
        "snapshot.mode".into(),
        crate::start_position::snapshot_mode(&next_source).into(),
    );
    match crate::start_position::marker(&target) {
        Some(m) => config.insert(crate::start_position::MARKER_KEY.into(), m),
        None => config.remove(crate::start_position::MARKER_KEY),
    };

    let sink = profile
        .has_managed_sink()
        .then(|| sink_connector_name_for(profile));
    if let Some(sink) = sink.as_deref() {
        halt_connector(state, sink).await?;
    }
    halt_connector(state, &name).await?;
    wait_for_stopped(state, &name).await?;
    let cleared = if clear_target {
        truncate_target_tables(profile).await?
    } else {
        Vec::new()
    };
    // Drop the whole stored offset first: a PATCH would leave lsn_proc / lsn_commit from
    // the old position next to the new lsn.
    reset_connector_offsets(state, &name).await?;
    upsert_connector(state, &name, &config).await?;
    connect_request(
        state,
        Method::PATCH,
        &format!("/connectors/{}/offsets", urlencoding::encode(&name)),
        Some(offsets),
    )
    .await?;
    resume_connector(state, &name).await?;
    if let Some(sink) = sink {
        resume_connector(state, &sink).await?;
        profile.sink_connector_name = Some(sink);
    }

    profile.source.start_position = target;
    profile.connector_name = Some(name.clone());
    profile.status = ProfileStatus::Running;
    profile.last_error = None;
    profile.updated_at = Utc::now();
    let cleared_note = if cleared.is_empty() {
        String::new()
    } else {
        format!(
            "; cleared {} target table(s) ({})",
            cleared.len(),
            cleared.join(", ")
        )
    };
    profile.push_history(HistoryItem {
        timestamp: Utc::now(),
        level: "warn".to_string(),
        event: "source_repositioned".to_string(),
        detail: format!(
            "{name} resumes at {}{cleared_note}",
            serde_json::to_string(&pos).unwrap_or_default()
        ),
    });
    Ok(pos)
}

/// The position the profile's source connector last committed, if any.
pub async fn committed_position(
    state: &AppState,
    profile: &CdcProfile,
) -> Result<Option<crate::models::LogPosition>, AppError> {
    if profile.source.capture_mode != crate::models::CaptureMode::Logical {
        return Ok(None);
    }
    let Some(dialect) = crate::start_position::Dialect::of(&profile.source.source_type) else {
        return Ok(None);
    };
    let name = connector_name_for(profile);
    if !connector_exists(state, &name).await? {
        return Ok(None);
    }
    let offsets = connect_request(
        state,
        Method::GET,
        &format!("/connectors/{}/offsets", urlencoding::encode(&name)),
        None,
    )
    .await?;
    Ok(crate::start_position::current_position(dialect, &offsets))
}

pub async fn apply_profile_action(
    state: &AppState,
    profile: &mut CdcProfile,
    action: &str,
) -> Result<(), AppError> {
    if !profile.enabled && action != "stop" {
        return Err(AppError::BadRequest(
            "profile is disabled; enable it before running actions".to_string(),
        ));
    }
    match action {
        "start" => reconcile_start(state, profile).await,
        "pause" => reconcile_pause(state, profile).await,
        "resume" => reconcile_resume(state, profile).await,
        "restart" => reconcile_restart(state, profile).await,
        "stop" => reconcile_stop(state, profile).await,
        // Clearing the target is destructive, so the plain action never does it; callers
        // that want it go through reconcile_resync directly with an explicit opt-in.
        "resync" => reconcile_resync(state, profile, false, None).await,
        _ => Err(AppError::BadRequest(
            "unsupported profile action".to_string(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{
        ColumnMapping, DeliveryMode, FlowConfig, ScheduleConfig, SourceConfig, TableMapping,
        TargetConfig, TransformStrategy,
    };
    use chrono::Utc;
    use uuid::Uuid;

    #[test]
    fn heartbeat_probe_adds_its_table_to_source_include_lists_and_sink_topics() {
        let mut p = crate::postgres_trigger_cdc::tests::profile();
        p.source.capture_mode = crate::models::CaptureMode::Logical;
        p.source.connection.insert("password".into(), "x".into());
        p.target
            .as_mut()
            .unwrap()
            .connection
            .insert("password".into(), "x".into());
        let src = build_debezium_config(&p, "http://sr:8081").unwrap();
        assert!(
            !src["table.include.list"].contains("hyper_cdc_heartbeat"),
            "off by default"
        );

        p.latency_probe.enabled = true;
        let src = build_debezium_config(&p, "http://sr:8081").unwrap();
        assert_eq!(src["schema.include.list"], "bookings,hyper_cdc");
        assert_eq!(
            src["table.include.list"],
            "bookings.tickets,hyper_cdc.hyper_cdc_heartbeat"
        );
        let sink = build_jdbc_sink_config(&p, "http://sr:8081").unwrap();
        assert!(
            sink["topics.regex"].contains("hyper_cdc\\.hyper_cdc_heartbeat"),
            "{}",
            sink["topics.regex"]
        );

        // Unsupported combinations never change the connector config.
        p.source.capture_mode = crate::models::CaptureMode::Trigger;
        assert!(!heartbeat_on(&p));
    }

    fn cfg(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    #[test]
    fn sync_once_to_streaming_resets_offsets() {
        let dbz = "io.debezium.connector.postgresql.PostgresConnector";
        let once = cfg(&[("connector.class", dbz), ("snapshot.mode", "initial_only")]);
        let cdc = cfg(&[("connector.class", dbz), ("snapshot.mode", "initial")]);
        assert!(offsets_incompatible_reason(&once, &cdc).is_some());
        // Same mode again, or streaming → streaming: keep offsets (no re-snapshot).
        assert!(offsets_incompatible_reason(&cdc, &cdc).is_none());
        assert!(offsets_incompatible_reason(&once, &once).is_none());
        let jdbc = cfg(&[(
            "connector.class",
            "io.confluent.connect.jdbc.JdbcSourceConnector",
        )]);
        assert!(offsets_incompatible_reason(&jdbc, &cdc).is_some());
    }

    #[test]
    fn test_sync_history_detail_reports_counts_and_stop() {
        let copied = vec![("app.orders".to_string(), 5), ("app.items".to_string(), 3)];
        let detail = test_sync_history_detail(5, &copied, &["app.orders".to_string()]);
        assert!(detail.contains("row_limit=5"));
        assert!(detail.contains("copied 8 row(s) across 2 table(s)"));
        assert!(detail.contains("app.orders=5, app.items=3"));
        assert!(detail.contains("Cleared 1 target table(s) first."));
        assert!(detail.contains("not a production sync"));
        assert!(!test_sync_history_detail(5, &copied, &[]).contains("Cleared"));
    }

    fn conn() -> std::collections::HashMap<String, String> {
        HashMap::from([
            ("host".into(), "localhost".into()),
            ("port".into(), "5432".into()),
            ("database".into(), "demo".into()),
            ("username".into(), "demo".into()),
            ("password".into(), "demo".into()),
        ])
    }

    fn profile_with_mapping(mapping: TableMapping) -> CdcProfile {
        CdcProfile {
            autostart: true,
            resume_on_enable: false,
            id: Uuid::new_v4(),
            name: "Orders CDC".into(),
            description: "demo".into(),
            pattern: ProfilePattern::SourceToTarget,
            stream_platform: None,
            transform_strategy: TransformStrategy::None,
            source: SourceConfig {
                source_type: "postgres".into(),
                connection: conn(),
                capture_mode: crate::models::CaptureMode::Logical,
                schema_mode: SchemaSelectionMode::SpecificSchemas,
                table_mode: TableSelectionMode::SpecificTables,
                schemas: vec!["bookings".into()],
                tables: vec!["bookings.a".into()],
                changelog_retention_hours: None,
                timestamp_column: None,
                incrementing_column: None,
                upsert_key_columns: vec![],
                table_poll: vec![],
                start_position: Default::default(),
            },
            target: Some(TargetConfig {
                name: "warehouse".into(),
                target_type: "postgres".into(),
                connection: conn(),
                schemas: vec![],
            }),
            lake: None,
            governance: crate::models::GovernanceConfig::default(),
            sink_error_policy: crate::models::SinkErrorPolicy::FailFast,
            flow: FlowConfig {
                transforms: vec![],
                schedule: ScheduleConfig {
                    delivery_mode: DeliveryMode::Realtime,
                    interval_seconds: None,
                    full_refresh_minutes: None,
                },
                mappings: vec![mapping],
            },
            status: ProfileStatus::Draft,
            enabled: true,
            last_error: None,
            history: vec![],
            created_at: Utc::now(),
            updated_at: Utc::now(),
            tags: vec![],
            connector_name: None,
            sink_connector_name: None,
            latency_probe: Default::default(),
        }
    }

    #[test]
    fn source_and_sink_default_to_avro() {
        let profile = profile_with_mapping(TableMapping {
            source_schema: "bookings".into(),
            source_table: "a".into(),
            target_schema: "bookings".into(),
            target_table: "a".into(),
            identical: true,
            columns: vec![],
            pk_columns: vec![],
        });
        let src = build_debezium_config(&profile, "http://cdc-message:8081").unwrap();
        let sink = build_jdbc_sink_config(&profile, "http://cdc-message:8081").unwrap();
        for cfg in [&src, &sink] {
            assert_eq!(
                cfg.get("key.converter").unwrap(),
                "io.confluent.connect.avro.AvroConverter"
            );
            assert_eq!(
                cfg.get("value.converter").unwrap(),
                "io.confluent.connect.avro.AvroConverter"
            );
            assert_eq!(
                cfg.get("value.converter.schema.registry.url").unwrap(),
                "http://cdc-message:8081"
            );
        }
        assert_eq!(src.get("snapshot.mode").unwrap(), "initial");
        assert_eq!(
            src.get("topic.creation.default.retention.ms").unwrap(),
            "604800000"
        );
        assert_eq!(
            src.get("topic.creation.default.segment.bytes").unwrap(),
            "134217728"
        );
        assert!(!src.contains_key("topic.creation.default.retention.bytes"));
        assert!(!sink.contains_key("errors.tolerance"));
        assert!(!sink.contains_key("errors.deadletterqueue.topic.name"));
    }

    #[test]
    fn logical_sink_uses_dlq_only_when_explicitly_selected() {
        let mut profile = profile_with_mapping(TableMapping {
            source_schema: "bookings".into(),
            source_table: "a".into(),
            target_schema: "bookings".into(),
            target_table: "a".into(),
            identical: true,
            columns: vec![],
            pk_columns: vec![],
        });
        profile.sink_error_policy = SinkErrorPolicy::Dlq;

        let sink = build_jdbc_sink_config(&profile, "http://cdc-message:8081").unwrap();
        assert_eq!(sink.get("errors.tolerance").unwrap(), "all");
        assert_eq!(
            sink.get("errors.deadletterqueue.topic.name").unwrap(),
            "cdc-orders-cdc-sink-dlq"
        );
        assert_eq!(
            sink.get("errors.deadletterqueue.context.headers.enable")
                .unwrap(),
            "true"
        );
    }

    fn bookings_a_profile() -> CdcProfile {
        profile_with_mapping(TableMapping {
            source_schema: "bookings".into(),
            source_table: "a".into(),
            target_schema: "bookings".into(),
            target_table: "a".into(),
            identical: true,
            columns: vec![],
            pk_columns: vec![],
        })
    }

    fn keyless(
        table: &str,
        facts: crate::connector_catalog::KeylessTable,
    ) -> HashMap<(String, String), crate::connector_catalog::KeylessTable> {
        HashMap::from([(("bookings".to_string(), table.to_string()), facts)])
    }

    #[test]
    fn keyless_partition_gets_identity_plus_partition_key() {
        let profile = bookings_a_profile();
        let mut cfg = build_debezium_config(&profile, "http://cdc-message:8081").unwrap();
        assert!(!cfg.contains_key("message.key.columns"));
        let facts = crate::connector_catalog::KeylessTable {
            unique_key: vec![],
            identity: vec!["id".into()],
            partition_key: vec!["created_at".into(), "id".into()],
        };
        apply_message_key_columns(&mut cfg, &profile, &keyless("a", facts)).unwrap();
        assert_eq!(
            cfg.get("message.key.columns").unwrap(),
            "bookings\\.a:id,created_at"
        );
    }

    #[test]
    fn keyless_unique_index_wins_and_unselected_tables_ignored() {
        let profile = bookings_a_profile();
        let mut cfg = HashMap::new();
        let mut map = keyless(
            "a",
            crate::connector_catalog::KeylessTable {
                unique_key: vec!["code".into()],
                identity: vec!["id".into()],
                partition_key: vec![],
            },
        );
        map.insert(
            ("bookings".into(), "other".into()),
            crate::connector_catalog::KeylessTable::default(),
        );
        apply_message_key_columns(&mut cfg, &profile, &map).unwrap();
        assert_eq!(cfg.get("message.key.columns").unwrap(), "bookings\\.a:code");
    }

    #[test]
    fn keyless_without_derivable_key_is_refused_for_target_sink() {
        let profile = bookings_a_profile();
        let mut cfg = HashMap::new();
        let err = apply_message_key_columns(
            &mut cfg,
            &profile,
            &keyless("a", crate::connector_catalog::KeylessTable::default()),
        )
        .unwrap_err();
        assert!(format!("{err:?}").contains("bookings.a"));
    }

    #[test]
    fn explicit_message_key_columns_override_wins() {
        let mut profile = bookings_a_profile();
        profile
            .source
            .connection
            .insert("message_key_columns".into(), "bookings.a:x,y".into());
        let mut cfg = build_debezium_config(&profile, "http://cdc-message:8081").unwrap();
        assert_eq!(cfg.get("message.key.columns").unwrap(), "bookings.a:x,y");
        apply_message_key_columns(
            &mut cfg,
            &profile,
            &keyless("a", crate::connector_catalog::KeylessTable::default()),
        )
        .unwrap();
        assert_eq!(cfg.get("message.key.columns").unwrap(), "bookings.a:x,y");
    }

    #[test]
    fn sync_once_uses_initial_only_snapshot() {
        let mut profile = profile_with_mapping(TableMapping {
            source_schema: "bookings".into(),
            source_table: "a".into(),
            target_schema: "bookings".into(),
            target_table: "a".into(),
            identical: true,
            columns: vec![],
            pk_columns: vec![],
        });
        profile.source.capture_mode = crate::models::CaptureMode::SyncOnce;
        let cfg = build_debezium_config(&profile, "http://cdc-message:8081").unwrap();
        assert_eq!(cfg.get("snapshot.mode").unwrap(), "initial_only");
    }

    #[test]
    fn incremental_uses_jdbc_source_not_debezium() {
        let mut profile = profile_with_mapping(TableMapping {
            source_schema: "bookings".into(),
            source_table: "a".into(),
            target_schema: "bookings".into(),
            target_table: "a".into(),
            identical: true,
            columns: vec![],
            pk_columns: vec![],
        });
        profile.source.capture_mode = crate::models::CaptureMode::Incremental;
        profile.source.tables = vec!["bookings.a".into()];
        profile.source.timestamp_column = Some("updated_at".into());
        profile.source.incrementing_column = Some("id".into());
        let src = crate::incremental_cdc::build_jdbc_source_config(
            &profile,
            "http://cdc-message:8081",
            &HashMap::new(),
        )
        .unwrap();
        let sink = crate::incremental_cdc::build_incremental_sink_config(
            &profile,
            "http://cdc-message:8081",
        )
        .unwrap();
        assert_eq!(
            src.get("connector.class").unwrap(),
            "io.confluent.connect.jdbc.JdbcSourceConnector"
        );
        assert_ne!(
            src.get("connector.class").unwrap(),
            "io.debezium.connector.postgresql.PostgresConnector"
        );
        assert_eq!(sink.get("delete.enabled").unwrap(), "false");
        assert!(!sink.get("transforms").unwrap().contains("unwrap"));
    }

    #[test]
    fn identical_tables_keep_default_route() {
        let profile = profile_with_mapping(TableMapping {
            source_schema: "bookings".into(),
            source_table: "a".into(),
            target_schema: "bookings".into(),
            target_table: "a".into(),
            identical: true,
            columns: vec![],
            pk_columns: vec![],
        });
        let cfg = build_jdbc_sink_config(&profile, "http://cdc-message:8081").unwrap();
        assert_eq!(cfg.get("transforms").unwrap(), "unwrap,route");
        assert!(!cfg.contains_key("predicates"));
        assert_eq!(
            cfg.get("value.converter").unwrap(),
            "io.confluent.connect.avro.AvroConverter"
        );
        assert_eq!(
            cfg.get("value.converter.schema.registry.url").unwrap(),
            "http://cdc-message:8081"
        );
    }

    #[test]
    fn remap_table_and_columns_adds_predicates() {
        let profile = profile_with_mapping(TableMapping {
            source_schema: "bookings".into(),
            source_table: "a".into(),
            target_schema: "public".into(),
            target_table: "b".into(),
            identical: false,
            columns: vec![ColumnMapping {
                source: "id".into(),
                sources: vec![],
                target: "ticket_id".into(),
                data_type: "int".into(),
                transform: None,
                transform_args: None,
            }],
            pk_columns: vec![],
        });
        let cfg = build_jdbc_sink_config(&profile, "http://cdc-message:8081").unwrap();
        assert_eq!(cfg.get("transforms").unwrap(), "unwrap,map0,cols0,route");
        assert_eq!(cfg.get("predicates").unwrap(), "p0");
        // Debezium topic shape: {prefix}.{schema}.{table}
        assert_eq!(cfg.get("predicates.p0.pattern").unwrap(), r".*bookings\.a$");
        assert_eq!(cfg.get("transforms.map0.replacement").unwrap(), "b");
        assert_eq!(cfg.get("transforms.cols0.include").unwrap(), "id");
        assert_eq!(cfg.get("transforms.cols0.renames").unwrap(), "id:ticket_id");
        assert!(cfg
            .get("connection.url")
            .unwrap()
            .contains("currentSchema=public"));
        // B-01: the sink table is schema-qualified, not resolved across schemas.
        assert_eq!(cfg.get("table.name.format").unwrap(), "public.${topic}");
    }

    #[test]
    fn sink_table_name_is_qualified_with_the_mapped_target_schema() {
        let profile = profile_with_mapping(TableMapping {
            source_schema: "bookings".into(),
            source_table: "airplanes_data".into(),
            target_schema: "pw_b01".into(),
            target_table: "airplanes_data".into(),
            identical: false,
            columns: vec![],
            pk_columns: vec![],
        });
        let cfg = build_jdbc_sink_config(&profile, "http://cdc-message:8081").unwrap();
        assert_eq!(cfg.get("table.name.format").unwrap(), "pw_b01.${topic}");
    }

    /// B-04: Enable is permission to run, not a Start.
    #[test]
    fn enable_only_resumes_what_disable_paused() {
        use crate::handlers::{enable_effect, EnableEffect};
        let mut p = profile_with_mapping(TableMapping {
            source_schema: "bookings".into(),
            source_table: "a".into(),
            target_schema: "bookings".into(),
            target_table: "a".into(),
            identical: true,
            columns: vec![],
            pk_columns: vec![],
        });

        // Enable never starts a pipeline that is not running, autostart or not.
        for status in [
            ProfileStatus::Draft,
            ProfileStatus::Validated,
            ProfileStatus::Stopped,
            ProfileStatus::Failed,
            ProfileStatus::Paused,
            ProfileStatus::Running,
        ] {
            for autostart in [true, false] {
                p.status = status.clone();
                p.autostart = autostart;
                p.resume_on_enable = false;
                assert_eq!(enable_effect(&p, true), EnableEffect::None, "{status:?}");
            }
        }

        // Disable pauses only a running pipeline.
        p.status = ProfileStatus::Running;
        assert_eq!(enable_effect(&p, false), EnableEffect::Pause);
        for status in [
            ProfileStatus::Draft,
            ProfileStatus::Paused,
            ProfileStatus::Stopped,
        ] {
            p.status = status.clone();
            assert_eq!(enable_effect(&p, false), EnableEffect::None, "{status:?}");
        }

        // Paused by Disable → Enable resumes it.
        p.status = ProfileStatus::Paused;
        p.resume_on_enable = true;
        assert_eq!(enable_effect(&p, true), EnableEffect::Resume);
        // Marker left over on a pipeline that is no longer paused (stopped, failed, …) → nothing.
        for status in [
            ProfileStatus::Stopped,
            ProfileStatus::Failed,
            ProfileStatus::Draft,
        ] {
            p.status = status.clone();
            assert_eq!(enable_effect(&p, true), EnableEffect::None, "{status:?}");
        }
    }

    #[test]
    fn resume_on_enable_is_optional_in_stored_json() {
        let p = profile_with_mapping(TableMapping {
            source_schema: "bookings".into(),
            source_table: "a".into(),
            target_schema: "bookings".into(),
            target_table: "a".into(),
            identical: true,
            columns: vec![],
            pk_columns: vec![],
        });
        let mut v = serde_json::to_value(&p).unwrap();
        // Not written while false, so existing rqlite rows and API clients see no change.
        assert!(v.get("resume_on_enable").is_none());
        // Rows written before the field existed still load.
        v.as_object_mut().unwrap().remove("resume_on_enable");
        let back: CdcProfile = serde_json::from_value(v.clone()).unwrap();
        assert!(!back.resume_on_enable);
        // And true round-trips.
        v["resume_on_enable"] = json!(true);
        let back: CdcProfile = serde_json::from_value(v).unwrap();
        assert!(back.resume_on_enable);
    }

    #[test]
    fn sink_table_name_format_by_target_type() {
        assert_eq!(
            sink_table_name_format("postgres", " analytics ").unwrap(),
            "analytics.${topic}"
        );
        assert_eq!(
            sink_table_name_format("postgresql", "Sales_TH").unwrap(),
            "Sales_TH.${topic}"
        );
        // Non-Postgres targets are unchanged.
        for db in ["mysql", "mariadb", "sqlserver", "oracle"] {
            assert_eq!(sink_table_name_format(db, "x").unwrap(), "${topic}");
        }
        // Names Debezium would split or re-quote are refused, not silently mangled.
        for bad in ["", "  ", "a.b", "we\"ird"] {
            assert!(sink_table_name_format("postgres", bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn quote_pg_ident_doubles_embedded_quotes() {
        assert_eq!(quote_pg_ident("pw_b01"), "\"pw_b01\"");
        assert_eq!(quote_pg_ident("สาขา"), "\"สาขา\"");
        assert_eq!(quote_pg_ident("a\"b"), "\"a\"\"b\"");
    }

    #[test]
    fn leftover_trigger_connectors_use_the_profile_base_name() {
        let mut profile = profile_with_mapping(TableMapping {
            source_schema: "bookings".into(),
            source_table: "a".into(),
            target_schema: "bookings".into(),
            target_table: "a".into(),
            identical: true,
            columns: vec![],
            pk_columns: vec![],
        });
        profile.name = "test01".into();
        profile.connector_name = Some("cdc-test01".into());
        let leftover = leftover_connector_names(&profile);
        assert_eq!(
            leftover,
            vec![
                "cdc-test01-changelog-src".to_string(),
                "cdc-test01-initial-load".to_string(),
                "cdc-test01-join-src".to_string(),
                "cdc-test01-join-sink".to_string(),
            ]
        );
    }
}
