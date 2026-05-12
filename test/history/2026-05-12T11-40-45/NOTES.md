# Run 2026-05-12T11-40-45

**Mudança:** Reescrita do scan IVF para SIMD f32 block-major com early exit.

Dataset versão 2 → 3 (preprocess.rs grava novo layout). Mudanças:

- **Centroides**: agora em f32 dim-major (`centroids[d * NUM_CENTROIDS + ci]`).
  Permite que um `_mm256_loadu_ps` traga 8 centroides da mesma dim em paralelo.
  Em `compute_centroid_dists`, calcula distância² de query→todos os 4096
  centroides em SIMD f32 com FMA (8 lanes × 14 dims).
- **Vetores em blocos**: agrupados em blocos de BLOCK_SIZE=8 vetores, dim-major
  dentro do bloco (8 valores da dim 0, 8 da dim 1, …, 8 da dim 13). Layout:
  `blocks[block_idx * DIM * 8 + d * 8 + slot]`. Um SSE load (`_mm_loadu_si128`)
  traz 8 i16 da mesma dim, convertidos a f32 via `_mm256_cvtepi32_ps × scale_inv`.
  FMA acumula (diff)² em 8 lanes simultâneas.
- **Early exit por bloco**: depois de 7 dims, se TODOS os 8 lanes têm partial² ≥
  threshold atual, pula as 7 dims restantes (lossless — adicionar dims só aumenta
  distância²).
- **Bbox removido**. Não precisa mais — block-level early exit é fineza melhor que
  cluster-level bbox. FULL_NPROBE reduzido para 80 (sem bbox) porque cada cluster
  scan é mais barato agora.
- **Vectorize retorna `[f32; 14]`** direto (sem passar por i16). Mantém os fixes
  de edge cases (avg=0 → ratio=1.0, diff negativo → clamp01).

## Comparação com run anterior (FAST=26, layout antigo — 2026-05-12T11-22-04)

| Métrica | Anterior | Atual | Delta |
|---|---|---|---|
| p99 | 2.13ms | **1.56ms** | -0.57ms |
| p99_score | 2671.24 | **2807.96** | +136.72 |
| FP | 391 | **0** | -391 |
| FN | 459 | **1** | -458 |
| E (weighted) | 1768 | **3** | -1765 |
| failure_rate | 1.57% | **0%** | — |
| rate_component | 1485.36 | **3000.0** (clamped) | +1514.64 |
| absolute_penalty | -974.32 | **-180.62** | +793.70 |
| detection_score | 511.04 | **2819.38** | +2308.34 |
| **final_score** | **3182.28** | **5627.34** | **+2445.06** |

## Por que o salto foi tão grande

Suspeita inicial: SIMD f32 mais rápido + early exit cortando trabalho. Verdade
parcial — mas a maior fonte do ganho de **detection** foi outra:

- **Antes**: FULL_NPROBE=150 com bbox pruning de 91% → scan efetivo de
  26 (FAST) + ~14 (clusters não-prunados) = **~40 clusters por borderline**.
- **Agora**: FULL_NPROBE=80 sem bbox → scan de 26 (FAST) + 54 = **80 clusters**.

O bbox era matematicamente correto (lossless), mas como prunava 91% das
candidatas, o scan EFETIVO acabava sendo bem estreito. Sem bbox + FULL=80, a
gente cobre 2x mais clusters → top-5 muito mais representativo → vota muito
melhor nas bordas.

O scan ficou tão mais barato (SIMD f32 dim-major + early exit) que cabe scanar
2x mais clusters dentro do mesmo orçamento de p99.

## Onde estamos vs top do ranking

Score 5627 nos coloca essencialmente em cima do top 5. Top 1 estimado ~6000
(p99_score + detection_score = max 3000 + max 3000 = 6000 teto absoluto).

O que falta pra chegar perto do 6000:
- p99: 1.56ms → cair pra 1ms = +192 pts. Difícil; o p99 não está no algoritmo
  mais, e sim na I/O / scheduler.
- detection: clampado em 3000, com penalty -180. Pra reduzir penalty, precisa de
  E menor. Hoje E=3 (FN=1). Eliminar esse 1 FN = +180. Limite teórico difícil.

## Métricas

- final_score: 5627.34
- p99: 1.56ms
- p99_score: 2807.96 (cut=False)
- detection_score: 2819.38 (rate=3000 penalty=-180.62)
- FP: 0
- FN: 1
- http_errors: 0
- failure_rate: 0%
- E (weighted): 3
- epsilon: 5.5e-05

## Git

- branch: `main`
- HEAD: `113ca226cbfc1328ba9f968ceec6f4e1fa3d48fe`
- working tree (dirty):

```
 M exemplo/rinha-backend-2026/rinha-2026-rust/src/bin/preprocess.rs
 M exemplo/rinha-backend-2026/rinha-2026-rust/src/main.rs
?? exemplo/.claude/
?? exemplo/ex-back/
?? exemplo/finance-bi/
?? exemplo/rinha-backend-2026/rinha-2026-rust/test/history/2026-05-12T11-40-45/
```

## Diff stat (vs HEAD)

```
 .../rinha-2026-rust/src/bin/preprocess.rs          | 118 +++----
 .../rinha-backend-2026/rinha-2026-rust/src/main.rs | 357 +++++++++++----------
 2 files changed, 243 insertions(+), 232 deletions(-)
```
