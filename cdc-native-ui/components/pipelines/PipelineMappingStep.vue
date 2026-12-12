<script setup lang="ts">
// Wizard step "mapping" of the pipeline editor — state from usePipelinesPageContext().
import { ArrowRight, Filter, RefreshCw, Wand2 } from "@lucide/vue"

const {
  loading,
  error,
  form,
  selected,
  canLoadTargetCatalog,
  mappingIsSameName,
  canContinueMapping,
  targetCatalogLoading,
  targetCatalogError,
  mappingBulkSchema,
  mappingSearch,
  colInspectCache,
  colKey,
  openStructureDiff,
  openColMapper,
  getColumnLinks,
  setColumnLinks,
  loadTargetCatalog,
  sourceTablesForMapping,
  mappingSchemaOptions,
  visibleMappings,
  refreshMappingMode,
  applySameNames,
  applyTargetSchemaToAll,
  targetTablesForSchema,
  mappingTargetMissing,
  missingTargetMappings,
  openCreateTables,
  mappingStatus,
  wizardBack,
  goToWizardStep,
  wizardNext,
} = usePipelinesPageContext()
</script>

<template>
  <div class="space-y-5">
    <div>
      <AppSectionTitle
        title="Map tables"
        hint="After the target connection, map each selected source table to a target table. Keep the same name, or type a new name. Existing target tables appear in the list."
      />
    </div>

    <div v-if="!sourceTablesForMapping.length" class="rounded-xl border border-border bg-muted/40 p-4">
      <p class="text-sm font-medium">Same names for all tables</p>
      <p class="mt-1 text-sm text-muted-foreground">
        Source capture is set to all tables in the selected schema(s), so each target table keeps the source name.
        Pick specific tables on Source if you need to rename them one by one.
      </p>
      <div class="mt-3">
        <AppButton @click="goToWizardStep('source')">Choose specific tables</AppButton>
      </div>
    </div>

    <div v-else class="space-y-4">
      <div class="flex flex-wrap items-end justify-between gap-3">
        <label class="min-w-[220px] flex-1">
          <span class="auth-label">Target schema for all</span>
          <div class="flex gap-2">
            <AppCombobox
              v-model="mappingBulkSchema"
              class="flex-1"
              :options="mappingSchemaOptions"
              placeholder="public"
              aria-label="Target schema for all mapped tables"
            />
            <AppButton :disabled="!mappingBulkSchema.trim()" @click="applyTargetSchemaToAll">Apply</AppButton>
          </div>
        </label>
        <label class="min-w-[180px]">
          <span class="auth-label">Find table</span>
          <AppInput v-model="mappingSearch" placeholder="Filter source or target" />
        </label>
        <div class="flex flex-wrap gap-2">
          <AppButton :disabled="targetCatalogLoading || !canLoadTargetCatalog" @click="loadTargetCatalog">
            <RefreshCw class="h-4 w-4" :class="{ 'animate-spin': targetCatalogLoading }" :stroke-width="1.75" />
            {{ targetCatalogLoading ? "Loading..." : "Refresh target tables" }}
          </AppButton>
          <AppButton @click="applySameNames">Use same names</AppButton>
          <AppButton
            :disabled="!missingTargetMappings.length || targetCatalogLoading || !canLoadTargetCatalog"
            title="Generate CREATE TABLE scripts (primary key, unique constraints and indexes) in the target database's syntax"
            @click="openCreateTables(missingTargetMappings)"
          >
            <Wand2 class="h-4 w-4" :stroke-width="1.75" />
            Create missing tables{{ missingTargetMappings.length ? ` (${missingTargetMappings.length})` : "" }}
          </AppButton>
        </div>
      </div>
      <p v-if="targetCatalogError" class="text-sm text-red-700 dark:text-red-400">{{ targetCatalogError }}</p>
      <p v-else-if="targetCatalogLoading" class="text-sm text-muted-foreground">Loading target catalog…</p>
      <p class="text-xs text-muted-foreground">
        {{ form.mappings.length }} selected source table{{ form.mappings.length === 1 ? "" : "s" }}.
        {{ form.mappings.filter((mapping) => !mappingIsSameName(mapping)).length }} renamed.
        Type a new name or pick an existing target table. Status uses the live target catalog.
      </p>
        <AppTable>
        <thead>
          <tr>
            <th scope="col">Source</th>
            <th scope="col">Target schema</th>
            <th scope="col">Target table</th>
            <th scope="col">Status</th>
            <th scope="col" v-if="form.captureMode === 'trigger'" class="whitespace-nowrap">
              Logical PK
              <span class="ml-1 text-xs font-normal text-surface-400" title="Leave blank to auto-detect from target table PRIMARY KEY">(?)</span>
            </th>
            <th scope="col">Columns</th>
          </tr>
        </thead>
        <tbody>
          <template v-for="mapping in visibleMappings" :key="`${mapping.source_schema}.${mapping.source_table}`">
            <tr>
              <td>
                <p class="font-medium">{{ mapping.source_table }}</p>
                <p class="mt-0.5 font-mono text-xs text-muted-foreground">{{ mapping.source_schema }}</p>
              </td>
              <td>
                <AppCombobox
                  v-model="mapping.target_schema"
                  :options="mappingSchemaOptions"
                  :placeholder="mapping.source_schema"
                  :aria-label="`Target schema for ${mapping.source_table}`"
                  @update:model-value="refreshMappingMode"
                />
              </td>
              <td>
                <AppCombobox
                  v-model="mapping.target_table"
                  :options="targetTablesForSchema(mapping.target_schema || mapping.source_schema).map((table) => table.name)"
                  :placeholder="mapping.source_table"
                  :aria-label="`Target table for ${mapping.source_table}`"
                  empty-text="No tables in this target schema yet — type a new name"
                  @update:model-value="refreshMappingMode"
                />
              </td>
              <td>
                <span :class="mappingStatus(mapping).tone">{{ mappingStatus(mapping).label }}</span>
              </td>
              <td v-if="form.captureMode === 'trigger'">
                <AppInput
                  :model-value="(mapping.pk_columns ?? []).join(', ')"
                  placeholder="id  (auto-detected)"
                  :class="mappingStatus(mapping).label === 'No PK' ? 'border-yellow-500' : ''"
                  title="Comma-separated PK column names. Leave blank to auto-detect from target table PRIMARY KEY constraint."
                  @update:model-value="mapping.pk_columns = ($event as string).split(',').map((c: string) => c.trim()).filter(Boolean)"
                />
                <p
                  v-if="mappingStatus(mapping).label === 'No PK' && !(mapping.pk_columns ?? []).length"
                  class="mt-1 text-xs text-yellow-600 dark:text-yellow-400"
                >
                  Target has no PK — enter columns above.
                </p>
              </td>
              <td>
                <div class="flex flex-wrap gap-2">
                  <button
                    type="button"
                    class="btn-secondary !h-8 !min-h-8 !px-3 !text-xs"
                    @click="openColMapper(mapping)"
                  >
                    <span v-if="!colInspectCache[colKey(mapping.source_schema, mapping.source_table)]?.expanded">
                      Map columns
                    </span>
                    <span v-else>Hide</span>
                  </button>
                  <button
                    type="button"
                    class="btn-secondary !h-8 !min-h-8 !px-3 !text-xs"
                    title="Compare source and target column structures"
                    @click="openStructureDiff(mapping)"
                  >
                    Compare
                  </button>
                  <button
                    v-if="mappingTargetMissing(mapping) && canLoadTargetCatalog"
                    type="button"
                    class="btn-secondary !h-8 !min-h-8 !px-3 !text-xs"
                    title="Script to create this table on the target with the source's primary key, unique constraints and indexes"
                    @click="openCreateTables([mapping])"
                  >
                    Create table
                  </button>
                </div>
              </td>
            </tr>
            <!-- Column mapper row (expandable) -->
            <tr
              v-if="colInspectCache[colKey(mapping.source_schema, mapping.source_table)]?.expanded"
              :key="`col-mapper-${mapping.source_schema}.${mapping.source_table}`"
            >
              <td :colspan="form.captureMode === 'trigger' ? 6 : 5" class="p-4">
                <p class="mb-3 text-xs font-semibold text-muted-foreground">
                  Column mapping: <span class="text-foreground">{{ mapping.source_schema }}.{{ mapping.source_table }}</span>
                  <span class="mx-1 text-brand-500">→</span>
                  <span class="text-foreground">{{ mapping.target_schema }}.{{ mapping.target_table }}</span>
                </p>
                <ColumnMapper
                  :source-columns="colInspectCache[colKey(mapping.source_schema, mapping.source_table)]?.cols ?? []"
                  :target-columns="colInspectCache[colKey(mapping.target_schema || mapping.source_schema, mapping.target_table || mapping.source_table)]?.cols ?? []"
                  :model-value="getColumnLinks(mapping)"
                  :loading="colInspectCache[colKey(mapping.source_schema, mapping.source_table)]?.loading ?? false"
                  :error="colInspectCache[colKey(mapping.source_schema, mapping.source_table)]?.error ?? ''"
                  @update:model-value="setColumnLinks(mapping, $event)"
                  @retry="() => { delete colInspectCache[colKey(mapping.source_schema, mapping.source_table)]; openColMapper(mapping) }"
                />
              </td>
            </tr>
          </template>
        </tbody>
      </AppTable>
      <p v-if="!visibleMappings.length" class="text-sm text-muted-foreground">No tables match that filter.</p>
    </div>
    <div class="flex justify-between border-t border-border pt-5">
      <AppButton @click="wizardBack">Back</AppButton>
      <AppButton variant="primary" :disabled="!canContinueMapping" @click="wizardNext">
        Review pipeline <ArrowRight class="h-4 w-4" :stroke-width="1.75" />
      </AppButton>
    </div>
  </div>
</template>
