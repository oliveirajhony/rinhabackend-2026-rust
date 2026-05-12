# Run 2026-05-12T10-32-27

**Mudança:** LB custom em Rust (TCP round-robin com `copy_bidirectional`, sem HAProxy).

Novo binário `src/bin/lb.rs` (~40 linhas): aceita TCP em :9999, conecta em api1:8080
ou api2:8080 alternando, e usa `tokio::io::copy_bidirectional` pra repassar bytes
sem parsing HTTP. Mesma imagem Docker dos APIs (ENTRYPOINT override no compose).
Removida a config `haproxy.cfg` do mount (arquivo continua no repo como rollback).

## Comparação com run anterior (NPROBE bumped + HAProxy — 2026-05-12T10-18-25)

| Métrica | NPROBE bumped (HAProxy) | LB custom | Delta |
|---|---|---|---|
| p99 | 2.14ms | 2.07ms | -0.07ms (~ruído) |
| p99_score | 2669.66 | 2682.99 | +13.33 |
| FP | 402 | 402 | 0 |
| FN | 462 | 462 | 0 |
| detection_score | 504.71 | 504.71 | **idêntico** |
| **final_score** | **3174.37** | **3187.70** | **+13.33** |

FP/FN/detection idênticos confirmam que só trocamos infra — algoritmo intacto.
HAProxy mode http já era bem otimizado pra esse caso; substituí-lo rendeu pouco
(~13 pts). Sem erros HTTP, sem regressão.

## Métricas

- final_score: 3187.7
- p99: 2.07ms
- p99_score: 2682.99 (cut=False)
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
 M exemplo/rinha-backend-2026/rinha-2026-rust/Dockerfile
 M exemplo/rinha-backend-2026/rinha-2026-rust/docker-compose.yml
 M exemplo/rinha-backend-2026/rinha-2026-rust/src/bin/preprocess.rs
 M exemplo/rinha-backend-2026/rinha-2026-rust/src/main.rs
?? exemplo/.claude/
?? exemplo/ex-back/
?? exemplo/finance-bi/
?? exemplo/rinha-backend-2026/rinha-2026-rust/run-test.sh
?? exemplo/rinha-backend-2026/rinha-2026-rust/src/bin/lb.rs
?? exemplo/rinha-backend-2026/rinha-2026-rust/test/
```

## Diff stat (vs HEAD)

```
 .../rinha-backend-2026/rinha-2026-rust/.gitignore  |   5 +
 .../rinha-backend-2026/rinha-2026-rust/Cargo.lock  | 284 ---------------------
 .../rinha-backend-2026/rinha-2026-rust/Cargo.toml  |   3 +-
 .../rinha-backend-2026/rinha-2026-rust/Dockerfile  |   1 +
 .../rinha-2026-rust/docker-compose.yml             |   8 +-
 .../rinha-2026-rust/src/bin/preprocess.rs          |  23 +-
 .../rinha-backend-2026/rinha-2026-rust/src/main.rs | 180 ++++++++++---
 7 files changed, 177 insertions(+), 327 deletions(-)
```
