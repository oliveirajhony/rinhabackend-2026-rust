# Run 2026-05-12T12-01-16

**Mudança experimental (NÃO commitada):** bbox revival em layout f32 + FULL_NPROBE 80→150.

**Hipótese**: bbox prune cluster-level + block-level early-exit é mais agressivo
que cada um sozinho, permitindo subir FULL_NPROBE pra mais cobertura sem custo
de CPU. Combinação que top 1 não tem (eles só têm block early-exit).

Dataset bump 3 → 4: adiciona `bbox_min` e `bbox_max` (NUM_CENTROIDS × DIM,
cluster-major, f32 dequantizado). Detecta slots padded via i16::MAX check.

## Comparação com run anterior (block-major sem bbox — 2026-05-12T11-40-45)

| Métrica | sem bbox (FULL=80) | bbox + FULL=150 | Delta |
|---|---|---|---|
| p99 | 1.56ms | 1.76ms | **+0.20ms** (pior) |
| p99_score | 2807.96 | 2755.13 | -52.83 |
| FP | 0 | 0 | 0 |
| FN | 1 | 1 | 0 |
| detection_score | 2819.38 | 2819.38 | **idêntico** |
| **final_score** | **5627.34** | **5574.51** | **-52.83** |

## Conclusão: experimento revertido

**Bbox revival não compensa**:
- **Detection inalterada** — bbox é lossless (FP/FN idênticos confirmam), mas o
  1 FN restante NÃO está nos clusters [81..150] de top-150 (provavelmente está
  num cluster muito distante por centroide ou é edge case inerente do dataset).
- **p99 piorou +0.20ms** — overhead do `lb_bbox` check (14 scalar ops × até 124
  clusters por borderline) + cache misses lendo bbox_min/bbox_max (~1.8 MB).

O 1 FN parece edge case inerente. Aumentar FULL_NPROBE com bbox não pega.

**Lição**: o block-level early-exit já faz o trabalho que o bbox faria; adicionar
um segundo nível de prune é redundante e custa CPU.

**Ação**: reverter os arquivos pra HEAD; deixar este history como prova
documentada da tentativa. Próximas tentativas devem focar em I/O / scheduler
pra cortar p99 (Nginx, Unix sockets, prefetch, mimalloc).

## Métricas

- final_score: 5574.51
- p99: 1.76ms
- p99_score: 2755.13 (cut=False)
- detection_score: 2819.38 (rate=3000 penalty=-180.62)
- FP: 0
- FN: 1
- http_errors: 0
- failure_rate: 0%
- E (weighted): 3
- epsilon: 5.5e-05

## Git

- branch: `main`
- HEAD: `fa3655ad32ddf4874ae0680aab84fa4b9f1fb7d7`
- working tree (dirty):

```
 M exemplo/rinha-backend-2026/rinha-2026-rust/src/bin/preprocess.rs
 M exemplo/rinha-backend-2026/rinha-2026-rust/src/main.rs
?? exemplo/.claude/
?? exemplo/ex-back/
?? exemplo/finance-bi/
?? exemplo/rinha-backend-2026/rinha-2026-rust/test/history/2026-05-12T12-01-16/
```

## Diff stat (vs HEAD)

```
 .../rinha-2026-rust/src/bin/preprocess.rs          | 32 ++++++++++++++-
 .../rinha-backend-2026/rinha-2026-rust/src/main.rs | 45 +++++++++++++++++++---
 2 files changed, 71 insertions(+), 6 deletions(-)
```
