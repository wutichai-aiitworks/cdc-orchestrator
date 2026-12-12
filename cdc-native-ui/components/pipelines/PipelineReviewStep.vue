<script setup lang="ts">
// Wizard step "review" of the pipeline editor — state from usePipelinesPageContext().
import { ArrowRight, Database, Save, Tags } from "@lucide/vue"

const {
  selectedId,
  saving,
  sshTunnelName,
  form,
  dualCaptureWarning,
  startBlockedReason,
  save,
  mappingStatus,
  wizardBack,
  goToWizardStep,
  allTags,
  transformCaption,
  captureCaption,
  mappingCaption,
} = usePipelinesPageContext()
</script>

<template>
  <div class="space-y-5">
    <div>
      <AppSectionTitle title="Review pipeline" hint="Name the pipeline, then save a draft. Database replica can Enable or Start after save; Event-first and Analytics-first stay drafts in this phase." />
    </div>
    <div class="grid grid-cols-1 gap-4">
      <label>
        <span class="auth-label">Pipeline name</span>
        <AppInput v-model="form.name" placeholder="Orders CDC" />
      </label>
      <label>
        <span class="auth-label">Description</span>
        <textarea
          v-model="form.description"
          rows="3"
          class="auth-input form-textarea"
          placeholder="What this pipeline captures and where it writes."
        />
      </label>
      <div>
        <span class="auth-label">Tags</span>
        <PipelineTagInput v-model="form.tags" :suggestions="allTags" />
        <p class="mt-1 text-xs text-muted-foreground">
          Group pipelines in the list, e.g. by system, team or schedule. Press Enter or comma to add.
        </p>
      </div>
    </div>
    <div class="grid grid-cols-1 gap-4 md:grid-cols-3">
      <div class="rounded-xl border border-border bg-muted/50 p-4">
        <div class="mb-3 h-14 w-14 overflow-hidden rounded-xl bg-white">
          <img src="/images/cdc/pipeline-source.png" alt="Source" class="h-full w-full object-contain" />
        </div>
        <p class="text-sm font-medium">Source · {{ form.sourceType }}</p>
        <p class="mt-1 text-sm text-muted-foreground">{{ form.host }}:{{ form.port }}/{{ form.database }}</p>
        <p v-if="form.sourceSshTunnelId" class="mt-1 text-xs text-primary">via SSH tunnel: {{ sshTunnelName(form.sourceSshTunnelId) }}</p>
        <p class="mt-1 text-xs text-muted-foreground">{{ captureCaption }}</p>
      </div>
      <div class="rounded-xl border border-border bg-muted/50 p-4">
        <div class="mb-3 h-14 w-14 overflow-hidden rounded-xl bg-white">
          <img src="/images/cdc/pipeline-transform.png" alt="Transform" class="h-full w-full object-contain" />
        </div>
        <div class="flex items-center gap-1">
          <p class="text-sm font-medium">Transform · {{ transformCaption }}</p>
          <AppInfoHint text="Optional SMT between source and target" />
        </div>
      </div>
      <div class="rounded-xl border border-border bg-muted/50 p-4">
        <div class="mb-3 h-14 w-14 overflow-hidden rounded-xl bg-white">
          <img src="/images/cdc/pipeline-target.png" alt="Target" class="h-full w-full object-contain" />
        </div>
        <p class="text-sm font-medium">
          Destination · {{
            form.pattern === "source_to_olake"
              ? "Iceberg (OLake)"
              : form.pattern === "source_to_lake"
              ? (form.lakeName || `${form.lakeZone} ${form.lakeFormat}`)
              : form.pattern === "source_to_target"
                ? (form.targetName || form.targetType)
                : form.streamPlatform
          }}
        </p>
        <p class="mt-1 text-sm text-muted-foreground">
          {{
            form.pattern === "source_to_olake"
              ? "OLake stack — no Debezium on this source"
              : form.pattern === "source_to_lake"
              ? `${form.lakeEndpoint} · ${form.lakeBucket}`
              : form.pattern === "source_to_target"
                ? `${form.targetHost}:${form.targetPort}/${form.targetDatabase}`
                : "Real-time change events"
          }}
        </p>
        <p v-if="form.pattern === 'source_to_target' && form.targetSshTunnelId" class="mt-1 text-xs text-primary">
          via SSH tunnel: {{ sshTunnelName(form.targetSshTunnelId) }}
        </p>
        <p class="mt-1 text-xs text-muted-foreground">{{ mappingCaption }}</p>
        <p v-if="form.pattern === 'source_to_target'" class="mt-1 text-xs text-muted-foreground">
          Rejected rows · {{ form.captureMode === "trigger" || form.sinkErrorPolicy === "dlq" ? "Dead-letter queue" : "Fail fast" }}
        </p>
      </div>
    </div>
    <div v-if="form.pattern === 'source_to_target'" class="rounded-xl border border-border bg-muted/40 p-4">
      <div class="flex items-center justify-between gap-3">
        <div class="flex items-center gap-1">
          <p class="text-sm font-medium">Table mapping</p>
          <AppInfoHint text="Same names as source when no custom mappings are defined." />
        </div>
        <AppButton @click="goToWizardStep('mapping')">Edit mapping</AppButton>
      </div>
      <ul v-if="form.mappings.length" class="mt-3 space-y-1.5">
        <li
          v-for="mapping in form.mappings"
          :key="`review-${mapping.source_schema}.${mapping.source_table}`"
          class="grid items-center gap-x-3 gap-y-1"
          style="grid-template-columns: 1fr auto 1fr auto"
        >
          <span class="truncate font-mono text-xs">{{ mapping.source_schema }}.{{ mapping.source_table }}</span>
          <ArrowRight class="h-3 w-3 shrink-0 text-muted-foreground" :stroke-width="1.75" />
          <span class="truncate font-mono text-xs">{{ mapping.target_schema }}.{{ mapping.target_table }}</span>
          <span :class="mappingStatus(mapping).tone">{{ mappingStatus(mapping).label }}</span>
        </li>
      </ul>
    </div>
    <AppContextHint
      v-if="form.pattern !== 'source_to_target'"
      tone="yellow"
      label="Start unavailable"
      :hint="`${startBlockedReason(form.pattern)} Save this draft. Only database replica can Start in this phase.`"
    />
    <div class="flex justify-between border-t border-border pt-5">
      <AppButton @click="wizardBack">Back</AppButton>
      <AppButton variant="primary" :disabled="saving || Boolean(dualCaptureWarning)" @click="save()">
        {{ saving ? "Saving..." : selectedId ? "Save and close" : "Save draft and close" }}
      </AppButton>
    </div>
  </div>
</template>
