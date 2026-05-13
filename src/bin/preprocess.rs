use std::fs::File;
use std::io::{BufReader, BufWriter, Write};

use flate2::read::GzDecoder;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use serde::Deserialize;

const DIM: usize = 14;            // logical dims stored in blocks
const SDIMS: usize = 16;          // SIMD-padded internal dim count used only inside k-means
const BLOCK_SIZE: usize = 8;
// SCALE=10000 (não 32000): valores round4 do gerador quantizam EXATAMENTE em
// inteiros sem erro de truncamento. Detalhes em src/main.rs.
const SCALE: f32 = 10000.0;
const SENTINEL: i16 = -10000;
const NUM_CENTROIDS: usize = 8192;
const SAMPLE_SIZE: usize = 50_000;
const KMEANS_ITERS: usize = 8;
const KMEANS_SEED: u64 = 0xdeadbeef_cafebabe;

#[derive(Deserialize)]
struct Record {
    vector: [f32; DIM],
    label: String,
}

fn quantize(v: f32) -> i16 {
    if v < 0.0 {
        SENTINEL
    } else {
        // .round() crítico: com SCALE=10000 e f32, valores como 0.0056 podem
        // virar 55.9999... e truncar pra 55 (deveria ser 56). Round corrige.
        (v.clamp(0.0, 1.0) * SCALE).round() as i16
    }
}

fn dist_sq(a: &[i16], b: &[f32]) -> f32 {
    let mut s = 0f32;
    for d in 0..SDIMS {
        let diff = a[d] as f32 - b[d];
        s += diff * diff;
    }
    s
}

fn nearest(point: &[i16], centroids: &[f32], k: usize) -> usize {
    let mut best = 0usize;
    let mut best_d = f32::MAX;
    for ci in 0..k {
        let d = dist_sq(point, &centroids[ci * SDIMS..(ci + 1) * SDIMS]);
        if d < best_d {
            best_d = d;
            best = ci;
        }
    }
    best
}

fn kmeans(data: &[i16], n: usize, k: usize) -> Vec<f32> {
    let mut rng = StdRng::seed_from_u64(KMEANS_SEED);
    let sample: Vec<usize> = (0..SAMPLE_SIZE.min(n))
        .map(|_| rng.gen_range(0..n))
        .collect();

    let mut centroids = vec![0f32; k * SDIMS];
    let first = sample[rng.gen_range(0..sample.len())];
    for d in 0..SDIMS {
        centroids[d] = data[first * SDIMS + d] as f32;
    }

    let mut min_dists = vec![f32::MAX; sample.len()];
    for ci in 1..k {
        let prev = &centroids[(ci - 1) * SDIMS..ci * SDIMS];
        for (si, &idx) in sample.iter().enumerate() {
            let point = &data[idx * SDIMS..(idx + 1) * SDIMS];
            let d = dist_sq(point, prev);
            if d < min_dists[si] {
                min_dists[si] = d;
            }
        }
        let total: f32 = min_dists.iter().sum();
        let pick = rng.gen::<f32>() * total;
        let mut acc = 0f32;
        let mut chosen = sample[0];
        for (si, &d) in min_dists.iter().enumerate() {
            acc += d;
            if acc >= pick {
                chosen = sample[si];
                break;
            }
        }
        for d in 0..SDIMS {
            centroids[ci * SDIMS + d] = data[chosen * SDIMS + d] as f32;
        }
    }

    for _ in 0..KMEANS_ITERS {
        let mut sums = vec![0f64; k * SDIMS];
        let mut counts = vec![0u32; k];
        for &idx in &sample {
            let point = &data[idx * SDIMS..(idx + 1) * SDIMS];
            let c = nearest(point, &centroids, k);
            counts[c] += 1;
            for d in 0..SDIMS {
                sums[c * SDIMS + d] += point[d] as f64;
            }
        }
        for ci in 0..k {
            if counts[ci] > 0 {
                let c = counts[ci] as f64;
                for d in 0..SDIMS {
                    centroids[ci * SDIMS + d] = (sums[ci * SDIMS + d] / c) as f32;
                }
            }
        }
    }

    centroids
}

fn main() {
    let input = std::env::args()
        .nth(1)
        .expect("usage: preprocess <references.json.gz> [out.bin]");
    let output = std::env::args().nth(2).unwrap_or_else(|| "dataset.bin".into());

    eprintln!("[1/5] loading {input}");
    let f = File::open(&input).expect("open input");
    let rdr = BufReader::new(GzDecoder::new(f));
    let records: Vec<Record> = serde_json::from_reader(rdr).expect("parse json");
    let n = records.len();
    eprintln!("      {n} records");

    eprintln!("[2/5] quantizing (DIM={DIM}, SDIMS={SDIMS} k-means pad)");
    let mut data = vec![0i16; n * SDIMS];
    let mut labels = vec![0u8; n];
    for (i, r) in records.iter().enumerate() {
        for d in 0..DIM {
            data[i * SDIMS + d] = quantize(r.vector[d]);
        }
        labels[i] = (r.label == "fraud") as u8;
    }
    drop(records);

    eprintln!("[3/5] k-means k={NUM_CENTROIDS} on {SAMPLE_SIZE} sample, {KMEANS_ITERS} iters");
    let centroids_kmeans = kmeans(&data, n, NUM_CENTROIDS);

    eprintln!("[4/5] assigning all {n} vectors");
    let mut assignments = vec![0u16; n];
    for i in 0..n {
        let point = &data[i * SDIMS..(i + 1) * SDIMS];
        assignments[i] = nearest(point, &centroids_kmeans, NUM_CENTROIDS) as u16;
    }

    eprintln!("[5/5] building block-major layout and writing {output}");
    // Group vectors by cluster.
    let mut cluster_vecs: Vec<Vec<usize>> = vec![Vec::new(); NUM_CENTROIDS];
    for (i, &a) in assignments.iter().enumerate() {
        cluster_vecs[a as usize].push(i);
    }

    // Bounding box (min/max por dim) por cluster, em i16 quantizado (mesma escala
    // dos vetores). Usado em runtime pra calcular lower bound da distância da
    // query ao cluster e pular clusters inteiros sem escanear nenhum bloco.
    // Layout: cluster-major, bb[ci * DIM + d].
    let mut bbox_min = vec![i16::MAX; NUM_CENTROIDS * DIM];
    let mut bbox_max = vec![i16::MIN; NUM_CENTROIDS * DIM];
    for ci in 0..NUM_CENTROIDS {
        for &vi in &cluster_vecs[ci] {
            for d in 0..DIM {
                let v = data[vi * SDIMS + d];
                if v < bbox_min[ci * DIM + d] { bbox_min[ci * DIM + d] = v; }
                if v > bbox_max[ci * DIM + d] { bbox_max[ci * DIM + d] = v; }
            }
        }
        // Cluster vazio (raro): zera bbox pra não dar lower-bound infinito.
        if cluster_vecs[ci].is_empty() {
            for d in 0..DIM {
                bbox_min[ci * DIM + d] = 0;
                bbox_max[ci * DIM + d] = 0;
            }
        }
    }

    // Block offsets in BLOCK units (one block holds BLOCK_SIZE vectors).
    let mut block_offsets = vec![0u32; NUM_CENTROIDS + 1];
    for ci in 0..NUM_CENTROIDS {
        let n_blocks = (cluster_vecs[ci].len() + BLOCK_SIZE - 1) / BLOCK_SIZE;
        block_offsets[ci + 1] = block_offsets[ci] + n_blocks as u32;
    }
    let total_blocks = block_offsets[NUM_CENTROIDS] as usize;
    let padded_n = total_blocks * BLOCK_SIZE;
    eprintln!("      total_blocks: {total_blocks}, padded_n: {padded_n}");

    // Block storage: total_blocks × DIM × BLOCK_SIZE i16 values.
    // Layout within a block: 8 values of dim 0, then 8 of dim 1, ..., then 8 of dim 13.
    // This lets the scanner do ONE 8-lane SIMD load per dim and process 8 vectors at once.
    // Empty slots in the last block of a cluster stay at i16::MAX → far from any real query.
    let mut blocks_i16 = vec![i16::MAX; total_blocks * DIM * BLOCK_SIZE];
    let mut labels_padded = vec![0u8; padded_n];

    for ci in 0..NUM_CENTROIDS {
        let block_start = block_offsets[ci] as usize;
        let vecs = &cluster_vecs[ci];
        for (idx, &vi) in vecs.iter().enumerate() {
            let block_idx = block_start + idx / BLOCK_SIZE;
            let slot = idx % BLOCK_SIZE;
            for d in 0..DIM {
                blocks_i16[block_idx * DIM * BLOCK_SIZE + d * BLOCK_SIZE + slot] =
                    data[vi * SDIMS + d];
            }
            labels_padded[block_idx * BLOCK_SIZE + slot] = labels[vi];
        }
    }

    // Centroids in f32 dim-major layout (DIM × NUM_CENTROIDS).
    // k-means sums are in i16-quantized scale (sums of i16 → f32 mean still in [0, SCALE]);
    // dividing by SCALE gives the original [0, 1] (or negative for sentinel) range, so the
    // f32 distance² is in the same units as the block scan (also dequantized via × 1/SCALE).
    let mut centroids_t = vec![0.0f32; DIM * NUM_CENTROIDS];
    for ci in 0..NUM_CENTROIDS {
        for d in 0..DIM {
            centroids_t[d * NUM_CENTROIDS + ci] = centroids_kmeans[ci * SDIMS + d] / SCALE;
        }
    }

    let mut out = BufWriter::new(File::create(&output).expect("create output"));
    out.write_all(b"RNHA").unwrap();
    out.write_all(&4u32.to_le_bytes()).unwrap();  // version 4: + bbox sections
    out.write_all(&(NUM_CENTROIDS as u32).to_le_bytes()).unwrap();
    out.write_all(&(total_blocks as u32).to_le_bytes()).unwrap();
    out.write_all(&(DIM as u32).to_le_bytes()).unwrap();
    out.write_all(&(BLOCK_SIZE as u32).to_le_bytes()).unwrap();
    out.write_all(bytemuck::cast_slice(&centroids_t)).unwrap();
    out.write_all(bytemuck::cast_slice(&bbox_min)).unwrap();
    out.write_all(bytemuck::cast_slice(&bbox_max)).unwrap();
    out.write_all(bytemuck::cast_slice(&block_offsets)).unwrap();
    out.write_all(bytemuck::cast_slice(&blocks_i16)).unwrap();
    out.write_all(&labels_padded).unwrap();
    out.flush().unwrap();

    eprintln!("done: {n} vectors in {NUM_CENTROIDS} clusters, {total_blocks} blocks");
}
