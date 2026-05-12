# Rinha de Backend 2026 — minha solução em Rust

Esse é o meu backend pra [Rinha de Backend 2026](https://github.com/zanfranceschi/rinha-de-backend-2026), o desafio anual organizado pelo Zanfranceschi.

## O desafio

Em duas linhas: a sua API recebe os dados de uma transação de cartão, transforma em um vetor de 14 dimensões, busca as 5 transações mais parecidas num dataset de 3 milhões e decide se aprova ou nega. Tudo isso com **1 CPU e 350 MB de RAM no total** entre todos os serviços (load balancer + APIs).

A pontuação combina latência (p99) com qualidade de detecção (FP/FN). Score vai de -6000 a +6000. A regra completa tá no [repositório oficial](https://github.com/zanfranceschi/rinha-de-backend-2026).

## Quem eu sou

Esse aqui é meu **primeiro ano na Rinha** — primeira submissão da minha vida nessa competição. Trabalho com programação há uns 3 anos profissionalmente, comecei a estudar lá por volta de 2016/2017. Hoje meu foco é backend e dados, então no dia a dia escrevo bastante SQL, Python e TypeScript.

Tentei começar no front lá no começo dos estudos mas vi rapidinho que não era pra mim, então migrei pro backend e fiquei. Algoritmos de baixo nível tipo SIMD, quantização, layout de cache, essa coisarada, não fazem parte do meu trabalho normal — foi um dos motivos que me animaram a entrar na Rinha.

Quem quiser bater um papo: [linkedin.com/in/oliveirajhony](https://www.linkedin.com/in/oliveirajhony/)

## Por que foi desafiador (e o que ajudou)

Eu **não conhecia profundamente** os algoritmos de IVF (Inverted File Index) e a parte de busca vetorial otimizada. O conceito de "agrupar em clusters e buscar só nos mais próximos", sim, mas implementar SIMD com AVX2 na mão, escolher layout de memória que aproveita cache, calibrar quantos clusters fazer no k-means, isso tudo foi novo.

Por outro lado, tive sorte porque no meu trabalho a gente tem um **módulo de reconhecimento facial**. Fizemos um sistema de cadastro facial pra alunos fazendo prova — você tira foto, gera embedding, e o sistema compara em tempo real com os cadastros já alocados no sistema. Então embedding, k-means, busca em vetores não eram totalmente alienígenas pra mim. O que mudou foi a **escala** (3 milhões de vetores em vez de algumas dezenas de milhares) e o **nível de otimização** baixo nível que a Rinha exige.

## O que eu fiz

Resumo do stack:

- **Rust** com `tokio` em current_thread (1 thread por processo, 2 processos por causa do limite de docker)
- **Servidor HTTP custom** — parser HTTP escrito do zero, sem axum, sem hyper, só `tokio::net::TcpListener` cru
- **Load balancer também custom em Rust** — substitui o HAProxy, faz round-robin via `copy_bidirectional` em umas 40 linhas
- `sonic-rs` pra parse do JSON do request
- **IVF com K=4096 clusters**, busca em duas fases: FAST (decide ~96% dos requests sozinha) e FULL (só quando dá ambiguidade no top-5)
- **AVX2 + FMA** com vetores em blocos de 8 e layout dim-major dentro do bloco — permite calcular 8 distâncias em paralelo por load SIMD
- Early exit por bloco quando todos os 8 candidatos já passaram do threshold atual
- Dataset pré-processado no build do Docker (`preprocess.rs` roda durante o build, faz k-means + agrupamento + grava `dataset.bin`)

A jornada foi de **3146 → 5627 pontos**, com vários passos de otimização documentados nos commits.

## Como rodar

Precisa de Docker e [k6](https://k6.io).

```bash
# Sobe a stack (api1, api2 e lb)
docker compose up -d --build

# Espera ficar pronto
until curl -fsS http://localhost:9999/ready; do sleep 1; done

# Roda o teste oficial — dashboard k6 abre em http://localhost:5665
./run-test.sh "descricao opcional do que voce ta testando"
```

O resultado fica em `test/history/<timestamp>/results.json`.

## Estrutura do repo

```
.
├── src/
│   ├── main.rs           # servidor HTTP + IVF scan
│   ├── bin/lb.rs         # load balancer TCP
│   └── bin/preprocess.rs # constroi o dataset.bin (rodado no build do docker)
├── test/
│   ├── test.js           # script k6 oficial
│   ├── test-data.json    # 27 MB de payloads de teste (gitignored)
│   └── history/<ts>/     # arquivo por run: results.json, report.html, k6.log
├── docker-compose.yml
├── Dockerfile            # multi-stage: builder -> preprocess -> distroless
├── run-test.sh           # wrapper do k6 com dashboard + arquivo
├── LICENSE               # MIT (exigido pela Rinha)
└── info.json             # metadados pra submissao
```

## Referências e o que me ajudou a aprender

Pra entender IVF do zero, esses três artigos foram os mais valiosos:

- [Milvus — How IVF indexes work](https://milvus.io/ai-quick-reference/how-do-inverted-file-ivf-indexes-work-in-vector-databases-and-what-role-do-clustering-centroids-play-in-the-search-process)
- [Inverted File Indexing (IVF) in FAISS — Medium](https://medium.com/@Jawabreh0/inverted-file-indexing-ivf-in-faiss-a-comprehensive-guide-c183fe979d20)
- [Pinecone — Vector Indexes](https://www.pinecone.io/learn/series/faiss/vector-indexes/)

Conversei bastante com o **Claude (Anthropic)** durante o processo também — principalmente pra entender as nuances de quantização i16 vs f32, alinhamento de cache pra SIMD e debug de erros chatos de borrow checker em Rust.

E claro, dei uma olhada nas soluções do top 5 da Rinha, principalmente a do [jairoblatt/rinha-2026-rust](https://github.com/jairoblatt/rinha-2026-rust). O padrão de scan block-major dim-major SIMD que ele usa foi o que me inspirou na reescrita que deu o maior salto de score do projeto.

## Histórico das tentativas

A pasta `test/history/` tem o `results.json` de cada rodada que rodei durante o desenvolvimento. Pra ver o que eu mudei em uma rodada específica:

```bash
git log -- test/history/<timestamp>/
```

O commit que adicionou aquele history mostra a mudança de código junto, então dá pra entender a evolução do score commit por commit.
