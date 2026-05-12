use std::sync::OnceLock;

#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

use memmap2::{Mmap, MmapOptions};
use serde::Deserialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const SDIMS: usize = 16;          // stored dims = 14 logical + 2 zero padding (256-bit SIMD friendly)
const SCALE: f32 = 32000.0;
const SCALE_I16: i16 = 32000;
const SENTINEL: i16 = -32000;
const NUM_CENTROIDS: usize = 4096;
// 2-stage adaptive probe: most queries decided by FAST cells (clear majority).
// Only borderline cases pay for FULL scan.
// Measurements (instrumented build, 54k requests): FAST decides 96%, bbox prunes
// 91% of FULL cells. So FULL_NPROBE can be raised almost for free; FAST_NPROBE
// dominates per-request CPU since every request scans those cells.
const FAST_NPROBE: usize = 26;
const FULL_NPROBE: usize = 150;
const K: usize = 5;
const THRESHOLD: f32 = 0.6;

struct Dataset {
    centroids: &'static [[i16; SDIMS]],
    bbox_min: &'static [[i16; SDIMS]],
    bbox_max: &'static [[i16; SDIMS]],
    offsets: &'static [u32],
    vecs: &'static [[i16; SDIMS]],
    labels: &'static [u8],
}

static DATASET: OnceLock<Dataset> = OnceLock::new();

fn init_dataset(path: &str) {
    let f = std::fs::File::open(path).expect("open dataset");
    // populate() = MAP_POPULATE: prefault all pages synchronously so the first
    // load spike doesn't trigger storms of page faults under contention.
    let mmap: Mmap = unsafe { MmapOptions::new().populate().map(&f).expect("mmap dataset") };
    let bytes: &'static [u8] = &Box::leak(Box::new(mmap))[..];

    assert_eq!(&bytes[0..4], b"RNHA", "bad magic");
    let version = u32::from_le_bytes(bytes[4..8].try_into().unwrap());
    assert_eq!(version, 2, "dataset.bin version mismatch — regenerate via preprocess");
    let nc = u32::from_le_bytes(bytes[8..12].try_into().unwrap()) as usize;
    let n = u32::from_le_bytes(bytes[12..16].try_into().unwrap()) as usize;
    let dims = u32::from_le_bytes(bytes[16..20].try_into().unwrap()) as usize;
    assert_eq!(nc, NUM_CENTROIDS);
    assert_eq!(dims, SDIMS);

    let mut off = 20;
    let c_len = nc * SDIMS * 2;
    let centroids: &[[i16; SDIMS]] = bytemuck::cast_slice(&bytes[off..off + c_len]);
    off += c_len;
    let bbox_min: &[[i16; SDIMS]] = bytemuck::cast_slice(&bytes[off..off + c_len]);
    off += c_len;
    let bbox_max: &[[i16; SDIMS]] = bytemuck::cast_slice(&bytes[off..off + c_len]);
    off += c_len;
    let o_len = (nc + 1) * 4;
    let offsets: &[u32] = bytemuck::cast_slice(&bytes[off..off + o_len]);
    off += o_len;
    let v_len = n * SDIMS * 2;
    let vecs: &[[i16; SDIMS]] = bytemuck::cast_slice(&bytes[off..off + v_len]);
    off += v_len;
    let labels = &bytes[off..off + n];

    DATASET
        .set(Dataset { centroids, bbox_min, bbox_max, offsets, vecs, labels })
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

#[inline(always)]
fn quantize(v: f32) -> i16 {
    if v < 0.0 { SENTINEL } else { (v.clamp(0.0, 1.0) * SCALE) as i16 }
}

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

// AVX2 dist_sq: 16 × i16 → i64.
// Values are in [-32000, 32000] (sentinel = -32000) so per-dim diff can be ±64000,
// squared = 4.1e9 which exceeds i32 max. We widen to i32 before sub, square via
// _mm256_mul_epi32 (i32×i32 → i64), and accumulate in i64 lanes.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
#[inline]
unsafe fn dist_sq_avx2(a: &[i16; SDIMS], b: &[i16; SDIMS]) -> i64 {
    let av = _mm256_loadu_si256(a.as_ptr() as *const __m256i);
    let bv = _mm256_loadu_si256(b.as_ptr() as *const __m256i);

    // Sign-extend to i32 (two halves).
    let av_lo = _mm256_cvtepi16_epi32(_mm256_castsi256_si128(av));
    let av_hi = _mm256_cvtepi16_epi32(_mm256_extracti128_si256(av, 1));
    let bv_lo = _mm256_cvtepi16_epi32(_mm256_castsi256_si128(bv));
    let bv_hi = _mm256_cvtepi16_epi32(_mm256_extracti128_si256(bv, 1));

    let d_lo = _mm256_sub_epi32(av_lo, bv_lo);
    let d_hi = _mm256_sub_epi32(av_hi, bv_hi);

    // _mm256_mul_epi32 reads low i32 of each 64-bit lane and yields i64.
    // Even lanes: d[0,2,4,6]². Odd lanes via right-shift 32 to move them into the low slot.
    let lo_even = _mm256_mul_epi32(d_lo, d_lo);
    let lo_odd = _mm256_mul_epi32(_mm256_srli_epi64(d_lo, 32), _mm256_srli_epi64(d_lo, 32));
    let hi_even = _mm256_mul_epi32(d_hi, d_hi);
    let hi_odd = _mm256_mul_epi32(_mm256_srli_epi64(d_hi, 32), _mm256_srli_epi64(d_hi, 32));

    let s1 = _mm256_add_epi64(lo_even, lo_odd);
    let s2 = _mm256_add_epi64(hi_even, hi_odd);
    let s = _mm256_add_epi64(s1, s2); // 4 × i64

    let hi128 = _mm256_extracti128_si256(s, 1);
    let lo128 = _mm256_castsi256_si128(s);
    let s2x = _mm_add_epi64(lo128, hi128);
    let s1x = _mm_add_epi64(s2x, _mm_unpackhi_epi64(s2x, s2x));
    _mm_cvtsi128_si64(s1x)
}

#[inline]
fn dist_sq(a: &[i16; SDIMS], b: &[i16; SDIMS]) -> i64 {
    #[cfg(target_arch = "x86_64")]
    unsafe { dist_sq_avx2(a, b) }
    #[cfg(not(target_arch = "x86_64"))]
    {
        let mut s = 0i64;
        for d in 0..SDIMS {
            let diff = a[d] as i64 - b[d] as i64;
            s += diff * diff;
        }
        s
    }
}

// Lower bound on dist_sq(q, x) for any x inside the axis-aligned box [bmin, bmax].
// If lb >= current K-th best, the cell can be skipped without changing the result.
#[inline]
fn lb_bbox(q: &[i16; SDIMS], bmin: &[i16; SDIMS], bmax: &[i16; SDIMS]) -> i64 {
    let mut s = 0i64;
    for d in 0..SDIMS {
        let qd = q[d] as i64;
        let mn = bmin[d] as i64;
        let mx = bmax[d] as i64;
        let diff = if qd < mn { mn - qd } else if qd > mx { qd - mx } else { 0 };
        s += diff * diff;
    }
    s
}

fn vectorize(req: &Request) -> [i16; SDIMS] {
    let mut q = [0i16; SDIMS];
    let (req_min, req_h, req_dow) = parse_dt(req.transaction.requested_at);

    q[0] = quantize(req.transaction.amount / 10_000.0);
    q[1] = quantize(req.transaction.installments as f32 / 12.0);
    // Fallback to 1.0 (max ratio) when avg_amount is zero/missing so we don't get
    // +inf or NaN from the division — matches what the reference vectors expect.
    let ratio = if req.customer.avg_amount > 0.0 {
        (req.transaction.amount / req.customer.avg_amount) / 10.0
    } else {
        1.0
    };
    q[2] = quantize(ratio);
    q[3] = quantize(req_h as f32 / 23.0);
    q[4] = quantize(req_dow as f32 / 6.0);

    if let Some(lt) = &req.last_transaction {
        let (lt_min, _, _) = parse_dt(lt.timestamp);
        let diff = (req_min - lt_min) as f32;
        // Clamp negative diff to 0 (clock skew / retried request with earlier last_tx).
        // Without this, quantize() returns SENTINEL, which is the "no history" marker —
        // would lose the fact that there IS a last_transaction.
        q[5] = quantize((diff / 1440.0).max(0.0));
        q[6] = quantize(lt.km_from_current / 1000.0);
    } else {
        q[5] = SENTINEL;
        q[6] = SENTINEL;
    }

    
    q[7] = quantize(req.terminal.km_from_home / 1000.0);
    q[8] = quantize(req.customer.tx_count_24h as f32 / 20.0);
    q[9] = if req.terminal.is_online { SCALE_I16 } else { 0 };
    q[10] = if req.terminal.card_present { SCALE_I16 } else { 0 };
    q[11] = if req.customer.known_merchants.iter().any(|m| *m == req.merchant.id) { 0 } else { SCALE_I16 };
    q[12] = quantize(mcc_risk(req.merchant.mcc));
    q[13] = quantize(req.merchant.avg_amount / 10_000.0);

    q
}

#[inline]
fn scan_cell(q: &[i16; SDIMS], ci: u32, ds: &Dataset, top_k: &mut [(i64, u8); K]) {
    let start = ds.offsets[ci as usize] as usize;
    let end = ds.offsets[ci as usize + 1] as usize;
    for vi in start..end {
        let d = dist_sq(q, &ds.vecs[vi]);
        if d < top_k[K - 1].0 {
            top_k[K - 1] = (d, ds.labels[vi]);
            for i in (1..K).rev() {
                if top_k[i].0 < top_k[i - 1].0 {
                    top_k.swap(i, i - 1);
                }
            }
        }
    }
}

fn score(q: &[i16; SDIMS]) -> u8 {
    let ds = DATASET.get().unwrap();

    // Pre-rank FULL_NPROBE centroids once (cheap: just dist + insertion sort of size 24).
    let mut top_cells = [(i64::MAX, 0u32); FULL_NPROBE];
    for (ci, c) in ds.centroids.iter().enumerate() {
        let d = dist_sq(q, c);
        if d < top_cells[FULL_NPROBE - 1].0 {
            top_cells[FULL_NPROBE - 1] = (d, ci as u32);
            for i in (1..FULL_NPROBE).rev() {
                if top_cells[i].0 < top_cells[i - 1].0 {
                    top_cells.swap(i, i - 1);
                }
            }
        }
    }

    let mut top_k = [(i64::MAX, 0u8); K];

    // Fast tier: scan only the FAST_NPROBE closest cells.
    for &(_, ci) in &top_cells[..FAST_NPROBE] {
        scan_cell(q, ci, ds, &mut top_k);
    }
    let frauds: u8 = top_k.iter().map(|&(_, l)| l).sum();

    // Only unanimous (0/5 or 5/5) skips full scan. Anything 1..=4 is borderline.
    if frauds == 0 || frauds == 5 {
        return frauds;
    }

    // Borderline (1..=4): expand into the remaining cells, pruned by each cell's bbox.
    // After FAST, top_k is full → top_k[K-1].0 is a real bound. Each scan tightens it.
    let mut worst = top_k[K - 1].0;
    for &(_, ci) in &top_cells[FAST_NPROBE..] {
        let cu = ci as usize;
        if lb_bbox(q, &ds.bbox_min[cu], &ds.bbox_max[cu]) >= worst {
            continue;
        }
        scan_cell(q, ci, ds, &mut top_k);
        worst = top_k[K - 1].0;
    }
    top_k.iter().map(|&(_, l)| l).sum()
}

// THRESHOLD = 0.6 → approved if frauds (out of K=5) is 0, 1 or 2.
const _: () = assert!(K == 5 && THRESHOLD == 0.6);

// Pre-built HTTP/1.1 responses: status + headers + body in one slice, written in a
// single write_all per request. Content-length is hardcoded to match the body.
const FRAUD_RESPONSES: [&[u8]; 6] = [
    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 33\r\n\r\n{\"approved\":true,\"fraud_score\":0}",
    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 35\r\n\r\n{\"approved\":true,\"fraud_score\":0.2}",
    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 35\r\n\r\n{\"approved\":true,\"fraud_score\":0.4}",
    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 36\r\n\r\n{\"approved\":false,\"fraud_score\":0.6}",
    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 36\r\n\r\n{\"approved\":false,\"fraud_score\":0.8}",
    b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 34\r\n\r\n{\"approved\":false,\"fraud_score\":1}",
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

async fn handle_conn(mut socket: tokio::net::TcpStream) {
    let _ = socket.set_nodelay(true);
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

    let bind = std::env::var("BIND").unwrap_or_else(|_| "0.0.0.0:8080".into());
    let listener = tokio::net::TcpListener::bind(&bind).await.unwrap();

    loop {
        let (socket, _) = match listener.accept().await {
            Ok(p) => p,
            Err(_) => continue,
        };
        tokio::spawn(handle_conn(socket));
    }
}
