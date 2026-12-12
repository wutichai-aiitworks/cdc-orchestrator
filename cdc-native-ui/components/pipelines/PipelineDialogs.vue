<script setup lang="ts">
// Dialogs of the pipelines page (start/verify, resync, split, duplicate, initial load, delete, inspectors).
const {
  selectedId,
  loading,
  deleting,
  pendingDelete,
  deleteSlot,
  deleteSlotLoading,
  keepSlot,
  error,
  selected,
  supportsCappedTableCopy,
  triggerInstalling,
  triggerError,
  triggerPreviewTables,
  inspectTable,
  structureDiff,
  ddlTables,
  confirmTriggerPreview,
  loadTargetCatalog,
  buildPayload,
  load,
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
  confirmDelete,
} = usePipelinesPageContext()
</script>

<template>
  <AppConfirmDialog
    :open="startVerifyOpen"
    title="Test initial sync?"
    confirm-label="Run test & stop"
    :loading="startVerifying"
    @update:open="(open) => { if (!open && !startVerifying) startVerifyOpen = false }"
    @confirm="confirmStartVerify"
  >
    <p>
      Checks connectivity and configuration for
      <span class="font-semibold text-foreground">{{ selected?.name }}</span>: starts the pipeline, copies a
      <span class="font-medium">limited</span> row sample from each captured table into the target, then
      <span class="font-medium">stops it and removes its connectors</span>. Nothing keeps syncing — use
      Start for production.
    </p>
    <label class="mt-3 block text-sm">
      <span class="auth-label">Rows per table</span>
      <AppInput v-model="startVerifyRowLimit" inputmode="numeric" placeholder="100" />
    </label>
    <label class="mt-3 flex items-start gap-2 text-sm">
      <input
        v-model="startVerifyClearTarget"
        type="checkbox"
        class="mt-0.5 h-4 w-4 rounded border-border accent-brand-500"
      />
      <span>
        Empty target tables first
        <span class="block text-xs text-muted-foreground">Recommended for a clean verify run.</span>
      </span>
    </label>
    <p class="mt-2 text-xs text-muted-foreground">
      Trigger and incremental replica. Rows are the first pages returned from the source (not a random sample).
      Source offsets are reset on stop, so a later Start begins from the beginning.
    </p>
  </AppConfirmDialog>

  <AppConfirmDialog
    :open="resyncOpen"
    title="Resync from the source?"
    confirm-label="Resync"
    :loading="resyncing"
    @update:open="(open) => { if (!open && !resyncing) resyncOpen = false }"
    @confirm="confirmResync"
  >
    <p>
      <template v-if="selected?.source?.capture_mode === 'trigger'">
        Copies the current rows of the captured source tables into
        <span class="font-semibold text-foreground">{{ selected?.name }}</span>.
        Trigger capture only tails the changelog, so this is the way to load the full
        table. Ongoing changes continue from the current changelog position.
      </template>
      <template v-else>
        Replays every row of
        <span class="font-semibold text-foreground">{{ selected?.name }}</span>
        from the source. The pipeline is stopped, its source position is reset, and both
        connectors are resumed.
      </template>
    </p>
    <label class="mt-3 flex items-start gap-2 text-sm">
      <input v-model="resyncClearTarget" type="checkbox" class="mt-0.5 h-4 w-4 rounded border-border accent-brand-500" />
      <span>
        Empty the target tables first
        <span class="block text-xs text-muted-foreground">
          <template v-if="selected?.source?.capture_mode === 'trigger'">
            Truncates the replica, then copies every current source row. Leave this
            checked for a full refresh.
          </template>
          <template v-else>
            Removes rows that no longer exist in the source. Without this, existing rows are
            overwritten in place and stale deletes remain.
          </template>
        </span>
      </span>
    </label>
    <label v-if="supportsCappedTableCopy" class="mt-3 block text-sm">
      <span class="auth-label">Row limit (optional test load)</span>
      <AppInput
        v-model="resyncRowLimit"
        inputmode="numeric"
        placeholder="e.g. 100 — leave empty for full table"
      />
      <span class="mt-1 block text-xs text-muted-foreground">
        <template v-if="selected?.source?.capture_mode === 'incremental'">
          Incremental: capped direct copy only (does not reset JDBC offsets). Leave empty for a full resync (offset reset + replay).
        </template>
        <template v-else>
          Copies at most this many rows per captured table (first pages from the source, not a random sample).
        </template>
      </span>
    </label>
  </AppConfirmDialog>

  <SplitPipelineDialog
    :open="splitOpen"
    :profile="selected"
    @update:open="(open) => (splitOpen = open)"
    @done="load()"
    @open-created="openSplitResult"
    @restart-original="restartAfterSplit"
  />

  <DuplicatePipelineDialog
    :open="duplicateOpen"
    :profile="selected"
    @update:open="(open) => (duplicateOpen = open)"
    @done="load()"
    @open-created="openDuplicateResult"
  />

  <InitialLoadDialog
    :open="initialLoadOpen"
    :profile="selected"
    @update:open="(open) => (initialLoadOpen = open)"
    @finished="load()"
  />

  <AppConfirmDialog
    :open="Boolean(pendingDelete)"
    title="Delete this pipeline?"
    danger
    confirm-label="Delete"
    @update:open="(open) => { if (!open && !deleting) pendingDelete = null }"
    @confirm="confirmDelete"
  >
    <p>
      Delete <span class="font-semibold text-foreground">{{ pendingDelete?.name }}</span>?
      This removes the pipeline and its Kafka Connect connectors.
    </p>
    <div v-if="deleteSlotLoading" class="mt-3 text-xs text-muted-foreground">Checking the replication slot…</div>
    <div v-else-if="deleteSlot?.applies" class="mt-3 space-y-2 rounded-lg border border-border bg-muted/30 p-3 text-sm">
      <p v-if="deleteSlot.exists">
        Replication slot <code class="font-mono text-xs">{{ deleteSlot.slot_name }}</code> on the source
        <template v-if="deleteSlot.retained"> (holds <b>{{ deleteSlot.retained }}</b> of WAL)</template>
        will be <b>dropped</b>.
      </p>
      <p v-else-if="deleteSlot.exists === false" class="text-muted-foreground">No replication slot on the source.</p>
      <p v-else class="flex items-center gap-1 text-amber-700 dark:text-amber-400">
        Could not check the replication slot.
        <AppInfoHint aria-label="Details">
          <p>{{ deleteSlot.error }}</p>
          <p class="mt-1">The delete stops (and keeps the pipeline) if the slot cannot be dropped. Tick “Keep the slot” to delete anyway and drop it on the source later.</p>
        </AppInfoHint>
      </p>
      <label v-if="deleteSlot.exists !== false" class="flex items-start gap-2 text-sm">
        <input v-model="keepSlot" type="checkbox" class="mt-1" />
        <span>
          Keep the replication slot
          <span class="block text-xs text-muted-foreground">Only if you will reuse it. It keeps WAL on the source until someone drops it.</span>
        </span>
      </label>
      <p v-if="keepSlot" class="text-xs text-amber-700 dark:text-amber-400">
        Drop it later on the source: <code class="font-mono">SELECT pg_drop_replication_slot('{{ deleteSlot.slot_name }}');</code>
      </p>
    </div>
  </AppConfirmDialog>

  <TriggerPreviewDialog
    :open="triggerPreviewTables.length > 0"
    :source="buildPayload().source"
    :tables="triggerPreviewTables"
    :installing="Boolean(triggerInstalling)"
    :install-error="triggerError"
    @update:open="(open) => { if (!open && !triggerInstalling) triggerPreviewTables = [] }"
    @confirm="confirmTriggerPreview"
  />
  <SourceTableInspectDialog
    v-if="inspectTable"
    :open="Boolean(inspectTable)"
    :source="inspectTable.side === 'source' ? buildPayload().source : undefined"
    :target="inspectTable.side === 'target' ? buildPayload().target || undefined : undefined"
    :schema="inspectTable.schema"
    :name="inspectTable.name"
    @update:open="(open) => { if (!open) inspectTable = null }"
  />
  <TableStructureDiffDialog
    v-if="structureDiff && buildPayload().target"
    :open="Boolean(structureDiff)"
    :source="buildPayload().source"
    :target="buildPayload().target!"
    :source-schema="structureDiff.source_schema"
    :source-table="structureDiff.source_table"
    :target-schema="structureDiff.target_schema"
    :target-table="structureDiff.target_table"
    :profile-id="selectedId || undefined"
    @update:open="(open) => { if (!open) structureDiff = null }"
  />
  <TargetTableDdlDialog
    v-if="ddlTables && buildPayload().target"
    :open="Boolean(ddlTables)"
    :source="buildPayload().source"
    :target="buildPayload().target!"
    :tables="ddlTables"
    :profile-id="selectedId || undefined"
    @created="loadTargetCatalog"
    @update:open="(open) => { if (!open) ddlTables = null }"
  />
</template>
