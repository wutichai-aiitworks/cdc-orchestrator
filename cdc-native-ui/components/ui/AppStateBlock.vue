<script setup lang="ts">
import { splitErrorMessage } from "~/utils/apiError"

const props = withDefaults(
  defineProps<{
    kind: "loading" | "error" | "empty" | "success"
    message: string
  }>(),
  {
    kind: "empty",
  }
)

// Errors from formatApiError carry "plain words — Technical detail: raw text": show the words,
// fold the raw text (status code, stack summary) under a disclosure for whoever needs it.
const parts = computed(() =>
  props.kind === "error" ? splitErrorMessage(props.message) : { summary: props.message, detail: "" },
)
</script>

<template>
  <div
    class="text-sm"
    :role="kind === 'error' ? 'alert' : kind === 'loading' ? 'status' : undefined"
    :class="
      kind === 'error'
        ? 'alert-error'
        : kind === 'success'
          ? 'alert-success'
        : kind === 'loading'
          ? 'alert-info'
          : 'rounded-xl border border-border bg-muted px-4 py-3 text-muted-foreground'
    "
  >
    <span class="whitespace-pre-line">{{ parts.summary }}</span>
    <details v-if="parts.detail" class="mt-1.5">
      <summary class="cursor-pointer select-none text-xs opacity-80 hover:opacity-100">Technical detail</summary>
      <pre class="mt-1 max-h-48 overflow-auto whitespace-pre-wrap break-words font-mono text-xs opacity-90">{{ parts.detail }}</pre>
    </details>
  </div>
</template>
