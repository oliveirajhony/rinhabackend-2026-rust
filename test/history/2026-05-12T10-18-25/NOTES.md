# Run 2026-05-12T10-18-25

**Mudança:** FAST_NPROBE 14→20 + FULL_NPROBE 80→150.

Baseado em dados coletados via endpoint /stats (instrumentação descartada antes
deste run): bbox poda 91% dos clusters no FULL path, FAST decide 96% dos requests.
Conclusão: FAST domina o trabalho real; subir FAST cresce recall em 96% dos
requests. Subir FULL é quase grátis com bbox.

## Comparação com run anterior (parser custom — 2026-05-12T09-51-58)

| Métrica | parser custom | NPROBE bumped | Delta |
|---|---|---|---|
| p99 | 1.82ms | 2.14ms | +0.32ms |
| p99_score | 2738.94 | 2669.66 | -69.28 |
| FP | 521 | **402** | **-119** |
| FN | 535 | **462** | **-73** |
| E (weighted) | 2126 | **1788** | **-338** |
| failure_rate | 1.95% | 1.6% | -0.35pp |
| absolute_penalty | -998.33 | -975.78 | +22.55 |
| rate_component | 1405.3 | **1480.49** | **+75.19** |
| detection_score | 406.97 | **504.71** | **+97.74** |
| **final_score** | **3145.90** | **3174.37** | **+28.47** |

Detection subiu +98 (FP/FN caíram bastante), p99 piorou +0.32ms. Saldo +28 pts.
Ainda há orçamento de p99 (2.14ms < 1000ms é onde teríamos +3000, e ainda longe
do corte de 2000ms).

## Métricas

- final_score: 3174.37
- p99: 2.14ms
- p99_score: 2669.66 (cut=False)
- detection_score: 504.71 (rate=1480.49 penalty=-975.78)
- FP: 402
- FN: 462
- http_errors: 0
- failure_rate: 1.6%
- E (weighted): 1788
- epsilon: 0.033076

## Git

- branch: `main`
- HEAD: `32151e4da44bf7ffc0ab8b2acd662a9d9f0e33f7`
- working tree (dirty):

```
 M exemplo/rinha-backend-2026/rinha-2026-rust/.gitignore
 M exemplo/rinha-backend-2026/rinha-2026-rust/Cargo.lock
 M exemplo/rinha-backend-2026/rinha-2026-rust/Cargo.toml
 M exemplo/rinha-backend-2026/rinha-2026-rust/src/bin/preprocess.rs
 M exemplo/rinha-backend-2026/rinha-2026-rust/src/main.rs
?? exemplo/.claude/
?? exemplo/ex-back/
?? exemplo/finance-bi/
?? exemplo/rinha-backend-2026/rinha-2026-rust/run-test.sh
?? exemplo/rinha-backend-2026/rinha-2026-rust/test/
```

## Diff stat (vs HEAD)

```
 .../rinha-backend-2026/rinha-2026-rust/.gitignore  |   5 +
 .../rinha-backend-2026/rinha-2026-rust/Cargo.lock  | 284 ---------------------
 .../rinha-backend-2026/rinha-2026-rust/Cargo.toml  |   3 +-
 .../rinha-2026-rust/src/bin/preprocess.rs          |  23 +-
 .../rinha-backend-2026/rinha-2026-rust/src/main.rs | 180 ++++++++++---
 5 files changed, 171 insertions(+), 324 deletions(-)
```
