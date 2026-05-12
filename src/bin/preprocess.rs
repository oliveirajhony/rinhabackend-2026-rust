use std::fs::File;
use std::io::{BufReader, BufWriter, Write};

use flate2::read::GzDecoder;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use serde::Deserialize;

const LDIMS: usize = 14; // logical dims in the payload
const SDIMS: usize = 16; // stored dims (padded so 8×i16 SIMD lanes fit cleanly)
const SCALE: f32 = 32000.0;
const SENTINEL: i16 = -32000;
const NUM_CENTROIDS: usize = 4096;
const SAMPLE_SIZE: usize = 50_000;
const KMEANS_ITERS: usize = 8;
const KMEANS_SEED: u64 = 0xdeadbeef_cafebabe;

#[derive(Deserialize)]
struct Record {
    vector: [f32; LDIMS],
    label: String,
}

fn quantize(v: f32) -> i16 {
    if v < 0.0 {
        SENTINEL
    } else {
        (v.clamp(0.0, 1.0) * SCALE) as i16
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

    eprintln!("[1/4] loading {input}");
    let f = File::open(&input).expect("open input");
    let rdr = BufReader::new(GzDecoder::new(f));
    let records: Vec<Record> = serde_json::from_reader(rdr).expect("parse json");
    let n = records.len();
    eprintln!("      {n} records");

    eprintln!("[2/4] quantizing (logical={LDIMS}, stored={SDIMS} for SIMD padding)");
    let mut data = vec![0i16; n * SDIMS];
    let mut labels = vec![0u8; n];
    for (i, r) in records.iter().enumerate() {
        for d in 0..LDIMS {
            data[i * SDIMS + d] = quantize(r.vector[d]);
        }
        labels[i] = (r.label == "fraud") as u8;
    }
    drop(records);

    eprintln!("[3/4] k-means k={NUM_CENTROIDS} on {SAMPLE_SIZE} sample, {KMEANS_ITERS} iters");
    let centroids = kmeans(&data, n, NUM_CENTROIDS);

    eprintln!("[4/4] assigning all {n} vectors and writing {output}");
    let mut assignments = vec![0u16; n];
    for i in 0..n {
        let point = &data[i * SDIMS..(i + 1) * SDIMS];
        assignments[i] = nearest(point, &centroids, NUM_CENTROIDS) as u16;
    }

    let mut counts = vec![0u32; NUM_CENTROIDS];
    for &c in &assignments {
        counts[c as usize] += 1;
    }
    let mut offsets = vec![0u32; NUM_CENTROIDS + 1];
    for i in 0..NUM_CENTROIDS {
        offsets[i + 1] = offsets[i] + counts[i];
    }

    let mut sorted_vecs = vec![0i16; n * SDIMS];
    let mut sorted_labels = vec![0u8; n];
    let mut cur = offsets.clone();
    for i in 0..n {
        let c = assignments[i] as usize;
        let pos = cur[c] as usize;
        cur[c] += 1;
        sorted_vecs[pos * SDIMS..(pos + 1) * SDIMS]
            .copy_from_slice(&data[i * SDIMS..(i + 1) * SDIMS]);
        sorted_labels[pos] = labels[i];
    }

    let mut centroids_i16 = vec![0i16; NUM_CENTROIDS * SDIMS];
    for (i, &c) in centroids.iter().enumerate() {
        centroids_i16[i] = if c < 0.0 {
            SENTINEL
        } else {
            (c.clamp(0.0, 1.0) * SCALE) as i16
        };
    }

    // Per-cluster axis-aligned bounding box (min/max per dim) over the assigned vectors.
    // Used by main.rs to prune cells whose closest possible point is already worse
    // than the current K-th neighbor — lossless skip, no recall loss.
    let mut bbox_min = vec![i16::MAX; NUM_CENTROIDS * SDIMS];
    let mut bbox_max = vec![i16::MIN; NUM_CENTROIDS * SDIMS];
    for ci in 0..NUM_CENTROIDS {
        let start = offsets[ci] as usize;
        let end = offsets[ci + 1] as usize;
        for vi in start..end {
            for d in 0..SDIMS {
                let v = sorted_vecs[vi * SDIMS + d];
                let mn = &mut bbox_min[ci * SDIMS + d];
                if v < *mn { *mn = v; }
                let mx = &mut bbox_max[ci * SDIMS + d];
                if v > *mx { *mx = v; }
            }
        }
    }

    let mut out = BufWriter::new(File::create(&output).expect("create output"));
    out.write_all(b"RNHA").unwrap();
    out.write_all(&2u32.to_le_bytes()).unwrap();
    out.write_all(&(NUM_CENTROIDS as u32).to_le_bytes()).unwrap();
    out.write_all(&(n as u32).to_le_bytes()).unwrap();
    out.write_all(&(SDIMS as u32).to_le_bytes()).unwrap();
    out.write_all(bytemuck::cast_slice(&centroids_i16)).unwrap();
    out.write_all(bytemuck::cast_slice(&bbox_min)).unwrap();
    out.write_all(bytemuck::cast_slice(&bbox_max)).unwrap();
    out.write_all(bytemuck::cast_slice(&offsets)).unwrap();
    out.write_all(bytemuck::cast_slice(&sorted_vecs)).unwrap();
    out.write_all(&sorted_labels).unwrap();
    out.flush().unwrap();

    eprintln!("done: {n} vectors in {NUM_CENTROIDS} cells");
}
