# Run 2026-05-12T09-10-08

**Mudança:** bbox pruning aplicado no caminho FULL (borderline) do `score()`.
Pré-computa min/max por dim por cluster no preprocess (versão do dataset bump 1→2).
Em runtime, `lb_bbox(q, cluster)` calcula a menor distância² possível ao bbox; se
`lb >= top_k[K-1].0` (pior do top-5 atual), pula o cluster inteiro. Operação
lossless: não muda o resultado do KNN, só pula clusters que matematicamente não
podem contribuir.

Esta é a 2ª execução desse mesmo build (1ª foi rodada antes de existir o
diretório `test/history/` e está perdida; deu final=3108.81 / p99=1.99ms).

## Métricas

- final_score: 3136.32
- p99: 1.86ms
- p99_score: 2729.36 (cut=false)
- detection_score: 406.96 (rate=1405.29 penalty=-998.33)
- FP: 521
- FN: 535
- http_errors: 0
- failure_rate: 1.95%
- E (weighted): 2126
- epsilon: 0.039329

## Comparação com baseline documentado (3146.31)

| Métrica | Baseline (recap) | Run atual | Delta |
|---|---|---|---|
| p99 | 1.74ms | 1.86ms | +0.12ms |
| p99_score | 2760 | 2729.36 | -30.64 |
| FP | 570 | 521 | -49 |
| FN | 543 | 535 | -8 |
| E | 2199 | 2126 | -73 |
| absolute_penalty | -1003 | -998.33 | +4.67 |
| detection_score | 386 | 406.96 | +20.96 |
| **final_score** | **3146.31** | **3136.32** | **-9.99** |

Detection melhorou (+21), p99 piorou (-31), saldo ligeiramente negativo (-10).
Provável explicação: o baseline 3146.31 foi rodado em condição diferente
(possivelmente com `FULL_NPROBE=55`, hoje o código tem 80). Sem run de controle
**sem bbox** na mesma máquina/instante, a comparação não é justa.

**Próximo passo sugerido:** rodar controle sem bbox (reverter temporariamente o
filtro em `score()` mantendo o resto) pra ter A/B real.

## Git

- branch: `main`
- HEAD: ver `git-head.txt`
- working tree: dirty (mudanças não commitadas — main.rs, preprocess.rs, .gitignore + novos arquivos test/)
