#!/usr/bin/env bash
# Roda k6 com dashboard ao vivo e arquiva o resultado em test/history/<timestamp>/.
# Uso: ./run-test.sh "descricao da mudanca desse run"
#
# O history guarda o minimo necessario pra entender depois o que foi rodado:
#   - description.txt   : 1 linha com a descricao da mudanca
#   - results.json      : output oficial do test.js (scoring completo)
#   - git-head.txt      : commit hash no momento do run
#   - git-diff.patch    : presente apenas quando working tree estava dirty
#
# Arquivos transientes do k6 (report.html, k6.log, test/last-run.log) ficam
# locais no git (.gitignore) e sao limpos no fim de cada run.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$SCRIPT_DIR"

NOTE="${1:-}"
TS="$(date +%Y-%m-%dT%H-%M-%S)"
HIST_DIR="test/history/$TS"
mkdir -p "$HIST_DIR"

# Snapshot do estado do repo
echo "$NOTE" > "$HIST_DIR/description.txt"
git rev-parse HEAD > "$HIST_DIR/git-head.txt" 2>/dev/null || true
DIFF_PATCH=$(git diff HEAD 2>/dev/null || true)
if [ -n "$DIFF_PATCH" ]; then
  echo "$DIFF_PATCH" > "$HIST_DIR/git-diff.patch"
fi

echo "=> dashboard: http://localhost:5665"
echo "=> arquivando em: $HIST_DIR"

K6_WEB_DASHBOARD=true \
K6_WEB_DASHBOARD_OPEN=true \
K6_WEB_DASHBOARD_PORT=5665 \
K6_WEB_DASHBOARD_EXPORT="$HIST_DIR/report.html" \
K6_NO_USAGE_REPORT=true \
k6 run test/test.js 2>&1 | tee "$HIST_DIR/k6.log"

# results.json e escrito pelo test.js em test/results.json; move pro history
mv test/results.json "$HIST_DIR/results.json"

FINAL_SCORE=$(/usr/bin/python3 - "$HIST_DIR/results.json" <<'PY'
import json, sys
print(json.load(open(sys.argv[1]))["scoring"]["final_score"])
PY
)

# Limpa transientes locais (todos no .gitignore, so ocupam disco)
rm -f test/last-run.log

echo
echo "=> arquivado: $HIST_DIR"
echo "=> final_score: $FINAL_SCORE"
