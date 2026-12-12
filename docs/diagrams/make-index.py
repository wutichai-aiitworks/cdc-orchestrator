#!/usr/bin/env python3
"""Rebuild docs/diagrams/index.html: one page that links every diagram in this folder.

    python3 docs/diagrams/make-index.py

Groups by file name: architecture.html (current), <group>-*.html (architecture views, sequences, data model,
production, design, …), history/*.html (newest first), and Archify pages kept elsewhere in the repo. Titles come from
src/<name>/candidate.json (meta.title), else the HTML <title>; a source without an HTML is listed as "source only".
Offline, no external assets.
"""
import datetime
import html
import os
import json
import re
import subprocess
from pathlib import Path

HERE = Path(__file__).resolve().parent
LABELS = {
    "architecture": ("Architecture views", "Other views of the system."),
    "production": ("Production", "Sites, the transition from the old system, a fresh customer site."),
    "design": ("Design", "Schemas and plans."),
    "sequence": ("Sequences", "Request and event flows, step by step."),
    "erd": ("Data model", "Tables, keys and relations."),
    "lifecycle": ("Lifecycles", "States and their transitions."),
    "workflow": ("Workflows", "Processes and runbooks."),
    "dataflow": ("Data flows", "Where the data goes."),
    "class": ("Classes", "Types and their relations."),
    "tree": ("Trees", "Containment and breakdowns."),
    "timeline": ("Timelines", "What happened when."),
    "waterfall": ("Waterfalls", "Where the time went."),
}


def repo_name() -> str:
    top = subprocess.run(["git", "rev-parse", "--show-toplevel"], cwd=HERE, capture_output=True, text=True).stdout.strip()
    return Path(top).name if top else HERE.parent.parent.name


def candidate(stem: str):
    try:
        return json.loads((HERE / "src" / stem / "candidate.json").read_text())
    except (OSError, ValueError):
        return None


def title_of(stem: str, page: Path | None) -> str:
    c = candidate(stem)
    if c and c.get("meta", {}).get("title"):
        return c["meta"]["title"]
    if page and page.exists():
        m = re.search(r"<title>(.*?)</title>", page.read_text(errors="ignore")[:20000], re.S)
        if m:
            return re.sub(r"\s+Diagram$", "", html.unescape(m.group(1)).strip())
    return stem


def kind_of(stem: str) -> str:
    c = candidate(stem)
    if not c:
        return "page"
    return c.get("diagram_type") or ("erd" if "entities" in c else "architecture")


def date_of(path: Path) -> str:
    out = subprocess.run(["git", "log", "-1", "--format=%cs", "--", str(path)], cwd=HERE,
                         capture_output=True, text=True).stdout.strip()
    return out or datetime.date.fromtimestamp(path.stat().st_mtime).isoformat()


def entry(href: str, title: str, kind: str, date: str, note: str = "") -> str:
    meta = " · ".join(x for x in (kind, date, note) if x)
    inner = f'<span class="t">{html.escape(title)}</span><span class="m">{html.escape(meta)}</span>'
    if href:
        return f'<a class="card" href="{html.escape(href)}">{inner}</a>'
    return f'<div class="card off">{inner}</div>'


groups = []
cur = HERE / "architecture.html"
if cur.exists():
    groups.append(("Current architecture", "The system as the code stands (updated at the end of every task).",
                   [entry("architecture.html", title_of("architecture", cur), kind_of("architecture"), date_of(cur))]))
by_prefix: dict[str, list] = {}
for p in sorted(HERE.glob("*.html")):
    if p.name in ("index.html", "architecture.html"):
        continue
    by_prefix.setdefault(p.stem.split("-")[0], []).append(p)
order = list(LABELS) + sorted(set(by_prefix) - set(LABELS))
for prefix in order:
    if prefix not in by_prefix:
        continue
    name, blurb = LABELS.get(prefix, (prefix.capitalize(), ""))
    groups.append((name, blurb, [entry(p.name, title_of(p.stem, p), kind_of(p.stem), date_of(p))
                                 for p in by_prefix[prefix]]))
# Archify pages kept elsewhere in the repo (linked from other docs by their path, so not moved here).
ROOT = HERE.parent.parent
SKIP = {".git", "node_modules", "target", "dist", "build", ".nuxt", ".output", ".next", "vendor", ".venv", "venv"}
elsewhere = []
for dirpath, dirnames, filenames in os.walk(ROOT):
    dirnames[:] = [d for d in dirnames if d not in SKIP and Path(dirpath, d) != HERE]
    for f in filenames:
        p = Path(dirpath, f)
        if f.endswith(".html"):
            try:
                with open(p, "rb") as fh:
                    head = fh.read(400_000)
            except OSError:
                continue
            if b"archify-node-enter" in head:
                elsewhere.append(p)
if elsewhere:
    groups.append(("Elsewhere in this repo", "Archify pages kept in their own folders (other docs link to them there).",
                   [entry(os.path.relpath(p, HERE), title_of("", p), str(p.relative_to(ROOT).parent) + "/", date_of(p))
                    for p in sorted(elsewhere)]))

hist = []
pages = {p.stem: p for p in (HERE / "history").glob("*.html")}
srcs = {p.name for p in (HERE / "src" / "history").glob("*") if p.is_dir()}
for stem in sorted(set(pages) | srcs, reverse=True):
    page = pages.get(stem)
    hist.append(entry(f"history/{stem}.html" if page else "", title_of(f"history/{stem}", page),
                      kind_of(f"history/{stem}"), "-".join(stem.split("-")[:3]), "" if page else "source only"))
if hist:
    groups.append(("History", "Earlier versions, newest first. Kept for reference; the current ones are above.", hist))

total = sum(len(g[2]) for g in groups)
body = "\n".join(
    f'<section><h2>{html.escape(n)} <small>{len(items)}</small></h2>'
    + (f"<p>{html.escape(b)}</p>" if b else "")
    + f'<div class="grid">{"".join(items)}</div></section>'
    for n, b, items in groups)
name = html.escape(repo_name())
page = f"""<!DOCTYPE html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>{name} diagrams</title>
<style>
:root {{ color-scheme: light dark; --bg:#f7f7f8; --fg:#1b1d22; --mut:#6b7080; --card:#fff; --bd:#e3e4e8; --acc:#2563eb; }}
@media (prefers-color-scheme: dark) {{ :root {{ --bg:#111317; --fg:#e8e9ec; --mut:#9097a6; --card:#1a1d23; --bd:#2a2e36; --acc:#6ea0ff; }} }}
* {{ box-sizing:border-box }}
body {{ margin:0; font:15px/1.5 -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif; background:var(--bg); color:var(--fg) }}
main {{ max-width:1100px; margin:0 auto; padding:40px 24px 64px }}
h1 {{ font-size:26px; margin:0 0 4px }} h1 + p {{ color:var(--mut); margin:0 0 32px }}
h2 {{ font-size:17px; margin:32px 0 2px }} h2 small {{ color:var(--mut); font-weight:400; font-size:13px }}
section > p {{ color:var(--mut); margin:0 0 12px; font-size:13.5px }}
.grid {{ display:grid; grid-template-columns:repeat(auto-fill, minmax(320px, 1fr)); gap:10px; margin-top:10px }}
.card {{ display:flex; flex-direction:column; gap:4px; padding:12px 14px; background:var(--card); border:1px solid var(--bd);
        border-radius:10px; text-decoration:none; color:inherit; transition:border-color .15s, transform .15s }}
a.card:hover {{ border-color:var(--acc); transform:translateY(-1px) }}
.card .t {{ font-weight:600; font-size:14px }} .card .m {{ color:var(--mut); font-size:12.5px }}
.card.off {{ opacity:.6 }}
</style></head>
<body><main>
<h1>{name} diagrams</h1>
<p>{total} diagram{"s" if total != 1 else ""}. Each opens offline in the browser. Sources: <code>src/</code>; how to update: <code>README.md</code>.</p>
{body}
</main></body></html>
"""
(HERE / "index.html").write_text(page)
print(f"index.html: {total} entries in {len(groups)} groups")
