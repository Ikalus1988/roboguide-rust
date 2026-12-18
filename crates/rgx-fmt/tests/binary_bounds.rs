//! AC3 回归：`rgx-fmt` 二进制解析器内存放大 DoS 与算术溢出加固。
//!
//! 覆盖：
//! 1. 10 字节恶意 `FE EF 00 01` + `declared_size=64MiB` 头在 `<50ms` 内返回
//!    `Err(truncated)`，且全程没有 64MiB 级单次分配；
//! 2. 合法压缩 `.tp` / `.sv` 夹具解压逐字节一致、解析结果等价（0 回归）；
//! 3. 损坏 `.sv` 结构体数组（`$FAKE` + `0x31` + `cnt=65535,size=65535` 截断体）
//!    返回 `Ok`、整段忽略、零 panic / 零溢出。

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rgx_fmt::error::ParseErrorKind;
use rgx_fmt::sv::{SvFile, SvValue};
use rgx_fmt::tp::{TpFile, decompress_lzss, is_compressed_tp};

/// 记录单次分配的最大字节数（证明恶意头不会预分配 64MiB）。
static MAX_SINGLE_ALLOC: AtomicUsize = AtomicUsize::new(0);

struct TrackingAllocator;

unsafe impl GlobalAlloc for TrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        MAX_SINGLE_ALLOC.fetch_max(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        MAX_SINGLE_ALLOC.fetch_max(layout.size(), Ordering::Relaxed);
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        MAX_SINGLE_ALLOC.fetch_max(new_size, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static GLOBAL: TrackingAllocator = TrackingAllocator;

const DECLARED_64M: usize = 64 * 1024 * 1024;
const MAX_ALLOWED_SINGLE_ALLOC: usize = 4 * 1024 * 1024;

fn malicious_10_byte_tp() -> Vec<u8> {
    let mut b = vec![0xfe, 0xef, 0x00, 0x01];
    b.extend_from_slice(&(DECLARED_64M as u32).to_be_bytes());
    // 流仅 2 字节：flags=0xFF → 1 个字面量后下一次读取即截断
    b.extend_from_slice(&[0xff, 0x41]);
    b
}

/// 全字面量 LZSS 压缩（合法压缩流；flag=1 表示字面量）。
fn lzss_literal_compress(data: &[u8]) -> Vec<u8> {
    let mut stream = Vec::new();
    for chunk in data.chunks(8) {
        stream.push(0xff);
        stream.extend_from_slice(chunk);
    }
    let mut out = vec![0xfe, 0xef, 0x00, 0x01];
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(&stream);
    out
}

/// 合成合法 `.tp` 容器体（与 `tp.rs` 单测同构，仓库只放合成夹具）。
fn synth_tp_container() -> Vec<u8> {
    let mut b = vec![0x00, 0x00, 0x06, 0x00];
    let mut name = vec![0u8; 38];
    name[..8].copy_from_slice(b"TESTPROG");
    b.extend_from_slice(&name);
    // 段1：属性区
    b.extend_from_slice(&[0xff, 0xff, 0x01, 0x00, 76]);
    let mut attr = vec![0u8; 76];
    attr[..8].copy_from_slice(b"MNEDITOR");
    attr[10..15].copy_from_slice(b"hello");
    attr[32..36].copy_from_slice(&1_700_000_000u32.to_be_bytes());
    attr[36..40].copy_from_slice(&1_700_000_100u32.to_be_bytes());
    attr[46..48].copy_from_slice(&1u16.to_be_bytes());
    b.extend_from_slice(&attr);
    // 段2：1 条指令
    b.extend_from_slice(&[0xff, 0xff, 0x02]);
    b.extend_from_slice(&3u16.to_be_bytes());
    b.extend_from_slice(&[0xaa, 0xbb, 0xcc]);
    // 段3：1 个 44 字节位置
    b.extend_from_slice(&[0xff, 0xff, 0x03]);
    let mut pb = vec![0u8; 44];
    pb[0..2].copy_from_slice(&1u16.to_be_bytes());
    pb[2] = 0x01;
    pb[9] = 1;
    pb[12..16].copy_from_slice(&465.0f32.to_be_bytes());
    pb[20..24].copy_from_slice(&365.0f32.to_be_bytes());
    pb[24..28].copy_from_slice(&180.0f32.to_be_bytes());
    pb[28..32].copy_from_slice(&(-90.0f32).to_be_bytes());
    pb[39] = 0x30;
    b.extend_from_slice(&(pb.len() as u16).to_be_bytes());
    b.extend_from_slice(&pb);
    // 段4 + 结束
    b.extend_from_slice(&[0xff, 0xff, 0x04, 0x00, 0x00, 0xff, 0xff]);
    b
}

/// 合成合法 `.sv` 体：1 类型（INT + REAL[2]）+ 1 个结构体数组实例。
fn synth_sv_body() -> Vec<u8> {
    let mut b = Vec::new();
    // 类型记录 FB "TEST_T" 0x11 id=1 unk=0 unk16=0 nfields=2
    b.extend_from_slice(&[0xFB]);
    b.extend_from_slice(b"TEST_T\0");
    b.extend_from_slice(&[0x11, 0x01, 0x00, 0x00, 0x00, 0x02]);
    // 字段 $COUNT 标量 INT
    b.extend_from_slice(b"$COUNT\0");
    b.extend_from_slice(&[0x00, 0x00, 0x10]);
    // 字段 $VALS 数组 REAL count=2
    b.extend_from_slice(b"$VALS\0");
    b.extend_from_slice(&[0x00, 0x20, 0x11, 0x00, 0x02]);
    // 数据记录 FC "$TEST" b=0x31 c=1
    b.extend_from_slice(&[0xFC]);
    b.extend_from_slice(b"$TEST\0");
    b.extend_from_slice(&[0x31, 0x01]);
    b.extend_from_slice(&[0x7f, 0xff, 0xff, 0xff, 0x7f, 0xff, 0xff, 0xff]);
    // 5B 前缀 + cnt=1 + size=16 + 实例
    b.extend_from_slice(&[0x03, 0x03, 0x03, 0x01, 0x02]);
    b.extend_from_slice(&[0x00, 0x01, 0x00, 0x10]);
    b.extend_from_slice(&42i32.to_be_bytes());
    b.extend_from_slice(&[0x00, 0x02, 0x00, 0x04]);
    b.extend_from_slice(&1.0f32.to_be_bytes());
    b.extend_from_slice(&2.0f32.to_be_bytes());
    b
}

/// 损坏 `.sv`：合法 schema（id=1）+ `$FAKE` 结构体数组声明 cnt=size=65535，
/// 实例体被截断（仅够旧实现解析第 1 个实例的前 4 字节）。
fn corrupt_sv_body() -> Vec<u8> {
    let mut b = Vec::new();
    b.extend_from_slice(&[0xFB]);
    b.extend_from_slice(b"FAKE_T\0");
    b.extend_from_slice(&[0x11, 0x01, 0x00, 0x00, 0x00, 0x01]);
    b.extend_from_slice(b"$X\0");
    b.extend_from_slice(&[0x00, 0x00, 0x10]);
    // 数据记录
    b.extend_from_slice(&[0xFC]);
    b.extend_from_slice(b"$FAKE\0");
    b.extend_from_slice(&[0x31, 0x01]);
    b.extend_from_slice(&[0x7f, 0xff, 0xff, 0xff, 0x7f, 0xff, 0xff, 0xff]);
    // 5B 前缀 + cnt=65535 + size=65535，但只给 4 字节实例体（截断）
    b.extend_from_slice(&[0x03, 0x03, 0x03, 0x01, 0x02]);
    b.extend_from_slice(&0xFFFFu16.to_be_bytes());
    b.extend_from_slice(&0xFFFFu16.to_be_bytes());
    b.extend_from_slice(&7i32.to_be_bytes());
    b
}

#[test]
fn malicious_64m_header_rejected_fast_without_preallocation() {
    let buf = malicious_10_byte_tp();
    assert_eq!(buf.len(), 10);

    MAX_SINGLE_ALLOC.store(0, Ordering::SeqCst);
    let start = Instant::now();

    let err = decompress_lzss(&buf[8..], DECLARED_64M).expect_err("恶意流必须失败");
    assert!(err.contains("truncated"), "应报截断: {err}");

    let err = TpFile::parse(&buf).expect_err("恶意 .tp 必须失败");
    assert_eq!(err.kind(), ParseErrorKind::Truncated, "{err}");
    assert!(err.contains("truncated"), "应报截断: {err}");

    let err = SvFile::parse(&buf).expect_err("恶意 .sv 必须失败");
    assert_eq!(err.kind(), ParseErrorKind::Truncated, "{err}");
    assert!(err.contains("truncated"), "应报截断: {err}");

    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_millis(50),
        "恶意头应在 <50ms 内拒绝，实际 {elapsed:?}"
    );

    let max_alloc = MAX_SINGLE_ALLOC.load(Ordering::SeqCst);
    assert!(
        max_alloc < MAX_ALLOWED_SINGLE_ALLOC,
        "恶意头疑似预分配大缓冲：单次最大分配 {max_alloc} 字节"
    );
}

#[test]
fn valid_compressed_tp_roundtrips_byte_for_byte() {
    let plain = synth_tp_container();
    let compressed = lzss_literal_compress(&plain);
    assert!(is_compressed_tp(&compressed));

    let decompressed = decompress_lzss(&compressed[8..], plain.len()).expect("合法压缩流应可解压");
    assert_eq!(decompressed, plain, "解压结果必须逐字节一致");

    let plain_tp = TpFile::parse(&plain).expect("未压缩合法 .tp 应可解析");
    let compressed_tp = TpFile::parse(&compressed).expect("压缩合法 .tp 应可解析");
    assert_eq!(compressed_tp, plain_tp, "压缩/未压缩解析结果必须一致");
    assert_eq!(compressed_tp.name, "TESTPROG");
    assert_eq!(compressed_tp.instructions.len(), 1);
    assert_eq!(compressed_tp.positions.len(), 1);
}

#[test]
fn valid_compressed_sv_roundtrips_byte_for_byte() {
    let plain = synth_sv_body();
    let compressed = lzss_literal_compress(&plain);

    let decompressed = decompress_lzss(&compressed[8..], plain.len()).expect("合法压缩流应可解压");
    assert_eq!(decompressed, plain, "解压结果必须逐字节一致");

    let plain_sv = SvFile::parse_body(&plain).expect("合法 .sv 应可解析");
    let compressed_sv = SvFile::parse(&compressed).expect("压缩合法 .sv 应可解析");
    assert_eq!(compressed_sv.leaves, plain_sv.leaves);
    assert_eq!(compressed_sv.records, plain_sv.records);
    assert_eq!(compressed_sv.types.len(), plain_sv.types.len());
    assert_eq!(
        compressed_sv.leaves.get("$TEST[1].$COUNT"),
        Some(&SvValue::Int(42))
    );
    assert_eq!(
        compressed_sv.leaves.get("$TEST[1].$VALS[2]"),
        Some(&SvValue::Real(2.0))
    );
}

#[test]
fn corrupt_sv_struct_array_is_ignored_without_panic_or_overflow() {
    let body = corrupt_sv_body();
    let sv = SvFile::parse_body(&body).expect("损坏结构体数组段应被忽略而非报错");
    assert!(
        sv.records.is_empty(),
        "截断的结构体数组不应登记记录: {:?}",
        sv.records
    );
    assert!(
        sv.leaves.is_empty(),
        "截断的结构体数组不应残留半截叶子: {:?}",
        sv.leaves
    );
    assert_eq!(sv.types.len(), 1, "schema 段仍应正常解析");
    // 压缩入口同样零 panic / 零溢出
    let compressed = lzss_literal_compress(&body);
    let compressed_sv = SvFile::parse(&compressed).expect("压缩损坏 .sv 同样应安全返回");
    assert!(compressed_sv.records.is_empty());
    assert!(compressed_sv.leaves.is_empty());
}
