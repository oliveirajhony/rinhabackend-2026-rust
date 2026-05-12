# Run 2026-05-12T11-22-04

**Mudança:** FAST_NPROBE 20→26.

FAST decide 96% dos requests; subir o numero de cells escaneadas nessa fase
melhora a chance de decisao unanime correta (0/5 ou 5/5 reflete vizinhanca mais
ampla). Custo extra de CPU: ~6 cells × ~58µs/14 = ~25µs por request.

## Comparação com run anterior (vectorize fixes — 2026-05-12T11-12-08)

| Métrica | FAST=20 | FAST=26 | Delta |
|---|---|---|---|
| p99 | 2.26ms | 2.13ms | -0.13ms |
| p99_score | 2646.05 | 2671.24 | +25.19 |
| FP | 402 | 391 | -11 |
| FN | 462 | 459 | -3 |
| E | 1788 | 1768 | -20 |
| detection_score | 504.71 | 511.04 | +6.33 |
| **final_score** | **3150.76** | **3182.28** | **+31.52** |

14 erros a menos. A maior parte do delta (+25) veio do p99 — provável mistura
de ganho real de detection (+6) e ruído de execução (~+20). Retorno decrescente
claro: o roadmap fácil já se exauriu, próximos ganhos exigem mudança de
algoritmo (dim-major blocks com early exit).

## Métricas

- final_score: 3182.28
- p99: 2.13ms
- p99_score: 2671.24 (cut=False)
- detection_score: 511.04 (rate=1485.36 penalty=-974.32)
- FP: 391
- FN: 459
- http_errors: 0
- failure_rate: 1.57%
- E (weighted): 1768
- epsilon: 0.032707

## Git

- branch: `main`
- HEAD: `5b1bd301e99a35d66a1182a4fae4803c5456d953`
- working tree (dirty):

```
 M exemplo/rinha-backend-2026/rinha-2026-rust/src/main.rs
?? exemplo/.claude/
?? exemplo/ex-back/
?? exemplo/finance-bi/
?? exemplo/rinha-backend-2026/rinha-2026-rust/test/history/2026-05-12T11-22-04/
```

## Diff stat (vs HEAD)

```
 exemplo/rinha-backend-2026/rinha-2026-rust/src/main.rs | 2 +-
 1 file changed, 1 insertion(+), 1 deletion(-)
```
