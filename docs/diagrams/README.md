# Diagrams

Every Archify diagram of this repo, in one folder. Open **[index.html](index.html)**: it lists them all, grouped, with
titles and dates. Each diagram is one self-contained HTML file that works offline.

```
index.html                       the list (rebuild: python3 docs/diagrams/make-index.py)
architecture.html                the architecture as the code stands now
architecture-<view>.html         another architecture view, when there is one
<type>-<name>.html               sequences, data model (erd), lifecycles, workflows, …
history/<date>-<name>.html       earlier versions, kept for reference
src/<name>/                      each diagram's source (candidate.json) and its Archify receipts
make-index.py                    builds index.html
```

## Updating the architecture (definition of done)

1. Keep the current one as a snapshot: copy `architecture.html` to `history/<YYYY-MM-DD-HHMM>-architecture.html`
   and `src/architecture/` to `src/history/<same name>/`.
2. Edit `src/architecture/candidate.json`: only what the task changed, plus `meta.repository.revision`
   (`git rev-parse HEAD`).
3. Finalize, then rebuild the index:

   ```bash
   node ~/.claude/skills/archify/bin/archify.mjs finalize architecture docs/diagrams/src/architecture/candidate.json \
     docs/diagrams/architecture.html --repo-root . --quality showcase --out-dir docs/diagrams/src/architecture
   python3 docs/diagrams/make-index.py
   ```

## Adding a diagram

Put its source in `src/<type>-<name>/candidate.json` and finalize it to `docs/diagrams/<type>-<name>.html` with
`--out-dir docs/diagrams/src/<type>-<name>`, then rebuild the index. Never write diagrams to `.archify/`: this folder
replaced it.
