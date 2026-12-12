<script setup lang="ts">
// Wizard step "source" of the pipeline editor — state from usePipelinesPageContext().
import { ArrowRight, CheckCircle2, Database, Eye, Filter, KeyRound, RefreshCw, TriangleAlert, Zap } from "@lucide/vue"
import type { DatabaseType } from "~/composables/useProfilesM3"
import { formatServer } from "~/utils/cdcReadiness"

const {
  loading,
  validating,
  error,
  sourceValidation,
  passwordStored,
  dbTypes,
  form,
  selected,
  sourceLiveCatalogSupported,
  canBrowseSource,
  canContinueSource,
  splitList,
  schemaPickerHint,
  incrementalSourceHint,
  catalogSchemas,
  catalogTables,
  catalogLoading,
  catalogError,
  triggerInstalling,
  triggerMessage,
  triggerError,
  triggerSql,
  tableSearch,
  inspectTable,
  selectedSchemaNames,
  selectedTableKeys,
  tableSelectionHint,
  schemaOptions,
  tablesForSelectedSchemas,
  tablesGrouped,
  formatRecordCount,
  countDeltaFor,
  lastCountLabel,
  formatPrimaryKey,
  isSchemaSelected,
  isTableSelected,
  tableCountFor,
  toggleSchema,
  toggleTable,
  selectAllVisibleTables,
  clearVisibleTables,
  isTriggerInstalled,
  requestTriggerPreview,
  installTableTrigger,
  loadSourceCatalog,
  captureModeCatalog,
  load,
  testConnection,
  checkReadiness,
  wizardNext,
} = usePipelinesPageContext()
</script>

<template>
  <div class="space-y-5">
    <div>
      <AppSectionTitle title="Source" hint="Where should Hyper CDC capture changes from? Choose all schemas/tables or a subset." />
    </div>
    <div class="grid grid-cols-1 gap-4 md:grid-cols-2">
      <div class="md:col-span-2">
        <span class="auth-label">Database Type</span>
        <div class="grid grid-cols-4 gap-2 sm:grid-cols-4 lg:grid-cols-8">
          <button
            v-for="t in dbTypes"
            :key="t.value"
            type="button"
            class="flex flex-col items-center gap-1.5 rounded-xl border px-2 py-2.5 text-center transition-all hover:border-brand-500/60 hover:bg-brand-500/5"
            :class="form.sourceType === t.value
              ? 'border-brand-500 bg-brand-500/10 text-foreground shadow-sm'
              : 'border-border bg-card text-muted-foreground'"
            @click="form.sourceType = t.value as DatabaseType; form.port = t.port"
          >
            <img :src="t.icon" :alt="t.label" class="h-7 w-7 object-contain" />
            <span class="text-xs font-medium leading-tight">{{ t.label }}</span>
          </button>
        </div>
      </div>
      <ConnectionMethod v-model="form.sourceSshTunnelId" :host="form.host" :port="form.port" side="source" />
      <label>
        <span class="auth-label">Host</span>
        <AppInput v-model="form.host" :placeholder="form.sourceSshTunnelId ? '127.0.0.1' : 'db.internal.example'" />
      </label>
      <label>
        <span class="auth-label">Port</span>
        <AppInput v-model="form.port" inputmode="numeric" placeholder="5432" />
      </label>
      <label>
        <span class="auth-label">Database</span>
        <AppInput v-model="form.database" placeholder="orders" />
      </label>
      <div class="grid grid-cols-2 gap-3">
        <label>
          <span class="auth-label">Username</span>
          <AppInput v-model="form.username" placeholder="cdc_reader" />
        </label>
        <label>
          <span class="auth-label">Password</span>
          <AppInput
            v-model="form.password"
            type="password"
            :placeholder="passwordStored && !form.password ? '•••••• (stored)' : 'Database password'"
            @input="passwordStored = false"
          />
          <p v-if="passwordStored && !form.password" class="mt-1 text-xs text-surface-400">
            Password is saved. Leave blank to keep existing, or type to change it.
          </p>
        </label>
      </div>
      <div class="md:col-span-2 rounded-xl border border-border bg-muted/40 p-4">
        <template v-if="form.captureMode === 'trigger'">
          <div class="flex items-start gap-3">
            <TriangleAlert class="mt-0.5 h-5 w-5 shrink-0 text-yellow-500" :stroke-width="1.75" />
            <div>
              <div class="flex items-center gap-1">
                <p class="text-sm font-medium text-foreground">Trigger sink uses a dead-letter queue</p>
                <AppInfoHint
                  text="This preserves existing trigger behavior. Rejected target rows continue to the DLQ with error-context headers and must be corrected and replayed."
                />
              </div>
            </div>
          </div>
        </template>
        <label v-else>
          <AppFormLabel
            label="Rejected record policy"
            hint="Fail fast prevents silent target gaps. DLQ keeps the sink running, but rejected rows remain missing until correction and replay."
          />
          <AppSelect v-model="form.sinkErrorPolicy" aria-label="Rejected record policy">
            <option value="fail_fast">Fail fast — stop the sink</option>
            <option value="dlq">Dead-letter queue — continue processing</option>
          </AppSelect>
        </label>
      </div>
    </div>
    <div class="space-y-3">
      <span class="auth-label">Capture mode</span>
      <div class="grid grid-cols-1 gap-3 md:grid-cols-2">
        <button
          v-for="item in captureModeCatalog"
          :key="item.value"
          type="button"
          class="list-option"
          :class="{
            'list-option-active': form.captureMode === item.value,
          }"
          @click="form.captureMode = item.value"
        >
          <div class="flex items-center gap-1">
            <p class="text-sm font-medium">{{ item.title }}</p>
            <AppInfoHint :text="item.description" />
          </div>
        </button>
      </div>
      <SourceCdcReadiness
        :source-type="form.sourceType"
        :capture-mode="form.captureMode"
        :username="form.username"
        :database="form.database"
        :tables="form.tableMode === 'specific_tables' ? form.tables : ''"
        :check="checkReadiness"
        :check-disabled="!canBrowseSource"
      />
      <div v-if="form.captureMode === 'trigger'" class="grid grid-cols-1 gap-4 md:grid-cols-2">
        <div class="md:col-span-2 grid grid-cols-1 gap-4 sm:grid-cols-2 sm:items-end">
          <label>
            <AppFormLabel
              label="Poll cadence"
              hint="Realtime polls the changelog every 1s. Interval reduces load on production sources."
            />
            <AppSelect v-model="form.deliveryMode" aria-label="Trigger poll cadence">
              <option value="realtime">Realtime (every 1s)</option>
              <option value="micro_batch">Interval (protect production)</option>
            </AppSelect>
          </label>
          <label :class="{ 'opacity-60': form.deliveryMode !== 'micro_batch' }">
            <AppFormLabel
              label="Interval (seconds)"
              hint="JDBC polls only the changelog table, not your live tables. 300 = every 5 minutes."
            />
            <AppInput
              v-model="form.intervalSeconds"
              inputmode="numeric"
              placeholder="300"
              :disabled="form.deliveryMode !== 'micro_batch'"
            />
          </label>
        </div>
        <label>
          <AppFormLabel
            label="Changelog retention (hours)"
            hint="Deletes changelog rows older than this. Must be larger than expected lag. Leave blank to disable. Oracle prune is SQL for a DBA job."
          />
          <AppInput v-model="form.changelogRetentionHours" inputmode="numeric" placeholder="Leave blank to keep all rows" />
        </label>
      </div>
      <div v-else-if="form.captureMode === 'incremental'" class="grid grid-cols-1 gap-4 md:grid-cols-2">
        <label>
          <AppFormLabel
            label="Timestamp column"
            hint="Required for text/composite PK upsert. Optional for append-only numeric-id tables. Same name on every selected table. NOT NULL and indexed."
          />
          <AppInput v-model="form.timestampColumn" placeholder="UPDATE_DATE" />
        </label>
        <label class="md:col-span-2">
          <AppFormLabel
            label="Upsert key columns"
            hint="Target PK for upsert (text/composite OK). Comma-separated — e.g. BRANCH_NO, PRO_CODE. With timestamp above, leave Incrementing empty; JDBC uses timestamp poll mode."
          />
          <AppInput v-model="form.upsertKeyColumns" placeholder="BRANCH_NO, PRO_CODE" />
        </label>
        <label>
          <AppFormLabel
            label="Incrementing column (numeric)"
            hint="Optional when upsert keys + timestamp are set. Single numeric monotonic column for JDBC poll (e.g. id). Not for varchar PKs."
          />
          <AppInput v-model="form.incrementingColumn" placeholder="id" />
        </label>
        <TablePollEditor
          v-model="form.tablePoll"
          class="md:col-span-2"
          :tables="splitList(form.tables)"
        />
        <div class="md:col-span-2 grid grid-cols-1 gap-4 sm:grid-cols-2 sm:items-end">
          <label>
            <AppFormLabel
              label="Poll cadence"
              hint="Realtime polls watermarks every 1s. Interval reduces JDBC load on large production tables."
            />
            <AppSelect v-model="form.deliveryMode" aria-label="Incremental poll cadence">
              <option value="realtime">Realtime (every 1s)</option>
              <option value="micro_batch">Interval (protect production)</option>
            </AppSelect>
          </label>
          <label :class="{ 'opacity-60': form.deliveryMode !== 'micro_batch' }">
            <AppFormLabel
              label="Interval (seconds)"
              hint="JDBC reads only rows newer than the last watermark. 300 = every 5 minutes. Prefer this on large production tables."
            />
            <AppInput
              v-model="form.intervalSeconds"
              inputmode="numeric"
              placeholder="300"
              :disabled="form.deliveryMode !== 'micro_batch'"
            />
          </label>
        </div>
        <label class="md:col-span-2">
          <AppFormLabel
            label="Full refresh (minutes)"
            hint="Reloads the whole table on a cycle so updates and deletes reach the target. Leave blank to disable. Costs a full table read each time — keep it well above the poll interval."
          />
          <AppInput v-model="form.fullRefreshMinutes" inputmode="numeric" placeholder="off" />
        </label>
      </div>
    </div>
    <div class="space-y-4">
      <div class="flex flex-wrap items-end justify-between gap-3">
        <label class="min-w-[220px] flex-1">
          <span class="auth-label">Schemas</span>
          <AppSelect v-model="form.schemaMode" aria-label="Schema selection mode">
            <option value="all_schemas">All schemas</option>
            <option value="specific_schemas">Selected schemas</option>
          </AppSelect>
        </label>
        <AppButton :disabled="catalogLoading || !canBrowseSource || !sourceLiveCatalogSupported" @click="loadSourceCatalog">
          <RefreshCw class="h-4 w-4" :class="{ 'animate-spin': catalogLoading }" :stroke-width="1.75" />
          {{ catalogLoading ? "Loading..." : "Load schemas" }}
        </AppButton>
      </div>
      <AppContextHint
        v-if="!sourceLiveCatalogSupported"
        tone="yellow"
        label="Manual schema entry"
        :hint="`Live catalog browsing is not available for ${form.sourceType}. Enter schema and table names below. DB2 and Informix require manual entry.`"
      />
      <AppContextHint
        v-else-if="form.schemaMode === 'all_schemas'"
        tone="neutral"
        label="All schemas"
        hint="Every schema and table in this database will be captured. Switch to Selected schemas to pick a subset."
      />
      <div v-else class="space-y-4">
        <AppContextHint tone="neutral" label="Schemas & tables" :hint="schemaPickerHint" />
        <p v-if="catalogError" class="text-sm text-red-700 dark:text-red-400">{{ catalogError }}</p>
        <AppContextHint
          v-else-if="!catalogSchemas.length && !catalogLoading"
          tone="neutral"
          label="Load schemas"
          hint="Test the connection or click Load schemas, then pick schemas to capture. Nothing is selected until you check a schema."
        />

        <!-- Saved selection summary — visible while catalog is loading or hasn't loaded yet -->
        <div
          v-if="catalogLoading || (!catalogSchemas.length && (selectedSchemaNames.length || selectedTableKeys.length))"
          class="rounded-xl border border-brand-500/30 bg-brand-500/5 p-3 space-y-2"
        >
          <div class="flex items-center gap-2">
            <span v-if="catalogLoading" class="h-3.5 w-3.5 animate-spin rounded-full border-2 border-brand-500/40 border-t-brand-500" />
            <p class="text-xs font-semibold text-brand-400">
              {{ catalogLoading ? "Reloading catalog…" : "Saved selection" }}
            </p>
          </div>
          <div v-if="selectedSchemaNames.length" class="flex flex-wrap gap-1.5">
            <span class="text-xs text-surface-400">Schemas:</span>
            <span
              v-for="schema in selectedSchemaNames"
              :key="schema"
              class="badge-neutral !text-[10px]"
            >{{ schema }}</span>
          </div>
          <div v-if="selectedTableKeys.length" class="flex flex-wrap gap-1.5">
            <span class="text-xs text-surface-400">Tables:</span>
            <span
              v-for="table in selectedTableKeys"
              :key="table"
              class="badge-neutral !text-[10px]"
            >{{ table }}</span>
          </div>
          <p v-if="!catalogLoading" class="text-xs text-surface-500">Click <strong>Load schemas</strong> to edit your selection.</p>
        </div>
        <div v-if="schemaOptions.length" class="grid grid-cols-1 gap-2 md:grid-cols-2">
          <label
            v-for="schema in schemaOptions"
            :key="schema"
            class="list-option flex cursor-pointer items-center gap-3"
            :class="{ 'list-option-active': isSchemaSelected(schema) }"
          >
            <input
              type="checkbox"
              class="h-4 w-4 accent-brand-500"
              :checked="isSchemaSelected(schema)"
              @change="toggleSchema(schema)"
            />
            <span class="min-w-0">
              <span class="block text-sm font-medium">{{ schema }}</span>
              <span class="mt-0.5 block text-xs text-muted-foreground">{{ tableCountFor(schema) }} tables</span>
            </span>
          </label>
        </div>
        <div v-if="selectedSchemaNames.length" class="space-y-3 rounded-xl border border-border bg-muted/40 p-4">
          <div class="flex flex-wrap items-center justify-between gap-3">
            <p class="text-sm font-medium">Tables in {{ selectedSchemaNames.join(", ") }}</p>
            <div class="flex flex-wrap gap-2">
              <AppButton
                v-if="form.captureMode === 'trigger'"
                :disabled="Boolean(triggerInstalling) || !canBrowseSource || !selectedTableKeys.length"
                @click="requestTriggerPreview(selectedTableKeys)"
              >
                <Zap class="h-4 w-4" :stroke-width="1.75" />
                {{ triggerInstalling === "*" ? "Creating..." : "Create triggers on selected" }}
              </AppButton>
              <AppButton :disabled="!tablesForSelectedSchemas.length" @click="selectAllVisibleTables">Select all</AppButton>
              <AppButton :disabled="!selectedTableKeys.length" @click="clearVisibleTables">Clear</AppButton>
            </div>
          </div>
          <AppInput v-model="tableSearch" placeholder="Filter tables..." />
          <p v-if="!catalogTables.length && !catalogLoading" class="text-sm text-muted-foreground">
            Load schemas to show tables for the selected schema.
          </p>
          <p v-else-if="!tablesForSelectedSchemas.length" class="text-sm text-muted-foreground">
            No tables match this filter.
          </p>
          <div v-else class="max-h-96 space-y-3 overflow-auto pr-1">
            <div v-for="group in tablesGrouped" :key="group.schema" class="space-y-2">
              <p class="text-xs font-medium text-muted-foreground">{{ group.schema }}</p>
              <div
                v-for="table in group.tables"
                :key="`${table.schema}.${table.name}`"
                class="flex items-center justify-between gap-3 rounded-xl border border-border px-3 py-2"
                :class="{
                  'border-brand-500/60 bg-brand-500/10': isTableSelected(table.schema, table.name) && !countDeltaFor(table.schema, table.name),
                  'border-emerald-500/50 bg-emerald-500/10': countDeltaFor(table.schema, table.name) > 0,
                  'border-red-500/50 bg-red-500/10': countDeltaFor(table.schema, table.name) < 0,
                }"
              >
                <label class="flex min-w-0 flex-1 cursor-pointer items-center gap-3">
                  <input
                    type="checkbox"
                    class="h-4 w-4 accent-brand-500"
                    :checked="isTableSelected(table.schema, table.name)"
                    @change="toggleTable(table.schema, table.name)"
                  />
                  <span class="min-w-0">
                    <span class="block truncate font-mono text-sm">{{ table.name }}</span>
                    <span
                      class="mt-0.5 inline-flex items-center gap-1 text-xs"
                      :class="table.primary_key?.length ? 'text-muted-foreground' : 'text-yellow-700 dark:text-yellow-400'"
                    >
                      <KeyRound class="h-3 w-3" :stroke-width="1.75" />
                      {{ formatPrimaryKey(table.primary_key) }}
                    </span>
                    <span
                      v-if="form.captureMode === 'trigger' && isTriggerInstalled(table.schema, table.name)"
                      class="mt-0.5 block text-xs text-emerald-700 dark:text-emerald-400"
                    >
                      Trigger ready
                    </span>
                  </span>
                </label>
                <span class="flex shrink-0 items-center gap-2">
                  <span class="text-right text-xs text-muted-foreground">
                    <span>{{ formatRecordCount(table.row_count) }}</span>
                    <span
                      v-if="countDeltaFor(table.schema, table.name)"
                      class="ml-1 font-medium"
                      :class="countDeltaFor(table.schema, table.name) > 0 ? 'text-emerald-600 dark:text-emerald-400' : 'text-red-600 dark:text-red-400'"
                    >
                      {{ countDeltaFor(table.schema, table.name) > 0 ? "+" : "" }}{{ countDeltaFor(table.schema, table.name).toLocaleString() }}
                    </span>
                  </span>
                  <AppButton
                    v-if="form.captureMode === 'trigger'"
                    size="sm"
                    :disabled="Boolean(triggerInstalling) || !canBrowseSource"
                    @click="installTableTrigger(table.schema, table.name)"
                  >
                    <Zap class="h-4 w-4" :stroke-width="1.75" />
                    {{ triggerInstalling === `${table.schema}.${table.name}` ? "Creating..." : isTriggerInstalled(table.schema, table.name) ? "Recreate" : "Create trigger" }}
                  </AppButton>
                  <AppButton size="sm" @click="inspectTable = { side: 'source', schema: table.schema, name: table.name }">
                    <Eye class="h-4 w-4" :stroke-width="1.75" />
                    View
                  </AppButton>
                </span>
              </div>
            </div>
          </div>
          <div class="flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
            <span>{{ selectedTableKeys.length ? `${selectedTableKeys.length} selected` : "Table selection" }}</span>
            <AppInfoHint :text="tableSelectionHint + (lastCountLabel ? ` ${lastCountLabel}` : '')" />
          </div>
          <p v-if="triggerError" class="text-sm text-red-700 dark:text-red-400">{{ triggerError }}</p>
          <p v-else-if="triggerMessage" class="text-sm text-emerald-700 dark:text-emerald-400">{{ triggerMessage }}</p>
          <pre v-if="triggerSql" class="code-block max-h-48 overflow-auto whitespace-pre-wrap text-xs">{{ triggerSql }}</pre>
        </div>
      </div>
    </div>
    <div class="flex flex-wrap items-center justify-between gap-3 border-t border-border pt-5">
      <div>
        <AppButton :disabled="validating || !canBrowseSource" @click="testConnection">
          <CheckCircle2 class="h-4 w-4" :stroke-width="1.75" />
          {{ validating ? "Testing..." : "Test Connection" }}
        </AppButton>
        <p
          v-if="sourceValidation"
          class="mt-2 text-sm"
          :class="sourceValidation.valid ? 'text-emerald-700 dark:text-emerald-400' : 'text-red-700 dark:text-red-400'"
        >
          {{ sourceValidation.message }}
        </p>
        <p v-if="sourceValidation?.valid && formatServer(sourceValidation.server)" class="mt-1 flex items-center gap-1.5 text-xs text-muted-foreground">
          <Database class="h-3.5 w-3.5" :stroke-width="1.75" />Source database: <span class="font-medium text-foreground">{{ formatServer(sourceValidation.server) }}</span>
        </p>
      </div>
      <AppContextHint
        v-if="incrementalSourceHint"
        tone="yellow"
        label="Incremental setup"
        :hint="incrementalSourceHint"
      />
      <AppButton variant="primary" :disabled="!canContinueSource" @click="wizardNext">
        Next: Transform <ArrowRight class="h-4 w-4" :stroke-width="1.75" />
      </AppButton>
    </div>
  </div>
</template>
