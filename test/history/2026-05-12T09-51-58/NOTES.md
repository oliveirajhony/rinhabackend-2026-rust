# Run 2026-05-12T09-51-58

**Mudança:** parser HTTP custom (bbox mantido, sonic-rs mantido).

Removidas as deps `axum` (e `hyper` via axum). Substituídos `Router::new() + axum::serve`
por loop manual em `tokio::net::TcpListener` com:
- spawn por conexão, keep-alive nativo (loop dentro da task)
- leitura de headers até `\r\n\r\n` em buffer rotativo
- `parse_content_length` case-insensitive
- 6 respostas pré-compiladas em `FRAUD_RESPONSES[i]` (header HTTP + body em uma slice byte)
- `set_nodelay(true)` por socket aceito
- sonic-rs continua fazendo o JSON

## Métricas

- final_score: 3145.9
- p99: 1.82ms
- p99_score: 2738.94 (cut=false)
- detection_score: 406.97 (rate=1405.3 penalty=-998.33)
- FP: 521
- FN: 535
- http_errors: 0
- failure_rate: 1.95%
- E (weighted): 2126
- epsilon: 0.039328

## Comparação com run anterior (bbox apenas — 2026-05-12T09-10-08)

| Métrica | bbox | parser custom | Delta |
|---|---|---|---|
| p99 | 1.86ms | 1.82ms | -0.04ms (≈ ruído) |
| p99_score | 2729.36 | 2738.94 | +9.58 |
| FP | 521 | 521 | 0 |
| FN | 535 | 535 | 0 |
| detection_score | 406.96 | 406.97 | ~0 |
| **final_score** | **3136.32** | **3145.90** | **+9.58** |

## Análise

Ganho real ~+10 pts, muito abaixo do estimado (+250 a +400). FP/FN/detection
idênticos confirmam que a troca foi semanticamente neutra (não introduziu bug).
O p99 está dominado pelo trabalho do `score()` (IVF scan), não pelo HTTP layer.
Axum/Hyper já é altamente otimizado; tirar removeu poucos µs por request.

**Onde o ganho de verdade está agora:**
1. Reduzir custo do `score()` (bbox foi um passo; subir NPROBE com bbox apertado é outro)
2. LB custom em Rust (trocar HAProxy)
3. Rerank f32 dos top candidatos (mexe no algoritmo, ataca FN/FP)

## Git

- branch: `main`
- HEAD: ver `git-head.txt`
- working tree: dirty (bbox + parser custom + workflow de history não commitados)
