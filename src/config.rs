use std::collections::HashMap;
use std::env;
use std::time::Duration;

/// APP_MODE — the one deployment-mode variable (replaces ORCH_ENV).
/// Production: no ribbon, hardened by default. Maintenance / Enhanced: a corner ribbon in the web UI.
/// Hardening defaults follow the mode (on only for Production); ORCH_REQUIRE_AUTH /
/// ORCH_REQUIRE_PERSISTENCE / ORCH_STRICT_PERSISTENCE override it either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppMode {
    /// Live system in normal service.
    Production,
    /// Stable release, fixes only.
    Maintenance,
    /// Release with new features in development.
    Enhanced,
}

impl AppMode {
    /// Accepts common spellings ("prod", "Maintainance", "enhance", …). Unknown or empty → None.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "production" | "prod" => Some(Self::Production),
            "maintenance" | "maintainance" | "maint" => Some(Self::Maintenance),
            "enhanced" | "enhance" | "enhancement" | "enhancements" => Some(Self::Enhanced),
            _ => None,
        }
    }

    /// APP_MODE, else the retired ORCH_ENV (dev → Enhanced, prod → Production), else Production.
    pub fn resolve(app_mode: Option<&str>, legacy_orch_env: Option<&str>) -> Self {
        if let Some(m) = app_mode.and_then(Self::parse) {
            return m;
        }
        match legacy_orch_env
            .map(|v| v.trim().to_ascii_lowercase())
            .as_deref()
        {
            Some("dev" | "development") => Self::Enhanced,
            _ => Self::Production,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Production => "production",
            Self::Maintenance => "maintenance",
            Self::Enhanced => "enhanced",
        }
    }

    /// Default for ORCH_REQUIRE_AUTH / _PERSISTENCE / ORCH_STRICT_PERSISTENCE when unset.
    pub fn hardened_by_default(&self) -> bool {
        *self == Self::Production
    }
}

#[derive(Clone, Debug)]
pub enum EngineProvider {
    DockerApi,
    Kubernetes,
}

impl EngineProvider {
    fn from_env(value: String) -> Self {
        match value.trim().to_ascii_lowercase().as_str() {
            "kubernetes" => Self::Kubernetes,
            _ => Self::DockerApi,
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::DockerApi => "docker_api",
            Self::Kubernetes => "kubernetes",
        }
    }
}

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub host: String,
    pub port: u16,
    pub enabled: bool,
    pub app_mode: AppMode,
    /// The retired ORCH_ENV, if still set; warned at startup.
    pub legacy_orch_env: Option<String>,
    pub engine_provider: EngineProvider,
    pub container_project_name: String,
    pub managed_containers: Vec<String>,
    pub connect_base_url: String,
    pub redpanda_container: String,
    pub schema_registry_url: Option<String>,
    pub ksql_url: Option<String>,
    /// ORCH_KSQL_ENABLED (default **false**). Off: the KSQL DB API and UI are turned off even if a URL is set.
    pub ksql_enabled: bool,
    /// cdc-wireguard gateway (ADR 0010): ORCH_WIREGUARD_URL / ORCH_WIREGUARD_TOKEN. Unset = no tunnels.
    pub wireguard_url: Option<String>,
    pub wireguard_token: Option<String>,
    /// cdc-sshtunnel gateway (ADR 0020): ORCH_SSHTUNNEL_URL / ORCH_SSHTUNNEL_TOKEN. Unset = no SSH tunnels.
    pub sshtunnel_url: Option<String>,
    pub sshtunnel_token: Option<String>,
    /// Host the tools use to reach SSH forwards (ORCH_SSHTUNNEL_FORWARD_HOST, default cdc-sshtunnel).
    pub sshtunnel_forward_host: String,
    /// Forward port range; must match the gateway's SSHT_FORWARD_PORT_MIN/MAX (default 22000-22999).
    pub sshtunnel_port_min: u16,
    pub sshtunnel_port_max: u16,
    /// Local time for clock windows (Redis auto-restart window): ORCH_TIME_ZONE_OFFSET, e.g.
    /// `+07:00`. Minutes east of UTC; default 0 (UTC).
    pub time_zone_offset_minutes: i32,
    pub command_timeout_secs: u64,
    pub api_token: Option<String>,
    pub jdbc_admin_url: Option<String>,
    pub jdbc_admin_token: Option<String>,
    pub pgcopy_url: Option<String>,
    pub pgcopy_token: Option<String>,
    pub redis_shake_url: Option<String>,
    pub redis_shake_token: Option<String>,
    pub pgloader_url: Option<String>,
    pub pgloader_token: Option<String>,
    pub mongocopy_url: Option<String>,
    pub mongocopy_token: Option<String>,
    pub pgdump_url: Option<String>,
    pub pgdump_token: Option<String>,
    pub rsync_url: Option<String>,
    pub rsync_token: Option<String>,
    /// VECTORSYNC_ENABLED / ORCH_VECTORSYNC_ENABLED (default off): AI vector sync (ADR 0018).
    pub vectorsync_enabled: bool,
    pub vectorsync_url: Option<String>,
    pub vectorsync_token: Option<String>,
    /// How often desired syncs are pushed to cdc-vectorsync (ORCH_VECTORSYNC_RECONCILE_SECS).
    pub vectorsync_reconcile_secs: u64,
    pub rqlite_url: Option<String>,
    pub rqlite_user: Option<String>,
    pub rqlite_pass: Option<String>,
    pub docker_socket_path: String,
    pub log_containers: HashMap<String, String>,
    pub poll_interval: Duration,
    /// How often the slot watcher reads replication slots (`ORCH_SLOT_WATCH_SECS`, ADR 0024).
    pub slot_watch_interval: Duration,
    /// Which pipelines the slot watcher reads (`ORCH_SLOT_WATCH`, ADR 0025).
    pub slot_watch_mode: SlotWatchMode,
    /// Optional Redis URL for durable CDC audit events (`ORCH_AUDIT_REDIS_URL`).
    pub audit_redis_url: Option<String>,
    pub audit_redis_key: String,
    pub audit_redis_max_len: usize,
    pub audit_rqlite_max_rows: usize,
    /// Encrypts notification channel secrets in rqlite (`ORCH_SECRET_KEY`, ADR 0015).
    pub secret_key: Option<crate::secretbox::SecretKey>,
    /// Base URL of the WebUI for links in notifications (`ORCH_PUBLIC_UI_URL`), optional.
    pub public_ui_url: Option<String>,
    /// Per-pipeline latency sampling interval (`ORCH_LATENCY_SAMPLE_SECS`, default 15).
    pub latency_sample_secs: u64,
    /// Kafka bootstrap for the latency sampler (`ORCH_KAFKA_BOOTSTRAP`, default cdc-message:9092).
    pub kafka_bootstrap: String,
    /// Connect `offset.flush.interval.ms`: committed sink offsets trail applied records by up to
    /// this much, so a younger backlog counts as caught up (`ORCH_CONNECT_OFFSET_FLUSH_MS`).
    pub connect_offset_flush_ms: i64,
    /// Copy & Sync timeline (ADR 0009): keep events this many days (ORCH_TOOL_EVENTS_RETENTION_DAYS).
    pub tool_events_retention_days: u32,
    /// …and at most this many rows (ORCH_TOOL_EVENTS_MAX_ROWS).
    pub tool_events_max_rows: usize,
    /// How often the run watcher reads the sidecars' job lists (ORCH_TOOL_EVENTS_POLL_SECS).
    pub tool_events_poll_secs: u64,
    /// How often to check JDBC poll schedules for interval audit events (seconds).
    pub poll_audit_check_secs: u64,
    /// How often the changelog pruner runs (seconds). Per-profile retention window
    /// is set on the source config; this only controls the sweep cadence.
    pub changelog_prune_interval_secs: u64,
    pub history_capacity: usize,
    pub stop_deletes_connector: bool,
    /// When true, refuse to start without a strong API token.
    pub require_auth: bool,
    /// When true, refuse to start / operate without rqlite.
    pub require_persistence: bool,
    /// When true, rqlite read failures do not silently fall back to memory.
    pub strict_persistence: bool,
    pub cors_origins: Vec<String>,
}

impl AppConfig {
    pub fn from_env() -> Self {
        let non_empty = |k: &str| env::var(k).ok().filter(|v| !v.trim().is_empty());
        let legacy_orch_env = non_empty("ORCH_ENV");
        let app_mode =
            AppMode::resolve(non_empty("APP_MODE").as_deref(), legacy_orch_env.as_deref());
        let host = env::var("ORCH_HOST").unwrap_or_else(|_| "0.0.0.0".to_string());
        let port = env::var("ORCH_PORT")
            .ok()
            .and_then(|v| v.parse::<u16>().ok())
            .unwrap_or(9788);
        let enabled = env::var("ORCH_ENABLED")
            .ok()
            .map(|v| {
                matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on"
                )
            })
            .unwrap_or(true);
        let engine_provider = EngineProvider::from_env(
            env::var("ORCH_ENGINE_PROVIDER").unwrap_or_else(|_| "docker_api".to_string()),
        );
        let container_project_name =
            env::var("ORCH_CONTAINER_PROJECT_NAME").unwrap_or_else(|_| "cdc-stack".to_string());
        let managed_containers = env::var("ORCH_MANAGED_CONTAINERS")
            .unwrap_or_else(|_| {
                "cdc-message,cdc-admin,cdc-connect,cdc-ksqldb,cdc-redis,cdc-vector".to_string()
            })
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        let connect_base_url = env::var("ORCH_CONNECT_BASE_URL")
            .unwrap_or_else(|_| "http://localhost:28083".to_string());
        let redpanda_container =
            env::var("ORCH_REDPANDA_CONTAINER").unwrap_or_else(|_| "cdc-message".to_string());
        let schema_registry_url = env::var("ORCH_SCHEMA_REGISTRY_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| Some("http://cdc-message:8081".to_string()));
        let ksql_url = env::var("ORCH_KSQL_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());
        let ksql_enabled = ksql_enabled_from(env::var("ORCH_KSQL_ENABLED").ok().as_deref());
        let wireguard_url = env::var("ORCH_WIREGUARD_URL")
            .ok()
            .map(|v| v.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty());
        let wireguard_token = env::var("ORCH_WIREGUARD_TOKEN")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());
        let sshtunnel_url = env::var("ORCH_SSHTUNNEL_URL")
            .ok()
            .map(|v| v.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty());
        let sshtunnel_token = env::var("ORCH_SSHTUNNEL_TOKEN")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());
        let sshtunnel_forward_host = env::var("ORCH_SSHTUNNEL_FORWARD_HOST")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "cdc-sshtunnel".to_string());
        let sshtunnel_port_min = env::var("ORCH_SSHTUNNEL_PORT_MIN")
            .ok()
            .and_then(|v| v.trim().parse::<u16>().ok())
            .unwrap_or(22000);
        let sshtunnel_port_max = env::var("ORCH_SSHTUNNEL_PORT_MAX")
            .ok()
            .and_then(|v| v.trim().parse::<u16>().ok())
            .filter(|max| *max >= sshtunnel_port_min)
            .unwrap_or(22999.max(sshtunnel_port_min));
        let time_zone_offset_minutes = env::var("ORCH_TIME_ZONE_OFFSET")
            .ok()
            .and_then(|v| parse_utc_offset(&v))
            .unwrap_or(0);
        let command_timeout_secs = env::var("ORCH_COMMAND_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(30);
        let api_token = env::var("ORCH_API_TOKEN")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());

        let jdbc_admin_url = env::var("ORCH_JDBC_ADMIN_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());
        let jdbc_admin_token = env::var("ORCH_JDBC_ADMIN_TOKEN")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());

        let pgcopy_url = env::var("ORCH_PGCOPY_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());
        let pgcopy_token = env::var("ORCH_PGCOPY_TOKEN")
            .ok()
            .or_else(|| env::var("PGCOPY_API_TOKEN").ok())
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());

        let redis_shake_url = env::var("ORCH_REDIS_SHAKE_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());
        let redis_shake_token = env::var("ORCH_REDIS_SHAKE_TOKEN")
            .ok()
            .or_else(|| env::var("REDIS_SHAKE_API_TOKEN").ok())
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());

        let pgloader_url = env::var("ORCH_PGLOADER_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());
        let pgloader_token = env::var("ORCH_PGLOADER_TOKEN")
            .ok()
            .or_else(|| env::var("PGLOADER_API_TOKEN").ok())
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());

        let mongocopy_url = env::var("ORCH_MONGOCOPY_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());
        let mongocopy_token = env::var("ORCH_MONGOCOPY_TOKEN")
            .ok()
            .or_else(|| env::var("MONGOCOPY_API_TOKEN").ok())
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());

        let pgdump_url = env::var("ORCH_PGDUMP_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());
        let pgdump_token = env::var("ORCH_PGDUMP_TOKEN")
            .ok()
            .or_else(|| env::var("PGDUMP_API_TOKEN").ok())
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());

        let rsync_url = env::var("ORCH_RSYNC_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());
        let rsync_token = env::var("ORCH_RSYNC_TOKEN")
            .ok()
            .or_else(|| env::var("RSYNC_API_TOKEN").ok())
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());

        let vectorsync_enabled = ksql_enabled_from(
            env::var("ORCH_VECTORSYNC_ENABLED")
                .or_else(|_| env::var("VECTORSYNC_ENABLED"))
                .ok()
                .as_deref(),
        );
        let vectorsync_url = env::var("ORCH_VECTORSYNC_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());
        let vectorsync_token = env::var("ORCH_VECTORSYNC_TOKEN")
            .ok()
            .or_else(|| env::var("VECTORSYNC_API_TOKEN").ok())
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());
        let vectorsync_reconcile_secs = env::var("ORCH_VECTORSYNC_RECONCILE_SECS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|v| *v >= 5)
            .unwrap_or(30);

        let rqlite_url = env::var("ORCH_RQLITE_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());
        let rqlite_user = env::var("ORCH_RQLITE_USER")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());
        let rqlite_pass = env::var("ORCH_RQLITE_PASS")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());

        let docker_socket_path = env::var("ORCH_DOCKER_SOCKET_PATH")
            .or_else(|_| env::var("DOCKER_SOCKET_PATH"))
            .unwrap_or_else(|_| "/var/run/docker.sock".to_string());

        let mut log_containers = HashMap::new();
        log_containers.insert(
            "connect".to_string(),
            env::var("ORCH_CONTAINER_CONNECT").unwrap_or_else(|_| "cdc-connect".to_string()),
        );
        log_containers.insert(
            "kafka".to_string(),
            env::var("ORCH_CONTAINER_KAFKA").unwrap_or_else(|_| redpanda_container.clone()),
        );
        log_containers.insert(
            "vector".to_string(),
            env::var("ORCH_CONTAINER_VECTOR").unwrap_or_else(|_| "cdc-vector".to_string()),
        );
        log_containers.insert(
            "redis".to_string(),
            env::var("ORCH_CONTAINER_REDIS").unwrap_or_else(|_| "cdc-redis".to_string()),
        );

        let poll_interval_ms = env::var("ORCH_POLL_INTERVAL_MS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(30_000)
            .max(1);
        let slot_watch_secs = env::var("ORCH_SLOT_WATCH_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(60)
            .clamp(15, 3600);
        let slot_watch_mode = SlotWatchMode::parse(env::var("ORCH_SLOT_WATCH").ok().as_deref());
        let audit_redis_url = env::var("ORCH_AUDIT_REDIS_URL")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|s| !s.is_empty());
        let audit_redis_key =
            env::var("ORCH_AUDIT_REDIS_KEY").unwrap_or_else(|_| "cdc:audit:events".to_string());
        let audit_redis_max_len = env::var("ORCH_AUDIT_REDIS_MAX_LEN")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(100_000)
            .max(1_000);
        let poll_audit_check_secs = env::var("ORCH_POLL_AUDIT_CHECK_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(10)
            .max(1);
        let audit_rqlite_max_rows = env::var("ORCH_AUDIT_RQLITE_MAX_ROWS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(200_000)
            .max(1_000);
        let secret_key = match env::var("ORCH_SECRET_KEY") {
            Ok(v) if !v.trim().is_empty() => match crate::secretbox::SecretKey::parse(&v) {
                Ok(k) => Some(k),
                Err(e) => {
                    eprintln!("FATAL: {e}");
                    std::process::exit(1);
                }
            },
            _ => None,
        };
        let public_ui_url = env::var("ORCH_PUBLIC_UI_URL")
            .ok()
            .map(|v| v.trim().trim_end_matches('/').to_string())
            .filter(|v| !v.is_empty());
        let latency_sample_secs = env::var("ORCH_LATENCY_SAMPLE_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(15)
            .clamp(5, 300);
        let kafka_bootstrap = env::var("ORCH_KAFKA_BOOTSTRAP")
            .ok()
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| "cdc-message:9092".to_string());
        let connect_offset_flush_ms = env::var("ORCH_CONNECT_OFFSET_FLUSH_MS")
            .or_else(|_| env::var("CDC_CONNECT_OFFSET_FLUSH_INTERVAL_MS"))
            .ok()
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(60_000)
            .max(0);
        let tool_events_retention_days = env::var("ORCH_TOOL_EVENTS_RETENTION_DAYS")
            .ok()
            .and_then(|v| v.trim().parse::<u32>().ok())
            .unwrap_or(365)
            .max(1);
        let tool_events_max_rows = env::var("ORCH_TOOL_EVENTS_MAX_ROWS")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .unwrap_or(200_000)
            .max(1_000);
        let tool_events_poll_secs = env::var("ORCH_TOOL_EVENTS_POLL_SECS")
            .ok()
            .and_then(|v| v.trim().parse::<u64>().ok())
            .unwrap_or(15)
            .max(5);
        let changelog_prune_interval_secs = env::var("ORCH_CHANGELOG_PRUNE_INTERVAL_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(3_600)
            .max(60);
        let history_capacity = env::var("ORCH_HISTORY_CAPACITY")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(500)
            .max(1);
        let stop_deletes_connector = env::var("ORCH_STOP_DELETES_CONNECTOR")
            .ok()
            .map(|v| {
                matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on"
                )
            })
            .unwrap_or(false);

        // Production defaults: require auth + persistence. Explicit flags override in any mode.
        let hardened = app_mode.hardened_by_default();
        let require_auth = env_truthy("ORCH_REQUIRE_AUTH").unwrap_or(hardened);
        let require_persistence = env_truthy("ORCH_REQUIRE_PERSISTENCE").unwrap_or(hardened);
        let strict_persistence = env_truthy("ORCH_STRICT_PERSISTENCE").unwrap_or(hardened);

        let cors_origins = env::var("ORCH_CORS_ORIGINS")
            .ok()
            .map(|s| {
                s.split(',')
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(ToString::to_string)
                    .collect()
            })
            .unwrap_or_default();

        Self {
            host,
            port,
            enabled,
            app_mode,
            legacy_orch_env,
            engine_provider,
            container_project_name,
            managed_containers,
            connect_base_url,
            redpanda_container,
            schema_registry_url,
            ksql_url,
            ksql_enabled,
            wireguard_url,
            wireguard_token,
            sshtunnel_url,
            sshtunnel_token,
            sshtunnel_forward_host,
            sshtunnel_port_min,
            sshtunnel_port_max,
            time_zone_offset_minutes,
            command_timeout_secs,
            api_token,
            jdbc_admin_url,
            jdbc_admin_token,
            pgcopy_url,
            pgcopy_token,
            redis_shake_url,
            redis_shake_token,
            pgloader_url,
            pgloader_token,
            mongocopy_url,
            mongocopy_token,
            pgdump_url,
            pgdump_token,
            rsync_url,
            rsync_token,
            vectorsync_enabled,
            vectorsync_url,
            vectorsync_token,
            vectorsync_reconcile_secs,
            rqlite_url,
            rqlite_user,
            rqlite_pass,
            docker_socket_path,
            log_containers,
            poll_interval: Duration::from_millis(poll_interval_ms),
            slot_watch_interval: Duration::from_secs(slot_watch_secs),
            slot_watch_mode,
            audit_redis_url,
            audit_redis_key,
            audit_redis_max_len,
            audit_rqlite_max_rows,
            secret_key,
            public_ui_url,
            latency_sample_secs,
            kafka_bootstrap,
            connect_offset_flush_ms,
            tool_events_retention_days,
            tool_events_max_rows,
            tool_events_poll_secs,
            poll_audit_check_secs,
            changelog_prune_interval_secs,
            history_capacity,
            stop_deletes_connector,
            require_auth,
            require_persistence,
            strict_persistence,
            cors_origins,
        }
    }

    pub fn persistence_enabled(&self) -> bool {
        self.rqlite_url.is_some()
    }

    /// Fail fast for production misconfiguration.
    pub fn validate_or_die(&self) {
        if self.require_auth {
            match &self.api_token {
                None => {
                    eprintln!(
                        "FATAL: ORCH_REQUIRE_AUTH=true requires ORCH_API_TOKEN (min 24 chars)"
                    );
                    std::process::exit(1);
                }
                Some(tok) if is_weak_token(tok) => {
                    eprintln!(
                        "FATAL: ORCH_API_TOKEN is weak/placeholder; use a strong secret (>=24 chars)"
                    );
                    std::process::exit(1);
                }
                Some(_) => {}
            }
        } else if self.api_token.is_none() {
            tracing::warn!("ORCH_API_TOKEN unset — all non-health routes are open (dev only)");
        } else if self
            .api_token
            .as_ref()
            .map(|t| is_weak_token(t))
            .unwrap_or(false)
        {
            tracing::warn!("ORCH_API_TOKEN looks weak — do not use in production");
        }

        if self.require_persistence {
            if self.rqlite_url.is_none() {
                eprintln!("FATAL: ORCH_REQUIRE_PERSISTENCE=true requires ORCH_RQLITE_URL");
                std::process::exit(1);
            }
        } else if !self.persistence_enabled() {
            tracing::warn!(
                "ORCH_RQLITE_URL unset — profiles/rules are memory-only and lost on restart"
            );
        }

        if let Some(v) = &self.legacy_orch_env {
            tracing::warn!(
                orch_env = %v,
                app_mode = self.app_mode.as_str(),
                "ORCH_ENV is retired: use APP_MODE=Production|Maintenance|Enhanced only"
            );
        }

        if self.host == "0.0.0.0" && self.require_auth {
            tracing::warn!(
                "ORCH_HOST=0.0.0.0 with auth required — prefer binding to a private interface or publish compose ports as 127.0.0.1 only"
            );
        }
    }
}

/// Feature switches (ORCH_KSQL_ENABLED, ORCH_VECTORSYNC_ENABLED): off unless explicitly turned on
/// (1/true/yes/on). Unset or empty = off.
fn ksql_enabled_from(v: Option<&str>) -> bool {
    matches!(
        v.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("1" | "true" | "yes" | "on")
    )
}

/// Unset or empty → None (compose passes `${VAR:-}` as an empty string; that must mean
/// "use the default", not "false").
fn env_truthy(key: &str) -> Option<bool> {
    env::var(key)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(|v| {
            matches!(
                v.trim().to_ascii_lowercase().as_str(),
                "1" | "true" | "yes" | "on"
            )
        })
}

pub fn is_weak_token(v: &str) -> bool {
    let t = v.trim();
    t.len() < 24
        || t.eq_ignore_ascii_case("replace-with-secure-token")
        || t.eq_ignore_ascii_case("changeme")
        || t.eq_ignore_ascii_case("secret")
        || t.eq_ignore_ascii_case("password")
}

#[cfg(test)]
mod app_mode_tests {
    use super::*;

    #[test]
    fn parses_the_three_modes_in_common_spellings() {
        for v in ["Production", "PRODUCTION", "prod"] {
            assert_eq!(AppMode::parse(v), Some(AppMode::Production), "{v}");
        }
        for v in ["MAINTENANCE", "Maintenance", " maintainance ", "maint"] {
            assert_eq!(AppMode::parse(v), Some(AppMode::Maintenance), "{v}");
        }
        for v in ["ENHANCED", "Enhanced", "enhance", "Enhancement"] {
            assert_eq!(AppMode::parse(v), Some(AppMode::Enhanced), "{v}");
        }
        for v in ["", "dev", "uat", "sit"] {
            assert_eq!(AppMode::parse(v), None, "{v}");
        }
    }

    #[test]
    fn resolves_app_mode_then_retired_orch_env_then_production() {
        assert_eq!(
            AppMode::resolve(Some("Enhanced"), Some("prod")),
            AppMode::Enhanced
        );
        assert_eq!(AppMode::resolve(None, Some("dev")), AppMode::Enhanced);
        assert_eq!(AppMode::resolve(None, Some("prod")), AppMode::Production);
        assert_eq!(AppMode::resolve(Some("bogus"), None), AppMode::Production);
        assert_eq!(AppMode::resolve(None, None), AppMode::Production);
    }

    #[test]
    fn ksql_is_off_unless_turned_on() {
        for v in [
            None,
            Some(""),
            Some("false"),
            Some("0"),
            Some("off"),
            Some("nope"),
        ] {
            assert!(!ksql_enabled_from(v), "{v:?}");
        }
        for v in ["true", "TRUE", "1", "yes", " on "] {
            assert!(ksql_enabled_from(Some(v)), "{v}");
        }
    }

    #[test]
    fn only_production_is_hardened_by_default() {
        assert!(AppMode::Production.hardened_by_default());
        assert!(!AppMode::Maintenance.hardened_by_default());
        assert!(!AppMode::Enhanced.hardened_by_default());
    }
}

/// `+07:00`, `-05:30`, `+7`, `UTC+7` → minutes east of UTC (±14 h at most).
pub fn parse_utc_offset(raw: &str) -> Option<i32> {
    let v = raw
        .trim()
        .trim_start_matches("UTC")
        .trim_start_matches("GMT")
        .trim();
    if v.is_empty() {
        return Some(0);
    }
    let (sign, rest) = match v.as_bytes()[0] {
        b'+' => (1, &v[1..]),
        b'-' => (-1, &v[1..]),
        _ => (1, v),
    };
    let (h, m) = match rest.split_once(':') {
        Some((h, m)) => (h.parse::<i32>().ok()?, m.parse::<i32>().ok()?),
        None => (rest.parse::<i32>().ok()?, 0),
    };
    (0..=14).contains(&h).then_some(())?;
    (0..60).contains(&m).then_some(())?;
    Some(sign * (h * 60 + m))
}

#[cfg(test)]
mod offset_tests {
    #[test]
    fn utc_offsets_parse() {
        assert_eq!(super::parse_utc_offset("+07:00"), Some(420));
        assert_eq!(super::parse_utc_offset("UTC+7"), Some(420));
        assert_eq!(super::parse_utc_offset("-05:30"), Some(-330));
        assert_eq!(super::parse_utc_offset(""), Some(0));
        assert_eq!(super::parse_utc_offset("+15:00"), None);
        assert_eq!(super::parse_utc_offset("abc"), None);
    }
}

/// `ORCH_SLOT_WATCH`: `rules` (default) reads only pipelines a slot alert rule covers;
/// `all` reads every logical pipeline so `/cdc/metrics` reports each slot; `off` reads none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SlotWatchMode {
    #[default]
    Rules,
    All,
    Off,
}

impl SlotWatchMode {
    pub fn parse(v: Option<&str>) -> Self {
        match v.map(|s| s.trim().to_ascii_lowercase()).as_deref() {
            Some("all") => Self::All,
            Some("off" | "false" | "0" | "none") => Self::Off,
            _ => Self::Rules,
        }
    }
}

#[cfg(test)]
mod slot_watch_mode_tests {
    use super::SlotWatchMode;

    #[test]
    fn parses_modes_with_rules_as_default() {
        assert_eq!(SlotWatchMode::parse(None), SlotWatchMode::Rules);
        assert_eq!(SlotWatchMode::parse(Some("ALL")), SlotWatchMode::All);
        assert_eq!(SlotWatchMode::parse(Some(" off ")), SlotWatchMode::Off);
        assert_eq!(SlotWatchMode::parse(Some("bogus")), SlotWatchMode::Rules);
    }
}
