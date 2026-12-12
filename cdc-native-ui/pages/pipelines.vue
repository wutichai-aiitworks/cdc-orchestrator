<script setup lang="ts">
// CDC Pipelines: list → detail (?pipeline=<id>) → create/edit wizard. The state lives in
// composables/usePipelinesPage.ts; the list, the wizard steps and the dialogs are in
// components/pipelines/ and read the same state through usePipelinesPageContext().
import { ArrowLeft, Database, Plus, RefreshCw } from "@lucide/vue"

const page = usePipelinesPage()
providePipelinesPage(page)
const {
  profilesLoaded,
  editing,
  loading,
  saving,
  error,
  dlqStatus,
  dlqLoading,
  startBlockedReason,
  selected,
  canStartSelected,
  supportsCappedTableCopy,
  resetForm,
  persistAutostart,
  tagsSaving,
  persistTags,
  load,
  actionBusy,
  pipelineConnectors,
  pipelineRoute,
  allTags,
  showDetailPage,
  backToList,
  selectedFlow,
  onDetailAction,
} = page
</script>

<template>
  <div class="page-container">
    <AppPageHeader
      :title="showDetailPage ? selected?.name || 'Pipeline' : 'CDC Pipelines'"
      :description="showDetailPage ? (selected ? pipelineRoute(selected) : '') : 'Database → database first. Capture from a source, write to a target, no Connect JSON.'"
    >
      <AppButton v-if="showDetailPage" @click="backToList">
        <ArrowLeft class="h-4 w-4" :stroke-width="1.75" />
        All pipelines
      </AppButton>
      <AppButton :disabled="loading" @click="load">
        <RefreshCw class="h-4 w-4" :class="{ 'animate-spin': loading }" :stroke-width="1.75" />
        Refresh
      </AppButton>
      <AppButton variant="primary" @click="resetForm">
        <Plus class="h-4 w-4" :stroke-width="1.75" />
        New Pipeline
      </AppButton>
    </AppPageHeader>

    <AppStateBlock v-if="error" kind="error" :message="error" />

    <PipelineEditor v-if="editing" />

    <template v-else-if="showDetailPage">
      <PipelineDetail
        v-if="selected && selectedFlow"
        :key="selected.id"
        :profile="selected"
        :flow="selectedFlow"
        :connectors="pipelineConnectors"
        :dlq-status="dlqStatus"
        :dlq-loading="dlqLoading"
        :can-start="canStartSelected"
        :start-blocked-reason="startBlockedReason(selected.pattern) || ''"
        :supports-test-sync="supportsCappedTableCopy"
        :busy="actionBusy"
        @action="onDetailAction"
        @autostart="persistAutostart"
        :tag-suggestions="allTags"
        :tags-saving="tagsSaving"
        @tags="persistTags"
      />
      <AppCard v-else>
        <AppStateBlock
          :kind="loading || !profilesLoaded ? 'loading' : 'empty'"
          :message="loading || !profilesLoaded ? 'Loading pipeline…' : 'This pipeline no longer exists. It may have been deleted.'"
        />
        <div v-if="!loading && profilesLoaded" class="mt-3 flex justify-center">
          <AppButton @click="backToList">
            <ArrowLeft class="h-4 w-4" :stroke-width="1.75" />
            All pipelines
          </AppButton>
        </div>
      </AppCard>
    </template>

    <PipelineList v-else />

    <PipelineDialogs />
  </div>
</template>
