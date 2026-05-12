#!/usr/bin/env bash
# Roda k6 com dashboard ao vivo e arquiva o resultado em test/history/<timestamp>/.
# Uso: ./run-test.sh "descricao da mudanca desse run"
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

NOTE="${1:-}"
TS="$(date +%Y-%m-%dT%H-%M-%S)"
HIST_DIR="test/history/$TS"
mkdir -p "$HIST_DIR"

# Snapshot do estado do repo ANTES do run
git rev-parse HEAD              > "$HIST_DIR/git-head.txt"        2>/dev/null || true
git rev-parse --abbrev-ref HEAD > "$HIST_DIR/git-branch.txt"      2>/dev/null || true
git status --porcelain          > "$HIST_DIR/git-status.txt"      2>/dev/null || true
git diff --stat HEAD            > "$HIST_DIR/git-diff-stat.txt"   2>/dev/null || true
git diff HEAD                   > "$HIST_DIR/git-diff.patch"      2>/dev/null || true

echo "=> dashboard: http://localhost:5665"
echo "=> arquivando em: $HIST_DIR"

K6_WEB_DASHBOARD=true \
K6_WEB_DASHBOARD_OPEN=true \
K6_WEB_DASHBOARD_PORT=5665 \
K6_WEB_DASHBOARD_EXPORT="$HIST_DIR/report.html" \
K6_NO_USAGE_REPORT=true \
k6 run test/test.js 2>&1 | tee "$HIST_DIR/k6.log"

# results.json é escrito pelo test.js em test/results.json; copia pro history
cp test/results.json "$HIST_DIR/results.json"

# NOTES.md com métricas-chave + contexto git
{
  echo "# Run $TS"
  echo
  if [ -n "$NOTE" ]; then
    echo "**Mudança:** $NOTE"
    echo
  fi
  echo "## Métricas"
  echo
  /usr/bin/python3 - "$HIST_DIR/results.json" <<'PY'
import json, sys
r = json.load(open(sys.argv[1]))
s = r["scoring"]; b = s["breakdown"]
p = s["p99_score"]; d = s["detection_score"]
print(f"- final_score: {s['final_score']}")
print(f"- p99: {r['p99']}")
print(f"- p99_score: {p['value']} (cut={p['cut_triggered']})")
print(f"- detection_score: {d['value']} (rate={d.get('rate_component')} penalty={d.get('absolute_penalty')})")
print(f"- FP: {b['false_positive_detections']}")
print(f"- FN: {b['false_negative_detections']}")
print(f"- http_errors: {b['http_errors']}")
print(f"- failure_rate: {s['failure_rate']}")
print(f"- E (weighted): {s['weighted_errors_E']}")
print(f"- epsilon: {s['error_rate_epsilon']}")
PY
  echo
  echo "## Git"
  echo
  echo "- branch: \`$(cat "$HIST_DIR/git-branch.txt")\`"
  echo "- HEAD: \`$(cat "$HIST_DIR/git-head.txt")\`"
  if [ -s "$HIST_DIR/git-status.txt" ]; then
    echo "- working tree (dirty):"
    echo
    echo '```'
    cat "$HIST_DIR/git-status.txt"
    echo '```'
  else
    echo "- working tree: clean"
  fi
  echo
  if [ -s "$HIST_DIR/git-diff-stat.txt" ]; then
    echo "## Diff stat (vs HEAD)"
    echo
    echo '```'
    cat "$HIST_DIR/git-diff-stat.txt"
    echo '```'
  fi
} > "$HIST_DIR/NOTES.md"

FINAL_SCORE=$(/usr/bin/python3 - "$HIST_DIR/results.json" <<'PY'
import json, sys
print(json.load(open(sys.argv[1]))["scoring"]["final_score"])
PY
)

echo
echo "=> arquivado: $HIST_DIR"
echo "=> final_score: $FINAL_SCORE"
