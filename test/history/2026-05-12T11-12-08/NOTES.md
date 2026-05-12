# Run 2026-05-12T11-12-08

**Mudança:** fix defensivo em `vectorize()` (dim 2 e dim 5).

Dois bugs encontrados comparando com o top 1 (jairoblatt-rust):

1. **dim 2**: divisão `amount / avg_amount` sem fallback quando `avg_amount == 0`.
   Produzia `+inf` (ou `NaN` se amount também 0) → quantize ficava com valor
   indefinido. Fix: ratio = 1.0 quando avg_amount <= 0.
2. **dim 5**: `quantize((req_min - lt_min) / 1440.0)` quando `last_tx > req`
   (clock skew, retry) → diff negativo → quantize retorna SENTINEL, sinalizando
   "sem histórico" erroneamente. Fix: `(diff/1440.0).max(0.0)`.

## Comparação com run anterior (LB custom — 2026-05-12T10-32-27)

| Métrica | LB custom | vectorize fixes | Delta |
|---|---|---|---|
| p99 | 2.07ms | 2.26ms | +0.19ms (ruído) |
| p99_score | 2682.99 | 2646.05 | -36.94 |
| FP | 402 | 402 | **0** |
| FN | 462 | 462 | **0** |
| detection_score | 504.71 | 504.71 | **idêntico** |
| **final_score** | **3187.70** | **3150.76** | **-36.94** (ruído de p99) |

**FP/FN/detection IDÊNTICOS** → os 2 bugs NÃO são exercitados pelo test-data.
Não tem transação com `customer.avg_amount == 0` nem `last_transaction.timestamp`
posterior ao `requested_at`. Fix vale como defesa em produção, mas zero impacto
na pontuação. Os 864 erros restantes vêm de OUTROS fatores (algoritmo, layout).

## Métricas

- final_score: 3150.76
- p99: 2.26ms
- p99_score: 2646.05 (cut=False)
- detection_score: 504.71 (rate=1480.49 penalty=-975.78)
- FP: 402
- FN: 462
- http_errors: 0
- failure_rate: 1.6%
- E (weighted): 1788
- epsilon: 0.033076

## Git

- branch: `main`
- HEAD: `93e7c4aeaea3989038d2c4b762779f91bed3234c`
- working tree (dirty):

```
 M exemplo/rinha-backend-2026/rinha-2026-rust/src/main.rs
?? exemplo/.claude/
?? exemplo/ex-back/
?? exemplo/finance-bi/
?? exemplo/rinha-backend-2026/rinha-2026-rust/test/history/2026-05-12T11-12-08/
```

## Diff stat (vs HEAD)

```
 exemplo/rinha-backend-2026/rinha-2026-rust/src/main.rs | 14 ++++++++++++--
 1 file changed, 12 insertions(+), 2 deletions(-)
```
