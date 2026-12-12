<script setup lang="ts">
// Wizard step "target" of the pipeline editor — state from usePipelinesPageContext().
import { ArrowRight, CheckCircle2, Database, Eye, Filter, KeyRound, RefreshCw, Save } from "@lucide/vue"
import type { DatabaseType, Sensitivity } from "~/composables/useProfilesM3"
import { formatServer } from "~/utils/cdcReadiness"

const {
  step,
  validating,
  targetValidation,
  targetPasswordStored,
  dbTypes,
  form,
  isEventFirstPattern,
  selectReplicaDestination,
  selectEventDestination,
  selectAnalyticsDestination,
  setEventLandIceberg,
  dualCaptureWarning,
  selected,
  canContinueTarget,
  canTestTarget,
  canLoadTargetCatalog,
  targetCatalogSchemas,
  targetCatalogTables,
  targetCatalogLoading,
  targetCatalogError,
  targetSelectedSchemas,
  targetTableSearch,
  inspectTable,
  targetSchemaOptions,
  tablesForSelectedTargetSchemas,
  targetTablesGrouped,
  formatRecordCount,
  formatPrimaryKey,
  targetTableCountFor,
  isTargetSchemaSelected,
  toggleTargetSchema,
  loadTargetCatalog,
  load,
  testTargetConnection,
  wizardBack,
  wizardNext,
} = usePipelinesPageContext()
</script>

<template>
  <div class="space-y-5">
    <div>
      <AppSectionTitle title="Destination" hint="Replica is the current product. Event-first and Analytics-first can be saved as drafts." />
    </div>
    <div class="grid grid-cols-1 gap-3 md:grid-cols-3">
      <button
        type="button"
        class="list-option"
        :class="{ 'list-option-active': form.pattern === 'source_to_target' }"
        @click="selectReplicaDestination"
      >
        <div class="flex items-center gap-1">
          <p class="text-sm font-medium">Database replica</p>
          <AppInfoHint text="Source → target database. Upsert and delete, auto-create tables. This is the current product path." />
        </div>
      </button>
      <button
        type="button"
        class="list-option"
        :class="{ 'list-option-active': isEventFirstPattern(form.pattern) }"
        @click="selectEventDestination"
      >
        <div class="flex items-center gap-1">
          <p class="text-sm font-medium">Event-first <span class="text-xs font-normal text-muted-foreground">Phase 2</span></p>
          <AppInfoHint text="Debezium publishes change events to Kafka. Save a draft now; Start comes in Phase 2." />
        </div>
      </button>
      <button
        type="button"
        class="list-option"
        :class="{ 'list-option-active': form.pattern === 'source_to_olake' }"
        @click="selectAnalyticsDestination"
      >
        <div class="flex items-center gap-1">
          <p class="text-sm font-medium">Analytics-first <span class="text-xs font-normal text-muted-foreground">Phase 3</span></p>
          <AppInfoHint text="OLake reads the source into Iceberg. Separate stack — never with Debezium on the same database." />
        </div>
      </button>
    </div>
    <label v-if="isEventFirstPattern(form.pattern)" class="flex items-start gap-3 rounded-xl border border-border bg-muted/40 p-4">
      <input
        type="checkbox"
        class="mt-1 h-4 w-4 rounded border-border"
        :checked="form.eventLandIceberg"
        @change="setEventLandIceberg(($event.target as HTMLInputElement).checked)"
      >
      <span>
        <span class="inline-flex items-center gap-1 text-sm font-medium">
          Also land Iceberg from Kafka
          <AppInfoHint text="Optional Event-first add-on (source_to_lake). Not OLake. Needs the lake Connect image in Phase 2b." />
        </span>
      </span>
    </label>
    <AppContextHint
      v-if="dualCaptureWarning"
      tone="red"
      label="Source conflict"
      :hint="dualCaptureWarning"
    />
    <AppContextHint
      v-if="form.pattern === 'source_to_target' && form.captureMode === 'logical'"
      tone="emerald"
      label="Logical replica"
      hint="Uses the capture mode from Source. PostgreSQL needs wal_level=logical. Leave Transform as None for a straight copy."
    />
    <AppContextHint
      v-else-if="form.pattern === 'source_to_target' && form.captureMode === 'trigger'"
      tone="yellow"
      label="Trigger replica"
      hint="JDBC source on the changelog table, not Debezium. Create triggers on Source before Start. The JDBC sink upserts into the target."
    />
    <AppContextHint
      v-else-if="form.pattern === 'source_to_target' && form.captureMode === 'incremental'"
      tone="blue"
      label="Incremental replica"
      hint="JDBC poll on live tables (not Debezium, not triggers). Sink upserts on incrementing or upsert key columns (text/composite OK with a timestamp). Hard deletes on the source are not applied on the target."
    />
    <AppContextHint
      v-else-if="form.pattern === 'source_to_target' && form.captureMode === 'sync_once'"
      tone="blue"
      label="One-time sync"
      hint="Debezium snapshot only (snapshot.mode=initial_only). No ongoing WAL/binlog after the copy finishes."
    />
    <AppContextHint
      v-else-if="form.pattern === 'source_to_lake'"
      tone="brand"
      label="Event-first + Iceberg"
      hint="Debezium reads the source; IcebergSink writes from Kafka topics. This is not Analytics-first / OLake."
    />
    <AppContextHint
      v-else-if="form.pattern === 'source_to_olake'"
      tone="brand"
      label="Analytics-first"
      hint="OLake stack only — no Debezium, Kafka Connect, or JDBC replica. Save a draft. Start is blocked until Phase 3."
    />
    <AppContextHint
      v-else-if="form.pattern === 'source_to_stream'"
      tone="blue"
      label="Event-first"
      hint="Change events publish to Redpanda/Kafka topics. Start is Phase 2. Enable Iceberg from Kafka above for a lake landing."
    />
    <div v-if="form.pattern === 'source_to_target'" class="grid grid-cols-1 gap-4 md:grid-cols-2">
      <label class="md:col-span-2">
        <AppFormLabel
          label="Target name"
          hint="Optional — auto-named from host and database when empty."
        />
        <AppInput v-model="form.targetName" placeholder="Orders warehouse" />
      </label>
      <div class="md:col-span-2">
        <span class="auth-label">Target Type</span>
        <div class="grid grid-cols-4 gap-2 sm:grid-cols-4 lg:grid-cols-8">
          <button
            v-for="t in dbTypes"
            :key="t.value"
            type="button"
            class="flex flex-col items-center gap-1.5 rounded-xl border px-2 py-2.5 text-center transition-all hover:border-brand-500/60 hover:bg-brand-500/5"
            :class="form.targetType === t.value
              ? 'border-brand-500 bg-brand-500/10 text-foreground shadow-sm'
              : 'border-border bg-card text-muted-foreground'"
            @click="form.targetType = t.value as DatabaseType; form.targetPort = t.port"
          >
            <img :src="t.icon" :alt="t.label" class="h-7 w-7 object-contain" />
            <span class="text-xs font-medium leading-tight">{{ t.label }}</span>
          </button>
        </div>
      </div>
      <ConnectionMethod v-model="form.targetSshTunnelId" :host="form.targetHost" :port="form.targetPort" side="target" />
      <label>
        <span class="auth-label">Target Host</span>
        <AppInput v-model="form.targetHost" :placeholder="form.targetSshTunnelId ? '127.0.0.1' : 'cdc-postgres-target'" />
      </label>
      <label>
        <span class="auth-label">Target Port</span>
        <AppInput v-model="form.targetPort" inputmode="numeric" placeholder="5432" />
      </label>
      <label>
        <span class="auth-label">Target Database</span>
        <AppInput v-model="form.targetDatabase" placeholder="demo" />
      </label>
      <div class="grid grid-cols-2 gap-3">
        <label>
          <span class="auth-label">Target Username</span>
          <AppInput v-model="form.targetUsername" placeholder="demo" />
        </label>
        <label>
          <span class="auth-label">Target Password</span>
          <AppInput
            v-model="form.targetPassword"
            type="password"
            name="targetPassword"
            autocomplete="current-password"
            :placeholder="targetPasswordStored && !form.targetPassword ? '•••••• (stored)' : 'Target password'"
            @input="targetPasswordStored = false"
          />
          <p v-if="targetPasswordStored && !form.targetPassword" class="mt-1 text-xs text-surface-400">
            Password is saved. Leave blank to keep existing, or type to change it.
          </p>
        </label>
      </div>
      <label v-if="form.pattern === 'source_to_target'" class="flex items-start gap-2 text-sm">
        <input
          v-model="form.autostart"
          type="checkbox"
          class="mt-0.5 h-4 w-4 rounded border-border accent-brand-500"
        />
        <span>
          Autostart after orchestrator restart
          <span class="mt-0.5 block text-xs text-muted-foreground">
            When running, reconcile again after redeploy or boot. Off = use Start manually.
          </span>
        </span>
      </label>
    </div>
    <div v-if="form.pattern === 'source_to_target'" class="space-y-4">
      <div class="flex flex-wrap items-end justify-between gap-3">
        <p class="text-sm text-muted-foreground">
          Connect to the target, then load schemas to preview tables that already exist.
          Table-by-table mapping (same name or rename) is the next step.
        </p>
        <AppButton :disabled="targetCatalogLoading || !canLoadTargetCatalog" @click="loadTargetCatalog">
          <RefreshCw class="h-4 w-4" :class="{ 'animate-spin': targetCatalogLoading }" :stroke-width="1.75" />
          {{ targetCatalogLoading ? "Loading..." : "Load schemas" }}
        </AppButton>
      </div>
      <p v-if="targetCatalogError" class="text-sm text-red-700 dark:text-red-400">{{ targetCatalogError }}</p>
      <p v-else-if="!targetCatalogSchemas.length && !targetCatalogLoading" class="text-sm text-muted-foreground">
        Test the target connection or click Load schemas. Check one or more schemas below to list their tables.
      </p>
      <p
        v-else-if="targetCatalogSchemas.length && !targetSelectedSchemas.length"
        class="text-sm text-muted-foreground"
      >
        Select at least one schema to show its tables.
      </p>
      <div v-if="targetSchemaOptions.length" class="grid max-h-72 grid-cols-1 gap-2 overflow-y-auto md:grid-cols-2">
        <label
          v-for="schema in targetSchemaOptions"
          :key="`target-${schema}`"
          class="list-option flex cursor-pointer items-center gap-3"
          :class="{ 'list-option-active': isTargetSchemaSelected(schema) }"
        >
          <input
            type="checkbox"
            class="h-4 w-4 accent-brand-500"
            :checked="isTargetSchemaSelected(schema)"
            @change="toggleTargetSchema(schema)"
          />
          <span class="min-w-0">
            <span class="block text-sm font-medium">{{ schema }}</span>
            <span class="mt-0.5 block text-xs text-muted-foreground">{{ targetTableCountFor(schema) }} tables</span>
          </span>
        </label>
      </div>
      <div v-if="targetSelectedSchemas.length" class="space-y-3 rounded-xl border border-border bg-muted/40 p-4">
        <p class="text-sm font-medium">Tables in {{ targetSelectedSchemas.join(", ") }}</p>
        <AppInput v-model="targetTableSearch" placeholder="Filter tables..." />
        <p v-if="!targetCatalogTables.length && !targetCatalogLoading" class="text-sm text-muted-foreground">
          Load schemas to show tables for the selected schema.
        </p>
        <p v-else-if="!tablesForSelectedTargetSchemas.length" class="text-sm text-muted-foreground">
          No tables match this filter.
        </p>
        <div v-else class="max-h-96 space-y-3 overflow-auto pr-1">
          <div v-for="group in targetTablesGrouped" :key="group.schema" class="space-y-2">
            <p class="text-xs font-medium text-muted-foreground">{{ group.schema }}</p>
            <div
              v-for="table in group.tables"
              :key="`${table.schema}.${table.name}`"
              class="flex items-center justify-between gap-3 rounded-xl border border-border px-3 py-2"
            >
              <span class="min-w-0">
                <span class="block truncate font-mono text-sm">{{ table.name }}</span>
                <span
                  class="mt-0.5 inline-flex items-center gap-1 text-xs"
                  :class="table.primary_key?.length ? 'text-muted-foreground' : 'text-yellow-700 dark:text-yellow-400'"
                >
                  <KeyRound class="h-3 w-3" :stroke-width="1.75" />
                  {{ formatPrimaryKey(table.primary_key) }}
                </span>
              </span>
              <span class="flex shrink-0 items-center gap-2">
                <span class="text-right text-xs text-muted-foreground">{{ formatRecordCount(table.row_count) }}</span>
                <AppButton size="sm" @click="inspectTable = { side: 'target', schema: table.schema, name: table.name }">
                  <Eye class="h-4 w-4" :stroke-width="1.75" />
                  View
                </AppButton>
              </span>
            </div>
          </div>
        </div>
      </div>
    </div>
    <div v-else-if="form.pattern === 'source_to_lake'" class="grid grid-cols-1 gap-4 md:grid-cols-2">
      <label class="md:col-span-2">
        <span class="auth-label">Lake name</span>
        <AppInput v-model="form.lakeName" placeholder="analytics-lake" />
      </label>
      <label>
        <span class="auth-label">Table format</span>
        <AppSelect v-model="form.lakeFormat" aria-label="Lake table format">
          <option value="iceberg">Apache Iceberg</option>
          <option value="parquet">Parquet files</option>
        </AppSelect>
      </label>
      <label>
        <span class="auth-label">Zone</span>
        <AppSelect v-model="form.lakeZone" aria-label="Lake zone">
          <option value="bronze">Bronze — raw CDC changelog</option>
          <option value="silver">Silver — curated current table</option>
        </AppSelect>
      </label>
      <label>
        <span class="auth-label">Change mode</span>
        <AppSelect v-model="form.lakeChangeMode" aria-label="Change mode" :disabled="form.lakeZone === 'bronze'">
          <option value="changelog">Changelog (append)</option>
          <option value="upsert">Upsert</option>
          <option value="scd2">SCD Type 2</option>
        </AppSelect>
      </label>
      <label>
        <span class="auth-label">Catalog</span>
        <AppSelect v-model="form.lakeCatalog" aria-label="Iceberg catalog">
          <option value="jdbc">JDBC catalog</option>
          <option value="rest">REST catalog</option>
          <option value="nessie">Nessie</option>
          <option value="glue">AWS Glue</option>
          <option value="hadoop">Hadoop</option>
        </AppSelect>
      </label>
      <label>
        <span class="auth-label">Object storage endpoint</span>
        <AppInput v-model="form.lakeEndpoint" placeholder="http://cdc-lake:9000" />
      </label>
      <label>
        <span class="auth-label">Bucket</span>
        <AppInput v-model="form.lakeBucket" placeholder="lake" />
      </label>
      <label>
        <span class="auth-label">Region</span>
        <AppInput v-model="form.lakeRegion" placeholder="us-east-1" />
      </label>
      <label>
        <span class="auth-label">Warehouse</span>
        <AppInput v-model="form.lakeWarehouse" placeholder="s3://lake/warehouse" />
      </label>
      <label>
        <span class="auth-label">Access key</span>
        <AppInput v-model="form.lakeAccessKey" placeholder="cdcadmin" />
      </label>
      <label>
        <span class="auth-label">Secret key</span>
        <AppInput
          v-model="form.lakeSecretKey"
          type="password"
          name="lakeSecretKey"
          autocomplete="current-password"
          placeholder="Enter object-storage secret"
        />
      </label>
      <label v-if="form.lakeFormat === 'iceberg' && form.lakeCatalog !== 'hadoop' && form.lakeCatalog !== 'glue'" class="md:col-span-2">
        <span class="auth-label">Catalog URI</span>
        <AppInput v-model="form.lakeCatalogUri" placeholder="jdbc:postgresql://cdc-postgres-target:5432/demo" />
      </label>
      <label>
        <span class="auth-label">Domain</span>
        <AppInput v-model="form.domain" placeholder="commerce" />
      </label>
      <label>
        <span class="auth-label">Dataset</span>
        <AppInput v-model="form.dataset" placeholder="orders" />
      </label>
      <label>
        <span class="auth-label">Sensitivity</span>
        <AppSelect v-model="form.sensitivity" aria-label="Dataset sensitivity">
          <option value="public">Public</option>
          <option value="internal">Internal</option>
          <option value="confidential">Confidential</option>
          <option value="restricted">Restricted</option>
        </AppSelect>
      </label>
      <label>
        <span class="auth-label">Industry pack (optional)</span>
        <AppSelect v-model="form.industryPack" aria-label="Industry pack">
          <option value="">None — industry-agnostic</option>
          <option value="retail">Retail</option>
          <option value="banking">Banking</option>
          <option value="healthcare">Healthcare</option>
          <option value="manufacturing">Manufacturing</option>
          <option value="logistics">Logistics</option>
          <option value="telecom">Telecom</option>
          <option value="public_sector">Public sector</option>
        </AppSelect>
      </label>
    </div>
    <div v-else-if="form.pattern === 'source_to_stream'" class="grid grid-cols-1 gap-4 md:grid-cols-2">
      <label>
        <span class="auth-label">Stream Platform</span>
        <AppSelect v-model="form.streamPlatform" aria-label="Stream platform">
          <option value="redpanda">Redpanda</option>
          <option value="kafka">Apache Kafka</option>
        </AppSelect>
      </label>
    </div>
    <div class="flex flex-wrap items-center justify-between gap-3 border-t border-border pt-5">
      <div>
        <AppButton v-if="form.pattern === 'source_to_target' || form.pattern === 'source_to_lake'" :disabled="validating || !canTestTarget" @click="testTargetConnection">
          <CheckCircle2 class="h-4 w-4" :stroke-width="1.75" />
          {{ validating ? "Testing..." : form.pattern === "source_to_lake" ? "Test lake connection" : "Test Target Connection" }}
        </AppButton>
        <p
          v-if="targetValidation"
          class="mt-2 text-sm"
          :class="targetValidation.valid ? 'text-emerald-700 dark:text-emerald-400' : 'text-red-700 dark:text-red-400'"
        >
          {{ targetValidation.message }}
        </p>
        <p v-if="targetValidation?.valid && formatServer(targetValidation.server)" class="mt-1 flex items-center gap-1.5 text-xs text-muted-foreground">
          <Database class="h-3.5 w-3.5" :stroke-width="1.75" />Target database: <span class="font-medium text-foreground">{{ formatServer(targetValidation.server) }}</span>
        </p>
      </div>
      <div class="flex gap-2">
        <AppButton @click="wizardBack">Back</AppButton>
        <AppButton variant="primary" :disabled="!canContinueTarget" @click="wizardNext">
          {{ form.pattern === "source_to_target" ? "Next: Mapping" : "Review pipeline" }}
          <ArrowRight class="h-4 w-4" :stroke-width="1.75" />
        </AppButton>
      </div>
    </div>
  </div>
</template>
