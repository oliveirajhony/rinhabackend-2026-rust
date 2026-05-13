# Investigação: zerando FN e FP

> Como descobri por que perdia **180.62 pontos** de penalidade no `detection_score`
> e fiz o score saltar de **5674 → 5779**.

Data: 2026-05-13.

---

## O problema

Em runs estáveis o `results.json` mostrava:

```json
"breakdown": {
    "false_positive_detections": 0,
    "false_negative_detections": 1,
    "true_positive_detections": 24036,
    "true_negative_detections": 30021
},
"detection_score": {
    "value": 2819.38,
    "rate_component": 3000,
    "absolute_penalty": -180.62
}
```

**1 FN** (1 fraude classificada como aprovada) custava **180.62 pts** porque
o FN tem peso 3 no `weighted_errors_E` (vs FP=1, http_error=5).

Era 4× mais que tudo que tinha mexido naquele dia (warmup, bbox pruning,
custom JSON parser, three-stage IVF — juntos rendiam ~+40 pts).

---

## Estratégia de diagnóstico

A análise da [`analise-top10/COMPARACAO-vs-TOP10.md`](../analise-top10/COMPARACAO-vs-TOP10.md)
listava 6 gaps técnicos vs o top 10. Tentei 4 deles, ganhos mínimos. Aí o
usuário apontou o óbvio: **o top 10 tem 0 FN. Se eles conseguem, é porque
o meu está mal feito.**

Reset de hipóteses:

1. **Cobertura insuficiente do IVF?** Aumentei `FULL_NPROBE` de 120 → 500.
   Resultado: FN ainda 1. **Diagnóstico: não é cobertura, é estrutural.**

2. **Features divergentes do gerador?** Fui ler
   [`oficial/data-generator/main.c`](../oficial/data-generator/main.c) —
   onde o ground truth da Rinha é computado. Achei **3 divergências**.

A lição operacional aqui: quando existe um **ground truth determinístico
gerado por código aberto**, ler esse código antes de mexer em algoritmo.
Eu tinha estado especulando sobre features, quantização e nprobe por
horas. Bastaram 5 minutos olhando o `normalize()` do gerador.

---

## Causa raiz: 3 divergências do gerador oficial

### 1. `round4` em cada dim

O gerador faz, depois de calcular as 14 features:

```c
// oficial/data-generator/main.c:735, 774
for (int j = 0; j < VDIM; j++) refs[i].v[j] = round4(refs[i].v[j]);
// onde:
static double round4(double v) { return round(v * 10000.0) / 10000.0; }
```

Tanto as references quanto os payloads de teste passam por `round4`. O KNN
ground truth opera nesses valores arredondados.

Meu código mantinha f32 raw. Para `hour=3` por exemplo:
- Eu: `q[3] = 3.0 / 23.0 = 0.13043478...`
- Gerador: `q[3] = round4(3/23) = 0.1304`

Diferença pequena, mas suficiente pra deslocar a query em queries borderline.

### 2. `SCALE=32000` introduzia ruído de quantização

Eu tinha `const SCALE: f32 = 32000.0` (i16 range maior). Mas:

- Os values do gerador são round4 (precisão 1/10000)
- `0.0056 * 32000 = 179.2` → quantização não dá inteiro exato

Top 10 usa `SCALE=10000`: cada valor round4 quantiza **exatamente** em um
inteiro (`0.0056 * 10000 = 56`). Zero erro de quantização.

### 3. Cast direto vs `.round() as i16`

Mesmo com `SCALE=10000`, a representação f32 introduz ruído:

```rust
0.0056 * 10000.0 = 55.99999618530273  // f32!
```

Truncar com `as i16` dá **55** (errado). `.round() as i16` dá **56** (certo).

Mesma armadilha em ambos os lados (preprocess e runtime). Sem `.round()`,
50% dos valores round4 quantizam pra inteiro abaixo do correto.

---

## Solução

**Aplicado em três pontos**, todos atômicos e pequenos:

| Arquivo | Mudança |
|---|---|
| [src/main.rs:14](src/main.rs#L14) | `SCALE: f32 = 10000.0` (era 32000) |
| [src/main.rs](src/main.rs) | nova função `round4()`; chamada no fim de `vectorize()` e `parse_to_vector()` |
| [src/main.rs:498](src/main.rs#L498) | `quantize_query()` usa `.round() as i16` |
| [src/bin/preprocess.rs:14](src/bin/preprocess.rs#L14) | `SCALE: f32 = 10000.0` |
| [src/bin/preprocess.rs:30](src/bin/preprocess.rs#L30) | `quantize()` usa `.round() as i16` |

Reset do `dataset.bin` (gerado durante o `docker compose build`) é automático.

---

## Resultado

| Métrica | Antes | Depois |
|---|---:|---:|
| `final_score` | 5674.31 (best) | **5779.58** (run 1), 5736.85 (run 2) |
| `detection_score.value` | 2819.38 | **3000.00** (máximo) |
| `detection_score.absolute_penalty` | −180.62 | **0** |
| FN | 1 | **0** |
| FP | 0 | **0** |
| `weighted_errors_E` | 3 | 0 |
| p99 | 1.40–1.66ms | 1.66–1.83ms |

Runs documentados em
[`test/history/2026-05-13T11-30-11/`](test/history/2026-05-13T11-30-11/results.json)
e [`test/history/2026-05-13T11-32-31/`](test/history/2026-05-13T11-32-31/results.json).

Net: **+105 pts** vs melhor run anterior. O p99 subiu ~150µs (variância da
máquina + custo do `.round()` em hot path), mas a recuperação dos 180.62 pts
do detection compensa de longe. Agora o teto técnico do binário é p99 —
não há mais perda em detecção.

---

## Estratégia mental

1. **Ler o código que gera o ground truth.** Quando uma competição usa um
   benchmark determinístico, o código que produz a verdade é a referência
   final. Especulação sobre algoritmo é desperdício se as features divergem.

2. **Isolar a causa antes de remediar.** Quando tentei `FULL_NPROBE=500`
   e o FN persistiu, ficou claro que não era cobertura. Sem esse teste eu
   teria gasto mais tempo otimizando IVF.

3. **Diferenças sutis se acumulam.** Cada um dos 3 fixes sozinhos não
   resolvia (testei round4 sozinho — gerou 1 FP novo). Os 3 juntos alinham
   a aritmética byte-a-byte com o gerador.

4. **Penalidade > microtuning.** Antes do fix eu perseguia ms no p99
   (warmup, bbox, three-stage) e ganhava pontos individuais (~10-40).
   A penalty era de **180 pontos**. Sempre priorizar o item de maior peso
   antes de afinar margem.
