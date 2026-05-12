# syntax=docker/dockerfile:1
FROM rust:1.95-bookworm AS builder
WORKDIR /build
# target-cpu=x86-64-v3 enables AVX2/BMI2/FMA — Mac Mini Late 2014 (Haswell) supports it.
# Lets LLVM auto-vectorize the tight i16 distance loop in score().
ENV RUSTFLAGS="-C target-cpu=x86-64-v3"
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --bins

FROM debian:bookworm-slim AS preprocess
WORKDIR /work
COPY --from=builder /build/target/release/preprocess .
ADD https://github.com/zanfranceschi/rinha-de-backend-2026/raw/main/resources/references.json.gz ./refs.json.gz
RUN ./preprocess refs.json.gz dataset.bin && rm refs.json.gz preprocess

FROM gcr.io/distroless/cc-debian12
COPY --from=builder /build/target/release/rinha-2026 /app
COPY --from=builder /build/target/release/lb /lb
COPY --from=preprocess /work/dataset.bin /dataset.bin
ENV DATASET=/dataset.bin
ENV BIND=0.0.0.0:8080
EXPOSE 8080
ENTRYPOINT ["/app"]
