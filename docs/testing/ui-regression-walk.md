# UI regression walk (`/pipelines`)

A browser check for refactors of the CDC Pipelines page. It builds the native UI twice (a base
ref, and your working tree), walks the same path through both, and compares what each page
showed. Use it before committing any change to the page that should not change what the page does:

- `pages/pipelines.vue`
- `composables/usePipelinesPage.ts` and `composables/usePipelineListView.ts`
- `components/pipelines/*`
- the shared components they use

The Playwright suite in `tests/api/` tests the API only; this is the check for the UI.

```bash
npm run ui:walk:compare                 # working tree vs HEAD
npm run ui:walk:compare -- v1.2.0       # working tree vs a tag or commit
```

Exit code: `0` same, `1` different (or a walk error), `2` setup problem. The runs and logs are in
`test-results/ui-walk/` (gitignored). One comparison takes about 2–3 minutes, mostly the two builds.

## What it needs

- The local stack up (`docker/dev/deploy.sh`): the orchestrator answering at `ORCH_URL`
  (default `http://127.0.0.1:9788`) with some pipelines in it.
- The API token in `docker/dev/secrets/dev/orch_api_token`, or set `ORCH_TOKEN_FILE`. The UI servers
  get it through their environment; it is never printed.
- `cdc-native-ui/node_modules` installed. The base build uses it through a symlink.

Both UIs run on random loopback ports with UI login switched off (`AUTH_MODE=none`,
`ALLOW_OPEN_AUTH=true`, `HOST=127.0.0.1`). They are stopped when the script ends. The base ref is
checked out in a temporary git worktree, which is removed when the script ends.

## What the walk does

`scripts/ui-walk/walk.mjs` records one run. At each step below, it records the visible page text
(digits masked) and every visible control (name, value or selected state, disabled):

1. **List.** All five views (table, cards, by tag, by capture, schedule), then:
   - sort by name, ascending and descending;
   - search, open the pipeline, and come back with *All pipelines* — the search must still apply;
   - the status filter and a tag filter.
2. **Detail and wizard.** For each chosen pipeline: its detail page, then *Edit* / *Continue setup*,
   every wizard step, and *Close*. Nothing is saved.
3. **New pipeline.** Every step of the empty wizard. Then it saves a draft named
   `ui-walk-<time>`, deletes it from its detail page, and checks that the draft is gone. If
   something fails, the draft is deleted through the API instead. `--no-write` skips this step.

**Which pipelines:** `UI_WALK_PIPELINES="Name A,Name B"` chooses them. Without it, the walk picks:
- the first draft by name;
- then the first non-draft of each source type;
- at most 3 in total.

The same data always gives the same choice.

The walk refuses any URL that is not `127.0.0.1` / `localhost`, because it writes a draft.

You can also run the parts on their own, for example against `npm run dev`:

```bash
npm run ui:walk -- --url http://127.0.0.1:5173 --out test-results/ui-walk/a.json [--no-write] [--headed]
npm run ui:walk:diff -- test-results/ui-walk/a.json test-results/ui-walk/b.json
```

## Reading a difference

- **Live data.** A running pipeline's latency or row counts can change between the two runs.
  The script walks both builds back to back to keep that window short. If a difference shows only
  in such a value, run the comparison again: a real change shows up every time.
- **A missing snapshot or `ABORTED`.** A step could not be reached, for example a button was
  renamed or a component did not render. Components register by file name (`pathPrefix: false`).
  A component tag that matches no file renders nothing, and neither the typecheck nor the build
  reports it. This walk does.
- **An intended change** (a new label, a new button) shows up as a difference. Check that it is
  the only one, and commit.

Base and new are walked against the same orchestrator. To test a change that also needs a new
orchestrator, deploy the orchestrator first, then compare.

`scripts/ui-walk/lib.mjs` holds the pure parts: choosing pipelines, masking, comparing. They are
unit-tested in `tests/unit/uiWalk.test.ts`.
