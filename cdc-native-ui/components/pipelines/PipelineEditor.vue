<script setup lang="ts">
// Create / edit wizard of a pipeline: flow header, name + draft bar, and the active step.
import { Save } from "@lucide/vue"

const {
  step,
  saving,
  form,
  canContinueSource,
  canContinueTarget,
  canContinueMapping,
  saveDraft,
  closeWizard,
  goToWizardStep,
  sourceCaption,
  transformCaption,
  targetCaption,
  mappingCaption,
} = usePipelinesPageContext()
</script>

<template>
  <section class="stat-card">
      <form class="contents" @submit.prevent>
      <PipelineFlow
        variant="designer"
        :pattern="form.pattern"
        :active-node="step"
        :source-configured="canContinueSource"
        :transform-configured="form.transformPreset !== 'none'"
        :target-configured="canContinueTarget"
        :mapping-configured="canContinueMapping && form.mappings.length > 0"
        :review-ready="step === 'review'"
        :source-caption="sourceCaption"
        :transform-caption="transformCaption"
        :target-caption="targetCaption"
        :mapping-caption="mappingCaption"
        @select="(id) => goToWizardStep(id)"
      />
      <div class="mb-4 flex items-center justify-center gap-1.5 text-sm font-medium text-foreground">
        <span>Pipeline steps</span>
        <AppInfoHint
          text="Click a step above to jump back. Connect the target first, then map source tables one by one. Save a draft at any time and continue later."
        />
      </div>
      <div class="mb-6 flex flex-wrap items-end justify-between gap-3 rounded-xl border border-border bg-muted/40 p-3">
        <label class="min-w-[220px] flex-1">
          <AppFormLabel
            label="Pipeline name"
            hint="Optional — saved as Draft with the source database type when empty."
          />
          <AppInput v-model="form.name" :placeholder="`Optional — saved as Draft · ${form.sourceType} if empty`" />
        </label>
        <div class="flex flex-wrap gap-2">
          <AppButton :disabled="saving" @click="closeWizard">Close</AppButton>
          <AppButton variant="primary" :disabled="saving" @click="saveDraft">
            <Save class="h-4 w-4" :stroke-width="1.75" />
            {{ saving ? "Saving..." : "Save draft" }}
          </AppButton>
        </div>
      </div>

      <PipelineSourceStep v-if="step === 'source'" />
      <PipelineTransformStep v-else-if="step === 'transform'" />
      <PipelineTargetStep v-else-if="step === 'target'" />
      <PipelineMappingStep v-else-if="step === 'mapping'" />
      <PipelineReviewStep v-else />
      </form>
    </section>
</template>
