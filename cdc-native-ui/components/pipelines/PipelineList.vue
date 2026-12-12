<script setup lang="ts">
// Pipeline list: search, filters, view modes (table, cards, tags, capture, schedule) and paging.
import { ArrowRight, Filter, Pencil, Radar, Search, Tags, Trash2, Waves } from "@lucide/vue"
import { versionLine, versionTitle } from "~/utils/cdcReadiness"
import type { PipelineSortKey } from "~/composables/usePipelinesPage"

const {
  dbVersions,
  profiles,
  step,
  loading,
  pendingDelete,
  selected,
  pipelineSearch,
  pipelineStatusFilter,
  pipelineTagFilter,
  UNTAGGED,
  PIPELINE_VIEW_MODES,
  pipelineViewMode,
  pipelineSortKey,
  latencyById,
  captureModeLabel,
  patternLabel,
  pipelineRoute,
  togglePipelineSort,
  pipelineSortIcon,
  pipelineAriaSort,
  filteredProfiles,
  allTags,
  profilesByTag,
  profilesByCapture,
  visibleProfileIds,
  PIPELINE_PAGE_SIZES,
  pipelinePage,
  pipelinePageSize,
  pagedProfiles,
  pagedProfilesByTag,
  pagedProfilesByCapture,
  pipelinePagerTotal,
  statusFilterOptions,
  openEdit,
  route,
  selectPipeline,
} = usePipelinesPageContext()
</script>

<template>
  <AppCard>
    <div class="grid grid-cols-1 gap-3 sm:grid-cols-4">
      <label class="sm:col-span-2">
        <span class="auth-label">Search</span>
        <div class="relative">
          <Search class="pointer-events-none absolute left-3 top-3 h-4 w-4 text-muted-foreground" :stroke-width="1.75" />
          <AppInput v-model="pipelineSearch" input-class="pl-9" placeholder="Search name, tag, source, or target..." />
        </div>
      </label>
      <label>
        <span class="auth-label">Status</span>
        <AppSelect v-model="pipelineStatusFilter" aria-label="Filter pipelines by status">
          <option v-for="status in statusFilterOptions" :key="status" :value="status">
            {{ status === "all" ? "All statuses" : status }}
          </option>
        </AppSelect>
      </label>
      <label>
        <span class="auth-label">Tag</span>
        <AppSelect v-model="pipelineTagFilter" aria-label="Filter pipelines by tag">
          <option value="all">All tags</option>
          <option v-for="tag in allTags" :key="tag" :value="tag">{{ tag }}</option>
          <option :value="UNTAGGED">Untagged</option>
        </AppSelect>
      </label>
    </div>
  </AppCard>

  <AppCard>
    <div class="mb-3 flex flex-wrap items-center justify-between gap-2">
      <p class="text-xs text-muted-foreground">
        {{ filteredProfiles.length }}{{ filteredProfiles.length !== profiles.length ? ` of ${profiles.length}` : "" }}
        pipeline{{ filteredProfiles.length === 1 ? "" : "s" }}
        <button
          v-if="pipelineTagFilter !== 'all'"
          type="button"
          class="ml-2 text-brand-600 hover:underline dark:text-brand-400"
          @click="pipelineTagFilter = 'all'"
        >
          Clear tag filter
        </button>
      </p>
      <div class="inline-flex rounded-lg border border-border bg-muted/40 p-0.5" role="tablist" aria-label="Pipeline view">
        <button
          v-for="mode in PIPELINE_VIEW_MODES"
          :key="mode.key"
          type="button"
          role="tab"
          :aria-selected="pipelineViewMode === mode.key"
          class="inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 text-xs font-medium transition-colors"
          :class="pipelineViewMode === mode.key ? 'bg-card text-foreground shadow-sm' : 'text-muted-foreground hover:text-foreground'"
          @click="pipelineViewMode = mode.key"
        >
          <component :is="mode.icon" class="h-3.5 w-3.5" :stroke-width="1.75" />
          <span class="hidden sm:inline">{{ mode.label }}</span>
        </button>
      </div>
    </div>

    <template v-if="pipelineViewMode === 'table'">
      <AppTable>
        <thead>
          <tr>
            <th scope="col"
              v-for="col in ([
                { key: 'name', label: 'Name' },
                { key: null, label: 'Source → target' },
                { key: 'capture', label: 'Capture' },
                { key: 'pattern', label: 'Pattern' },
                { key: 'latency', label: 'Latency' },
              ] as Array<{ key: PipelineSortKey | null; label: string }>)"
              :key="col.label"
              :aria-sort="col.key ? pipelineAriaSort(col.key) : undefined"
            >
              <button
                v-if="col.key"
                type="button"
                class="group/sort -mx-1 inline-flex items-center gap-1 rounded px-1 hover:text-foreground"
                :class="pipelineSortKey === col.key ? 'text-foreground' : ''"
                :title="`Sort by ${col.label.toLowerCase()}`"
                @click="togglePipelineSort(col.key)"
              >
                {{ col.label }}
                <component
                  :is="pipelineSortIcon(col.key)"
                  class="h-3.5 w-3.5 shrink-0"
                  :class="pipelineSortKey === col.key ? 'opacity-100' : 'opacity-40 group-hover/sort:opacity-80'"
                  :stroke-width="1.75"
                />
              </button>
              <template v-else>{{ col.label }}</template>
            </th>
            <th scope="col">Status</th>
            <th scope="col" class="w-28" />
          </tr>
        </thead>
        <tbody>
          <tr
            v-for="profile in pagedProfiles"
            :key="profile.id"
            class="group cursor-pointer"
            @click="selectPipeline(profile.id)"
          >
            <td>
              <div class="flex items-center gap-1.5">
                <p class="font-medium">{{ profile.name }}</p>
                <!-- Description sits behind an icon so long notes don't widen the table. -->
                <AppInfoHint
                  v-if="profile.description"
                  :text="profile.description"
                  :aria-label="`About ${profile.name}`"
                />
              </div>
              <div v-if="profile.tags?.length" class="mt-1 flex flex-wrap gap-1" @click.stop>
                <button
                  v-for="tag in profile.tags"
                  :key="tag"
                  type="button"
                  class="tag-chip hover:bg-brand-500/20"
                  :title="`Show only '${tag}'`"
                  @click="pipelineTagFilter = tag"
                >
                  {{ tag }}
                </button>
              </div>
            </td>
            <td>
              <div class="flex items-center gap-1.5">
                <AppDbIcon :type="profile.source.source_type" size="sm" class="opacity-90" />
                <ArrowRight class="h-3 w-3 shrink-0 text-muted-foreground" :stroke-width="1.75" />
                <AppDbIcon
                  v-if="profile.pattern === 'source_to_target'"
                  :type="profile.target?.target_type || 'postgres'"
                  size="sm"
                  class="opacity-90"
                />
                <Waves v-else class="h-4 w-4 text-muted-foreground" :stroke-width="1.75" />
              </div>
              <p class="mt-1 font-mono text-xs text-muted-foreground">{{ pipelineRoute(profile) }}</p>
              <p
                v-if="versionLine(dbVersions[profile.id], profile.pattern === 'source_to_target')"
                class="mt-0.5 text-[11px] text-muted-foreground"
                :title="[versionTitle(dbVersions[profile.id]?.source), versionTitle(dbVersions[profile.id]?.target)].filter(Boolean).join('\n')"
              >{{ versionLine(dbVersions[profile.id], profile.pattern === 'source_to_target') }}</p>
            </td>
            <td>{{ captureModeLabel(profile) }}</td>
            <td>{{ patternLabel(profile) }}</td>
            <td>
              <LatencyChip v-if="profile.status === 'running'" :latency="latencyById.get(profile.id)" />
              <span v-else class="text-xs text-muted-foreground">—</span>
            </td>
            <td><AppStatusBadge :status="profile.status" /></td>
            <td>
              <div class="flex items-center justify-end gap-1" @click.stop>
                <button
                  type="button"
                  class="icon-button"
                  :title="profile.status === 'draft' ? 'Continue setup' : 'Edit'"
                  :aria-label="profile.status === 'draft' ? 'Continue setup' : 'Edit'"
                  @click="openEdit(profile)"
                >
                  <Pencil class="h-4 w-4" :stroke-width="1.75" />
                </button>
                <button
                  type="button"
                  class="icon-button text-red-500"
                  title="Delete"
                  aria-label="Delete"
                  @click="pendingDelete = profile"
                >
                  <Trash2 class="h-4 w-4" :stroke-width="1.75" />
                </button>
              </div>
            </td>
          </tr>
          <tr v-if="loading && !profiles.length">
            <td colspan="6" class="py-6 text-center text-sm text-muted-foreground">Loading pipelines…</td>
          </tr>
          <tr v-else-if="!filteredProfiles.length">
            <td colspan="6">
              <AppStateBlock
                kind="empty"
                :message="profiles.length ? 'No pipelines match this search.' : 'No pipelines configured yet. Use New Pipeline to add one.'"
              />
            </td>
          </tr>
        </tbody>
      </AppTable>
    </template>

    <template v-else-if="pipelineViewMode === 'cards'">
      <div v-if="filteredProfiles.length" class="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-3">
        <PipelineCard
          v-for="profile in pagedProfiles"
          :key="profile.id"
          :profile="profile"
          :route="pipelineRoute(profile)"
          :capture="captureModeLabel(profile)"
          :pattern="patternLabel(profile)"
          :latency="latencyById.get(profile.id)"
          @select="selectPipeline(profile.id)"
          @edit="openEdit(profile)"
          @delete="pendingDelete = profile"
          @tag="pipelineTagFilter = $event"
        />
      </div>
      <AppStateBlock
        v-else
        :kind="loading && !profiles.length ? 'loading' : 'empty'"
        :message="loading && !profiles.length ? 'Loading pipelines…' : profiles.length ? 'No pipelines match this search.' : 'No pipelines configured yet. Use New Pipeline to add one.'"
      />
    </template>

    <template v-else-if="pipelineViewMode === 'tags'">
      <div v-if="profilesByTag.length" class="space-y-5">
        <section v-for="group in pagedProfilesByTag" :key="group.key">
          <h3 class="mb-2 flex items-center gap-2 text-sm font-semibold text-foreground">
            <Tags class="h-4 w-4 text-muted-foreground" :stroke-width="1.75" />
            <button
              v-if="group.key !== UNTAGGED"
              type="button"
              class="hover:underline"
              :title="`Show only '${group.label}'`"
              @click="pipelineTagFilter = group.key"
            >
              {{ group.label }}
            </button>
            <span v-else class="text-muted-foreground">{{ group.label }}</span>
            <span class="badge-neutral">{{ group.total }}</span>
          </h3>
          <div class="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-3">
              <PipelineCard
            v-for="profile in group.items"
            :key="profile.id"
            :profile="profile"
            :route="pipelineRoute(profile)"
            :capture="captureModeLabel(profile)"
            :pattern="patternLabel(profile)"
          :latency="latencyById.get(profile.id)"
            @select="selectPipeline(profile.id)"
            @edit="openEdit(profile)"
            @delete="pendingDelete = profile"
            @tag="pipelineTagFilter = $event"
          />
          </div>
        </section>
      </div>
      <AppStateBlock
        v-else
        :kind="loading && !profiles.length ? 'loading' : 'empty'"
        :message="loading && !profiles.length ? 'Loading pipelines…' : profiles.length ? 'No pipelines match this search.' : 'No pipelines configured yet. Use New Pipeline to add one.'"
      />
      <p v-if="profilesByTag.length && !allTags.length" class="mt-3 text-xs text-muted-foreground">
        No tags yet. Edit a pipeline and add tags on the first step to group it here.
      </p>
    </template>

    <template v-else-if="pipelineViewMode === 'capture'">
      <div v-if="profilesByCapture.length" class="space-y-5">
        <section v-for="group in pagedProfilesByCapture" :key="group.key">
          <h3 class="flex items-center gap-2 text-sm font-semibold text-foreground">
            <Radar class="h-4 w-4 text-muted-foreground" :stroke-width="1.75" />
            {{ group.label }}
            <span class="badge-neutral">{{ group.total }}</span>
          </h3>
          <p class="mb-2 mt-0.5 text-xs text-muted-foreground">{{ group.description }}</p>
          <div class="grid grid-cols-1 gap-3 md:grid-cols-2 xl:grid-cols-3">
            <PipelineCard
              v-for="profile in group.items"
              :key="profile.id"
              :profile="profile"
              :route="pipelineRoute(profile)"
              :capture="captureModeLabel(profile)"
              :pattern="patternLabel(profile)"
          :latency="latencyById.get(profile.id)"
              @select="selectPipeline(profile.id)"
              @edit="openEdit(profile)"
              @delete="pendingDelete = profile"
              @tag="pipelineTagFilter = $event"
            />
          </div>
        </section>
      </div>
      <AppStateBlock
        v-else
        :kind="loading && !profiles.length ? 'loading' : 'empty'"
        :message="loading && !profiles.length ? 'Loading pipelines…' : profiles.length ? 'No pipelines match this search.' : 'No pipelines configured yet. Use New Pipeline to add one.'"
      />
    </template>

    <PipelineScheduleView
      v-else
      v-model:page="pipelinePage"
      v-model:page-size="pipelinePageSize"
      :page-sizes="PIPELINE_PAGE_SIZES"
      :visible-ids="visibleProfileIds"
      @select="selectPipeline"
    />

    <AppListPager
      v-if="pipelineViewMode !== 'schedule'"
      v-model:page="pipelinePage"
      v-model:page-size="pipelinePageSize"
      :total="pipelinePagerTotal"
      :sizes="PIPELINE_PAGE_SIZES"
      :noun="pipelineViewMode === 'tags' ? 'entries' : 'pipelines'"
    />
  </AppCard>
</template>
