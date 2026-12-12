// State and behaviour of the CDC Pipelines page (pages/pipelines.vue): the list, the detail view,
// the create/edit wizard and their dialogs. Moved out of the page unchanged so the template can be
// split into components (components/pipelines/*), which read it through usePipelinesPageContext().
// Call usePipelinesPage() once, in the page's setup: it registers the page's watchers and hooks.
import type { PipelineDetailAction } from "~/components/PipelineDetail.vue"
import {
  Database,
  Save,
  Tags,
} from "@lucide/vue"
import type {
  CdcProfile,
  ChangeMode,
  ColumnLink,
  DatabaseType,
  GovernanceConfig,
  LakeCatalogType,
  LakeZone,
  PipelinePattern,
  ProfileDlqStatus,
  ProfilePayload,
  Sensitivity,
  SinkErrorPolicy,
  SourceTableColumn,
  TableFormat,
  TableMapping,
  TablePollRule,
} from "~/composables/useProfilesM3"
import { type LatencyCurrent } from "~/utils/latency"
import { formatApiError } from "~/utils/apiError"
import { type ServerInfo } from "~/utils/cdcReadiness"
import { DB_TYPE_OPTIONS, dbIconPath } from "~/utils/dbIcon"
import type { InjectionKey } from "vue"
import type { PipelineSortKey, PipelineViewMode } from "~/composables/usePipelineListView"

export type { PipelineSortKey, PipelineViewMode }

export type WizardStep = "source" | "transform" | "target" | "mapping" | "review"

export type TransformPreset = "none" | "mask_pii" | "normalize_names"

export type MappingMode = "identical" | "custom"

export type CaptureMode = "logical" | "trigger" | "sync_once" | "incremental"

export type CatalogSchema = { name: string; table_count: number }

export type CatalogTable = { schema: string; name: string; row_count?: number | null; primary_key?: string[] }

// Per-table column inspector state (keyed by "schema.table")
export type ColInspect = { cols: SourceTableColumn[]; loading: boolean; error: string; expanded: boolean }

export type LifecycleAction = "start" | "pause" | "resume" | "restart" | "stop"

/** MinIO inside the compose stack's network (default of src/lake.rs); TLS is not used on that network. */
const DEFAULT_LAKE_ENDPOINT = "http://cdc-lake:9000" // NOSONAR(S5332): in-network service, no TLS by design

export function usePipelinesPage() {
  const {
    fetchProfiles,
    createProfile,
    updateProfile,
    deleteProfile,
    fetchProfileSlot,
    fetchDlqStatus,
    validateSource,
    validateTarget,
    checkSourceReadiness,
    dbVersions,
    validateLake,
    browseSourceCatalog,
    browseTargetCatalog,
    inspectSourceTable,
    inspectTargetTable,
    installSourceTriggers,
    sourceTriggerStatus,
    setEnabled,
    runAction,
    resyncProfile,
  } = useProfilesM3()

  const toast = useToast()

  const profiles = ref<CdcProfile[]>([])

  /** True after the first successful list load; tells "loading" from "not found" on the detail page. */
  const profilesLoaded = ref(false)

  const selectedId = ref("")

  const editing = ref(false)

  const step = ref<WizardStep>("source")

  const loading = ref(false)

  const saving = ref(false)

  const deleting = ref(false)

  const pendingDelete = ref<CdcProfile | null>(null)

  // B-02: deleting a pipeline also drops its PostgreSQL replication slot (an orphaned slot keeps WAL
  // until the source disk fills). The dialog shows the slot and offers to keep it.
  const deleteSlot = ref<import("~/composables/useProfilesM3").ProfileSlot | null>(null)

  const deleteSlotLoading = ref(false)

  const keepSlot = ref(false)

  watch(pendingDelete, async (p) => {
    deleteSlot.value = null
    keepSlot.value = false
    if (!p) return
    deleteSlotLoading.value = true
    try {
      deleteSlot.value = await fetchProfileSlot(p.id)
    } catch {
      deleteSlot.value = { applies: true, error: "Could not check the replication slot." }
    } finally {
      deleteSlotLoading.value = false
    }
  })

  const validating = ref(false)

  const error = ref("")

  const sourceValidation = ref<{ valid: boolean; message: string; server?: ServerInfo } | null>(null)

  const targetValidation = ref<{ valid: boolean; message: string; server?: ServerInfo } | null>(null)

  const dlqStatus = ref<ProfileDlqStatus | null>(null)

  const dlqLoading = ref(false)

  const dlqError = ref("")

  /** True when a password is already stored in the saved profile (not re-entered yet). */
  const passwordStored = ref(false)

  const targetPasswordStored = ref(false)

  const dbTypes = DB_TYPE_OPTIONS

  const { tunnelName: sshTunnelName } = useSshTunnels()

  const form = reactive({
    name: "",
    description: "",
    tags: [] as string[],
    pattern: "source_to_target" as PipelinePattern,
    sourceType: "postgres" as DatabaseType,
    host: "",
    port: "5432",
    database: "",
    username: "",
    password: "",
    /** Connection method (ADR 0020): "" = Direct, else SSH tunnel id; host/port are then as seen from the SSH server. */
    sourceSshTunnelId: "",
    schemaMode: "specific_schemas" as "all_schemas" | "specific_schemas",
    tableMode: "all_tables" as "all_tables" | "specific_tables",
    schemas: "",
    tables: "",
    captureMode: "logical" as CaptureMode,
    sinkErrorPolicy: "fail_fast" as SinkErrorPolicy,
    autostart: true,
    streamPlatform: "redpanda" as "kafka" | "redpanda",
    transformPreset: "none" as TransformPreset,
    deliveryMode: "realtime" as "realtime" | "micro_batch",
    intervalSeconds: "",
    fullRefreshMinutes: "",
    changelogRetentionHours: "",
    timestampColumn: "",
    incrementingColumn: "",
    upsertKeyColumns: "",
    tablePoll: [] as TablePollRule[],
    targetName: "",
    targetType: "postgres" as DatabaseType,
    targetHost: "",
    targetPort: "5432",
    targetDatabase: "",
    targetUsername: "",
    targetPassword: "",
    targetSshTunnelId: "",
    mappingMode: "identical" as MappingMode,
    mappings: [] as TableMapping[],
    lakeName: "",
    lakeFormat: "iceberg" as TableFormat,
    lakeZone: "bronze" as LakeZone,
    lakeChangeMode: "changelog" as ChangeMode,
    lakeCatalog: "jdbc" as LakeCatalogType,
    lakeEndpoint: DEFAULT_LAKE_ENDPOINT,
    lakeBucket: "lake",
    lakeRegion: "us-east-1",
    lakeAccessKey: "cdcadmin",
    lakeSecretKey: "",
    lakeWarehouse: "s3://lake/warehouse",
    lakeNamespace: "",
    lakeCatalogUri: "jdbc:postgresql://cdc-postgres-target:5432/demo",
    lakeCatalogUser: "demo",
    lakeCatalogPassword: "",
    domain: "",
    dataset: "",
    sensitivity: "internal" as Sensitivity,
    industryPack: "",
    eventLandIceberg: false,
  })

  const filled = (value: string | number | null | undefined) => String(value ?? "").trim().length > 0

  const textValue = (value: string | number | null | undefined) => String(value ?? "").trim()

  const isEventFirstPattern = (pattern: PipelinePattern) =>
    pattern === "source_to_stream" || pattern === "source_to_lake"

  const forceLogicalCapture = () => {
    if (form.captureMode === "trigger" || form.captureMode === "incremental") {
      form.captureMode = "logical"
    }
  }

  const selectReplicaDestination = () => {
    form.pattern = "source_to_target"
    form.eventLandIceberg = false
  }

  const selectEventDestination = () => {
    if (!isEventFirstPattern(form.pattern)) form.eventLandIceberg = false
    form.pattern = form.eventLandIceberg ? "source_to_lake" : "source_to_stream"
    forceLogicalCapture()
  }

  const selectAnalyticsDestination = () => {
    form.pattern = "source_to_olake"
    form.eventLandIceberg = false
    forceLogicalCapture()
  }

  const setEventLandIceberg = (value: boolean) => {
    form.eventLandIceberg = value
    form.pattern = value ? "source_to_lake" : "source_to_stream"
    forceLogicalCapture()
  }

  const captureIdentityKey = (sourceType: string, host: string, port: string, database: string) =>
    `${sourceType.trim().toLowerCase()}|${host.trim().toLowerCase()}|${port.trim()}|${database.trim().toLowerCase()}`

  const dualCaptureWarning = computed(() => {
    if (!form.host.trim() && !form.database.trim()) return ""
    const identity = captureIdentityKey(form.sourceType, form.host, form.port, form.database)
    const formIsOlake = form.pattern === "source_to_olake"
    for (const existing of profiles.value) {
      if (selectedId.value && existing.id === selectedId.value) continue
      const other = captureIdentityKey(
        existing.source.source_type,
        existing.source.connection.host || "",
        existing.source.connection.port || "",
        existing.source.connection.database || "",
      )
      if (other !== identity) continue
      const otherOlake = existing.pattern === "source_to_olake"
      if (formIsOlake !== otherOlake) {
        return `This source is already captured by “${existing.name}”. One reader per database: Analytics-first (OLake) cannot share a source with replica or Event-first (Debezium).`
      }
    }
    return ""
  })

  const startBlockedReason = (pattern?: string | null) => {
    if (!pattern || pattern === "source_to_target") return ""
    if (pattern === "source_to_olake") {
      return "Analytics-first cannot start yet. Save a draft; the OLake stack is Phase 3."
    }
    return "Event-first start is Phase 2. Database replica can Start now."
  }

  const selected = computed(() => profiles.value.find((profile) => profile.id === selectedId.value) || null)

  const canStartSelected = computed(() => selected.value?.pattern === "source_to_target")

  const supportsCappedTableCopy = computed(() => {
    const mode = String(selected.value?.source?.capture_mode || "").toLowerCase()
    return mode === "trigger" || mode === "incremental"
  })

  const LIVE_CATALOG_TYPES = ["postgres", "postgresql", "mysql", "mariadb", "sqlserver", "mssql", "sqlite", "oracle"]

  const sourceLiveCatalogSupported = computed(() =>
    LIVE_CATALOG_TYPES.includes(form.sourceType.toLowerCase())
  )

  const canBrowseSource = computed(
    () =>
      form.sourceType === "sqlite"
        ? filled(form.database)
        : filled(form.host) &&
          filled(form.port) &&
          filled(form.database) &&
          filled(form.username) &&
          Boolean(selectedId.value || form.password)
  )

  const canContinueSource = computed(
    () =>
      canBrowseSource.value &&
      (form.schemaMode !== "specific_schemas" || filled(form.schemas)) &&
      (form.tableMode !== "specific_tables" || filled(form.tables)) &&
      (form.captureMode !== "trigger" || filled(form.tables)) &&
      (!isIncrementalCapture() || incrementalSourceReady()) &&
      ((form.captureMode !== "incremental" && form.captureMode !== "trigger") || form.deliveryMode !== "micro_batch" || filled(form.intervalSeconds))
  )

  const canContinueTarget = computed(() => {
    if (form.pattern === "source_to_stream" || form.pattern === "source_to_olake") return true
    if (form.pattern === "source_to_lake") {
      return (
        filled(form.lakeEndpoint) &&
        filled(form.lakeBucket) &&
        filled(form.lakeAccessKey) &&
        Boolean(selectedId.value || form.lakeSecretKey) &&
        (form.lakeFormat !== "iceberg" ||
          form.lakeCatalog === "hadoop" ||
          form.lakeCatalog === "glue" ||
          filled(form.lakeCatalogUri))
      )
    }
    // targetName is optional (display label only — auto-derived from host/database)
    return (
      filled(form.targetHost) &&
      filled(form.targetPort) &&
      filled(form.targetDatabase) &&
      filled(form.targetUsername) &&
      Boolean(selectedId.value || form.targetPassword)
    )
  })

  const canTestTarget = computed(() => {
    if (form.pattern === "source_to_stream" || form.pattern === "source_to_olake") return false
    if (form.pattern === "source_to_lake") {
      return filled(form.lakeEndpoint) && filled(form.lakeBucket) && filled(form.lakeAccessKey)
    }
    return (
      filled(form.targetHost) &&
      filled(form.targetPort) &&
      filled(form.targetDatabase) &&
      filled(form.targetUsername)
    )
  })

  const canLoadTargetCatalog = computed(
    () =>
      canTestTarget.value &&
      Boolean(selectedId.value || form.targetPassword || targetPasswordStored.value),
  )

  const syncAutofilledSecrets = () => {
    if (typeof document === "undefined") return
    const targetPassword = document.querySelector<HTMLInputElement>('input[name="targetPassword"]')
    if (targetPassword?.value && !form.targetPassword) form.targetPassword = targetPassword.value
    const lakeSecret = document.querySelector<HTMLInputElement>('input[name="lakeSecretKey"]')
    if (lakeSecret?.value && !form.lakeSecretKey) form.lakeSecretKey = lakeSecret.value
  }

  const mappingValid = (mapping: TableMapping) => {
    if (!filled(mapping.source_table) || !filled(mapping.target_schema) || !filled(mapping.target_table)) return false
    return mapping.columns
      .filter((column) => filled(column.source) || filled(column.target) || filled(column.data_type))
      .every((column) => filled(column.source) && filled(column.target) && filled(column.data_type))
  }

  const mappingKey = (schema: string, table: string) => `${schema}.${table}`.toLowerCase()

  const mappingIsSameName = (mapping: TableMapping) =>
    mapping.source_schema.trim().toLowerCase() === mapping.target_schema.trim().toLowerCase() &&
    mapping.source_table.trim().toLowerCase() === mapping.target_table.trim().toLowerCase() &&
    !mapping.columns.some(
      (column) => filled(column.source) && filled(column.target) && column.source.trim() !== column.target.trim()
    )

  const canContinueMapping = computed(() => {
    if (form.pattern !== "source_to_target") return true
    if (form.tableMode !== "specific_tables" || !form.tables.trim()) return true
    return form.mappings.length > 0 && form.mappings.every(mappingValid)
  })

  const splitList = (value: string) => value.split(",").map((item) => item.trim()).filter(Boolean)

  /** Map incrementing + upsert form fields to API (comma-separated PKs → upsert_key_columns). */
  const isIncrementalCapture = () => String(form.captureMode || "").toLowerCase() === "incremental"

  const upsertKeysFromSource = (source: CdcProfile["source"]) => {
    const cols = source.upsert_key_columns
    if (Array.isArray(cols)) return cols.map((c) => String(c).trim()).filter(Boolean)
    return [] as string[]
  }

  const upsertKeysFromMappings = (mappings: TableMapping[] | undefined) => {
    const seen = new Set<string>()
    const out: string[] = []
    for (const mapping of mappings || []) {
      for (const col of mapping.pk_columns || []) {
        const key = String(col).trim()
        if (!key) continue
        const fold = key.toLowerCase()
        if (seen.has(fold)) continue
        seen.add(fold)
        out.push(key)
      }
    }
    return out
  }

  const upsertKeysForForm = (profile: CdcProfile) => {
    const fromSource = upsertKeysFromSource(profile.source)
    if (fromSource.length) return fromSource.join(", ")
    return upsertKeysFromMappings(profile.flow.mappings).join(", ")
  }

  const qualifiedTableParts = (qualified: string) => {
    const trimmed = qualified.trim()
    const dot = trimmed.indexOf(".")
    if (dot <= 0) {
      return { source_schema: splitList(form.schemas)[0] || "public", source_table: trimmed }
    }
    return { source_schema: trimmed.slice(0, dot), source_table: trimmed.slice(dot + 1) }
  }

  /** Persist upsert PK on flow.mappings when orchestrator build lacks source.upsert_key_columns. */
  const incrementalPkStubMappings = (upsertKeys: string[]) => {
    if (!upsertKeys.length) return [] as TableMapping[]
    const stubs: TableMapping[] = []
    for (const qualified of splitList(form.tables)) {
      const { source_schema, source_table } = qualifiedTableParts(qualified)
      if (!source_table) continue
      const target_schema = source_schema
      const target_table = source_table
      stubs.push({
        source_schema,
        source_table,
        target_schema,
        target_table,
        identical: mappingIsSameName({
          source_schema,
          source_table,
          target_schema,
          target_table,
          identical: true,
          columns: [],
          pk_columns: upsertKeys,
        }),
        columns: [],
        pk_columns: [...upsertKeys],
      })
    }
    return stubs
  }

  const applyIncrementalSourceToForm = (profile: CdcProfile) => {
    const mode = String(profile.source.capture_mode || "").toLowerCase()
    if (mode) form.captureMode = mode as CaptureMode
    form.timestampColumn = profile.source.timestamp_column ?? ""
    form.incrementingColumn = profile.source.incrementing_column ?? ""
    form.upsertKeyColumns = upsertKeysForForm(profile)
    form.tablePoll = [...(profile.source.table_poll ?? [])]
  }

  /** Non-watermark poll rules for tables that are still selected (dropped tables lose their rule). */
  const activeTablePoll = (): TablePollRule[] => {
    const selected = splitList(form.tables).map((t) => t.toLowerCase())
    return form.tablePoll.filter(
      (rule) => rule.strategy !== "watermark" && selected.includes(rule.table.toLowerCase()),
    )
  }

  /** True when every selected table has a rolling-window / full-copy rule (no watermark needed). */
  const everyTableCustomPolled = () => {
    const tables = splitList(form.tables)
    if (!tables.length) return false
    const rules = activeTablePoll()
    return tables.every((t) => rules.some((r) => r.table.toLowerCase() === t.toLowerCase()))
  }

  /** Rolling-window rules missing their date column. */
  const incompleteRollingRules = () =>
    activeTablePoll().filter((r) => r.strategy === "rolling_window" && !filled(r.window_column ?? ""))

  /** Watermark columns are an incremental-only concept; other modes always post them empty. */
  const buildSourceWatermarkFields = () => {
    if (!isIncrementalCapture()) {
      return {
        timestamp_column: null as string | null,
        incrementing_column: null as string | null,
        upsert_key_columns: [] as string[],
      }
    }
    const wm = incrementalWatermarkFields()
    return {
      timestamp_column: textValue(form.timestampColumn) || null,
      incrementing_column: wm.incrementing_column,
      upsert_key_columns: wm.upsert_key_columns,
    }
  }

  const incrementalWatermarkFields = () => {
    const raw = textValue(form.incrementingColumn)
    const upsertExtra = splitList(form.upsertKeyColumns)
    if (!raw) {
      return { incrementing_column: null as string | null, upsert_key_columns: upsertExtra }
    }
    if (raw.includes(",")) {
      const merged = [...splitList(raw), ...upsertExtra]
      const seen = new Set<string>()
      const upsert_key_columns = merged.filter((col) => {
        const key = col.toLowerCase()
        if (seen.has(key)) return false
        seen.add(key)
        return true
      })
      return { incrementing_column: null, upsert_key_columns }
    }
    return { incrementing_column: raw, upsert_key_columns: upsertExtra }
  }

  const incrementalSourceReady = () => {
    if (!filled(form.tables)) return false
    if (incompleteRollingRules().length) return false
    const { incrementing_column, upsert_key_columns } = incrementalWatermarkFields()
    if (everyTableCustomPolled()) {
      // No watermark poll: only the sink upsert key is needed for a replica.
      return form.pattern !== "source_to_target" || upsert_key_columns.length > 0 || Boolean(incrementing_column)
    }
    if (incrementing_column) return true
    if (filled(form.timestampColumn) && upsert_key_columns.length > 0) return true
    if (filled(form.timestampColumn) && form.pattern !== "source_to_target") return true
    return false
  }

  const schemaPickerHint = computed(() => {
    if (form.captureMode === "trigger") {
      return "Select tables to capture, then create a changelog trigger on each. Trigger mode requires an explicit table list."
    }
    if (isIncrementalCapture()) {
      return "Select large tables to poll. Incremental requires an explicit list. Prefer tables that share the same timestamp and PK column names."
    }
    return "Select schemas, then check source tables to capture. Leave tables unchecked to capture every table in a selected schema."
  })

  const incrementalSourceHint = computed(() => {
    if (!isIncrementalCapture() || incrementalSourceReady()) return ""
    if (!filled(form.tables)) return "Select at least one table for incremental capture."
    const missingColumn = incompleteRollingRules()
    if (missingColumn.length) {
      return `Set the date column for the rolling window on ${missingColumn.map((r) => r.table).join(", ")}.`
    }
    if (everyTableCustomPolled()) {
      return "Set Upsert key columns (e.g. BRANCH_NO, PRO_CODE) so the target can upsert the re-read rows."
    }
    if (form.pattern === "source_to_target") {
      if (!filled(form.timestampColumn)) {
        return "For replica: set Timestamp column, then Upsert key columns (e.g. BRANCH_NO, PRO_CODE), or a single numeric Incrementing column."
      }
      return "For replica with a timestamp: set Upsert key columns (comma-separated PK). Numeric-only tables can use Incrementing column instead."
    }
    return "Set a timestamp column and/or incrementing column."
  })

  const catalogSchemas = ref<CatalogSchema[]>([])

  const catalogTables = ref<CatalogTable[]>([])

  const catalogLoading = ref(false)

  const catalogError = ref("")

  const targetCatalogSchemas = ref<CatalogSchema[]>([])

  const targetCatalogTables = ref<CatalogTable[]>([])

  const targetCatalogLoading = ref(false)

  const targetCatalogError = ref("")

  const targetSelectedSchemas = ref<string[]>([])

  const targetTableSearch = ref("")

  const triggerKeys = ref<string[]>([])

  const triggerInstalling = ref("")

  const triggerMessage = ref("")

  const triggerError = ref("")

  const triggerSql = ref("")

  const triggerPreviewTables = ref<string[]>([])

  const tableSearch = ref("")

  const countRefreshing = ref(false)

  const lastCountAt = ref<number | null>(null)

  const countDeltas = ref<Record<string, number>>({})

  const inspectTable = ref<{ side: "source" | "target"; schema: string; name: string } | null>(null)

  const structureDiff = ref<{ source_schema: string; source_table: string; target_schema: string; target_table: string } | null>(null)

  // Mapping step: generate/run CREATE TABLE scripts for target tables that do not exist yet.
  const ddlTables = ref<Array<{ source_schema: string; source_table: string; target_schema: string; target_table: string }> | null>(null)

  const mappingBulkSchema = ref("")

  const mappingSearch = ref("")

  const colInspectCache = reactive<Record<string, ColInspect>>({})

  const colKey = (schema: string, table: string) => `${schema}.${table}`

  const ensureColInspect = async (
    schema: string,
    table: string,
    side: "source" | "target"
  ) => {
    const key = colKey(schema, table)
    if (!colInspectCache[key]) {
      colInspectCache[key] = { cols: [], loading: false, error: "", expanded: true }
    }
    const entry = colInspectCache[key]
    if (entry.cols.length || entry.loading) return
    entry.loading = true
    entry.error = ""
    try {
      const payload = buildPayload()
      const profileId = selectedId.value || undefined
      let result
      if (side === "source") {
        result = await inspectSourceTable({ source: payload.source, schema, name: table, limit: 0, profile_id: profileId })
      } else {
        const target = payload.target
        if (!target) return
        result = await inspectTargetTable({ target, schema, name: table, limit: 0, profile_id: profileId })
      }
      entry.cols = result.columns
    } catch (e: any) {
      entry.error = formatApiError(e, "Failed to load columns")
    } finally {
      entry.loading = false
    }
  }

  const toggleColExpand = (schema: string, table: string) => {
    const key = colKey(schema, table)
    if (!colInspectCache[key]) {
      colInspectCache[key] = { cols: [], loading: false, error: "", expanded: true }
    } else {
      colInspectCache[key].expanded = !colInspectCache[key].expanded
    }
  }

  const openStructureDiff = (mapping: { source_schema: string; source_table: string; target_schema: string; target_table: string }) => {
    structureDiff.value = {
      source_schema: mapping.source_schema,
      source_table: mapping.source_table,
      target_schema: mapping.target_schema || mapping.source_schema,
      target_table: mapping.target_table || mapping.source_table,
    }
  }

  const openColMapper = (mapping: { source_schema: string; source_table: string; target_schema: string; target_table: string }) => {
    toggleColExpand(mapping.source_schema, mapping.source_table)
    const nowExpanded = colInspectCache[colKey(mapping.source_schema, mapping.source_table)]?.expanded
    if (nowExpanded) {
      void ensureColInspect(mapping.source_schema, mapping.source_table, "source")
      if (filled(mapping.target_table) && canTestTarget.value) {
        const tSchema = mapping.target_schema || mapping.source_schema
        const tTable = mapping.target_table || mapping.source_table
        void ensureColInspect(tSchema, tTable, "target")
      }
    }
  }

  // Get column links for a mapping row (initialise from existing columns if needed)
  const getColumnLinks = (mapping: TableMapping): ColumnLink[] => {
    if (mapping.column_links) return mapping.column_links
    // Migrate old `columns` array to column_links
    return (mapping.columns || []).map((c) => ({
      id: domId("lnk"),
      sources: c.sources?.length ? c.sources : [c.source].filter(Boolean),
      target: c.target,
      fn: c.transform ?? null,
      fn_args: (c.transform_args as Record<string, unknown>) ?? {},
    }))
  }

  const setColumnLinks = (mapping: TableMapping, links: ColumnLink[]) => {
    mapping.column_links = links
  }

  let countPollTimer: ReturnType<typeof setInterval> | null = null

  let deltaClearTimer: ReturnType<typeof setTimeout> | null = null

  let statusPollTimer: ReturnType<typeof setInterval> | null = null

  const selectedSchemaNames = computed({
    get: () => splitList(form.schemas),
    set: (names: string[]) => {
      form.schemas = names.join(", ")
    },
  })

  const selectedTableKeys = computed({
    get: () => splitList(form.tables),
    set: (keys: string[]) => {
      form.tables = keys.join(", ")
      form.tableMode = keys.length ? "specific_tables" : "all_tables"
    },
  })

  const tableSelectionHint = computed(() => {
    if (selectedTableKeys.value.length) {
      return `${selectedTableKeys.value.length} table(s) selected for capture.`
    }
    if (form.captureMode === "trigger") return "Select tables, then create a trigger on each one."
    if (isIncrementalCapture()) return "Select tables to poll on the watermark column."
    return "All tables in the selected schema(s) will be captured."
  })

  const schemaOptions = computed(() =>
    [...new Set(catalogSchemas.value.map((item) => item.name))].sort((a, b) => a.localeCompare(b))
  )

  const tablesForSelectedSchemas = computed(() => {
    const schemas = new Set(selectedSchemaNames.value)
    if (!schemas.size) return []
    const search = tableSearch.value.trim().toLowerCase()
    return catalogTables.value.filter((table) => {
      if (!schemas.has(table.schema)) return false
      if (!search) return true
      return `${table.schema}.${table.name}`.toLowerCase().includes(search)
    })
  })

  const tablesGrouped = computed(() => {
    const groups = new Map<string, CatalogTable[]>()
    for (const table of tablesForSelectedSchemas.value) {
      const list = groups.get(table.schema) || []
      list.push(table)
      groups.set(table.schema, list)
    }
    return [...groups.entries()].map(([schema, tables]) => ({ schema, tables }))
  })

  const targetSchemaOptions = computed(() =>
    [...new Set(targetCatalogSchemas.value.map((item) => item.name))].sort((a, b) => a.localeCompare(b))
  )

  const tablesForSelectedTargetSchemas = computed(() => {
    const schemas = new Set(targetSelectedSchemas.value)
    if (!schemas.size) return []
    const search = targetTableSearch.value.trim().toLowerCase()
    return targetCatalogTables.value.filter((table) => {
      if (!schemas.has(table.schema)) return false
      if (!search) return true
      return `${table.schema}.${table.name}`.toLowerCase().includes(search)
    })
  })

  const targetTablesGrouped = computed(() => {
    const groups = new Map<string, CatalogTable[]>()
    for (const table of tablesForSelectedTargetSchemas.value) {
      const list = groups.get(table.schema) || []
      list.push(table)
      groups.set(table.schema, list)
    }
    return [...groups.entries()].map(([schema, tables]) => ({ schema, tables }))
  })

  const qualifiedKey = (schema: string, name: string) => `${schema}.${name}`

  const formatRecordCount = (count: number | null | undefined) => {
    if (count == null || Number.isNaN(Number(count))) return "—"
    const n = Math.max(0, Math.trunc(Number(count)))
    return `${n.toLocaleString()} ${n === 1 ? "record" : "records"}`
  }

  const countDeltaFor = (schema: string, name: string) => countDeltas.value[qualifiedKey(schema, name)] || 0

  const lastCountLabel = computed(() => {
    if (!lastCountAt.value) return ""
    return `Counts updated ${new Date(lastCountAt.value).toLocaleTimeString()}`
  })

  const formatPrimaryKey = (keys?: string[]) => {
    if (!keys?.length) return "No PK"
    return keys.length === 1 ? `PK ${keys[0]}` : `PK ${keys.join(", ")}`
  }

  const isSchemaSelected = (name: string) => selectedSchemaNames.value.includes(name)

  const isTableSelected = (schema: string, name: string) => {
    const key = qualifiedKey(schema, name)
    return selectedTableKeys.value.includes(key)
  }

  const tableCountFor = (schema: string) =>
    catalogSchemas.value.find((item) => item.name === schema)?.table_count
    ?? catalogTables.value.filter((t) => t.schema === schema).length

  const targetTableCountFor = (schema: string) =>
    targetCatalogSchemas.value.find((item) => item.name === schema)?.table_count
    ?? targetCatalogTables.value.filter((t) => t.schema === schema).length

  const isTargetSchemaSelected = (name: string) => targetSelectedSchemas.value.includes(name)

  const toggleTargetSchema = (name: string) => {
    const selected = new Set(targetSelectedSchemas.value)
    if (selected.has(name)) selected.delete(name)
    else selected.add(name)
    targetSelectedSchemas.value = [...selected]
  }

  const toggleSchema = (name: string) => {
    form.schemaMode = "specific_schemas"
    const selected = new Set(selectedSchemaNames.value)
    if (selected.has(name)) {
      selected.delete(name)
      selectedTableKeys.value = selectedTableKeys.value.filter((key) => {
        const schema = key.includes(".") ? key.slice(0, key.lastIndexOf(".")) : ""
        return schema !== name
      })
    } else {
      selected.add(name)
    }
    selectedSchemaNames.value = [...selected]
  }

  const toggleTable = (schema: string, name: string) => {
    const key = qualifiedKey(schema, name)
    const selected = new Set(selectedTableKeys.value)
    if (isTableSelected(schema, name)) {
      for (const item of [...selected]) {
        if (item.toLowerCase() === key.toLowerCase() || item.toLowerCase() === name.toLowerCase()) {
          selected.delete(item)
        }
      }
    } else {
      selected.add(key)
      if (!isSchemaSelected(schema)) {
        selectedSchemaNames.value = [...selectedSchemaNames.value, schema]
      }
    }
    selectedTableKeys.value = [...selected]
  }

  const selectAllVisibleTables = () => {
    const selected = new Set(selectedTableKeys.value)
    for (const table of tablesForSelectedSchemas.value) {
      selected.add(qualifiedKey(table.schema, table.name))
    }
    selectedTableKeys.value = [...selected]
  }

  const clearVisibleTables = () => {
    const visible = new Set(
      tablesForSelectedSchemas.value.map((table) => qualifiedKey(table.schema, table.name).toLowerCase())
    )
    selectedTableKeys.value = selectedTableKeys.value.filter(
      (key) => !visible.has(key.toLowerCase())
    )
  }

  const isTriggerInstalled = (schema: string, name: string) =>
    triggerKeys.value.some((item) => item.toLowerCase() === qualifiedKey(schema, name).toLowerCase())

  const applyTriggerStatus = (tables: Array<{ schema: string; name: string; installed: boolean }>) => {
    triggerKeys.value = tables
      .filter((table) => table.installed)
      .map((table) => qualifiedKey(table.schema, table.name))
  }

  const loadTriggerStatus = async () => {
    if (form.captureMode !== "trigger" || !canBrowseSource.value) return
    try {
      const result = await sourceTriggerStatus({
        source: buildPayload().source,
        tables: selectedTableKeys.value,
        profile_id: selectedId.value || undefined,
      })
      applyTriggerStatus(result.tables || [])
    } catch {
      /* status is optional until install */
    }
  }

  const requestTriggerPreview = (tables: string[]) => {
    if (form.captureMode !== "trigger") return
    const qualified = [...new Set(tables.map((item) => item.trim()).filter(Boolean))]
    if (!qualified.length) {
      triggerError.value = "Select at least one table, then create its trigger."
      return
    }
    triggerError.value = ""
    triggerMessage.value = ""
    triggerPreviewTables.value = qualified
  }

  const installTriggers = async (tables: string[]) => {
    if (form.captureMode !== "trigger") return
    const qualified = [...new Set(tables.map((item) => item.trim()).filter(Boolean))]
    if (!qualified.length) {
      triggerError.value = "Select at least one table, then create its trigger."
      return
    }
    triggerInstalling.value = qualified.length === 1 ? qualified[0] : "*"
    triggerError.value = ""
    triggerMessage.value = ""
    triggerSql.value = ""
    try {
      const result = await installSourceTriggers({
        source: buildPayload().source,
        tables: qualified,
        profile_id: selectedId.value || undefined,
      })
      triggerMessage.value = result.message
      triggerSql.value = result.sql || ""
      if (result.executed !== false) toast.success(result.message)
      else toast.warning(result.message)
      await loadTriggerStatus()
      triggerPreviewTables.value = []
    } catch (e: any) {
      triggerError.value = formatApiError(e, "Failed to create changelog triggers")
    } finally {
      triggerInstalling.value = ""
    }
  }

  const confirmTriggerPreview = () => installTriggers(triggerPreviewTables.value)

  const installTableTrigger = (schema: string, name: string) => {
    const key = qualifiedKey(schema, name)
    if (!isTableSelected(schema, name)) toggleTable(schema, name)
    return requestTriggerPreview([key])
  }

  const loadSourceCatalog = async () => {
    if (!canBrowseSource.value) return
    if (!sourceLiveCatalogSupported.value) {
      catalogSchemas.value = []
      catalogTables.value = []
      catalogError.value = ""
      return
    }
    catalogLoading.value = true
    catalogError.value = ""
    try {
      const profileId = selectedId.value || undefined
      // Browse every schema, not just the saved selection: when editing a pipeline the
      // payload carries its selected schemas, which the API treats as a filter — the
      // picker would then show only what is already chosen. Selection state lives in the form.
      const result = await browseSourceCatalog({ ...buildPayload().source, schemas: [], profile_id: profileId })
      catalogSchemas.value = result.schemas || []
      catalogTables.value = result.tables || []
      countDeltas.value = {}
      lastCountAt.value = Date.now()
      if (!catalogSchemas.value.length) {
        catalogError.value = result.message || "No schemas found."
      }
      await loadTriggerStatus()
    } catch (e: any) {
      catalogSchemas.value = []
      catalogTables.value = []
      catalogError.value = formatApiError(e, "Failed to load schemas and tables")
    } finally {
      catalogLoading.value = false
    }
  }

  const loadTargetCatalog = async () => {
    syncAutofilledSecrets()
    if (!canLoadTargetCatalog.value) {
      if (canTestTarget.value) {
        targetCatalogError.value = "Enter the target password or save a draft first so credentials are stored."
      }
      return
    }
    const payload = buildPayload().target
    if (!payload) return
    targetCatalogLoading.value = true
    targetCatalogError.value = ""
    try {
      const profileId = selectedId.value || undefined
      const result = await browseTargetCatalog({ ...payload, profile_id: profileId })
      targetCatalogSchemas.value = result.schemas || []
      targetCatalogTables.value = result.tables || []
      targetSelectedSchemas.value = targetSelectedSchemas.value.filter((name) =>
        targetCatalogSchemas.value.some((schema) => schema.name.toLowerCase() === name.toLowerCase())
      )
      if (!targetSelectedSchemas.value.length && targetCatalogSchemas.value.length) {
        const withTables = targetCatalogSchemas.value.filter((schema) => schema.table_count > 0)
        targetSelectedSchemas.value = (withTables.length ? withTables : targetCatalogSchemas.value).map(
          (schema) => schema.name,
        )
      }
      if (!targetCatalogSchemas.value.length) {
        targetCatalogError.value = result.message || "No schemas found."
      }
    } catch (e: any) {
      targetCatalogSchemas.value = []
      targetCatalogTables.value = []
      targetCatalogError.value = formatApiError(e, "Failed to load target schemas and tables")
    } finally {
      targetCatalogLoading.value = false
    }
  }

  const applyCountUpdates = (nextTables: CatalogTable[]) => {
    const keyOf = (table: CatalogTable) => `${table.schema}.${table.name}`.toLowerCase()
    const byKey = new Map(nextTables.map((table) => [keyOf(table), table]))
    const deltas: Record<string, number> = {}
    const merged = catalogTables.value.map((table) => {
      const fresh = byKey.get(keyOf(table))
      if (!fresh || fresh.row_count == null) return table
      if (table.row_count != null && Number(table.row_count) !== Number(fresh.row_count)) {
        deltas[qualifiedKey(table.schema, table.name)] = Number(fresh.row_count) - Number(table.row_count)
      }
      return { ...table, row_count: fresh.row_count, primary_key: fresh.primary_key?.length ? fresh.primary_key : table.primary_key }
    })
    for (const table of nextTables) {
      if (!merged.some((item) => keyOf(item) === keyOf(table))) merged.push(table)
    }
    catalogTables.value = merged
    lastCountAt.value = Date.now()
    if (!Object.keys(deltas).length) return
    countDeltas.value = { ...countDeltas.value, ...deltas }
    if (deltaClearTimer) clearTimeout(deltaClearTimer)
    deltaClearTimer = setTimeout(() => {
      countDeltas.value = {}
    }, 5000)
  }

  const refreshTableCounts = async (silent = false) => {
    if (!canBrowseSource.value || !sourceLiveCatalogSupported.value || catalogLoading.value || countRefreshing.value) return
    countRefreshing.value = true
    try {
      // Counts only for the selected schemas (cheap); keep the full schema list from loadSourceCatalog.
      const result = await browseSourceCatalog({ ...buildPayload().source, profile_id: selectedId.value || undefined })
      applyCountUpdates(result.tables || [])
      const fresh = new Map((result.schemas || []).map((schema) => [schema.name, schema]))
      catalogSchemas.value = catalogSchemas.value.map((schema) => ({ ...schema, ...(fresh.get(schema.name) ?? {}) }))
    } catch (e: any) {
      if (!silent) catalogError.value = formatApiError(e, "Failed to refresh record counts")
    } finally {
      countRefreshing.value = false
    }
  }

  const resetCatalog = () => {
    catalogSchemas.value = []
    catalogTables.value = []
    catalogError.value = ""
    tableSearch.value = ""
    countDeltas.value = {}
    lastCountAt.value = null
    countRefreshing.value = false
    inspectTable.value = null
    structureDiff.value = null
    ddlTables.value = null
    triggerKeys.value = []
    triggerInstalling.value = ""
    triggerMessage.value = ""
    triggerError.value = ""
    triggerSql.value = ""
    triggerPreviewTables.value = []
    targetCatalogSchemas.value = []
    targetCatalogTables.value = []
    targetCatalogError.value = ""
    targetSelectedSchemas.value = []
    targetTableSearch.value = ""
  }

  const transformCatalog: Array<{
    value: TransformPreset
    title: string
    description: string
  }> = [
    { value: "none", title: "None", description: "Pass events through without an SMT." },
    { value: "mask_pii", title: "PII mask", description: "Partially mask email and phone fields." },
    { value: "normalize_names", title: "Normalize names", description: "Title-case name fields in the event." },
  ]

  const captureModeCatalog: Array<{
    value: CaptureMode
    title: string
    description: string
  }> = [
    {
      value: "logical",
      title: "CDC (WAL)",
      description: "Ongoing change capture from the transaction log. PostgreSQL needs wal_level=logical.",
    },
    {
      value: "trigger",
      title: "Trigger",
      description: "Table triggers write a changelog when WAL/binlog CDC is not available. Works across the supported database types.",
    },
    {
      value: "sync_once",
      title: "One-time sync",
      description: "Copy current rows once, then stop. No ongoing CDC after the snapshot finishes.",
    },
    {
      value: "incremental",
      title: "Incremental",
      description: "Poll tables on updated_at / id. No WAL, no triggers. Best for large tables. Hard deletes are not captured.",
    },
  ]

  const captureModeCaption = computed(
    () => captureModeCatalog.find((item) => item.value === form.captureMode)?.title || "CDC (WAL)"
  )

  const buildTransforms = (): ProfilePayload["flow"]["transforms"] => {
    if (form.transformPreset === "mask_pii") {
      return [{ name: "std_mask_pii", enabled: true, config: { strategy: "partial_mask", fields: "email,phone" } }]
    }
    if (form.transformPreset === "normalize_names") {
      return [{ name: "std_normalize_name", enabled: true, config: { mode: "title_case" } }]
    }
    return []
  }

  const presetFromProfile = (profile: CdcProfile): TransformPreset => {
    const name = profile.flow.transforms.find((item) => item.enabled)?.name || ""
    if (name.includes("mask")) return "mask_pii"
    if (name.includes("normalize")) return "normalize_names"
    return "none"
  }

  const buildLakePayload = (): NonNullable<ProfilePayload["lake"]> => ({
    name: textValue(form.lakeName) || `${textValue(form.name) || "pipeline"}-lake`,
    table_format: form.lakeFormat,
    zone: form.lakeZone,
    change_mode: form.lakeChangeMode,
    catalog_type: form.lakeCatalog,
    namespace: textValue(form.lakeNamespace),
    warehouse: textValue(form.lakeWarehouse),
    connection: {
      endpoint: textValue(form.lakeEndpoint),
      bucket: textValue(form.lakeBucket),
      region: textValue(form.lakeRegion) || "us-east-1",
      access_key: textValue(form.lakeAccessKey),
      secret_key: form.lakeSecretKey,
      catalog_uri: textValue(form.lakeCatalogUri),
      catalog_user: textValue(form.lakeCatalogUser),
      catalog_password: form.lakeCatalogPassword,
    },
  })

  const buildGovernance = (): GovernanceConfig => ({
    domain: textValue(form.domain),
    dataset: textValue(form.dataset) || textValue(form.name),
    sensitivity: form.sensitivity,
    industry_pack: textValue(form.industryPack) || null,
    pii_fields: [],
  })

  const optionalPositiveInt = (value: string): number | null => {
    const n = Number(value)
    if (!Number.isFinite(n) || n <= 0) return null
    return Math.floor(n)
  }

  /** SSH connection method keys; the orchestrator turns host/port into the cdc-sshtunnel forward. */
  const sshConnectionFields = (tunnelId: string, host: string, port: string): Record<string, string> =>
    tunnelId
      ? { ssh_tunnel_id: tunnelId, ssh_remote_host: textValue(host), ssh_remote_port: textValue(port) }
      : {}

  const buildPayload = (): ProfilePayload => {
    // The picked capture mode is authoritative. Watermark columns linger in the form
    // after switching away from Incremental (they are re-hydrated on every save), and
    // used to flip the saved mode back to incremental — e.g. One-time sync came back
    // as Incremental on the next edit.
    const incrementalCapture = isIncrementalCapture()
    const watermarks = buildSourceWatermarkFields()
    return {
    name: textValue(form.name),
    description: textValue(form.description),
    tags: [...form.tags],
    pattern: form.pattern,
    stream_platform: form.pattern === "source_to_stream" ? form.streamPlatform : null,
    transform_strategy: form.transformPreset === "none" ? "none" : "predefined",
    sink_error_policy: form.sinkErrorPolicy,
    autostart: form.autostart,
    source: {
      source_type: form.sourceType,
      connection: {
        host: textValue(form.host),
        port: textValue(form.port),
        database: textValue(form.database),
        username: textValue(form.username),
        password: form.password,
        ...sshConnectionFields(form.sourceSshTunnelId, form.host, form.port),
      },
      schema_mode: form.schemaMode,
      table_mode:
        form.captureMode === "trigger" || incrementalCapture ? "specific_tables" : form.tableMode,
      capture_mode: form.captureMode,
      schemas: form.schemaMode === "specific_schemas" ? splitList(form.schemas) : [],
      tables:
        form.tableMode === "specific_tables" ||
        form.captureMode === "trigger" ||
        incrementalCapture
          ? splitList(form.tables)
          : [],
      changelog_retention_hours:
        form.captureMode === "trigger" ? optionalPositiveInt(form.changelogRetentionHours) : null,
      timestamp_column: watermarks.timestamp_column,
      incrementing_column: watermarks.incrementing_column,
      upsert_key_columns: watermarks.upsert_key_columns,
      table_poll: incrementalCapture ? activeTablePoll() : [],
    },
    target:
      form.pattern === "source_to_target"
        ? {
            name: textValue(form.targetName),
            target_type: form.targetType,
            connection: {
              host: textValue(form.targetHost),
              port: textValue(form.targetPort),
              database: textValue(form.targetDatabase),
              username: textValue(form.targetUsername),
              password: form.targetPassword,
              ...sshConnectionFields(form.targetSshTunnelId, form.targetHost, form.targetPort),
            },
          }
        : null,
    lake: form.pattern === "source_to_lake" ? buildLakePayload() : null,
    governance: buildGovernance(),
    flow: {
      transforms: buildTransforms(),
      schedule: {
        delivery_mode: form.deliveryMode,
        interval_seconds: form.deliveryMode === "micro_batch" ? optionalPositiveInt(form.intervalSeconds) : null,
        full_refresh_minutes: optionalPositiveInt(form.fullRefreshMinutes),
      },
      mappings: (() => {
        if (form.pattern !== "source_to_target") return []
        const upsertKeys = watermarks.upsert_key_columns
        const pkStubs = incrementalCapture ? incrementalPkStubMappings(upsertKeys) : []
        const includeMappings =
          form.mappingMode === "custom" ||
          form.mappings.some((mapping) => (mapping.pk_columns ?? []).length > 0) ||
          pkStubs.length > 0
        if (!includeMappings) return []
        const byKey = new Map<string, TableMapping>()
        for (const mapping of form.mappings) {
          if (!filled(mapping.source_table) || !filled(mapping.target_table)) continue
          byKey.set(mappingKey(mapping.source_schema, mapping.source_table), mapping)
        }
        for (const stub of pkStubs) {
          const key = mappingKey(stub.source_schema, stub.source_table)
          const existing = byKey.get(key)
          if (existing) {
            if (!(existing.pk_columns ?? []).length) existing.pk_columns = stub.pk_columns
          } else {
            byKey.set(key, stub)
          }
        }
        return [...byKey.values()].map((mapping) => {
                // Serialize column_links → backend ColumnMapping[]
                const links = mapping.column_links ?? []
                const columns = links
                  .filter((lnk) => lnk.sources.length && lnk.target)
                  .map((lnk) => ({
                    source: lnk.sources[0] ?? "",
                    sources: lnk.sources.length > 1 ? lnk.sources : [],
                    target: lnk.target,
                    data_type: "",
                    transform: lnk.fn ?? undefined,
                    transform_args: Object.keys(lnk.fn_args).length ? lnk.fn_args : undefined,
                  }))
                const pkRaw = (mapping.pk_columns ?? []).join(",")
                const pk_columns = pkRaw
                  .split(",")
                  .map((c) => c.trim())
                  .filter(Boolean)
                return {
                  source_schema: mapping.source_schema,
                  source_table: mapping.source_table,
                  target_schema: mapping.target_schema,
                  target_table: mapping.target_table,
                  identical: mappingIsSameName(mapping),
                  columns,
                  ...(pk_columns.length ? { pk_columns } : {}),
                }
              })
      })(),
    },
    }
  }

  const resetForm = () => {
    selectedId.value = ""
    editing.value = true
    // A new pipeline belongs to the list, not to the detail page it was started from.
    if (detailId.value) void router.replace({ query: withoutDetail() })
    step.value = "source"
    sourceValidation.value = null
    targetValidation.value = null
    passwordStored.value = false
    targetPasswordStored.value = false
    resetCatalog()
    Object.assign(form, {
      name: "",
      description: "",
      tags: [],
      pattern: "source_to_target",
      sourceType: "postgres",
      host: "cdc-postgres-source",
      port: "5432",
      database: "demo",
      username: "demo",
      password: "",
      sourceSshTunnelId: "",
      schemaMode: "specific_schemas",
      tableMode: "all_tables",
      schemas: "",
      tables: "",
      captureMode: "logical",
      sinkErrorPolicy: "fail_fast",
      transformPreset: "none",
      streamPlatform: "redpanda",
      deliveryMode: "realtime",
      intervalSeconds: "",
      fullRefreshMinutes: "",
      changelogRetentionHours: "",
      timestampColumn: "",
      incrementingColumn: "",
      upsertKeyColumns: "",
    tablePoll: [] as TablePollRule[],
      targetName: "",
      targetType: "postgres",
      targetHost: "cdc-postgres-target",
      targetPort: "5432",
      targetDatabase: "demo",
      targetUsername: "demo",
      targetPassword: "",
      targetSshTunnelId: "",
      mappingMode: "identical",
      mappings: [],
      lakeName: "",
      lakeFormat: "iceberg",
      lakeZone: "bronze",
      lakeChangeMode: "changelog",
      lakeCatalog: "jdbc",
      lakeEndpoint: DEFAULT_LAKE_ENDPOINT,
      lakeBucket: "lake",
      lakeRegion: "us-east-1",
      lakeAccessKey: "cdcadmin",
      lakeSecretKey: "",
      lakeWarehouse: "s3://lake/warehouse",
      lakeNamespace: "",
      lakeCatalogUri: "jdbc:postgresql://cdc-postgres-target:5432/demo",
      lakeCatalogUser: "demo",
      lakeCatalogPassword: "",
      domain: "",
      dataset: "",
      sensitivity: "internal",
      industryPack: "",
      eventLandIceberg: false,
      autostart: true,
    })
  }

  const payloadFromProfile = (profile: CdcProfile): ProfilePayload => ({
    name: profile.name,
    description: profile.description || "",
    tags: profile.tags ?? [],
    pattern: profile.pattern,
    stream_platform: profile.stream_platform ?? null,
    transform_strategy: profile.transform_strategy,
    sink_error_policy: profile.sink_error_policy,
    autostart: profile.autostart !== false,
    source: profile.source,
    target: profile.target ?? null,
    lake: profile.lake ?? null,
    governance: profile.governance,
    flow: profile.flow,
  })

  const persistAutostart = async (autostart: boolean) => {
    if (!selected.value) return
    try {
      await updateProfile(selected.value.id, { ...payloadFromProfile(selected.value), autostart })
      toast.success(autostart ? "Autostart enabled." : "Manual start after restart.")
      await load()
    } catch (e: any) {
      error.value = formatApiError(e, "Failed to update autostart")
    }
  }

  const tagsSaving = ref(false)

  const persistTags = async (tags: string[]) => {
    if (!selected.value) return
    tagsSaving.value = true
    try {
      await updateProfile(selected.value.id, { ...payloadFromProfile(selected.value), tags })
      toast.success(tags.length ? "Tags saved." : "Tags cleared.")
      await load()
    } catch (e: any) {
      toast.error(formatApiError(e, "Failed to save tags"))
    } finally {
      tagsSaving.value = false
    }
  }

  const editSelected = () => {
    if (!selected.value) return
    const profile = selected.value
    selectedId.value = profile.id
    editing.value = true
    step.value = "source"
    sourceValidation.value = null
    targetValidation.value = null
    resetCatalog()
    Object.assign(form, {
      name: profile.name,
      description: profile.description || "",
      tags: [...(profile.tags ?? [])],
      pattern: profile.pattern,
      sourceType: profile.source.source_type,
      // Through an SSH tunnel the stored host/port are the gateway forward; show the database address.
      host: profile.source.connection.ssh_remote_host || profile.source.connection.host || "",
      port: profile.source.connection.ssh_remote_port || profile.source.connection.port || "",
      sourceSshTunnelId: profile.source.connection.ssh_tunnel_id || "",
      database: profile.source.connection.database || "",
      username: profile.source.connection.username || "",
      password: "",
      schemaMode: profile.source.schema_mode,
      tableMode:
        profile.source.table_mode ||
        (profile.source.tables?.length ? "specific_tables" : "all_tables"),
      schemas: profile.source.schemas.join(", "),
      tables: profile.source.tables.join(", "),
      captureMode: (String(profile.source.capture_mode || "logical").toLowerCase() as CaptureMode) || "logical",
      sinkErrorPolicy: profile.sink_error_policy || "fail_fast",
      autostart: profile.autostart !== false,
      transformPreset: presetFromProfile(profile),
      streamPlatform: profile.stream_platform || "redpanda",
      deliveryMode: profile.flow.schedule.delivery_mode,
      intervalSeconds: profile.flow.schedule.interval_seconds ? String(profile.flow.schedule.interval_seconds) : "",
      fullRefreshMinutes: profile.flow.schedule.full_refresh_minutes
        ? String(profile.flow.schedule.full_refresh_minutes)
        : "",
      changelogRetentionHours: profile.source.changelog_retention_hours
        ? String(profile.source.changelog_retention_hours)
        : "",
      timestampColumn: profile.source.timestamp_column || "",
      incrementingColumn: profile.source.incrementing_column || "",
      upsertKeyColumns: upsertKeysForForm(profile),
      tablePoll: [...(profile.source.table_poll ?? [])],
      targetName: profile.target?.name || "",
      targetType: (profile.target?.target_type as DatabaseType) || "postgres",
      targetHost: profile.target?.connection.ssh_remote_host || profile.target?.connection.host || "",
      targetPort: profile.target?.connection.ssh_remote_port || profile.target?.connection.port || "5432",
      targetSshTunnelId: profile.target?.connection.ssh_tunnel_id || "",
      targetDatabase: profile.target?.connection.database || "",
      targetUsername: profile.target?.connection.username || "",
      targetPassword: "",
      mappingMode: profile.flow.mappings?.length ? "custom" : "identical",
      mappings: (profile.flow.mappings || []).map((mapping) => ({
        source_schema: mapping.source_schema || "",
        source_table: mapping.source_table || "",
        target_schema: mapping.target_schema || "",
        target_table: mapping.target_table || "",
        identical: Boolean(mapping.identical),
        columns: (mapping.columns || []).map((column) => ({
          source: column.source || "",
          target: column.target || "",
          data_type: column.data_type || "",
        })),
        pk_columns: mapping.pk_columns ?? [],
      })),
      lakeName: profile.lake?.name || "",
      lakeFormat: profile.lake?.table_format || "iceberg",
      lakeZone: profile.lake?.zone || "bronze",
      lakeChangeMode: profile.lake?.change_mode || "changelog",
      lakeCatalog: profile.lake?.catalog_type || "jdbc",
      lakeEndpoint: profile.lake?.connection.endpoint || DEFAULT_LAKE_ENDPOINT,
      lakeBucket: profile.lake?.connection.bucket || "lake",
      lakeRegion: profile.lake?.connection.region || "us-east-1",
      lakeAccessKey: profile.lake?.connection.access_key === "***" ? "" : (profile.lake?.connection.access_key || "cdcadmin"),
      lakeSecretKey: "",
      lakeWarehouse: profile.lake?.warehouse || "s3://lake/warehouse",
      lakeNamespace: profile.lake?.namespace || "",
      lakeCatalogUri: profile.lake?.connection.catalog_uri || "",
      lakeCatalogUser: profile.lake?.connection.catalog_user || "",
      lakeCatalogPassword: "",
      domain: profile.governance?.domain || "",
      dataset: profile.governance?.dataset || "",
      sensitivity: profile.governance?.sensitivity || "internal",
      industryPack: profile.governance?.industry_pack || "",
      eventLandIceberg: profile.pattern === "source_to_lake",
    })
    // Password fields are not returned by the API for security (replaced with "***").
    // Mark them as "stored" so the UI shows the right placeholder and
    // buildPayload sends an empty string, which preserve_secret_fields keeps.
    passwordStored.value = profile.source.connection.password === "***"
    targetPasswordStored.value = profile.target?.connection.password === "***"
    // Auto-reload the source catalog so schemas/tables appear immediately without
    // the user having to click "Load schemas" again.
    // This uses profile_id so the backend fills in the stored credentials.
    if (passwordStored.value) {
      void nextTick(() => loadSourceCatalog())
    }
  }

  const load = async () => {
    loading.value = true
    error.value = ""
    try {
      profiles.value = await fetchProfiles()
      profilesLoaded.value = true
      if (selected.value) void loadSelectedDlq(selected.value.id)
    } catch (e: any) {
      error.value = formatApiError(e, "Failed to load CDC pipelines")
    } finally {
      loading.value = false
    }
  }

  const { fetchLatency } = useLatency()

  const latencyById = ref(new Map<string, LatencyCurrent>())

  const refreshLatency = async () => {
    try {
      const res = await fetchLatency()
      latencyById.value = new Map(res.items.map((l) => [l.profile_id, l]))
    } catch {
      // Latency is decoration on this page; the status poll reports real errors.
    }
  }

  const refreshPipelineStatuses = async () => {
    if (editing.value || document.hidden) return
    void refreshLatency()
    try {
      profiles.value = await fetchProfiles()
    } catch {
      // Keep the last known status during a transient polling failure. Manual
      // refresh still surfaces request errors to the user.
    }
  }

  const testTargetConnection = async () => {
    if (!canTestTarget.value) return
    syncAutofilledSecrets()
    validating.value = true
    targetValidation.value = null
    try {
      if (form.pattern === "source_to_lake") {
        const payload = buildPayload().lake
        if (!payload) return
        targetValidation.value = await validateLake(payload)
      } else {
        const payload = buildPayload().target
        if (!payload) return
        const profileId = selectedId.value || undefined
        targetValidation.value = await validateTarget({ ...payload, profile_id: profileId })
      }
      if (targetValidation.value.valid) {
        toast.success("Destination connection validated.")
        if (form.pattern === "source_to_target") await loadTargetCatalog()
      }
      else toast.warning(targetValidation.value.message)
    } catch (e: any) {
      targetValidation.value = { valid: false, message: formatApiError(e, "Destination validation failed") }
    } finally {
      validating.value = false
    }
  }

  const testConnection = async () => {
    syncAutofilledSecrets()
    validating.value = true
    sourceValidation.value = null
    try {
      const profileId = selectedId.value || undefined
      sourceValidation.value = await validateSource({ ...buildPayload().source, profile_id: profileId })
      if (sourceValidation.value.valid) {
        toast.success("Source connection validated.")
        await loadSourceCatalog()
      } else toast.warning(sourceValidation.value.message)
    } catch (e: any) {
      sourceValidation.value = { valid: false, message: formatApiError(e, "Connection validation failed") }
    } finally {
      validating.value = false
    }
  }

  // Live CDC readiness (ADR 0019): same payload and saved-credential merge as Test Connection.
  const checkReadiness = () => {
    syncAutofilledSecrets()
    return checkSourceReadiness({ ...buildPayload().source, profile_id: selectedId.value || undefined })
  }

  const saveDraft = () => save(true)

  const closeWizard = () => {
    editing.value = false
    // Back to the view that opened the wizard: the detail page, or the list.
    selectedId.value = detailId.value
  }

  const save = async (stayInWizard = false) => {
    saving.value = true
    error.value = ""
    try {
      // Capture any browser-autofilled passwords that Vue's v-model may have missed.
      syncAutofilledSecrets()

      if (!filled(form.name)) form.name = `Draft · ${form.sourceType}`
      if (dualCaptureWarning.value) {
        toast.warning(dualCaptureWarning.value)
        return
      }
      const payload = buildPayload()
      const result = selectedId.value
        ? await updateProfile(selectedId.value, payload)
        : await createProfile(payload)
      toast.success(
        stayInWizard
          ? "Draft saved. You can finish this later."
          : selectedId.value
            ? "Pipeline updated."
            : "Draft saved."
      )
      selectedId.value = result.profile.id
      const priorUpsert = textValue(form.upsertKeyColumns)
      const priorTimestamp = textValue(form.timestampColumn)
      applyIncrementalSourceToForm(result.profile)
      if (priorUpsert && !upsertKeysForForm(result.profile)) {
        form.upsertKeyColumns = priorUpsert
      }
      if (priorTimestamp && !result.profile.source.timestamp_column) {
        form.timestampColumn = priorTimestamp
      }

      // Mark passwords as stored and clear plaintext from the form so subsequent
      // saves correctly send an empty password (backend restores from the profile).
      if (form.password) {
        passwordStored.value = true
        form.password = ""
      }
      if (form.targetPassword) {
        targetPasswordStored.value = true
        form.targetPassword = ""
      }
      if (form.lakeSecretKey) {
        form.lakeSecretKey = ""
      }

      if (!stayInWizard) {
        // Show the saved pipeline on its detail page.
        editing.value = false
        if (detailId.value !== result.profile.id) {
          void router.replace({ query: { ...route.query, pipeline: result.profile.id } })
        }
      }
      await load()
    } catch (e: any) {
      error.value = formatApiError(e, "Failed to save pipeline")
    } finally {
      saving.value = false
    }
  }

  const toggleEnabled = async () => {
    if (!selected.value) return
    if (!selected.value.enabled && !canStartSelected.value) {
      toast.warning(startBlockedReason(selected.value.pattern) || "Only replica pipelines can Enable in this phase.")
      return
    }
    try {
      const wasEnabled = selected.value.enabled
      const { profile } = await setEnabled(selected.value.id, !wasEnabled)
      // Enable only lifts the block; it resumes a pipeline only when Disable paused it (B-04).
      toast.success(
        wasEnabled
          ? profile.status === "paused" ? "Pipeline disabled and paused." : "Pipeline disabled."
          : profile.status === "running" ? "Pipeline enabled and resumed." : "Pipeline enabled. Use Start to run it.",
      )
      await load()
    } catch (e: any) {
      error.value = formatApiError(e, "Failed to change pipeline state")
    }
  }

  /**
   * A lifecycle action is in flight. Start can take several seconds (column lookup on a
   * remote Oracle, connector creation); a second click meanwhile used to send a second
   * Start, which the orchestrator now refuses with 409 — so don't send it at all.
   */
  const actionBusy = ref(false)

  const execute = async (action: LifecycleAction) => {
    if (!selected.value || actionBusy.value) return
    if ((action === "start" || action === "restart") && !canStartSelected.value) {
      toast.warning(startBlockedReason(selected.value.pattern) || "Only replica pipelines can Start in this phase.")
      return
    }
    actionBusy.value = true
    try {
      await runAction(selected.value.id, action)
      toast.success(`${action[0].toUpperCase()}${action.slice(1)} requested.`)
      await load()
    } catch (e: any) {
      error.value = formatApiError(e, "Pipeline action failed")
    } finally {
      actionBusy.value = false
    }
  }

  const resyncOpen = ref(false)

  const initialLoadOpen = ref(false)

  // ── Split tables into a new pipeline ─────────────────────────────────────────
  const splitOpen = ref(false)

  /** Show the new (draft) pipeline after a split. */
  const openSplitResult = async (id: string) => {
    splitOpen.value = false
    await load()
    selectPipeline(id)
  }

  // ── Duplicate as a new pipeline ──────────────────────────────────────────────
  const duplicateOpen = ref(false)

  /** Show the new (draft) copy after a duplicate. */
  const openDuplicateResult = async (id: string) => {
    duplicateOpen.value = false
    await load()
    selectPipeline(id)
  }

  /** Restart the original so it stops capturing the moved tables. */
  const restartAfterSplit = async () => {
    splitOpen.value = false
    await execute("restart")
  }

  const resyncClearTarget = ref(true)

  const resyncRowLimit = ref("")

  const resyncing = ref(false)

  const startVerifyOpen = ref(false)

  const startVerifyClearTarget = ref(true)

  const startVerifyRowLimit = ref("100")

  const startVerifying = ref(false)

  const confirmStartVerify = async () => {
    if (!selected.value) return
    if (!canStartSelected.value) {
      toast.warning(startBlockedReason(selected.value.pattern))
      startVerifyOpen.value = false
      return
    }
    const rowLimit = optionalPositiveInt(startVerifyRowLimit.value)
    if (!rowLimit) {
      toast.warning("Enter a row limit (e.g. 100) for test initial sync.")
      return
    }
    startVerifying.value = true
    try {
      const res = await runAction(selected.value.id, "start", {
        clearTarget: startVerifyClearTarget.value,
        rowLimit,
      })
      const history = (res?.profile as { history?: Array<{ event: string; detail: string }> } | undefined)?.history
      const last = history?.at(-1)
      toast.success(last?.event === "profile_test_initial_sync" ? last.detail : `Test initial sync passed (up to ${rowLimit} rows per table). Pipeline stopped.`)
      startVerifyOpen.value = false
      await load()
    } catch (e: any) {
      error.value = formatApiError(e, "Test initial sync failed")
    } finally {
      startVerifying.value = false
    }
  }

  const confirmResync = async () => {
    if (!selected.value) return
    if (!canStartSelected.value) {
      toast.warning(startBlockedReason(selected.value.pattern))
      resyncOpen.value = false
      return
    }
    resyncing.value = true
    try {
      const rowLimit = optionalPositiveInt(resyncRowLimit.value)
      await resyncProfile(selected.value.id, resyncClearTarget.value, rowLimit)
      toast.success(
        selected.value.source?.capture_mode === "trigger"
          ? resyncClearTarget.value
            ? "Target cleared and current source tables copied."
            : "Current source tables copied to the target."
          : resyncClearTarget.value
            ? "Target cleared and replay started from the beginning of the source."
            : "Replay started from the beginning of the source.",
      )
      resyncOpen.value = false
      await load()
    } catch (e: any) {
      error.value = formatApiError(e, "Resync failed")
    } finally {
      resyncing.value = false
    }
  }

  // ── Processing log (per-pipeline) ──────────────────────────────────────────

  /** Mirror the orchestrator's connector slug: lowercase alnum, others → '-'. */
  const connectorSlug = (value: string) =>
    value
      .split("")
      .map((c) => (/[a-zA-Z0-9]/.test(c) ? c.toLowerCase() : "-"))
      .join("")
      .replace(/^-+|-+$/g, "")

  /**
   * Connector name tokens used to filter this pipeline's logs. The base name
   * (`cdc-<slug>`) is a prefix shared by every connector the pipeline owns
   * (source, sink, join, initial-load), so filtering on it catches them all.
   */
  const pipelineConnectors = computed<string[]>(() => {
    const p = selected.value
    if (!p) return []
    const base = (p.connector_name && p.connector_name.trim())
      ? p.connector_name.trim()
      : `cdc-${connectorSlug(p.name)}`
    const sink = (p.sink_connector_name && p.sink_connector_name.trim())
      ? p.sink_connector_name.trim()
      : `${base}-sink`
    return Array.from(new Set([base, sink]))
  })

  const loadSelectedDlq = async (id: string) => {
    dlqLoading.value = true
    dlqError.value = ""
    try {
      dlqStatus.value = await fetchDlqStatus(id)
    } catch (e: any) {
      dlqStatus.value = null
      dlqError.value = formatApiError(e, "Failed to load DLQ status")
    } finally {
      dlqLoading.value = false
    }
  }

  // Collapse stale logs and refresh rejected-record state when switching pipelines.
  watch(
    () => selected.value?.id,
    (id) => {
      dlqStatus.value = null
      dlqError.value = ""
      if (id) void loadSelectedDlq(id)
    },
    { immediate: true }
  )

  watch(
    () => form.captureMode,
    (mode) => {
      if (mode !== "trigger") {
        triggerMessage.value = ""
        triggerError.value = ""
      }
      if (mode === "trigger" || mode === "incremental") {
        form.schemaMode = "specific_schemas"
        form.tableMode = "specific_tables"
      }
      if (mode === "trigger") {
        void loadTriggerStatus()
      }
    }
  )

  watch(
    () => form.sourceType,
    (type, prev) => {
      if (type === prev) return
      const nextPort = dbTypes.find((item) => item.value === type)?.port
      if (nextPort && (!textValue(form.port) || dbTypes.some((item) => item.port === textValue(form.port)))) {
        form.port = nextPort
      }
      sourceValidation.value = null
    }
  )

  watch(
    () => form.targetType,
    (type, prev) => {
      if (type === prev) return
      const nextPort = dbTypes.find((item) => item.value === type)?.port
      if (nextPort && (!textValue(form.targetPort) || dbTypes.some((item) => item.port === textValue(form.targetPort)))) {
        form.targetPort = nextPort
      }
      targetValidation.value = null
    }
  )

  const parseQualified = (value: string) => {
    const parts = value.split(".").map((part) => part.trim()).filter(Boolean)
    if (parts.length >= 2) {
      return { schema: parts.slice(0, -1).join("."), table: parts[parts.length - 1] }
    }
    return { schema: splitList(form.schemas)[0] || "", table: value.trim() }
  }

  const sourceTablesForMapping = computed(() => {
    if (form.tableMode !== "specific_tables") return []
    return splitList(form.tables)
      .map(parseQualified)
      .filter((item) => item.table)
  })

  const mappingSchemaOptions = computed(() => {
    const names = new Set<string>([
      ...targetSchemaOptions.value,
      ...selectedSchemaNames.value,
      ...form.mappings.flatMap((mapping) => [mapping.source_schema, mapping.target_schema]),
    ])
    return [...names].map((name) => name.trim()).filter(Boolean).sort((a, b) => a.localeCompare(b))
  })

  const visibleMappings = computed(() => {
    const query = mappingSearch.value.trim().toLowerCase()
    if (!query) return form.mappings
    return form.mappings.filter((mapping) =>
      `${mapping.source_schema}.${mapping.source_table} ${mapping.target_schema}.${mapping.target_table}`
        .toLowerCase()
        .includes(query)
    )
  })

  const refreshMappingMode = () => {
    form.mappingMode =
      form.mappings.length > 0 && form.mappings.every(mappingIsSameName) ? "identical" : "custom"
  }

  const syncMappingsFromSource = () => {
    const sources = sourceTablesForMapping.value
    if (!sources.length) {
      form.mappings = []
      form.mappingMode = "identical"
      return
    }
    const previous = new Map(
      form.mappings.map((mapping) => [mappingKey(mapping.source_schema, mapping.source_table), mapping])
    )
    form.mappings = sources.map((source) => {
      const prev = previous.get(mappingKey(source.schema, source.table))
      if (prev) return prev
      return {
        source_schema: source.schema,
        source_table: source.table,
        target_schema: source.schema,
        target_table: source.table,
        identical: true,
        columns: [],
      }
    })
    refreshMappingMode()
  }

  const applySameNames = () => {
    form.mappings = form.mappings.map((mapping) => ({
      ...mapping,
      target_schema: mapping.source_schema,
      target_table: mapping.source_table,
      identical: true,
    }))
    refreshMappingMode()
  }

  const applyTargetSchemaToAll = () => {
    const schema = mappingBulkSchema.value.trim()
    if (!schema) return
    form.mappings = form.mappings.map((mapping) => ({ ...mapping, target_schema: schema }))
    refreshMappingMode()
  }

  const targetTablesForSchema = (schema: string) =>
    targetCatalogTables.value.filter((table) => table.schema.toLowerCase() === schema.trim().toLowerCase())

  const targetTableExists = (schema: string, table: string) =>
    targetTablesForSchema(schema).some((item) => item.name.toLowerCase() === table.trim().toLowerCase())

  const mappingTargetMissing = (mapping: TableMapping) =>
    filled(mapping.target_table) &&
    !targetTableExists(mapping.target_schema || mapping.source_schema, mapping.target_table)

  const missingTargetMappings = computed(() => form.mappings.filter(mappingTargetMissing))

  const ddlRef = (mapping: TableMapping) => ({
    source_schema: mapping.source_schema,
    source_table: mapping.source_table,
    target_schema: mapping.target_schema || mapping.source_schema,
    target_table: mapping.target_table || mapping.source_table,
  })

  const openCreateTables = (mappings: TableMapping[]) => {
    if (!mappings.length || !buildPayload().target) return
    ddlTables.value = mappings.map(ddlRef)
  }

  const mappingStatus = (mapping: TableMapping) => {
    if (!filled(mapping.target_table)) return { label: "Need name", tone: "badge-warning" }
    const exists = targetTableExists(mapping.target_schema, mapping.target_table)
    if (mappingIsSameName(mapping)) {
      return exists
        ? { label: "Same name · exists", tone: "badge-success" }
        : { label: "Same name · new", tone: "badge-neutral" }
    }
    return exists
      ? { label: "Renamed · exists", tone: "badge-warning" }
      : { label: "Renamed · new", tone: "badge-neutral" }
  }

  watch(
    () => form.lakeZone,
    (zone) => {
      if (zone === "bronze") form.lakeChangeMode = "changelog"
      else if (form.lakeChangeMode === "changelog") form.lakeChangeMode = "upsert"
    }
  )

  const wizardBack = () => {
    if (step.value === "transform") step.value = "source"
    else if (step.value === "target") step.value = "transform"
    else if (step.value === "mapping") step.value = "target"
    else if (step.value === "review") step.value = form.pattern === "source_to_target" ? "mapping" : "target"
  }

  const goToWizardStep = (next: WizardStep) => {
    if (next === "source" || next === "transform") {
      step.value = next
      return
    }
    if (next === "target") {
      step.value = "target"
      return
    }
    if (next === "mapping") {
      if (!canContinueTarget.value) {
        step.value = "target"
        return
      }
      syncMappingsFromSource()
      if (canTestTarget.value && !targetCatalogTables.value.length) void loadTargetCatalog()
      step.value = "mapping"
      return
    }
    if (form.pattern === "source_to_target" && !canContinueTarget.value) {
      step.value = "target"
      return
    }
    if (form.pattern === "source_to_target" && !canContinueMapping.value) {
      step.value = "mapping"
      return
    }
    step.value = "review"
  }

  const wizardNext = () => {
    if (step.value === "source") {
      if (!canContinueSource.value) return
      step.value = "transform"
      return
    }
    if (step.value === "transform") {
      step.value = "target"
      return
    }
    if (step.value === "target") {
      syncAutofilledSecrets()
      if (!canContinueTarget.value) return
      if (form.pattern === "source_to_target") {
        syncMappingsFromSource()
        if (canTestTarget.value && !targetCatalogTables.value.length) void loadTargetCatalog()
        step.value = "mapping"
        return
      }
      step.value = "review"
      return
    }
    if (step.value === "mapping") {
      if (!canContinueMapping.value) return
      step.value = "review"
    }
  }

  const destinationSummary = (profile: {
    pattern: string
    target?: { name?: string; target_type?: string } | null
    lake?: { name?: string; table_format?: string; zone?: string } | null
    stream_platform?: string | null
    governance?: { domain?: string; dataset?: string } | null
  }) => {
    if (profile.pattern === "source_to_olake") return "Iceberg (OLake)"
    if (profile.pattern === "source_to_lake") {
      const identity = [profile.governance?.domain, profile.governance?.dataset].filter(Boolean).join(".")
      return profile.lake?.name || identity || `${profile.lake?.zone || "bronze"} ${profile.lake?.table_format || "iceberg"}`
    }
    if (profile.pattern === "source_to_target") {
      return profile.target?.name || profile.target?.target_type || "target"
    }
    return profile.stream_platform || "stream"
  }

  const captureModeLabel = (profile: CdcProfile) => {
    const mode = profile.source.capture_mode || "logical"
    if (mode === "trigger") return "Trigger"
    if (mode === "sync_once") return "One-time sync"
    if (mode === "incremental") return "Incremental"
    return "CDC (WAL)"
  }

  const databaseLabel = (type?: string | null) =>
    dbTypes.find((option) => option.value === type)?.label || type || "Database"

  const connectionCaption = (connection?: Record<string, string> | null) => {
    if (!connection) return ""
    const host = connection.host || ""
    const database = connection.database || connection.path || ""
    return [host, database].filter(Boolean).join("/") || "Configured connection"
  }

  const viewerTargetCaption = (profile: CdcProfile) => {
    if (profile.pattern === "source_to_target") return connectionCaption(profile.target?.connection)
    if (profile.pattern === "source_to_lake") {
      return profile.lake?.warehouse || profile.lake?.connection?.endpoint || `${profile.lake?.zone || "bronze"} zone`
    }
    if (profile.pattern === "source_to_olake") return "Apache Iceberg tables"
    return `${profile.stream_platform || "Kafka"} event stream`
  }

  const viewerTransformCaption = (profile: CdcProfile) =>
    `${captureModeLabel(profile)} · ${profile.flow.schedule.delivery_mode.replace("_", " ")}`

  const pipelineRoute = (profile: CdcProfile) => {
    const sourceHost = profile.source.connection.host || profile.source.source_type
    const sourceDb = profile.source.connection.database || ""
    const source = sourceDb ? `${sourceHost}/${sourceDb}` : sourceHost
    if (profile.pattern === "source_to_target") {
      const targetHost = profile.target?.connection.host || profile.target?.target_type || "target"
      const targetDb = profile.target?.connection.database || ""
      const target = targetDb ? `${targetHost}/${targetDb}` : targetHost
      return `${source} → ${target}`
    }
    if (profile.pattern === "source_to_olake") {
      return `${source} → Iceberg (OLake)`
    }
    if (profile.pattern === "source_to_lake") {
      return `${source} → ${destinationSummary(profile)}`
    }
    return `${source} → ${profile.stream_platform || "stream"}`
  }

  /** Every tag in use, first spelling wins, sorted for the filter and suggestions. */
  const allTags = computed(() => {
    const seen = new Map<string, string>()
    for (const profile of profiles.value) {
      for (const tag of profile.tags ?? []) {
        const fold = tag.toLowerCase()
        if (!seen.has(fold)) seen.set(fold, tag)
      }
    }
    return [...seen.values()].sort((a, b) => a.localeCompare(b, undefined, { sensitivity: "base", numeric: true }))
  })

  // The detail view is its own URL (/pipelines?pipeline=<id>) so it opens as a page,
  // survives reload, works with browser Back, and the breadcrumb can link to the list.
  // The wizard stays ref-driven (unsaved form state); it returns to whichever view opened it.
  const route = useRoute()

  const router = useRouter()

  const detailId = computed(() => (typeof route.query.pipeline === "string" ? route.query.pipeline : ""))

  watch(
    detailId,
    (id) => {
      if (!editing.value) selectedId.value = id
    },
    { immediate: true },
  )

  const showDetailPage = computed(() => !editing.value && Boolean(detailId.value))

  const withoutDetail = () => {
    const { pipeline: _pipeline, ...rest } = route.query
    return rest
  }

  const selectPipeline = (id: string) => {
    editing.value = false
    selectedId.value = id
    void router.push({ query: { ...route.query, pipeline: id } })
  }

  const backToList = () => {
    editing.value = false
    selectedId.value = ""
    if (detailId.value) void router.push({ query: withoutDetail() })
  }

  // Sidebar / breadcrumb "CDC Pipelines" while already here: back to the list, like a fresh visit.
  const { onNavReselect } = useNavReselect()

  onNavReselect("/pipelines", backToList)

  // Trailing breadcrumb crumbs for the top bar: CDC / CDC Pipelines / <pipeline> / Edit.
  const pageCrumbs = usePageCrumbs()

  watchEffect(() => {
    if (editing.value) {
      pageCrumbs.value = selectedId.value ? [selected.value?.name || "Pipeline", "Edit"] : ["New pipeline"]
    } else if (detailId.value) {
      pageCrumbs.value = [selected.value?.name || (loading.value ? "Loading…" : "Not found")]
    } else {
      pageCrumbs.value = []
    }
  })

  onUnmounted(() => {
    pageCrumbs.value = []
  })

  const confirmDelete = async () => {
    const profile = pendingDelete.value
    if (!profile) return
    deleting.value = true
    error.value = ""
    try {
      const report = await deleteProfile(profile.id, keepSlot.value)
      const slot = report?.slot
      if (slot?.result === "dropped") {
        toast.success(`Deleted ${profile.name} and dropped slot ${slot.slot_name}${slot.freed ? ` (${slot.freed} WAL freed)` : ""}.`)
      } else if (slot?.result === "kept") {
        toast.error(`Deleted ${profile.name}. Slot ${slot.slot_name} was kept: drop it when no longer needed.`)
      } else {
        toast.success(`Deleted ${profile.name}.`)
      }
      if (selectedId.value === profile.id) selectedId.value = ""
      if (detailId.value === profile.id) void router.replace({ query: withoutDetail() })
      pendingDelete.value = null
      await load()
    } catch (e: any) {
      error.value = formatApiError(e, "Failed to delete pipeline")
    } finally {
      deleting.value = false
    }
  }

  const sourceCaption = computed(() =>
    canContinueSource.value ? `${form.host}/${form.database}` : "",
  )

  const transformCaption = computed(() =>
    transformCatalog.find((item) => item.value === form.transformPreset)?.title || "None",
  )

  const targetCaption = computed(() => {
    if (form.pattern === "source_to_olake") return "Iceberg (OLake)"
    if (form.pattern === "source_to_stream") return form.streamPlatform
    if (form.pattern === "source_to_lake") {
      return form.lakeName || `${form.lakeZone} ${form.lakeFormat}`
    }
    return filled(form.targetName) ? form.targetName : `${form.targetHost}/${form.targetDatabase}`
  })

  const captureCaption = computed(() => {
    const schema = form.schemaMode === "all_schemas" ? "all schemas" : `schemas ${textValue(form.schemas) || "—"}`
    const table = form.tableMode === "all_tables" ? "all tables" : `tables ${textValue(form.tables) || "—"}`
    return `${captureModeCaption.value} · ${schema} · ${table}`
  })

  const mappingCaption = computed(() => {
    if (form.pattern === "source_to_olake") return "OLake stack (Phase 3)"
    if (form.pattern === "source_to_lake") return `${form.lakeZone} · ${form.lakeChangeMode}`
    if (form.pattern !== "source_to_target") return "Not used for Event-first"
    if (!sourceTablesForMapping.value.length || form.mappingMode === "identical") {
      return "Same names as source"
    }
    const renamed = form.mappings.filter((mapping) => !mappingIsSameName(mapping)).length
    return `${form.mappings.length} tables · ${renamed} renamed`
  })

  watch(
    () => step.value,
    (next) => {
      if (next === "mapping") {
        syncMappingsFromSource()
        if (canTestTarget.value && !targetCatalogTables.value.length) void loadTargetCatalog()
      }
    }
  )

  watch(
    () =>
      editing.value &&
      step.value === "source" &&
      form.schemaMode === "specific_schemas" &&
      selectedSchemaNames.value.length > 0 &&
      catalogTables.value.length > 0 &&
      canBrowseSource.value,
    (active) => {
      if (countPollTimer) {
        clearInterval(countPollTimer)
        countPollTimer = null
      }
      if (!active) return
      // Load record counts once when schemas are selected (no auto-refresh polling).
      void refreshTableCounts(true)
    },
    { immediate: true }
  )

  const selectedFlow = computed(() => {
    const profile = selected.value
    if (!profile) return null
    return {
      sourceLabel: databaseLabel(profile.source.source_type),
      sourceCaption: connectionCaption(profile.source.connection),
      sourceImage: dbIconPath(profile.source.source_type),
      transformCaption: viewerTransformCaption(profile),
      targetLabel: destinationSummary(profile),
      targetCaption: viewerTargetCaption(profile),
      targetImage: profile.pattern === "source_to_target" ? dbIconPath(profile.target?.target_type) : "",
    }
  })

  const onDetailAction = (action: PipelineDetailAction) => {
    switch (action) {
      case "edit":
        editSelected()
        return
      case "toggle-enabled":
        void toggleEnabled()
        return
      case "delete":
        pendingDelete.value = selected.value
        return
      case "test-sync":
        startVerifyOpen.value = true
        return
      case "resync":
        resyncOpen.value = true
        return
      case "initial-load":
        initialLoadOpen.value = true
        return
      case "split":
        splitOpen.value = true
        return
      case "duplicate":
        duplicateOpen.value = true
        return
      default:
        void execute(action)
    }
  }

  onMounted(() => {
    void load()
    void refreshLatency()
    statusPollTimer = setInterval(() => void refreshPipelineStatuses(), 5000)
  })

  onUnmounted(() => {
    if (countPollTimer) clearInterval(countPollTimer)
    if (deltaClearTimer) clearTimeout(deltaClearTimer)
    if (statusPollTimer) clearInterval(statusPollTimer)
  })

  // List view: search, filters, sort, view modes and paging (composables/usePipelineListView.ts).
  // Created here, not in PipelineList, so it keeps its state while the wizard or a detail page is open.
  const listView = usePipelineListView({
    profiles,
    selectedId,
    editSelected,
    allTags,
    captureModeCatalog,
    captureModeLabel,
    pipelineRoute,
    destinationSummary,
    latencyById,
  })

  return {
    fetchProfiles,
    createProfile,
    updateProfile,
    deleteProfile,
    fetchProfileSlot,
    fetchDlqStatus,
    validateSource,
    validateTarget,
    checkSourceReadiness,
    dbVersions,
    validateLake,
    browseSourceCatalog,
    browseTargetCatalog,
    inspectSourceTable,
    inspectTargetTable,
    installSourceTriggers,
    sourceTriggerStatus,
    setEnabled,
    runAction,
    resyncProfile,
    toast,
    profiles,
    profilesLoaded,
    selectedId,
    editing,
    step,
    loading,
    saving,
    deleting,
    pendingDelete,
    deleteSlot,
    deleteSlotLoading,
    keepSlot,
    validating,
    error,
    sourceValidation,
    targetValidation,
    dlqStatus,
    dlqLoading,
    dlqError,
    passwordStored,
    targetPasswordStored,
    dbTypes,
    sshTunnelName,
    form,
    filled,
    textValue,
    isEventFirstPattern,
    forceLogicalCapture,
    selectReplicaDestination,
    selectEventDestination,
    selectAnalyticsDestination,
    setEventLandIceberg,
    captureIdentityKey,
    dualCaptureWarning,
    startBlockedReason,
    selected,
    canStartSelected,
    supportsCappedTableCopy,
    LIVE_CATALOG_TYPES,
    sourceLiveCatalogSupported,
    canBrowseSource,
    canContinueSource,
    canContinueTarget,
    canTestTarget,
    canLoadTargetCatalog,
    syncAutofilledSecrets,
    mappingValid,
    mappingKey,
    mappingIsSameName,
    canContinueMapping,
    splitList,
    isIncrementalCapture,
    upsertKeysFromSource,
    upsertKeysFromMappings,
    upsertKeysForForm,
    qualifiedTableParts,
    incrementalPkStubMappings,
    applyIncrementalSourceToForm,
    activeTablePoll,
    everyTableCustomPolled,
    incompleteRollingRules,
    buildSourceWatermarkFields,
    incrementalWatermarkFields,
    incrementalSourceReady,
    schemaPickerHint,
    incrementalSourceHint,
    catalogSchemas,
    catalogTables,
    catalogLoading,
    catalogError,
    targetCatalogSchemas,
    targetCatalogTables,
    targetCatalogLoading,
    targetCatalogError,
    targetSelectedSchemas,
    targetTableSearch,
    triggerKeys,
    triggerInstalling,
    triggerMessage,
    triggerError,
    triggerSql,
    triggerPreviewTables,
    tableSearch,
    countRefreshing,
    lastCountAt,
    countDeltas,
    inspectTable,
    structureDiff,
    ddlTables,
    mappingBulkSchema,
    mappingSearch,
    colInspectCache,
    colKey,
    ensureColInspect,
    toggleColExpand,
    openStructureDiff,
    openColMapper,
    getColumnLinks,
    setColumnLinks,
    countPollTimer,
    deltaClearTimer,
    statusPollTimer,
    selectedSchemaNames,
    selectedTableKeys,
    tableSelectionHint,
    schemaOptions,
    tablesForSelectedSchemas,
    tablesGrouped,
    targetSchemaOptions,
    tablesForSelectedTargetSchemas,
    targetTablesGrouped,
    qualifiedKey,
    formatRecordCount,
    countDeltaFor,
    lastCountLabel,
    formatPrimaryKey,
    isSchemaSelected,
    isTableSelected,
    tableCountFor,
    targetTableCountFor,
    isTargetSchemaSelected,
    toggleTargetSchema,
    toggleSchema,
    toggleTable,
    selectAllVisibleTables,
    clearVisibleTables,
    isTriggerInstalled,
    applyTriggerStatus,
    loadTriggerStatus,
    requestTriggerPreview,
    installTriggers,
    confirmTriggerPreview,
    installTableTrigger,
    loadSourceCatalog,
    loadTargetCatalog,
    applyCountUpdates,
    refreshTableCounts,
    resetCatalog,
    transformCatalog,
    captureModeCatalog,
    captureModeCaption,
    buildTransforms,
    presetFromProfile,
    buildLakePayload,
    buildGovernance,
    optionalPositiveInt,
    sshConnectionFields,
    buildPayload,
    resetForm,
    payloadFromProfile,
    persistAutostart,
    tagsSaving,
    persistTags,
    editSelected,
    load,
    fetchLatency,
    latencyById,
    refreshLatency,
    refreshPipelineStatuses,
    testTargetConnection,
    testConnection,
    checkReadiness,
    saveDraft,
    closeWizard,
    save,
    toggleEnabled,
    actionBusy,
    execute,
    resyncOpen,
    initialLoadOpen,
    splitOpen,
    openSplitResult,
    duplicateOpen,
    openDuplicateResult,
    restartAfterSplit,
    resyncClearTarget,
    resyncRowLimit,
    resyncing,
    startVerifyOpen,
    startVerifyClearTarget,
    startVerifyRowLimit,
    startVerifying,
    confirmStartVerify,
    confirmResync,
    connectorSlug,
    pipelineConnectors,
    loadSelectedDlq,
    parseQualified,
    sourceTablesForMapping,
    mappingSchemaOptions,
    visibleMappings,
    refreshMappingMode,
    syncMappingsFromSource,
    applySameNames,
    applyTargetSchemaToAll,
    targetTablesForSchema,
    targetTableExists,
    mappingTargetMissing,
    missingTargetMappings,
    ddlRef,
    openCreateTables,
    mappingStatus,
    wizardBack,
    goToWizardStep,
    wizardNext,
    destinationSummary,
    captureModeLabel,
    databaseLabel,
    connectionCaption,
    viewerTargetCaption,
    viewerTransformCaption,
    pipelineRoute,
    allTags,
    route,
    router,
    detailId,
    showDetailPage,
    withoutDetail,
    selectPipeline,
    backToList,
    onNavReselect,
    pageCrumbs,
    confirmDelete,
    sourceCaption,
    transformCaption,
    targetCaption,
    captureCaption,
    mappingCaption,
    selectedFlow,
    onDetailAction,
    ...listView,
  }
}

export type PipelinesPage = ReturnType<typeof usePipelinesPage>

const PIPELINES_PAGE: InjectionKey<PipelinesPage> = Symbol("pipelines-page")

/** The page provides its state once; every pipelines component reads the same instance. */
export function providePipelinesPage(page: PipelinesPage) {
  provide(PIPELINES_PAGE, page)
}

export function usePipelinesPageContext(): PipelinesPage {
  const page = inject(PIPELINES_PAGE)
  if (!page) throw new Error("usePipelinesPageContext() used outside pages/pipelines.vue")
  return page
}
