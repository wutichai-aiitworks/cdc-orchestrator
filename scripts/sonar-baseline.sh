#!/bin/bash
# Pin a SonarQube project's new-code period to its latest analysis.
#
# Why: sonar.scm.disabled=true (shallow tag clones), so Sonar cannot date lines.
# When a directory joins sonar.sources, every existing issue in it counts as new
# and the gate fails on new_violations / new_coverage. Run this once after the
# first analysis that includes the new directory; later analyses then measure
# only what changed since.
#
# Usage:
#   SONAR_HOST_URL=http://localhost:9900 SONAR_TOKEN=... scripts/sonar-baseline.sh <projectKey> [branch]
#   ./sonar.sh                      # rescan: the gate now judges changes after the baseline
#
# Needs "Administer" on the project. Prints the analysis it pinned; never prints the token.
set -euo pipefail

project="${1:?usage: $0 <projectKey> [branch]}"
branch="${2:-}"
host="${SONAR_HOST_URL:?set SONAR_HOST_URL}"
token="${SONAR_TOKEN:-${SONAR_LOCAL_TOKEN:-}}"
: "${token:?set SONAR_TOKEN (or SONAR_LOCAL_TOKEN)}"

branch_q=""
[ -n "$branch" ] && branch_q="&branch=$branch"

analyses=$(curl -fsS -u "$token:" "$host/api/project_analyses/search?project=$project&ps=1$branch_q")
key=$(printf '%s' "$analyses" | node -e 'let s="";process.stdin.on("data",d=>s+=d).on("end",()=>{const a=JSON.parse(s).analyses||[];if(!a.length)process.exit(3);console.log(a[0].key+"\t"+a[0].date+"\t"+(a[0].projectVersion||""))})') || {
  echo "No analysis found for $project; scan it first." >&2
  exit 3
}
IFS=$'\t' read -r analysis date version <<<"$key"

curl -fsS -u "$token:" -X POST "$host/api/new_code_periods/set" \
  --data-urlencode "project=$project" \
  ${branch:+--data-urlencode "branch=$branch"} \
  --data-urlencode "type=SPECIFIC_ANALYSIS" \
  --data-urlencode "value=$analysis"

echo "New code for $project${branch:+ ($branch)} now starts after analysis $analysis ($date, version $version)."
