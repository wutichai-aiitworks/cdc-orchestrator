<script setup lang="ts">
// Wizard step "transform" of the pipeline editor — state from usePipelinesPageContext().
import { ArrowRight, Filter } from "@lucide/vue"

const {
  step,
  form,
  transformCatalog,
  wizardBack,
  wizardNext,
} = usePipelinesPageContext()
</script>

<template>
  <div class="space-y-5">
    <div>
      <AppSectionTitle title="Transform" hint="Optional single-message transforms, the same SMT step as Debezium Stage. Skip with None." />
    </div>
    <div class="grid grid-cols-1 gap-3 md:grid-cols-3">
      <button
        v-for="item in transformCatalog"
        :key="item.value"
        type="button"
        class="list-option"
        :class="{ 'list-option-active': form.transformPreset === item.value }"
        @click="form.transformPreset = item.value"
      >
        <div class="flex items-start gap-3">
          <div class="mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-xl bg-white">
            <img
              v-if="item.value !== 'none'"
              src="/images/cdc/pipeline-transform.png"
              alt=""
              class="h-8 w-8 object-contain"
            />
            <Filter v-else class="h-4 w-4 text-muted-foreground" :stroke-width="1.75" />
          </div>
          <div class="min-w-0 text-left">
            <div class="flex items-center gap-1">
              <p class="text-sm font-medium">{{ item.title }}</p>
              <AppInfoHint :text="item.description" />
            </div>
          </div>
        </div>
      </button>
    </div>
    <div class="flex justify-between border-t border-border pt-5">
      <AppButton @click="wizardBack">Back</AppButton>
      <AppButton variant="primary" @click="wizardNext">
        Next: Target <ArrowRight class="h-4 w-4" :stroke-width="1.75" />
      </AppButton>
    </div>
  </div>
</template>
