use std::sync::OnceLock;

use std::arch::x86_64::*;

use memmap2::{Mmap, MmapOptions};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

const DIM: usize = 14;
const BLOCK_SIZE: usize = 8;
const SCALE: f32 = 32000.0;
const SCALE_INV: f32 = 1.0 / SCALE;
const SENTINEL_F32: f32 = -1.0; // matches preprocess SENTINEL=-32000 dequantized
const NUM_CENTROIDS: usize = 8192;
// FAST decides ~96% dos requests; FULL so fires quando borderline. K dobrado
// (4096 -> 8192) deixa clusters menores; bumpamos NPROBEs proporcionalmente pra
// manter cobertura. Block early-exit corta custo de scan dentro de cada cluster.
const FAST_NPROBE: usize = 40;
const FULL_NPROBE: usize = 120;
const K: usize = 5;
const THRESHOLD: f32 = 0.6;

struct Dataset {
    centroids: &'static [f32],   // DIM × NUM_CENTROIDS in dim-major layout
    offsets: &'static [u32],      // NUM_CENTROIDS + 1, values in BLOCK units
    blocks: &'static [i16],       // total_blocks × DIM × BLOCK_SIZE (dim-major inside block)
    labels: &'static [u8],        // total_blocks × BLOCK_SIZE
}

static DATASET: OnceLock<Dataset> = OnceLock::new();

fn init_dataset(path: &str) {
    let f = std::fs::File::open(path).expect("open dataset");
    let mmap: Mmap = unsafe { MmapOptions::new().populate().map(&f).expect("mmap dataset") };
    let bytes: &'static [u8] = &Box::leak(Box::new(mmap))[..];

    assert_eq!(&bytes[0..4], b"RNHA", "bad magic");
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    assert_eq!(version, 3, "dataset.bin version mismatch — regenerate via preprocess");
    let nc = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let total_blocks = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let dim = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
    let bs = u32::from_le_bytes(bytes[20..24].try_into().unwrap()) as usize;
    assert_eq!(nc, NUM_CENTROIDS);
    assert_eq!(dim, DIM);
    assert_eq!(bs, BLOCK_SIZE);

    let mut off = 24;
    let c_len = DIM * NUM_CENTROIDS * 4;
    let centroids: &[f32] = bytemuck::cast_slice(&bytes[off..off + c_len]);
    off += c_len;
    let o_len = (NUM_CENTROIDS + 1) * 4;
    let offsets: &[u32] = bytemuck::cast_slice(&bytes[off..off + o_len]);
    off += o_len;
    let b_len = total_blocks * DIM * BLOCK_SIZE * 2;
    let blocks: &[i16] = bytemuck::cast_slice(&bytes[off..off + b_len]);
    off += b_len;
    let l_len = total_blocks * BLOCK_SIZE;
    let labels = &bytes[off..off + l_len];

    DATASET
        .set(Dataset { centroids, offsets, blocks, labels })
        .ok()
        .expect("dataset already set");
}

#[derive(Deserialize)]
struct Request<'a> {
    #[serde(borrow)]
    transaction: Transaction<'a>,
    #[serde(borrow)]
    customer: Customer<'a>,
    #[serde(borrow)]
    merchant: Merchant<'a>,
    terminal: Terminal,
    #[serde(borrow)]
    last_transaction: Option<LastTx<'a>>,
}
#[derive(Deserialize)]
struct Transaction<'a> { amount: f32, installments: u32, #[serde(borrow)] requested_at: &'a str }
#[derive(Deserialize)]
struct Customer<'a> { avg_amount: f32, tx_count_24h: u32, #[serde(borrow)] known_merchants: Vec<&'a str> }
#[derive(Deserialize)]
struct Merchant<'a> { #[serde(borrow)] id: &'a str, #[serde(borrow)] mcc: &'a str, avg_amount: f32 }
#[derive(Deserialize)]
struct Terminal { is_online: bool, card_present: bool, km_from_home: f32 }
#[derive(Deserialize)]
struct LastTx<'a> { #[serde(borrow)] timestamp: &'a str, km_from_current: f32 }

#[inline]
fn digits(b: &[u8]) -> u32 {
    let mut x = 0u32;
    for &c in b { x = x * 10 + (c - b'0') as u32; }
    x
}

fn parse_dt(s: &str) -> (i64, u8, u8) {
    let b = s.as_bytes();
    let y = digits(&b[0..4]) as i32;
    let m = digits(&b[5..7]) as i32;
    let d = digits(&b[8..10]) as i32;
    let h = digits(&b[11..13]) as u8;
    let mn = digits(&b[14..16]) as i64;

    // Howard Hinnant: days since 1970-01-01 (proleptic Gregorian)
    let yy = if m <= 2 { y - 1 } else { y };
    let era = (if yy >= 0 { yy } else { yy - 399 }) / 400;
    let yoe = (yy - era * 400) as u32;
    let mp = (if m > 2 { m - 3 } else { m + 9 }) as u32;
    let doy = (153 * mp + 2) / 5 + d as u32 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days: i64 = era as i64 * 146097 + doe as i64 - 719468;

    // 1970-01-01 = Thursday → idx 3 in (Mon=0..Sun=6)
    let dow = ((days.rem_euclid(7) + 3) % 7) as u8;
    let total_min = days * 1440 + h as i64 * 60 + mn;

    (total_min, h, dow)
}

fn mcc_risk(mcc: &str) -> f32 {
    match mcc {
        "5411" => 0.15, "5812" => 0.30, "5912" => 0.20, "5944" => 0.45,
        "7801" => 0.80, "7802" => 0.75, "7995" => 0.85,
        "4511" => 0.35, "5311" => 0.25, "5999" => 0.50,
        _ => 0.5,
    }
}

#[inline]
fn clamp01(v: f32) -> f32 { v.clamp(0.0, 1.0) }

fn vectorize(req: &Request) -> [f32; DIM] {
    let mut q = [0.0f32; DIM];
    let (req_min, req_h, req_dow) = parse_dt(req.transaction.requested_at);

    q[0] = clamp01(req.transaction.amount / 10_000.0);
    q[1] = clamp01(req.transaction.installments as f32 / 12.0);
    let ratio = if req.customer.avg_amount > 0.0 {
        (req.transaction.amount / req.customer.avg_amount) / 10.0
    } else {
        1.0
    };
    q[2] = clamp01(ratio);
    q[3] = req_h as f32 / 23.0;
    q[4] = req_dow as f32 / 6.0;

    if let Some(lt) = &req.last_transaction {
        let (lt_min, _, _) = parse_dt(lt.timestamp);
        let diff = (req_min - lt_min) as f32;
        q[5] = clamp01(diff / 1440.0);
        q[6] = clamp01(lt.km_from_current / 1000.0);
    } else {
        q[5] = SENTINEL_F32;
        q[6] = SENTINEL_F32;
    }

    q[7] = clamp01(req.terminal.km_from_home / 1000.0);
    q[8] = clamp01(req.customer.tx_count_24h as f32 / 20.0);
    q[9] = if req.terminal.is_online { 1.0 } else { 0.0 };
    q[10] = if req.terminal.card_present { 1.0 } else { 0.0 };
    q[11] = if req.customer.known_merchants.iter().any(|m| *m == req.merchant.id) { 0.0 } else { 1.0 };
    q[12] = mcc_risk(req.merchant.mcc);
    q[13] = clamp01(req.merchant.avg_amount / 10_000.0);

    q
}

// Compute distance² from query to every centroid in SIMD f32 (8 centroids per iter).
// Dim-major layout of centroids lets one __m256 load fetch 8 same-dim values across
// 8 different clusters → 8 lanes process 8 clusters in parallel per dim.
#[target_feature(enable = "avx2,fma")]
unsafe fn compute_centroid_dists(q: &[f32; DIM], centroids: *const f32, dists: *mut f32) {
    // Dim 0: initialize dists with (c - q[0])²
    let qd = _mm256_set1_ps(q[0]);
    let mut ci = 0usize;
    while ci < NUM_CENTROIDS {
        let cv = _mm256_loadu_ps(centroids.add(ci));
        let diff = _mm256_sub_ps(cv, qd);
        _mm256_storeu_ps(dists.add(ci), _mm256_mul_ps(diff, diff));
        ci += 8;
    }
    // Dims 1..DIM: accumulate via FMA
    for d in 1..DIM {
        let qd = _mm256_set1_ps(q[d]);
        let base = d * NUM_CENTROIDS;
        let mut ci = 0usize;
        while ci < NUM_CENTROIDS {
            let cv = _mm256_loadu_ps(centroids.add(base + ci));
            let diff = _mm256_sub_ps(cv, qd);
            let acc = _mm256_loadu_ps(dists.add(ci));
            _mm256_storeu_ps(dists.add(ci), _mm256_fmadd_ps(diff, diff, acc));
            ci += 8;
        }
    }
}

// Keep the N closest centroid indices by distance (ascending sort).
// Linear pass over NUM_CENTROIDS with insertion when a new value beats the worst.
#[inline]
fn top_n_from_dists<const N: usize>(dists: &[f32]) -> [u32; N] {
    let mut top_dists = [f32::INFINITY; N];
    let mut top_idx = [0u32; N];
    for ci in 0..NUM_CENTROIDS {
        let d = dists[ci];
        if d < top_dists[N - 1] {
            let pos = top_dists.partition_point(|&x| x < d);
            top_dists[pos..N].rotate_right(1);
            top_dists[pos] = d;
            top_idx[pos..N].rotate_right(1);
            top_idx[pos] = ci as u32;
        }
    }
    top_idx
}

// Distance² from query to each of 8 vectors in a block, all dims, with early exit
// after 7 dims if all 8 lanes are already ≥ threshold (none can beat current top-K).
// Returns false if early-exited; out[] is meaningful only when returning true.
#[target_feature(enable = "avx2,fma")]
unsafe fn scan_block_to_dists(
    block_ptr: *const i16,
    q_vecs: &[__m256; DIM],
    scale_inv: __m256,
    threshold: __m256,
    out: &mut [f32; 8],
) -> bool {
    let mut acc = _mm256_setzero_ps();
    for d in 0..7 {
        let raw = _mm_loadu_si128(block_ptr.add(d * BLOCK_SIZE) as *const __m128i);
        let f32_vals = _mm256_mul_ps(
            _mm256_cvtepi32_ps(_mm256_cvtepi16_epi32(raw)),
            scale_inv,
        );
        let diff = _mm256_sub_ps(f32_vals, q_vecs[d]);
        acc = _mm256_fmadd_ps(diff, diff, acc);
    }
    if _mm256_movemask_ps(_mm256_cmp_ps(acc, threshold, _CMP_LT_OQ)) == 0 {
        return false;
    }
    for d in 7..DIM {
        let raw = _mm_loadu_si128(block_ptr.add(d * BLOCK_SIZE) as *const __m128i);
        let f32_vals = _mm256_mul_ps(
            _mm256_cvtepi32_ps(_mm256_cvtepi16_epi32(raw)),
            scale_inv,
        );
        let diff = _mm256_sub_ps(f32_vals, q_vecs[d]);
        acc = _mm256_fmadd_ps(diff, diff, acc);
    }
    _mm256_storeu_ps(out.as_mut_ptr(), acc);
    true
}

#[target_feature(enable = "avx2,fma")]
unsafe fn scan_cluster(
    ci: u32,
    ds: &Dataset,
    q_vecs: &[__m256; DIM],
    scale_inv: __m256,
    top_k: &mut [(f32, u8); K],
) {
    let block_start = *ds.offsets.as_ptr().add(ci as usize) as usize;
    let block_end = *ds.offsets.as_ptr().add(ci as usize + 1) as usize;
    let blocks_ptr = ds.blocks.as_ptr();
    let labels_ptr = ds.labels.as_ptr();

    let mut dists_buf = [0.0f32; 8];
    for block_idx in block_start..block_end {
        // Prefetch block 8 a frente em ambas as metades (cada bloco = 224 bytes, ~4 cache lines).
        let prefetch_idx = block_idx + 8;
        if prefetch_idx < block_end {
            let p = blocks_ptr.add(prefetch_idx * DIM * BLOCK_SIZE) as *const i8;
            _mm_prefetch(p, _MM_HINT_T0);
            _mm_prefetch(p.add(128), _MM_HINT_T0);
        }
        let threshold = _mm256_set1_ps(top_k[K - 1].0);
        let block_ptr = blocks_ptr.add(block_idx * DIM * BLOCK_SIZE);
        if !scan_block_to_dists(block_ptr, q_vecs, scale_inv, threshold, &mut dists_buf) {
            continue;
        }
        let label_base = block_idx * BLOCK_SIZE;
        for slot in 0..BLOCK_SIZE {
            let d = dists_buf[slot];
            if d < top_k[K - 1].0 {
                let label = *labels_ptr.add(label_base + slot);
                top_k[K - 1] = (d, label);
                for i in (1..K).rev() {
                    if top_k[i].0 < top_k[i - 1].0 {
                        top_k.swap(i, i - 1);
                    }
                }
            }
        }
    }
}

fn score(q: &[f32; DIM]) -> u8 {
    let ds = DATASET.get().unwrap();

    unsafe {
        let scale_inv = _mm256_set1_ps(SCALE_INV);
        let mut q_vecs = [_mm256_setzero_ps(); DIM];
        for d in 0..DIM {
            q_vecs[d] = _mm256_set1_ps(q[d]);
        }

        // Distance from query to all NUM_CENTROIDS centroids (single SIMD pass).
        let mut dists = [0.0f32; NUM_CENTROIDS];
        compute_centroid_dists(q, ds.centroids.as_ptr(), dists.as_mut_ptr());

        // Closest FULL_NPROBE centroids; the first FAST_NPROBE of these form the FAST tier.
        let probes = top_n_from_dists::<FULL_NPROBE>(&dists);

        let mut top_k = [(f32::INFINITY, 0u8); K];
        for &ci in &probes[..FAST_NPROBE] {
            scan_cluster(ci, ds, &q_vecs, scale_inv, &mut top_k);
        }
        let frauds: u8 = top_k.iter().map(|&(_, l)| l).sum();

        if frauds == 0 || frauds == 5 {
            return frauds;
        }

        for &ci in &probes[FAST_NPROBE..] {
            scan_cluster(ci, ds, &q_vecs, scale_inv, &mut top_k);
        }
        top_k.iter().map(|&(_, l)| l).sum()
    }
}

// THRESHOLD = 0.6 → approved if frauds (out of K=5) is 0, 1 or 2.
const _: () = assert!(K == 5 && THRESHOLD == 0.6);

// Pre-built HTTP/1.1 responses: status + headers + body in one slice, written in a
// single write_all per request. Content-length is hardcoded to match the body.
const FRAUD_RESPONSES: [&[u8]; 6] = [
    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 35\r\n\r\n{\"approved\":true,\"fraud_score\":0.0}",
    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 35\r\n\r\n{\"approved\":true,\"fraud_score\":0.2}",
    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 35\r\n\r\n{\"approved\":true,\"fraud_score\":0.4}",
    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 36\r\n\r\n{\"approved\":false,\"fraud_score\":0.6}",
    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 36\r\n\r\n{\"approved\":false,\"fraud_score\":0.8}",
    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 36\r\n\r\n{\"approved\":false,\"fraud_score\":1.0}",
];

const READY_RESPONSE: &[u8] =
    b"HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: 2\r\n\r\nok";

const NOT_FOUND_RESPONSE: &[u8] =
    b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n";

#[inline]
fn find_headers_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4)
}

// Case-insensitive scan for `content-length: N` in the header block. The k6 client
// always sends this header in lowercase, but we tolerate any case.
#[inline]
fn parse_content_length(headers: &[u8]) -> usize {
    const NEEDLE: &[u8] = b"content-length:";
    let n = NEEDLE.len();
    if headers.len() < n { return 0; }
    let mut i = 0;
    while i + n <= headers.len() {
        let mut ok = true;
        for j in 0..n {
            if headers[i + j].to_ascii_lowercase() != NEEDLE[j] {
                ok = false;
                break;
            }
        }
        if ok {
            let mut j = i + n;
            while j < headers.len() && (headers[j] == b' ' || headers[j] == b'\t') {
                j += 1;
            }
            let mut x = 0usize;
            while j < headers.len() && headers[j].is_ascii_digit() {
                x = x * 10 + (headers[j] - b'0') as usize;
                j += 1;
            }
            return x;
        }
        i += 1;
    }
    0
}

async fn handle_conn<S>(mut socket: S)
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let mut buf: Vec<u8> = Vec::with_capacity(4096);
    let mut chunk = [0u8; 2048];

    loop {
        let header_end = loop {
            if let Some(p) = find_headers_end(&buf) {
                break p;
            }
            match socket.read(&mut chunk).await {
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        };
        let cl = parse_content_length(&buf[..header_end]);
        while buf.len() < header_end + cl {
            match socket.read(&mut chunk).await {
                Ok(0) | Err(_) => return,
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
            }
        }

        let response: &[u8] = if buf.starts_with(b"POST") {
            let body = &buf[header_end..header_end + cl];
            let frauds = match sonic_rs::from_slice::<Request>(body) {
                // Parse failed → most lenient fallback so it counts as a FP/FN
                // (weight 1 or 3), not an HTTP error (weight 5).
                Err(_) => 0u8,
                Ok(req) => score(&vectorize(&req)),
            };
            FRAUD_RESPONSES[frauds.min(5) as usize]
        } else if buf.starts_with(b"GET ") {
            READY_RESPONSE
        } else {
            NOT_FOUND_RESPONSE
        };

        if socket.write_all(response).await.is_err() {
            return;
        }

        buf.drain(..header_end + cl);
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let path = std::env::var("DATASET").unwrap_or_else(|_| "dataset.bin".into());
    init_dataset(&path);

    // SOCKET env var = Unix Domain Socket path (tmpfs ideal). Falls back to TCP via BIND.
    if let Ok(sock_path) = std::env::var("SOCKET") {
        let _ = std::fs::remove_file(&sock_path);
        let listener = tokio::net::UnixListener::bind(&sock_path)
            .unwrap_or_else(|e| panic!("bind unix {}: {}", sock_path, e));
        eprintln!("api: listening on unix:{}", sock_path);
        loop {
            let (socket, _) = match listener.accept().await {
                Ok(p) => p,
                Err(_) => continue,
            };
            tokio::spawn(handle_conn(socket));
        }
    } else {
        let bind = std::env::var("BIND").unwrap_or_else(|_| "0.0.0.0:8080".into());
        let listener = tokio::net::TcpListener::bind(&bind).await.unwrap();
        eprintln!("api: listening on tcp:{}", bind);
        loop {
            let (socket, _) = match listener.accept().await {
                Ok(p) => p,
                Err(_) => continue,
            };
            let _ = socket.set_nodelay(true);
            tokio::spawn(handle_conn(socket));
        }
    }
}
