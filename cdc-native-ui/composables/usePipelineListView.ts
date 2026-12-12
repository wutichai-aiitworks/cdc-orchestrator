// List view of the CDC Pipelines page: search, status / tag filters, sort, the five view modes
// (table, cards, tags, capture, schedule) and paging. View mode and page size are remembered per
// browser. Created once by usePipelinesPage(); the template is components/pipelines/PipelineList.vue.
import type { Component, ComputedRef, Ref } from "vue"
import { ArrowDown, ArrowUp, ArrowUpDown, CalendarClock, LayoutGrid, Radar, Table2, Tags } from "@lucide/vue"
import type { CdcProfile } from "~/composables/useProfilesM3"
import type { LatencyCurrent } from "~/utils/latency"
import { latencySortValue } from "~/utils/latency"
import type { CaptureMode } from "~/composables/usePipelinesPage"

export type PipelineViewMode = "table" | "cards" | "tags" | "capture" | "schedule"

/** List sort: column + direction; `null` keeps the API order (newest first). */
export type PipelineSortKey = "name" | "capture" | "pattern" | "latency"

export interface PipelineListInputs {
  profiles: Ref<CdcProfile[]>
  selectedId: Ref<string>
  editSelected: () => void
  allTags: ComputedRef<string[]>
  captureModeCatalog: Array<{ value: CaptureMode; title: string; description: string }>
  captureModeLabel: (profile: CdcProfile) => string
  pipelineRoute: (profile: CdcProfile) => string
  destinationSummary: (profile: CdcProfile) => string
  latencyById: Ref<Map<string, LatencyCurrent>>
}

export function usePipelineListView({
  profiles,
  selectedId,
  editSelected,
  allTags,
  captureModeCatalog,
  captureModeLabel,
  pipelineRoute,
  destinationSummary,
  latencyById,
}: PipelineListInputs) {
  const pipelineSearch = ref("")

  const pipelineStatusFilter = ref("all")

  /** "all", "__untagged__", or one tag (matched case-insensitively). */
  const pipelineTagFilter = ref("all")

  const UNTAGGED = "__untagged__"

  const PIPELINE_VIEW_MODES: Array<{ key: PipelineViewMode; label: string; icon: Component }> = [
    { key: "table", label: "Table", icon: Table2 },
    { key: "cards", label: "Cards", icon: LayoutGrid },
    { key: "tags", label: "By tag", icon: Tags },
    { key: "capture", label: "By capture", icon: Radar },
    { key: "schedule", label: "Schedule", icon: CalendarClock },
  ]

  const { getPref, setPref } = useViewPrefs()

  const pipelineViewMode = ref<PipelineViewMode>("table")

  onMounted(() => {
    const saved = getPref<string>("pipelines.viewMode", "table")
    if (PIPELINE_VIEW_MODES.some((m) => m.key === saved)) pipelineViewMode.value = saved as PipelineViewMode
  })

  watch(pipelineViewMode, (mode) => setPref("pipelines.viewMode", mode))

  const pipelineSortKey = ref<PipelineSortKey | null>(null)

  const pipelineSortDir = ref<"asc" | "desc">("asc")

  const patternLabel = (profile: CdcProfile) => {
    if (profile.pattern === "source_to_olake") return "Analytics-first"
    if (profile.pattern === "source_to_lake") return "Event-first (Iceberg)"
    if (profile.pattern === "source_to_stream") return "Event-first"
    return "Replica"
  }

  /** Click a header: first click sorts ascending, second flips, third returns to API order. */
  const togglePipelineSort = (key: PipelineSortKey) => {
    if (pipelineSortKey.value !== key) {
      pipelineSortKey.value = key
      pipelineSortDir.value = "asc"
    } else if (pipelineSortDir.value === "asc") {
      pipelineSortDir.value = "desc"
    } else {
      pipelineSortKey.value = null
      pipelineSortDir.value = "asc"
    }
  }

  const pipelineSortValue = (profile: CdcProfile, key: PipelineSortKey) => {
    switch (key) {
      case "name":
        return profile.name || ""
      case "capture":
        return captureModeLabel(profile)
      case "pattern":
        return patternLabel(profile)
      case "latency":
        return ""
    }
  }

  const pipelineSortIcon = (key: PipelineSortKey) =>
    pipelineSortKey.value !== key ? ArrowUpDown : pipelineSortDir.value === "asc" ? ArrowUp : ArrowDown

  const pipelineAriaSort = (key: PipelineSortKey) =>
    pipelineSortKey.value !== key ? "none" : pipelineSortDir.value === "asc" ? "ascending" : "descending"

  const filteredProfiles = computed(() => {
    const query = pipelineSearch.value.trim().toLowerCase()
    const status = pipelineStatusFilter.value
    const key = pipelineSortKey.value
    const dir = pipelineSortDir.value === "asc" ? 1 : -1
    const collator = new Intl.Collator(undefined, { sensitivity: "base", numeric: true })
    const tag = pipelineTagFilter.value
    const matches = profiles.value.filter((profile) => {
      if (status !== "all" && String(profile.status || "").toLowerCase() !== status) return false
      const tags = profile.tags ?? []
      if (tag === UNTAGGED && tags.length) return false
      if (tag !== "all" && tag !== UNTAGGED && !tags.some((t) => t.toLowerCase() === tag.toLowerCase())) return false
      if (!query) return true
      const haystack = [
        profile.name,
        profile.description,
        ...tags,
        profile.status,
        profile.source.source_type,
        profile.target?.target_type,
        captureModeLabel(profile),
        patternLabel(profile),
        pipelineRoute(profile),
        destinationSummary(profile),
      ]
        .filter(Boolean)
        .join(" ")
        .toLowerCase()
      return haystack.includes(query)
    })
    if (!key) return matches
    if (key === "latency") {
      // Numeric; pipelines without a measurement sort last in both directions.
      const v = (p: CdcProfile) => latencySortValue(latencyById.value.get(p.id))
      return [...matches].sort((a, b) => {
        const x = v(a)
        const y = v(b)
        if (x === null && y === null) return collator.compare(a.name || "", b.name || "")
        if (x === null) return 1
        if (y === null) return -1
        return (x - y) * dir
      })
    }
    // Stable: equal keys keep the API order, and ties on capture/pattern fall back to name.
    return [...matches].sort((a, b) => {
      const primary = collator.compare(pipelineSortValue(a, key), pipelineSortValue(b, key))
      if (primary) return primary * dir
      return key === "name" ? 0 : collator.compare(a.name || "", b.name || "")
    })
  })

  /** Tag view: one group per tag (a pipeline with two tags shows in both), untagged last. */
  const profilesByTag = computed(() => {
    const groups = new Map<string, { key: string; label: string; items: CdcProfile[] }>()
    for (const tag of allTags.value) groups.set(tag.toLowerCase(), { key: tag, label: tag, items: [] })
    const untagged: CdcProfile[] = []
    for (const profile of filteredProfiles.value) {
      const tags = profile.tags ?? []
      if (!tags.length) untagged.push(profile)
      for (const tag of tags) groups.get(tag.toLowerCase())?.items.push(profile)
    }
    const out = [...groups.values()].filter((g) => g.items.length)
    if (untagged.length) out.push({ key: UNTAGGED, label: "Untagged", items: untagged })
    return out
  })

  /**
   * Capture view: one group per capture mode, in catalog order, empty groups hidden.
   * Missing/unknown modes fold into "logical" so headers agree with captureModeLabel().
   */
  const profilesByCapture = computed(() => {
    const groups = new Map(
      captureModeCatalog.map((c) => [c.value, { key: c.value, label: c.title, description: c.description, items: [] as CdcProfile[] }])
    )
    for (const profile of filteredProfiles.value) {
      const mode = String(profile.source.capture_mode || "logical").toLowerCase() as CaptureMode
      ;(groups.get(mode) ?? groups.get("logical")!).items.push(profile)
    }
    return [...groups.values()].filter((g) => g.items.length)
  })

  const visibleProfileIds = computed(() => new Set(filteredProfiles.value.map((p) => p.id)))

  // ── Pagination (client-side, every view mode) ────────────────────────────────
  const PIPELINE_PAGE_SIZES = [12, 24, 48, 96]

  const pipelinePage = ref(1)

  const pipelinePageSize = ref(24)

  onMounted(() => {
    const saved = Number(getPref<number>("pipelines.pageSize", 24))
    if (PIPELINE_PAGE_SIZES.includes(saved)) pipelinePageSize.value = saved
  })

  watch(pipelinePageSize, (size) => setPref("pipelines.pageSize", size))

  // A new query or view starts from the first page.
  watch(
    [pipelineSearch, pipelineStatusFilter, pipelineTagFilter, pipelineSortKey, pipelineSortDir, pipelineViewMode],
    () => {
      pipelinePage.value = 1
    },
  )

  const pageSlice = <T,>(items: T[]) => {
    const start = (pipelinePage.value - 1) * pipelinePageSize.value
    return items.slice(start, start + pipelinePageSize.value)
  }

  const pagedProfiles = computed(() => pageSlice(filteredProfiles.value))

  /**
   * Grouped views page over the flattened (group, pipeline) entries so groups stay
   * contiguous across pages; a group cut by a page boundary continues on the next.
   * `total` keeps the group's full size for its header badge.
   */
  const pageGroups = <G extends { key: string; items: CdcProfile[] }>(groups: G[]) => {
    const flat = groups.flatMap((group) => group.items.map((profile) => ({ group, profile })))
    const out = new Map<string, G & { total: number }>()
    for (const { group, profile } of pageSlice(flat)) {
      if (!out.has(group.key)) out.set(group.key, { ...group, total: group.items.length, items: [] })
      out.get(group.key)!.items.push(profile)
    }
    return [...out.values()]
  }

  const profilesByTagEntries = computed(() => profilesByTag.value.reduce((n, g) => n + g.items.length, 0))

  const profilesByCaptureEntries = computed(() => profilesByCapture.value.reduce((n, g) => n + g.items.length, 0))

  const pagedProfilesByTag = computed(() => pageGroups(profilesByTag.value))

  const pagedProfilesByCapture = computed(() => pageGroups(profilesByCapture.value))

  /** Rows the pager counts in the current view (tag view repeats multi-tag pipelines). */
  const pipelinePagerTotal = computed(() => {
    if (pipelineViewMode.value === "tags") return profilesByTagEntries.value
    if (pipelineViewMode.value === "capture") return profilesByCaptureEntries.value
    return filteredProfiles.value.length
  })

  const statusFilterOptions = computed(() => {
    const seen = new Set<string>()
    for (const profile of profiles.value) {
      const status = String(profile.status || "").trim().toLowerCase()
      if (status) seen.add(status)
    }
    return ["all", ...[...seen].sort((a, b) => a.localeCompare(b))]
  })

  const openEdit = (profile: CdcProfile) => {
    selectedId.value = profile.id
    editSelected()
  }

  return {
    pipelineSearch,
    pipelineStatusFilter,
    pipelineTagFilter,
    UNTAGGED,
    PIPELINE_VIEW_MODES,
    pipelineViewMode,
    pipelineSortKey,
    pipelineSortDir,
    patternLabel,
    togglePipelineSort,
    pipelineSortValue,
    pipelineSortIcon,
    pipelineAriaSort,
    filteredProfiles,
    profilesByTag,
    profilesByCapture,
    visibleProfileIds,
    PIPELINE_PAGE_SIZES,
    pipelinePage,
    pipelinePageSize,
    pageSlice,
    pagedProfiles,
    pageGroups,
    profilesByTagEntries,
    profilesByCaptureEntries,
    pagedProfilesByTag,
    pagedProfilesByCapture,
    pipelinePagerTotal,
    statusFilterOptions,
    openEdit,
  }
}
