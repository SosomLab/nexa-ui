//! 텍스트 스택 최소 경로 — **ab_glyph**(SP-1c 실측 후 사용자 확정 08-08).
//!
//! 폰트 파싱(ttf-parser 계열)·글리프 래스터만 쓴다. **셰이핑 엔진은 v1에 없다** — 한글은
//! 완성형 음절이 cmap에 직접 있어 글리프 치환이 필요 없고(아랍어·인도계와 다른 점), v1 요구는
//! 한/영(FR-U-3)이다. 복잡 문자는 v2에서 이 모듈 뒤(DR-21 이음새)에 셰이핑을 추가한다.
//!
//! **폰트 바이트는 밖에서 온다** — 이 크레이트는 파일을 읽지 않는다(플랫폼 중립).
//! 시스템 폰트 경로 발견은 `<app>-plat` 소관(ADR-0001 — 폰트 열거는 플랫폼 계층).

/// ★ 탭 폭(칸 · 기본 4) — 프로세스 전역(nexa-sql `editor.tab_size` · 09-15). 측정·그리기·캐럿이 같은 값을 쓴다.
static TAB_COLS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(4);

/// 탭 폭 설정(1~16 · 그 밖은 4).
pub fn set_tab_cols(n: u32) {
    let n = if (1..=16).contains(&n) { n } else { 4 };
    TAB_COLS.store(n, std::sync::atomic::Ordering::Relaxed);
}

/// ★ 텍스트 대비(커버리지 감마 · 기본 1.0 = 선형) — 프로세스 전역(nexa-sql `ui.text_contrast` · 09-16). GDI ClearType의
///   진한 획에 가깝게 중간 알파를 올린다: `cov' = cov^(1/γ)` · γ 1.4 ≈ Windows 텍스트 감마.
static TEXT_GAMMA: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3F80_0000);
/// ★ 글리프 원점 정수 스냅(기본 끔) — 켜면 가로 서브픽셀(1/3px) 배치를 끄고 펜 x를 반올림해 세로획이 한 픽셀에 앉는다
///   (힌팅 없는 래스터에서 흐림의 주원인 · 작은 UI 글꼴에 효과 · nexa-sql `ui.text_snap`).
static TEXT_SNAP: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// 텍스트 대비 감마(0.5~3.0 · 그 밖은 1.0).
pub fn set_text_contrast(gamma: f32) {
    let g = if (0.5..=3.0).contains(&gamma) {
        gamma
    } else {
        1.0
    };
    TEXT_GAMMA.store(g.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

/// 현재 텍스트 대비 감마.
#[must_use]
pub fn text_contrast() -> f32 {
    f32::from_bits(TEXT_GAMMA.load(std::sync::atomic::Ordering::Relaxed))
}

/// ★ 오토힌트 근사(기본 끔 · nexa-sql `ui.text_hint` · T-99 09-16) — GDI/FreeType light처럼 **가로 획은 x-높이를 정수 px에
///   맞추는 크기 보정**으로, **세로 줄기는 이웃 행과 이어진 좁은 열을 한 픽셀 열로 모으는 후처리**로 격자에 앉힌다.
///   대각선·곡선은 손대지 않는다(AA 유지). 정수 스냅·대비 감마와 조합.
static TEXT_HINT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// ★ OS 래스터라이저(Windows GDI) 글리프 사용 여부(기본 끔 · 다른 OS에서는 늘 끔).
static TEXT_GDI: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// OS(GDI) ClearType 글리프를 쓴다 — Windows에서만 효과. 켜면 그 face의 글리프(채널별 커버리지)·전진 폭·진짜
/// 볼드를 GDI에서 얻는다(Windows·Golden과 같은 래스터 · 감마/오토힌트/굵기 보강은 그 face에 적용하지 않는다).
/// face 패밀리 이름은 글꼴 `name` 테이블 + [`Font::set_face_family`](없으면 ab_glyph 경로).
pub fn set_text_gdi(on: bool) {
    TEXT_GDI.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// 현재 GDI 글리프 사용 여부(Windows 밖에서는 늘 `false`).
#[must_use]
pub fn text_gdi() -> bool {
    (cfg!(windows) || cfg!(target_os = "macos"))
        && TEXT_GDI.load(std::sync::atomic::Ordering::Relaxed)
}

/// ★ 획 두께 보강(0.0~0.6 · 기본 0.0 · nexa-sql `ui.text_weight` 25%) — FreeType stem darkening 근사: 커버리지를 오른쪽으로
///   `w`px만큼 번지게 해(`cov[x] += cov[x-1]·w`) 세로 줄기를 1px에서 1+w px로. GDI ClearType의 진한 획(≈1.2px)에 가깝게.
static TEXT_WEIGHT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// ★ T-11 셰이핑(스파이크 · nexa-sql D-383 · 10-29): **UI 텍스트 한정** 스위치. 켜면 [`Font::shape`]가 rustybuzz로 글리프 배치
/// (커닝 · 합자 · 한글 자모 조합)를 만들고 호스트(nexa-ctl `RasterCtx`)가 기본(비례) 글꼴의 라벨·메뉴·대화상자에만 쓴다 —
/// 편집기·그리드의 고정폭 경로는 그대로. feature `shaping`이 없으면 늘 꺼짐([`shaping_available`]).
static TEXT_SHAPING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_text_shaping(on: bool) {
    TEXT_SHAPING.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// 셰이핑이 켜져 있고 **빌드에 들어 있는가**.
#[must_use]
pub fn text_shaping() -> bool {
    shaping_available() && TEXT_SHAPING.load(std::sync::atomic::Ordering::Relaxed)
}

/// 이 빌드에 셰이퍼(feature `shaping` = rustybuzz)가 들어 있는가.
#[must_use]
pub const fn shaping_available() -> bool {
    cfg!(feature = "shaping")
}

/// 셰이핑된 글리프 하나 — 위치는 px(요청 크기 기준) · `cluster` = 원문 바이트 오프셋(글자 ↔ 글리프 대응).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShapedGlyph {
    pub face: u8,
    pub gid: u16,
    pub x_advance: f32,
    pub x_offset: f32,
    pub y_offset: f32,
    pub cluster: u32,
}

/// 셰이핑된 런의 폭(px) = 전진 폭 합.
#[must_use]
pub fn measure_shaped(glyphs: &[ShapedGlyph]) -> f32 {
    glyphs.iter().map(|g| g.x_advance).sum()
}

/// rustybuzz face 캐시 — 키 = 원본 바이트 주소·길이·컬렉션 인덱스(Font 복제본·폴백 체인이 같은 `&'static` 바이트를 공유하므로 1회 파싱).
#[cfg(feature = "shaping")]
type ShaperEntry = ((usize, usize, u32), Arc<rustybuzz::Face<'static>>);
#[cfg(feature = "shaping")]
static SHAPERS: Mutex<Vec<ShaperEntry>> = Mutex::new(Vec::new());

#[cfg(feature = "shaping")]
fn shaper_face(data: &'static [u8], index: u32) -> Option<Arc<rustybuzz::Face<'static>>> {
    let key = (data.as_ptr() as usize, data.len(), index);
    if let Ok(c) = SHAPERS.lock() {
        if let Some((_, f)) = c.iter().find(|(k, _)| *k == key) {
            return Some(Arc::clone(f));
        }
    }
    let face = Arc::new(rustybuzz::Face::from_slice(data, index)?);
    if let Ok(mut c) = SHAPERS.lock() {
        c.push((key, Arc::clone(&face)));
    }
    Some(face)
}

/// 획 두께 보강(0.0~0.6).
pub fn set_text_weight(w: f32) {
    let w = if (0.0..=0.6).contains(&w) { w } else { 0.0 };
    TEXT_WEIGHT.store(w.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

/// 현재 획 두께 보강.
#[must_use]
pub fn text_weight() -> f32 {
    f32::from_bits(TEXT_WEIGHT.load(std::sync::atomic::Ordering::Relaxed))
}

/// 커버리지를 오른쪽으로 `w`(0~1)만큼 번지게 한다 — 행마다 `cov[x] = min(1, cov[x] + cov[x-1]·w)`.
pub(crate) fn embolden(cov: &mut [u8], w: usize, h: usize, weight: f32) {
    if weight <= 0.0 || w < 2 {
        return;
    }
    for r in 0..h {
        let row = &mut cov[r * w..(r + 1) * w];
        let mut prev = 0.0f32;
        for c in row.iter_mut() {
            let cur = f32::from(*c) / 255.0;
            let v = (cur + prev * weight).min(1.0);
            *c = (v * 255.0 + 0.5) as u8;
            prev = cur;
        }
    }
}

/// 오토힌트 근사 켬/끔.
pub fn set_text_hint(on: bool) {
    TEXT_HINT.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// 오토힌트 상태.
#[must_use]
pub fn text_hint() -> bool {
    TEXT_HINT.load(std::sync::atomic::Ordering::Relaxed)
}

/// 세로 줄기 정렬(힌트 후처리): 행마다 커버리지 런을 보고, **위아래 행과 같은 자리에 이어지는**(= 세로 줄기) 런이
/// 정수 폭보다 한 열 넓게 번져 있으면(예 `[0.5, 0.5]`) 무게중심 쪽 한 열로 모은다(`[1.0, 0]`). 대각선은 행마다
/// 중심이 옮겨가므로(0.3px 초과) 건드리지 않는다.
pub(crate) fn snap_stems(cov: &mut [u8], w: usize, h: usize) {
    if w == 0 || h == 0 {
        return;
    }
    // 행별 런 (시작, 끝, 합, 무게중심)
    let mut runs: Vec<Vec<(usize, usize, f32, f32)>> = Vec::with_capacity(h);
    for r in 0..h {
        let row = &cov[r * w..(r + 1) * w];
        let mut v = Vec::new();
        let mut c = 0;
        while c < w {
            if row[c] == 0 {
                c += 1;
                continue;
            }
            let s0 = c;
            let mut total = 0.0f32;
            let mut moment = 0.0f32;
            while c < w && row[c] != 0 {
                let a = f32::from(row[c]) / 255.0;
                total += a;
                moment += (c as f32 + 0.5) * a;
                c += 1;
            }
            v.push((s0, c, total, moment / total.max(1e-6)));
        }
        runs.push(v);
    }
    let mut out = cov.to_vec();
    for r in 0..h {
        for &(s0, e0, total, center) in &runs[r] {
            let len = e0 - s0;
            let wpx = (total.round().max(1.0)) as usize;
            // 정수 폭보다 딱 한 열 넓게 번진 런만(그 이상은 곡선/대각선 · 그 이하는 이미 또렷).
            if len != wpx + 1 {
                continue;
            }
            // 위·아래 행에 중심이 0.6px 안에서 이어지는 런이 있어야 세로 줄기.
            let near = |rr: usize| {
                runs[rr]
                    .iter()
                    // 같은 줄기의 이웃 행은 중심이 거의 같다(0.3px 안) — 대각선의 끝 행(1px 런)은 0.5px 어긋나 제외.
                    .any(|&(a, b, _, c)| a < e0 && b > s0 && (c - center).abs() <= 0.3)
            };
            let up = r > 0 && near(r - 1);
            let down = r + 1 < h && near(r + 1);
            // 줄기의 맨 위/아래 행은 한쪽만 이어진다.
            if !(up || down) {
                continue;
            }
            let start = ((center - wpx as f32 / 2.0).round().max(s0 as f32)) as usize;
            let start = start.min(e0 - wpx);
            for c in s0..e0 {
                out[r * w + c] = 0;
            }
            let level = ((total / wpx as f32) * 255.0).round().min(255.0) as u8;
            for k in 0..wpx {
                out[r * w + start + k] = level;
            }
        }
    }
    cov.copy_from_slice(&out);
}

/// 글리프 정수 스냅 켬/끔.
pub fn set_text_snap(on: bool) {
    TEXT_SNAP.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// 글리프 정수 스냅 상태.
#[must_use]
pub fn text_snap() -> bool {
    TEXT_SNAP.load(std::sync::atomic::Ordering::Relaxed)
}

/// 현재 탭 폭(칸).
#[must_use]
pub fn tab_cols() -> u32 {
    TAB_COLS.load(std::sync::atomic::Ordering::Relaxed)
}

/// ★ 탭 = **정지점**(줄 시작부터 탭 폭의 배수 열까지 · Golden/Sublime/VS Code 관례 · 기본) 또는 **절대 폭**(항상 탭 폭만큼 ·
/// 종전 동작). nexa-sql `editor.tab_stops`(사용자 09-16 "앞 글자 수를 고려해 1~4칸").
static TAB_STOPS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// 탭 정지점 방식 설정(`false` = 절대 폭).
pub fn set_tab_stops(on: bool) {
    TAB_STOPS.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// 탭이 정지점 방식인가.
#[must_use]
pub fn tab_stops() -> bool {
    TAB_STOPS.load(std::sync::atomic::Ordering::Relaxed)
}

thread_local! {
    /// ★ 보이지 않는 글자를 코드로 그리는가([`set_invisible_codes`]) — 그리는 스레드의 상태(탭 폭과 달리 **범위를 좁혀** 쓴다:
    ///   편집기 글상자가 자기 페인트 동안만 켠다 → 라벨·그리드 칸은 종전대로).
    static INVISIBLE_CODES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// ★ 보이지 않는 글자(줄바꿈 없는 공백 U+00A0 · 폭 없는 공백 · 제어 문자 …)를 `<0xa0>` 꼴 코드로 그린다(Sublime Text).
/// 켜면 측정과 그리기가 함께 바뀐다 = 그 글자는 **한 글자**인 채로 코드 글 폭만큼 자리를 차지한다(캐럿·선택·클릭은 한 글자 단위).
/// 돌려주는 값 = 앞 상태(호출자가 끝나고 되돌린다). nexa-sql `editor.invisible_codes`.
pub fn set_invisible_codes(on: bool) -> bool {
    INVISIBLE_CODES.with(|c| c.replace(on))
}

/// 보이지 않는 글자를 코드로 그리는 중인가.
#[must_use]
pub fn invisible_codes() -> bool {
    INVISIBLE_CODES.with(std::cell::Cell::get)
}

/// 코드로 그릴 글자인가 — 눈에 안 보이거나 보통 공백과 구별되지 않아 글(특히 SQL)을 깨뜨리는 것들. 순수.
/// 탭 · 줄바꿈(`\n` · `\r`) · 보통 공백(U+0020)은 아니다(탭·공백 표시는 따로 있다).
#[must_use]
pub fn is_invisible_code(c: char) -> bool {
    match c {
        '\t' | '\n' | '\r' | ' ' => false,
        '\u{0}'..='\u{1f}' | '\u{7f}'..='\u{a0}' | '\u{ad}' => true,
        '\u{34f}' | '\u{61c}' | '\u{180e}' => true,
        '\u{2000}'..='\u{200f}' | '\u{2028}'..='\u{202f}' | '\u{205f}'..='\u{206f}' => true,
        '\u{3000}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' => true,
        _ => false,
    }
}

/// 글에 코드로 그릴 글자가 있는가(켜져 있을 때만 참) — 셰이핑처럼 글자 단위 규칙을 건너뛰는 경로가 물러나는 데 쓴다.
#[must_use]
pub fn has_invisible_code(text: &str) -> bool {
    invisible_codes() && text.chars().any(is_invisible_code)
}

/// 코드 글(`<0xa0>` · 소문자 16진 · 앞 0 없음 — Sublime Text와 같은 꼴). `buf`에 써서 빌려준다(할당 없음).
pub fn invisible_code_label(c: char, buf: &mut [u8; 12]) -> &str {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let v = c as u32;
    let digits = ((32 - v.leading_zeros()).div_ceil(4)).max(1) as usize;
    buf[..3].copy_from_slice(b"<0x");
    for i in 0..digits {
        buf[3 + i] = HEX[((v >> (4 * (digits - 1 - i))) & 0xf) as usize];
    }
    buf[3 + digits] = b'>';
    core::str::from_utf8(&buf[..4 + digits]).unwrap_or("<?>")
}

/// 코드 글의 색 = 본문 색을 중간 회색 쪽으로 반쯤(밝은·어두운 테마 모두에서 본문보다 흐리다 · 배경을 몰라도 된다).
fn invisible_code_color(c: Color) -> Color {
    let (r, g, b) = c.rgb();
    let mix = |v: u8| u32::from(v) * 45 / 100 + 0x80 * 55 / 100;
    Color((mix(r) << 16) | (mix(g) << 8) | mix(b))
}

use crate::surface::{Color, Surface};
use ab_glyph::{Font as _, FontRef, ScaleFont as _};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// ★ 글리프 비트맵 캐시 키(09-15 사용자 "글리프 캐시가 없다") — (폴백 face · 글리프 id · 크기 비트 · 가로 서브픽셀 1/3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct GlyphKey {
    face: u8,
    gid: u16,
    size: u32,
    sub: u8,
    /// 대비 감마 비트(바뀌면 다른 비트맵 · 캐시를 비울 필요 없음).
    gamma: u32,
    /// 오토힌트 켬 여부(비트맵이 다르다).
    hint: bool,
    /// 획 두께 보강 비트.
    weight: u32,
    /// GDI 글리프 여부.
    gdi: bool,
    /// 진짜 볼드 face(GDI) 여부 — ab_glyph 경로는 늘 false(faux 볼드는 그리기 때).
    bold: bool,
}

/// 래스터된 글리프 — 원점(펜 정수 x · 베이스라인 정수 y) 기준 오프셋 + 8비트 커버리지.
#[derive(Debug)]
pub struct GlyphBitmap {
    /// 폭·높이(px).
    pub w: u16,
    /// 폭·높이(px).
    pub h: u16,
    /// 원점 기준 좌상단 오프셋.
    pub ox: i16,
    /// 원점 기준 좌상단 오프셋.
    pub oy: i16,
    /// `w*h` 커버리지(0~255) · [`Self::rgb`]면 픽셀당 3바이트(R·G·B 서브픽셀 커버리지 · `w*h*3`).
    pub cov: Vec<u8>,
    /// 채널별(ClearType) 커버리지 여부.
    pub rgb: bool,
}

/// 캐시 상한 기본값(항목 수) — 넘으면 비우고 다시 채운다(글꼴 크기를 여러 번 바꿔도 메모리가 제자리).
pub const GLYPH_CACHE_MAX: usize = 8192;
/// 현재 상한(전역 · 호스트가 설정 `ui.glyph_cache`로 [`set_glyph_cache_max`] · nexa-sql docs/39 §3-6 T-90d).
static GLYPH_CACHE_LIMIT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(GLYPH_CACHE_MAX);

/// 글리프 비트맵 캐시 상한을 바꾼다(0은 1로). 이미 넘친 캐시는 **다음 삽입** 때 비워진다(폰트 인스턴스마다 캐시가 있어 즉시 순회하지 않는다).
pub fn set_glyph_cache_max(n: usize) {
    GLYPH_CACHE_LIMIT.store(n.max(1), std::sync::atomic::Ordering::Relaxed);
}

/// 현재 글리프 캐시 상한.
#[must_use]
pub fn glyph_cache_max() -> usize {
    GLYPH_CACHE_LIMIT.load(std::sync::atomic::Ordering::Relaxed)
}
/// 가로 서브픽셀 단계(1/3 px — 비례 글꼴의 자간 떨림을 막으면서 캐시 적중을 높인다).
const SUBPX: f32 = 3.0;

/// GDI 전진 폭 캐시 — (face, em px, 문자) → px.
type GdiAdvCache = HashMap<(u8, i32, char, bool), f32>;
/// 전진 폭 캐시 상한(항목 수 · 글꼴 인스턴스마다) — 넘으면 비우고 다시 채운다(글리프 캐시와 같은 정책 · 항목 ≈ 17 B라 꽉 차도
/// ≈ 0.5 MB · nexa-sql T-578 B7: 글꼴 크기 · 배율 · 굵게 조합이 늘어도 메모리가 제자리).
pub const ADV_CACHE_MAX: usize = 16_384;
/// (face, size 비트) → GDI face(패밀리 이름 후보들, em px) 또는 없음.
type GdiFaceCache = HashMap<(u8, u32), Option<(Arc<[String]>, i32)>>;

/// 로드된 폰트 — **프로세스 수명 자원**(로드 1회 · 앱 종료까지 사용).
///
/// 바이트는 `&'static`이다 — `<app>-plat`의 mmap(파일 백드 페이지 · 힙 0)이 정상 경로이고,
/// [`Font::from_bytes`]는 소유 바이트를 의도적으로 누수해 같은 표현으로 수렴한다(테스트·특수 경로용).
pub struct Font {
    /// ★ 폴백 체인(09-01 사용자 요청 "두부 예방") — [0] = 주 폰트, 이후 = 대체.
    /// 글자마다 글리프가 있는 첫 보을 쓴다(JetBrains Mono + 한글 = 시스템 본이 받는다).
    faces: Vec<FontRef<'static>>,
    /// face별 원본 바이트·컬렉션 인덱스(`name` 테이블 읽기용 · OS 래스터라이저 이름 후보).
    raw: Vec<(&'static [u8], u32)>,
    /// ★ 글리프 비트맵 캐시 — 외곽선 추출+래스터(글리프당 ≈1.4µs)를 **처음 한 번만**. 복제본끼리 공유(Arc).
    cache: Arc<Mutex<HashMap<GlyphKey, Arc<GlyphBitmap>>>>,
    /// 힌트용 크기 보정 캐시 — (face, size 비트) → 래스터 크기(x-높이가 정수 px가 되게).
    hint_size: Arc<Mutex<HashMap<(u8, u32), f32>>>,
    /// face별 패밀리 이름(OS 래스터라이저용 · [`Font::set_face_family`]) — 없으면 그 face는 ab_glyph 경로.
    families: Arc<Mutex<Vec<Option<String>>>>,
    /// GDI 전진 폭 캐시 — (face, em px, 문자) → px.
    gdi_adv: Arc<Mutex<GdiAdvCache>>,
    /// (face, size 비트) → GDI face(패밀리, em px) 또는 없음.
    gdi_ok: Arc<Mutex<GdiFaceCache>>,
    /// 폴백 face를 주 글꼴과 **같은 em 크기**로 그릴까([`Font::set_fallback_em_match`] · 기본 꺼짐 = 같은 전체 높이).
    em_match: bool,
}

impl Clone for Font {
    fn clone(&self) -> Self {
        Self {
            faces: self.faces.clone(),
            raw: self.raw.clone(),
            cache: Arc::clone(&self.cache),
            hint_size: Arc::clone(&self.hint_size),
            families: Arc::clone(&self.families),
            gdi_adv: Arc::clone(&self.gdi_adv),
            gdi_ok: Arc::clone(&self.gdi_ok),
            em_match: self.em_match,
        }
    }
}

impl core::fmt::Debug for Font {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Font").finish_non_exhaustive()
    }
}

/// 폰트 로드 실패(파싱 불가·인덱스 없음).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FontError;

/// 텍스트 스타일(faux 볼드·이탤릭).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct TextStyle {
    /// 굵게(faux — 이중 그리기).
    pub bold: bool,
    /// 기울임(faux — 전단).
    pub italic: bool,
}

impl TextStyle {
    /// 스타일 없음.
    pub const PLAIN: Self = Self {
        bold: false,
        italic: false,
    };
}

impl Font {
    /// `'static` 폰트 바이트에서 로드한다(mmap 정상 경로). `index`는 TTC 컬렉션 인덱스.
    ///
    /// # Errors
    /// 파싱 불가·인덱스 범위 밖이면 [`FontError`].
    pub fn from_static(data: &'static [u8], index: u32) -> Result<Self, FontError> {
        FontRef::try_from_slice_and_index(data, index)
            .map(|f| Self {
                faces: vec![f],
                raw: vec![(data, index)],
                cache: Arc::new(Mutex::new(HashMap::new())),
                hint_size: Arc::new(Mutex::new(HashMap::new())),
                families: Arc::new(Mutex::new(vec![None])),
                gdi_adv: Arc::new(Mutex::new(HashMap::new())),
                gdi_ok: Arc::new(Mutex::new(HashMap::new())),
                em_match: false,
            })
            .map_err(|_| FontError)
    }

    /// ★ 폴백 폰트 추가(09-01) — 주 폰트에 없는 글자만 이 보이 받는다.
    /// 기준선(ascent·줄 높이)은 주 폰트가 계속 정한다 — 줌 안 주 글꼴이 섮여도 행이 안 흔들린다.
    ///
    /// # Errors
    /// 파싱 불가·인덱스 범위 밖이면 [`FontError`].
    pub fn push_fallback(&mut self, data: &'static [u8], index: u32) -> Result<(), FontError> {
        let f = FontRef::try_from_slice_and_index(data, index).map_err(|_| FontError)?;
        self.faces.push(f);
        self.raw.push((data, index));
        if let Ok(mut fam) = self.families.lock() {
            fam.push(None);
        }
        self.clear_glyph_cache();
        Ok(())
    }

    /// 폴백 face의 크기 기준(125차 · nexa-dir3 Linux 실기 10-03 "터미널 한글이 작고 벌어진다"). 기본(꺼짐) = 종전: 모든 face를
    /// **같은 전체 높이**(어센트−디센트)로 그린다 — 높이/em 비가 큰 글꼴(한글·CJK ≈ 1.45)은 주 글꼴(고정폭 ≈ 1.2)보다 글자가
    /// 작아진다. 켜면 폴백 face를 주 글꼴과 **같은 em**으로 그린다(터미널·텍스트 엔진의 관례 — 전각 글자가 정확히 두 칸을 채운다).
    /// 기준선·줄 높이는 그대로 주 글꼴이 정한다(OS 래스터라이저 경로에도 같은 크기를 넘긴다).
    pub fn set_fallback_em_match(&mut self, on: bool) {
        if self.em_match != on {
            self.em_match = on;
            if let Ok(mut c) = self.hint_size.lock() {
                c.clear();
            }
            self.clear_glyph_cache();
        }
    }

    /// 지금 폴백 face를 같은 em으로 그리는가.
    #[must_use]
    pub fn fallback_em_match(&self) -> bool {
        self.em_match
    }

    /// face `face_i`를 그릴 크기(px): 주 글꼴이거나 em 맞춤이 꺼져 있으면 `size` 그대로 · 켜져 있으면
    /// `size × (그 face의 높이/em) ÷ (주 글꼴의 높이/em)`.
    fn face_size(&self, face_i: usize, size: f32) -> f32 {
        if !self.em_match || face_i == 0 {
            return size;
        }
        let ratio = |f: &FontRef<'static>| {
            f.units_per_em()
                .filter(|u| *u > 0.0)
                .map(|u| f.height_unscaled() / u)
                .filter(|r| *r > 0.0)
        };
        match (ratio(&self.faces[0]), ratio(&self.faces[face_i])) {
            (Some(main), Some(this)) => fallback_size_with(size, main, this),
            _ => size,
        }
    }

    /// face `i`의 패밀리 이름(OS 래스터라이저가 같은 글꼴을 열 수 있게 · `set_text_gdi`). 범위 밖이면 무시.
    pub fn set_face_family(&mut self, i: usize, family: &str) {
        if let Ok(mut fam) = self.families.lock() {
            if i < fam.len() {
                fam[i] = Some(family.to_string());
            }
        }
        if let Ok(mut c) = self.gdi_ok.lock() {
            c.clear();
        }
        self.clear_glyph_cache();
    }

    /// GDI 경로가 이 face에 적용되는가 → (패밀리, em px). (face, size) 단위로 캐시 — 글자마다 문자열을 만들지 않는다.
    fn gdi_face(&self, face_i: usize, size: f32) -> Option<(Arc<[String]>, i32)> {
        if !text_gdi() {
            return None;
        }
        let key = (face_i as u8, size.to_bits());
        if let Ok(c) = self.gdi_ok.lock() {
            if let Some(v) = c.get(&key) {
                return v.clone();
            }
        }
        let v = self.gdi_face_uncached(face_i, size);
        if let Ok(mut c) = self.gdi_ok.lock() {
            c.insert(key, v.clone());
        }
        v
    }

    /// `size`(ab_glyph 높이 스케일 = ascent−descent px)를 em 픽셀로 바꿔 OS face(Windows GDI · macOS CoreText)를 연다.
    #[cfg(any(windows, target_os = "macos"))]
    fn gdi_face_uncached(&self, face_i: usize, size: f32) -> Option<(Arc<[String]>, i32)> {
        let names = self.face_family_names(face_i);
        if names.is_empty() {
            return None;
        }
        let face = &self.faces[face_i];
        let upm = face.units_per_em()?;
        let h = face.height_unscaled();
        // 폴백 em 맞춤(125차)이 켜져 있으면 이 face의 크기는 주 글꼴과 같은 em이 되는 값.
        let size = self.face_size(face_i, size);
        let em = if h > 0.0 { size * upm / h } else { size };
        let em_px = em.round().max(1.0) as i32;
        #[cfg(windows)]
        let ok = crate::gdi::face_ok(&names, em_px);
        #[cfg(target_os = "macos")]
        let ok = crate::coretext::face_ok(&names, em_px);
        ok.then(|| (Arc::from(names), em_px))
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[allow(clippy::unused_self)]
    fn gdi_face_uncached(&self, _face_i: usize, _size: f32) -> Option<(Arc<[String]>, i32)> {
        None
    }

    /// face `i`의 패밀리 이름 후보 — [`Font::set_face_family`]로 준 이름을 앞에, 글꼴 `name` 테이블의 패밀리
    /// 이름(영문·현지어 전부)을 뒤에(중복 제거). 비어 있으면 OS 래스터라이저 경로를 쓰지 않는다.
    #[must_use]
    pub fn face_family_names(&self, i: usize) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        if let Ok(fam) = self.families.lock() {
            if let Some(Some(n)) = fam.get(i) {
                out.push(n.clone());
            }
        }
        if let Some((data, index)) = self.raw.get(i) {
            for n in crate::names::family_names(data, *index) {
                if !out.iter().any(|o| o == &n) {
                    out.push(n);
                }
            }
        }
        out
    }

    /// 문자 하나의 전진 폭(px) — GDI face면 정수 전진(캐시 · 굵게는 볼드 face 폭) · 아니면 ab_glyph(굵게 무시 = faux).
    fn advance_of(&self, face_i: usize, ch: char, size: f32, bold: bool) -> f32 {
        if let Some((names, em_px)) = self.gdi_face(face_i, size) {
            let key = (face_i as u8, em_px, ch, bold);
            if let Ok(c) = self.gdi_adv.lock() {
                if let Some(a) = c.get(&key) {
                    return *a;
                }
            }
            #[cfg(windows)]
            if let Some(g) = crate::gdi::glyph(&names, em_px, bold, ch) {
                if let Ok(mut c) = self.gdi_adv.lock() {
                    if c.len() >= ADV_CACHE_MAX {
                        c.clear();
                    }
                    c.insert(key, g.adv as f32);
                }
                return g.adv as f32;
            }
            // macOS CoreText: 소수 전진 폭(서브픽셀 위치 · 파인더와 같은 자간).
            #[cfg(target_os = "macos")]
            if let Some(a) = crate::coretext::advance(&names, em_px, bold, ch) {
                if let Ok(mut c) = self.gdi_adv.lock() {
                    if c.len() >= ADV_CACHE_MAX {
                        c.clear();
                    }
                    c.insert(key, a);
                }
                return a;
            }
            let _ = (names, bold);
        }
        let face = &self.faces[face_i];
        face.as_scaled(self.face_size(face_i, size))
            .h_advance(face.glyph_id(ch))
    }

    /// 글자가 있는 첫 보 — 없으면 주 폰트(.notdef 표시가 정직하다).
    /// ★ 다른 글꼴의 얼굴 전부를 폴백으로 잇는다(09-04 — 고정폭 글꼴에 주 글꼴 체인을 통째로).
    pub fn push_fallback_font(&mut self, other: &Font) {
        self.faces.extend(other.faces.iter().cloned());
        self.raw.extend(other.raw.iter().copied());
        let extra: Vec<Option<String>> =
            other.families.lock().map(|f| f.clone()).unwrap_or_default();
        if let Ok(mut fam) = self.families.lock() {
            fam.extend(extra);
            fam.resize(self.faces.len(), None);
        }
        if let Ok(mut c) = self.gdi_ok.lock() {
            c.clear();
        }
        self.clear_glyph_cache();
    }

    /// 글리프 캐시를 비운다(face 목록이 바뀔 때).
    pub fn clear_glyph_cache(&self) {
        if let Ok(mut c) = self.cache.lock() {
            c.clear();
        }
    }

    /// 캐시된 글리프 수(진단·테스트).
    #[must_use]
    pub fn glyph_cache_len(&self) -> usize {
        self.cache.lock().map(|c| c.len()).unwrap_or(0)
    }

    /// 전진 폭 캐시의 항목 수(진단·테스트 · 상한 = [`ADV_CACHE_MAX`]).
    #[must_use]
    pub fn adv_cache_len(&self) -> usize {
        self.gdi_adv.lock().map(|c| c.len()).unwrap_or(0)
    }

    /// 글리프 비트맵 캐시와 전진 폭 캐시를 **표 용량까지** 놓는다(호스트의 유휴 메모리 회수용 — 다음 그리기에서 보이는 글자만 다시
    /// 채운다 · 복제본끼리 공유하는 캐시라 한 번이면 된다). 놓은 양(바이트 어림)을 돌려준다.
    pub fn trim_caches(&self) -> u64 {
        let mut freed = self.glyph_cache_bytes();
        if let Ok(mut c) = self.cache.lock() {
            *c = HashMap::new();
        }
        if let Ok(mut c) = self.gdi_adv.lock() {
            let entry = std::mem::size_of::<((u8, i32, char, bool), f32)>() + 1;
            freed += (c.capacity() * entry) as u64;
            *c = GdiAdvCache::new();
        }
        freed
    }

    /// 글자가 있는 face의 **인덱스**(캐시 키용).
    fn face_index_for(&self, ch: char) -> usize {
        self.faces
            .iter()
            .position(|f| f.glyph_id(ch).0 != 0)
            .unwrap_or(0)
    }

    /// 힌트 크기 보정: 이 face·크기에서 `x`의 높이(x-높이)가 정수 px가 되도록 래스터 크기를 살짝(±수%) 조정한다
    /// (FreeType light의 세로 격자 맞춤 근사). `x`가 없거나 너무 작으면 그대로.
    fn hint_size_for(&self, face_i: usize, size: f32) -> f32 {
        let key = (face_i as u8, size.to_bits());
        if let Ok(c) = self.hint_size.lock() {
            if let Some(v) = c.get(&key) {
                return *v;
            }
        }
        let face = &self.faces[face_i];
        let gid = face.glyph_id('x');
        // 소수 px 크기(10pt = 13.33px)는 먼저 정수로(가로 획이 반 픽셀에 걸치는 흐림의 주원인 · 09-16) — 전진 폭은 원래 크기.
        let base = size.round().max(1.0);
        let adjusted = if gid.0 == 0 {
            base
        } else {
            let scaled = face.as_scaled(base);
            match scaled.outline_glyph(gid.with_scale(base)) {
                Some(o) => {
                    let b = o.px_bounds();
                    let xh = b.max.y - b.min.y;
                    if xh < 4.0 {
                        base
                    } else {
                        let target = xh.round().max(1.0);
                        (base * target / xh).clamp(base * 0.9, base * 1.1)
                    }
                }
                None => base,
            }
        };
        if let Ok(mut c) = self.hint_size.lock() {
            c.insert(key, adjusted);
        }
        adjusted
    }

    /// 글리프 비트맵 — 캐시 적중이면 그대로, 아니면 래스터해 넣는다. 외곽선이 없는 글자(공백)는 `None`.
    fn glyph_bitmap(
        &self,
        face_i: usize,
        ch: char,
        size: f32,
        sub: u8,
        bold: bool,
    ) -> Option<Arc<GlyphBitmap>> {
        let face = &self.faces[face_i];
        let gid = face.glyph_id(ch);
        let gamma_bits = TEXT_GAMMA.load(std::sync::atomic::Ordering::Relaxed);
        let hint = text_hint();
        let weight_bits = TEXT_WEIGHT.load(std::sync::atomic::Ordering::Relaxed);
        let gdi = self.gdi_face(face_i, size);
        let key = GlyphKey {
            face: face_i as u8,
            gid: gid.0,
            size: size.to_bits(),
            sub,
            gamma: gamma_bits,
            hint,
            weight: weight_bits,
            gdi: gdi.is_some(),
            bold: bold && gdi.is_some(),
        };
        if let Ok(c) = self.cache.lock() {
            if let Some(bm) = c.get(&key) {
                return Some(Arc::clone(bm));
            }
        }
        // ★ GDI 경로: ClearType 채널별 커버리지를 그대로(감마·오토힌트·굵기 보강 없음 — GDI가 이미 했다).
        #[cfg(windows)]
        if let Some((names, em_px)) = gdi {
            let g = crate::gdi::glyph(&names, em_px, bold, ch)?;
            if g.w == 0 || g.h == 0 {
                return None;
            }
            let bm = Arc::new(GlyphBitmap {
                w: g.w,
                h: g.h,
                ox: g.ox,
                oy: g.oy,
                cov: g.cov,
                rgb: true,
            });
            if let Ok(mut c) = self.cache.lock() {
                if c.len() >= glyph_cache_max() {
                    c.clear();
                }
                c.insert(key, Arc::clone(&bm));
            }
            return Some(bm);
        }
        // ★ CoreText 경로(macOS · T-100): 회색 커버리지 + 서브픽셀 위치 그대로(스무딩·감마는 CoreText가 했다).
        #[cfg(target_os = "macos")]
        if let Some((names, em_px)) = gdi {
            let g = crate::coretext::glyph(&names, em_px, bold, ch, sub)?;
            if g.w == 0 || g.h == 0 {
                return None;
            }
            let bm = Arc::new(GlyphBitmap {
                w: g.w,
                h: g.h,
                ox: g.ox,
                oy: g.oy,
                cov: g.cov,
                rgb: false,
            });
            if let Ok(mut c) = self.cache.lock() {
                if c.len() >= glyph_cache_max() {
                    c.clear();
                }
                c.insert(key, Arc::clone(&bm));
            }
            return Some(bm);
        }
        self.raster_outline(key, face_i, gid, size, sub, hint, gamma_bits, weight_bits)
    }

    /// ★ 글리프 **id**로 래스터(셰이핑 경로 · T-11): OS 래스터라이저(GDI·CoreText)는 글자 단위라 쓰지 않고 ab_glyph 외곽선만 —
    /// 캐시 키는 `gdi=false`라 글자 경로와 섞이지 않는다.
    fn glyph_bitmap_gid(
        &self,
        face_i: usize,
        gid: u16,
        size: f32,
        sub: u8,
    ) -> Option<Arc<GlyphBitmap>> {
        let gamma_bits = TEXT_GAMMA.load(std::sync::atomic::Ordering::Relaxed);
        let hint = text_hint();
        let weight_bits = TEXT_WEIGHT.load(std::sync::atomic::Ordering::Relaxed);
        let key = GlyphKey {
            face: face_i as u8,
            gid,
            size: size.to_bits(),
            sub,
            gamma: gamma_bits,
            hint,
            weight: weight_bits,
            gdi: false,
            bold: false,
        };
        if let Ok(c) = self.cache.lock() {
            if let Some(bm) = c.get(&key) {
                return Some(Arc::clone(bm));
            }
        }
        self.raster_outline(
            key,
            face_i,
            ab_glyph::GlyphId(gid),
            size,
            sub,
            hint,
            gamma_bits,
            weight_bits,
        )
    }

    /// ab_glyph 외곽선 래스터 + 캐시 삽입(글자 경로·글리프 id 경로 공용).
    #[allow(clippy::too_many_arguments)]
    fn raster_outline(
        &self,
        key: GlyphKey,
        face_i: usize,
        gid: ab_glyph::GlyphId,
        size: f32,
        sub: u8,
        hint: bool,
        gamma_bits: u32,
        weight_bits: u32,
    ) -> Option<Arc<GlyphBitmap>> {
        let face = &self.faces[face_i];
        // 힌트: x-높이가 정수 px가 되는 크기로 래스터(자간·전진 폭은 원래 크기 그대로 — 배치 불변).
        let fsize = self.face_size(face_i, size);
        let rsize = if hint {
            self.hint_size_for(face_i, fsize)
        } else {
            fsize
        };
        let scaled = face.as_scaled(rsize);
        let glyph =
            gid.with_scale_and_position(rsize, ab_glyph::point(f32::from(sub) / SUBPX, 0.0));
        let outlined = scaled.outline_glyph(glyph)?;
        let b = outlined.px_bounds();
        let (w, h) = (
            (b.max.x - b.min.x).ceil().max(0.0) as usize + 1,
            (b.max.y - b.min.y).ceil().max(0.0) as usize + 1,
        );
        let mut cov = vec![0u8; w * h];
        let gamma = f32::from_bits(gamma_bits);
        let inv = if (gamma - 1.0).abs() < 1e-3 {
            None
        } else {
            Some(1.0 / gamma)
        };
        outlined.draw(|gx, gy, c| {
            let (gx, gy) = (gx as usize, gy as usize);
            if gx < w && gy < h {
                let c = c.clamp(0.0, 1.0);
                let c = match inv {
                    Some(e) => c.powf(e),
                    None => c,
                };
                cov[gy * w + gx] = (c * 255.0 + 0.5) as u8;
            }
        });
        if hint {
            snap_stems(&mut cov, w, h);
        }
        embolden(&mut cov, w, h, f32::from_bits(weight_bits));
        let bm = Arc::new(GlyphBitmap {
            w: w as u16,
            h: h as u16,
            ox: b.min.x.floor() as i16,
            oy: b.min.y.floor() as i16,
            cov,
            rgb: false,
        });
        if let Ok(mut c) = self.cache.lock() {
            if c.len() >= glyph_cache_max() {
                c.clear();
            }
            c.insert(key, Arc::clone(&bm));
        }
        Some(bm)
    }

    /// ★ 비트맵 글리프(CBDT·sbix의 PNG) 한 개를 `size`에 맞춰 축소·확대해 그린다(nexa-clip T-18f 이식 · 192차).
    ///
    /// 윤곽이 없는 글리프에서만 불린다. 비트맵도 없으면(공백 등) 아무것도 하지 않는다 — 종전 동작 그대로.
    /// 배치: 스트라이크 ppem → 요청 ppem 비율 `k`로, 왼쪽 = 펜 + `origin.x·k`,
    /// 아래 = 베이스라인 − `origin.y·k`(글꼴 좌표는 y가 위로 — ttf-parser가 CBDT·sbix 모두 "아래 변"으로 맞춰 준다).
    /// 전진 폭은 호출 측이 hmtx로 옮긴다(측정과 동일). 폴백 face는 [`Self::face_size`]의 크기로(em 맞춤 설정 존중).
    #[allow(clippy::too_many_arguments)]
    fn draw_bitmap_glyph(
        &self,
        surface: &mut Surface<'_>,
        face_i: usize,
        ch: char,
        pen: f32,
        baseline: i32,
        size: f32,
        clip: (i32, i32, i32, i32),
    ) {
        let face = &self.faces[face_i];
        let gid = face.glyph_id(ch);
        if gid.0 == 0 {
            return;
        }
        // ab_glyph의 `size`는 (ascent − descent) 높이다 → em당 픽셀로 환산해 스트라이크를 고른다.
        let fsize = self.face_size(face_i, size);
        let height = face.height_unscaled();
        let Some(upem) = face.units_per_em() else {
            return;
        };
        if height <= 0.0 || fsize <= 0.0 {
            return;
        }
        let ppem = fsize * upem / height;
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let want = ppem.ceil().clamp(1.0, f32::from(u16::MAX)) as u16;
        // 표 조회만(디코드 없음) — 비트맵 표가 없는 본은 여기서 바로 끝난다(캐시도 건드리지 않는다).
        let Some(raw) = face.glyph_raster_image2(gid, want) else {
            return;
        };
        if raw.pixels_per_em == 0 {
            return;
        }
        let (data, index) = self.raw[face_i];
        let key = (data.as_ptr() as usize, index);
        let Some(img) = crate::bitmap_glyph::cached(key, gid.0, &raw) else {
            return;
        };
        let k = ppem / f32::from(raw.pixels_per_em);
        #[allow(clippy::cast_precision_loss)]
        let (dw, dh) = (img.w as f32 * k, img.h as f32 * k);
        let left = pen + raw.origin.x * k;
        #[allow(clippy::cast_precision_loss)]
        let bottom = baseline as f32 - raw.origin.y * k;
        #[allow(clippy::cast_possible_truncation)]
        surface.blend_image_scaled(
            left.round() as i32,
            (bottom - dh).round() as i32,
            dw.round().max(1.0) as i32,
            dh.round().max(1.0) as i32,
            &img,
            clip,
        );
    }

    /// 테스트용: 글리프의 **세로 획 가시성** — 열마다 "커버리지 ≥ 0.375(rgb는 최대 채널)인 행 수"를 재서 가장 높은 열의
    /// 행 비율(0~1). ClearType은 서브픽셀에 걸친 줄기를 채널 하나에 반쯤 담을 수 있어 문턱을 중간 아래로 둔다.
    /// 세로 획이 있는 글자(ㅏ·l·|)가 흐리면(반 픽셀에 걸쳐 두 열로 번짐) 이 값이 낮다(09-16 GGO 회색 `닫` = 0).
    #[must_use]
    pub fn glyph_stem_visibility(&self, ch: char, size: f32, bold: bool) -> f32 {
        let face_i = self.face_index_for(ch);
        let Some(bm) = self.glyph_bitmap(face_i, ch, size, 0, bold) else {
            return 0.0;
        };
        let (w, h) = (bm.w as usize, bm.h as usize);
        if w == 0 || h == 0 {
            return 0.0;
        }
        let at = |r: usize, c: usize| -> u8 {
            let i = r * w + c;
            if bm.rgb {
                bm.cov[i * 3].max(bm.cov[i * 3 + 1]).max(bm.cov[i * 3 + 2])
            } else {
                bm.cov[i]
            }
        };
        let best = (0..w)
            .map(|c| (0..h).filter(|&r| at(r, c) >= 96).count())
            .max()
            .unwrap_or(0);
        best as f32 / h as f32
    }

    /// 테스트용: 글리프가 **서브픽셀(ClearType) 색 프린지**를 갖는가 — 채널 차가 32를 넘는 픽셀이 하나라도 있으면.
    /// 회색으로 떨어진 환경(헤드리스 러너 · ClearType 끔)에서는 `false`.
    #[must_use]
    pub fn glyph_is_subpixel(&self, ch: char, size: f32) -> bool {
        let face_i = self.face_index_for(ch);
        let Some(bm) = self.glyph_bitmap(face_i, ch, size, 0, false) else {
            return false;
        };
        bm.rgb
            && bm.cov.chunks_exact(3).any(|p| {
                let (mx, mn) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
                mx - mn > 32
            })
    }

    /// 글리프 **잉크의 세로 범위**(기준선 기준 px · `(위, 아래)` · 위쪽이 음수) — 폴백 얼굴까지 찾는다. 외곽선이 없으면 `None`.
    /// 아이콘 글꼴 글리프(Segoe MDL2 등)를 칸의 정중앙에 놓을 때 쓴다 — 본문 글꼴의 줄 높이로 가운데를 잡으면 1~2 px 어긋난다(118차).
    #[must_use]
    pub fn ink_v(&self, ch: char, size: f32) -> Option<(f32, f32)> {
        let i = self.face_index_for(ch);
        let g = self.faces[i]
            .glyph_id(ch)
            .with_scale_and_position(size, ab_glyph::point(0.0, 0.0));
        self.faces[i].outline_glyph(g).map(|og| {
            let b = og.px_bounds();
            (b.min.y, b.max.y)
        })
    }

    /// 테스트용: 글리프 커버리지 합(잉크 양 · rgb면 채널 평균).
    #[must_use]
    pub fn glyph_ink(&self, ch: char, size: f32, bold: bool) -> f32 {
        let face_i = self.face_index_for(ch);
        let Some(bm) = self.glyph_bitmap(face_i, ch, size, 0, bold) else {
            return 0.0;
        };
        let sum: f32 = bm.cov.iter().map(|&v| f32::from(v) / 255.0).sum();
        if bm.rgb {
            sum / 3.0
        } else {
            sum
        }
    }

    /// 진단·테스트용: 글리프 비트맵을 ASCII 아트로(행마다 `#`(≥192) `+`(≥96) `.`(>0) 공백) — 첫 줄은
    /// `w×h ox,oy adv` 메타. 외곽선이 없으면 `"(none)"`. 자동 캡처 대신 래스터 결과를 곧바로 검사한다.
    #[must_use]
    pub fn glyph_ascii(&self, ch: char, size: f32) -> String {
        let face_i = self.face_index_for(ch);
        let adv = self.advance_of(face_i, ch, size, false);
        let Some(bm) = self.glyph_bitmap(face_i, ch, size, 0, false) else {
            return "(none)".to_string();
        };
        let mut out = format!("{}x{} {},{} adv {adv}\n", bm.w, bm.h, bm.ox, bm.oy);
        for r in 0..bm.h as usize {
            for c in 0..bm.w as usize {
                let i = r * bm.w as usize + c;
                let v = if bm.rgb {
                    bm.cov[i * 3].max(bm.cov[i * 3 + 1]).max(bm.cov[i * 3 + 2])
                } else {
                    bm.cov[i]
                };
                out.push(match v {
                    0 => ' ',
                    1..=95 => '.',
                    96..=191 => '+',
                    _ => '#',
                });
            }
            out.push('\n');
        }
        out
    }

    /// 소유 바이트에서 로드 — **의도적 누수**로 `'static`화(폰트는 프로세스 수명 자원).
    ///
    /// # Errors
    /// 파싱 불가·인덱스 범위 밖이면 [`FontError`].
    pub fn from_bytes(data: Vec<u8>, index: u32) -> Result<Self, FontError> {
        Self::from_static(Box::leak(data.into_boxed_slice()), index)
    }

    /// 글꼴 파일 매핑들(폴백 체인 전체 · 같은 버퍼를 나눠 쓰는 face는 한 번만) — 호스트가 실제 상주 페이지를 재는 데 쓴다
    /// (nexa-dir3 10-06: 매핑 크기 ≠ 메모리 점유 · 파일 매핑은 건드린 페이지만 상주하고 Private에는 들지 않는다).
    #[must_use]
    pub fn data_slices(&self) -> Vec<&'static [u8]> {
        let mut out: Vec<&'static [u8]> = Vec::new();
        for (data, _) in &self.raw {
            if !out.iter().any(|d| d.as_ptr() == data.as_ptr()) {
                out.push(data);
            }
        }
        out
    }

    /// 글꼴 파일 원본 바이트 합(폴백 체인 전체 · 같은 버퍼를 나눠 쓰는 face는 한 번만) — 호스트의 메모리 계측용(nexa-dir3 10-04).
    #[must_use]
    pub fn data_bytes(&self) -> u64 {
        self.data_slices().iter().map(|d| d.len() as u64).sum()
    }

    /// 글리프 비트맵 캐시가 쥔 바이트(커버리지 버퍼 + 항목 머리 어림) — 호스트의 메모리 계측용. 복제본끼리 캐시를 공유하므로
    /// 같은 글꼴의 복제본마다 더하면 중복된다.
    #[must_use]
    pub fn glyph_cache_bytes(&self) -> u64 {
        self.cache.lock().map_or(0, |c| {
            c.values()
                .map(|g| g.cov.len() as u64 + std::mem::size_of::<GlyphBitmap>() as u64 + 32)
                .sum()
        })
    }

    /// 이 폰트가 문자의 글리프를 갖고 있는가(폴백 체인 판단 근거).
    #[must_use]
    pub fn covers(&self, ch: char) -> bool {
        self.faces.iter().any(|f| f.glyph_id(ch).0 != 0)
    }

    /// **em 크기 → 이 글꼴의 nexa-gfx 크기(px)**: nexa-gfx/ab_glyph의 `size`는 어센트−디센트 **전체 높이**이고 GDI `lfHeight`(음수)·CSS `font-size`는
    /// **em**이다. 같은 숫자를 주면 nexa-gfx 쪽이 약 25 % 작게 보인다(맑은 고딕 높이/em ≈ 1.33 · nexa-dir3 사용자 10-03 "글이 작게 보임").
    /// 설정값을 em(dir2 DIP)으로 받는 앱은 이 변환으로 그린다. 메트릭을 못 읽으면 그대로.
    #[must_use]
    pub fn em_to_px(&self, em: f32) -> f32 {
        let face = &self.faces[0];
        match face.units_per_em() {
            Some(upm) => em_to_px_with(em, face.height_unscaled(), upm),
            None => em,
        }
    }

    /// `size`(px)에서의 줄 높이.
    #[must_use]
    pub fn line_height(&self, size: f32) -> f32 {
        let s = self.faces[0].as_scaled(size);
        s.ascent() - s.descent() + s.line_gap()
    }

    /// 텍스트 폭(px) — 그리지 않고 잰다(라벨 실측 정렬 — [docs/12 §B]). 탭은 이 문자열의 시작을 줄 시작(원점)으로 본다.
    #[must_use]
    pub fn measure(&self, text: &str, size: f32) -> f32 {
        self.measure_from(text, size, 0.0)
    }

    /// 텍스트 폭(px) — 텍스트가 **줄 시작(탭 원점)에서 `start_rel`px 떨어진 곳**에서 시작할 때. 탭 정지점은 원점 기준이라
    /// 같은 문자열도 시작 위치에 따라 폭이 다르다. 반환값은 `text`만의 폭(시작 위치 제외) · 누적 순서는 [`Self::measure`]와
    /// 같다(호출자가 런을 이어 붙여도 접두사 폭과 비트 동일 — nexa-ctl `text_prefix_widths` 계약).
    #[must_use]
    pub fn measure_from(&self, text: &str, size: f32, start_rel: f32) -> f32 {
        self.measure_from_styled(text, size, start_rel, false)
    }

    /// [`Self::measure_from`]의 스타일 변형 — `bold`면 GDI face는 볼드 face 전진 폭(그리기와 일치) · ab_glyph는 같다.
    #[must_use]
    pub fn measure_from_styled(&self, text: &str, size: f32, start_rel: f32, bold: bool) -> f32 {
        let mut local = 0f32;
        let codes = invisible_codes();
        for c in text.chars() {
            local += if c == '\t' {
                let rel = (start_rel + local).ceil();
                rel + self.tab_advance(size, rel) - (start_rel + local)
            } else if codes && is_invisible_code(c) {
                self.invisible_code_advance(c, size, bold)
            } else {
                Self::control_advance(c)
                    .unwrap_or_else(|| self.advance_of(self.face_index_for(c), c, size, bold))
            };
        }
        local
    }

    /// 탭 한 개의 전진 폭 — `rel` = 줄 시작(탭 원점)부터 펜까지의 거리(px · 정수로 올림한 값). 정지점 방식이면 다음 정지점까지
    /// (탭 폭 = 공백 폭 × `tab_cols` · 정지점 위면 한 칸 전체) · 절대 방식이면 늘 탭 폭.
    #[must_use]
    pub fn tab_advance(&self, size: f32, rel: f32) -> f32 {
        let tabw = self.advance_of(self.face_index_for(' '), ' ', size, false) * tab_cols() as f32;
        if !tab_stops() || tabw <= 0.0 {
            return tabw;
        }
        let n = (rel / tabw + 1e-4).floor();
        ((n + 1.0) * tabw - rel).max(0.0)
    }

    /// ★ 제어 문자 표시 규칙(09-03 실기 — 탭이 두부(□)로 그려졌다): 탭은 [`Self::tab_advance`](글리프는 그리지 않음) ·
    /// 그 외 제어(CR 등) = 폭 0. 측정과 그리기가 같은 규칙을 쓰므로 캐럿 좌표도 일관된다.
    fn control_advance(c: char) -> Option<f32> {
        c.is_control().then_some(0.0)
    }

    /// ★ 코드로 그리는 글자 하나의 전진 폭 = 코드 글(`<0xa0>`)의 글자 폭 합(0부터 차례로 접는다 — 측정과 그리기가 이 값 하나를 쓴다).
    fn invisible_code_advance(&self, c: char, size: f32, bold: bool) -> f32 {
        let mut buf = [0u8; 12];
        let mut w = 0f32;
        for l in invisible_code_label(c, &mut buf).chars() {
            w += self.advance_of(self.face_index_for(l), l, size, bold);
        }
        w
    }

    /// `size`에서의 어센트(베이스라인 위 높이, px) — 상단 기준 배치를 베이스라인으로 변환.
    #[must_use]
    pub fn ascent(&self, size: f32) -> f32 {
        self.faces[0].as_scaled(size).ascent()
    }

    /// 이 폰트에 `c`의 글리프가 있는가(.notdef = 없음) — 슬롯 폴백 판단용(08-10).
    #[must_use]
    pub fn has_glyph(&self, c: char) -> bool {
        self.covers(c)
    }

    /// `size`에서 숫자 '0'의 **실측 외곽 높이**(px) — 광학 크기 보정용(08-10).
    /// 같은 px라도 폰트마다 숫자가 차지하는 높이가 달라(Consolas ≫ 맑은 고딕)
    /// 나란히 그리면 커 보인다. 외곽선이 없으면 경험 근사(0.7em).
    #[must_use]
    pub fn digit_height(&self, size: f32) -> f32 {
        let g = self.faces[0]
            .glyph_id('0')
            .with_scale_and_position(size, ab_glyph::point(0.0, 0.0));
        self.faces[0]
            .outline_glyph(g)
            .map_or(size * 0.7, |og| og.px_bounds().height())
    }

    /// `size`에서의 텍스트 상자 높이(어센트+디센트, px) — 세로 중앙 정렬 실측용.
    /// `line_height`와 달리 줄 간격(line gap)을 빼서 한 줄 배치에 쓴다.
    #[must_use]
    pub fn text_box_height(&self, size: f32) -> f32 {
        let s = self.faces[0].as_scaled(size);
        s.ascent() - s.descent()
    }

    /// [`Font::draw_text`]의 클립 변형 — `clip = (x0, y0, x1, y1)` 밖 픽셀은 찍지 않는다
    /// (행 배경 안에서만 그리는 `text_opaque` 모델의 기초).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_text_clipped(
        &self,
        surface: &mut Surface<'_>,
        x: f32,
        y: f32,
        size: f32,
        color: Color,
        text: &str,
        clip: (i32, i32, i32, i32),
    ) -> f32 {
        self.draw_styled(surface, x, y, size, color, text, clip, TextStyle::PLAIN, x)
    }

    /// [`Font::draw_text_clipped`]의 **스타일 변형** — 실제 볼드/이탤릭 폰트 파일 없이
    /// **faux 볼드**(x축 2회 그리기)·**faux 이탤릭**(베이스라인 위 거리 비례 전단)로 근사한다.
    /// 진짜 글꼴 패밀리·굵기 face는 폰트 열거(M3-3 확장)에서. 지금은 시스템 폰트 1벌 위 근사.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_styled(
        &self,
        surface: &mut Surface<'_>,
        x: f32,
        y: f32,
        size: f32,
        color: Color,
        text: &str,
        clip: (i32, i32, i32, i32),
        style: TextStyle,
        tab_origin: f32,
    ) -> f32 {
        let slant = if style.italic { 0.22 } else { 0.0 };
        let mut pen = x;
        // 베이스라인은 정수로 스냅(캐시 비트맵은 y 서브픽셀을 갖지 않는다 — 한 줄 안에서 일관).
        let base_y = y.round() as i32;
        let codes = invisible_codes();
        for ch in text.chars() {
            // ★ 보이지 않는 글자 = 코드 글을 흐린 색으로 그리고 그 폭만큼 옮긴다(글자는 여전히 하나 · 측정과 같은 폭).
            if codes && is_invisible_code(ch) {
                let mut buf = [0u8; 12];
                let label = invisible_code_label(ch, &mut buf);
                let plain = TextStyle {
                    bold: style.bold,
                    italic: false,
                };
                let dim = invisible_code_color(color);
                self.draw_styled(surface, pen, y, size, dim, label, clip, plain, pen);
                pen += self.invisible_code_advance(ch, size, style.bold);
                continue;
            }
            // ★ 탭 = 원점(`tab_origin` · 줄 시작 x) 기준 다음 정지점까지 폭만 옮긴다(글리프 없음 · 측정과 같은 올림 규칙).
            if ch == '\t' {
                let rel = (pen - tab_origin).ceil();
                pen = tab_origin + rel + self.tab_advance(size, rel);
                continue;
            }
            // ★ 제어 문자 = 폭만 옮기고 글리프 없음(탭 두부 차단 · 09-03).
            if let Some(adv) = Self::control_advance(ch) {
                pen += adv;
                continue;
            }
            let face_i = self.face_index_for(ch);
            let gdi = self.gdi_face(face_i, size).is_some();
            // 굵게: GDI face는 진짜 볼드 face · ab_glyph는 faux(x축 2회).
            let bold_pass = if style.bold && !gdi { 2 } else { 1 };
            // 정수 스냅이면(또는 GDI 글리프 — 정수 전진) 펜을 반올림하고 서브픽셀 0 · 아니면 1/3px 배치.
            let (pen_i, sub) = if text_snap() || (gdi && cfg!(windows)) {
                (pen.round(), 0u8)
            } else {
                let pi = pen.floor();
                (
                    pi,
                    ((pen - pi) * SUBPX).floor().clamp(0.0, SUBPX - 1.0) as u8,
                )
            };
            if let Some(bm) = self.glyph_bitmap(face_i, ch, size, sub, style.bold) {
                let gx0 = pen_i as i32 + i32::from(bm.ox);
                if gx0 >= clip.2 {
                    break;
                }
                let gy0 = base_y + i32::from(bm.oy);
                for dx in 0..bold_pass {
                    surface.blend_mask(gx0 + dx, gy0, &bm, color, clip, slant, base_y);
                }
            } else {
                // ★ 윤곽이 없는 글리프 = 비트맵 컬러 이모지 후보(nexa-clip T-18f · 192차). 볼드·이탤릭은 적용하지 않는다.
                self.draw_bitmap_glyph(surface, face_i, ch, pen_i, base_y, size, clip);
            }
            pen += self.advance_of(face_i, ch, size, style.bold);
        }
        pen - x
    }

    /// `(x, y)`를 **베이스라인 왼쪽 끝**으로 텍스트를 그린다. 그린 폭(px)을 돌려준다.
    ///
    /// 커버리지를 배경과 블렌드(안티에일리어싱). 표면 밖은 [`Surface`]가 클립한다.
    pub fn draw_text(
        &self,
        surface: &mut Surface<'_>,
        x: f32,
        y: f32,
        size: f32,
        color: Color,
        text: &str,
    ) -> f32 {
        let clip = (0, 0, surface.width() as i32, surface.height() as i32);
        self.draw_styled(surface, x, y, size, color, text, clip, TextStyle::PLAIN, x)
    }

    /// ★ T-11 셰이핑(스파이크): 텍스트를 face(폴백 체인) 단위 런으로 나눠 rustybuzz로 배치한다. 반환 `None` = 셰이핑 안 함
    /// (꺼짐 · feature 없음 · 탭/제어 문자 포함 · face 파싱 실패) → 호출자는 종전 글자 단위 경로로. 위치 단위 = px(요청 크기).
    #[must_use]
    pub fn shape(&self, text: &str, size: f32) -> Option<Vec<ShapedGlyph>> {
        #[cfg(not(feature = "shaping"))]
        {
            let _ = (text, size);
            None
        }
        #[cfg(feature = "shaping")]
        {
            if !text_shaping()
                || text.is_empty()
                || text.chars().any(char::is_control)
                || has_invisible_code(text)
            {
                return None;
            }
            let mut out = Vec::with_capacity(text.len());
            // 런 = 같은 face의 연속 글자(공백은 앞 런을 따른다 — 폴백 런 분할 규칙과 같음).
            let mut run_start = 0usize;
            let mut run_face: Option<usize> = None;
            let flush =
                |start: usize, end: usize, face_i: usize, out: &mut Vec<ShapedGlyph>| -> bool {
                    if start >= end {
                        return true;
                    }
                    let (data, index) = self.raw[face_i];
                    let Some(face) = shaper_face(data, index) else {
                        return false;
                    };
                    let scaled = self.faces[face_i].as_scaled(self.face_size(face_i, size));
                    let sf = scaled.scale_factor();
                    let mut buf = rustybuzz::UnicodeBuffer::new();
                    buf.push_str(&text[start..end]);
                    buf.guess_segment_properties();
                    let gb = rustybuzz::shape(&face, &[], buf);
                    // ★ 정수 스냅(`text_snap` · 기본 켬)이면 **전진 폭·오프셋을 글리프마다 정수로**(GDI의 정수 전진 폭과 같은 규칙) —
                    //   소수 전진 폭을 펜에 누적한 뒤 글리프마다 반올림하면 자간이 7·8·7·8px로 흔들렸다(nexa-sql 166차 V1
                    //   "데이터베이스" 자간 불균일). 측정(`measure_shaped`)도 같은 값을 더하므로 그리기와 일치한다.
                    let snap = text_snap();
                    let q = |v: f32| if snap { v.round() } else { v };
                    for (info, pos) in gb.glyph_infos().iter().zip(gb.glyph_positions()) {
                        out.push(ShapedGlyph {
                            face: face_i as u8,
                            gid: info.glyph_id as u16,
                            x_advance: q(pos.x_advance as f32 * sf.horizontal),
                            x_offset: q(pos.x_offset as f32 * sf.horizontal),
                            y_offset: pos.y_offset as f32 * sf.vertical,
                            cluster: info.cluster + start as u32,
                        });
                    }
                    true
                };
            for (i, ch) in text.char_indices() {
                let f = if ch == ' ' {
                    run_face.unwrap_or_else(|| self.face_index_for(ch))
                } else {
                    self.face_index_for(ch)
                };
                if run_face != Some(f) {
                    if let Some(rf) = run_face {
                        if !flush(run_start, i, rf, &mut out) {
                            return None;
                        }
                    }
                    run_start = i;
                    run_face = Some(f);
                }
            }
            if let Some(rf) = run_face {
                if !flush(run_start, text.len(), rf, &mut out) {
                    return None;
                }
            }
            Some(out)
        }
    }

    /// 셰이핑된 런을 `(x, y)` = 베이스라인 왼쪽 끝에 그린다(ab_glyph 외곽선 · 글리프 id 래스터 · faux 볼드/이탤릭은 글자 경로와 같음).
    /// 반환 = 그린 폭(px).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_shaped(
        &self,
        surface: &mut Surface<'_>,
        x: f32,
        y: f32,
        size: f32,
        color: Color,
        glyphs: &[ShapedGlyph],
        clip: (i32, i32, i32, i32),
        style: TextStyle,
    ) -> f32 {
        let slant = if style.italic { 0.22 } else { 0.0 };
        let base_y = y.round() as i32;
        let bold_pass = if style.bold { 2 } else { 1 };
        let mut pen = x;
        for g in glyphs {
            let gx = pen + g.x_offset;
            let (pen_i, sub) = if text_snap() {
                (gx.round(), 0u8)
            } else {
                let pi = gx.floor();
                (
                    pi,
                    ((gx - pi) * SUBPX).floor().clamp(0.0, SUBPX - 1.0) as u8,
                )
            };
            if let Some(bm) = self.glyph_bitmap_gid(usize::from(g.face), g.gid, size, sub) {
                let gx0 = pen_i as i32 + i32::from(bm.ox);
                if gx0 >= clip.2 {
                    break;
                }
                let gy0 = base_y - g.y_offset.round() as i32 + i32::from(bm.oy);
                for dx in 0..bold_pass {
                    surface.blend_mask(gx0 + dx, gy0, &bm, color, clip, slant, base_y);
                }
            }
            pen += g.x_advance;
        }
        pen - x
    }
}

/// 폴백 face 크기의 순수 계산(시험용): 주 글꼴 크기 `size`(전체 높이 px)와 같은 em이 되는 폴백 크기 —
/// `size ÷ 주 글꼴(높이/em) × 폴백(높이/em)`.
#[must_use]
pub fn fallback_size_with(size: f32, main_ratio: f32, face_ratio: f32) -> f32 {
    if main_ratio > 0.0 && face_ratio > 0.0 {
        size * face_ratio / main_ratio
    } else {
        size
    }
}

/// `em_to_px`의 순수 계산(시험용): `em × 높이/upm` · 높이 0 = 그대로.
#[must_use]
pub fn em_to_px_with(em: f32, height_unscaled: f32, upm: f32) -> f32 {
    if height_unscaled > 0.0 && upm > 0.0 {
        em * height_unscaled / upm
    } else {
        em
    }
}

#[cfg(test)]
mod hint_tests {
    use super::*;

    /// em → px: 맑은 고딕(upm 2048 · 높이 2732) 12 em = 16 px · 메트릭 없음 = 그대로.
    /// 폴백 em 맞춤: 주 글꼴 1.2 · 한글 1.448 → 같은 em이 되도록 1.207배 · 비가 같으면 그대로 · 0 = 그대로.
    #[test]
    fn fallback_size_matches_main_em() {
        let s = fallback_size_with(17.6, 1.2, 1.448);
        assert!((s - 21.237).abs() < 0.01, "{s}");
        // 그 크기에서 폴백의 em = 주 글꼴의 em(17.6 / 1.2 = 14.67).
        assert!((s / 1.448 - 17.6 / 1.2).abs() < 0.001);
        assert_eq!(fallback_size_with(16.0, 1.3, 1.3), 16.0);
        assert_eq!(fallback_size_with(16.0, 0.0, 1.3), 16.0);
        assert_eq!(fallback_size_with(16.0, 1.3, 0.0), 16.0);
    }

    #[test]
    fn em_to_px_ratio() {
        assert!((em_to_px_with(12.0, 2732.0, 2048.0) - 16.007_8).abs() < 0.01);
        assert_eq!(em_to_px_with(12.0, 0.0, 2048.0), 12.0);
        assert_eq!(em_to_px_with(9.0, 1000.0, 1000.0), 9.0);
    }

    /// T-90d(nexa-sql docs/39 §3-6): 글리프 캐시 상한 세터 — 기본 8192 · 0은 1로 · 삽입 경로가 `glyph_cache_max()`를 본다.
    #[test]
    fn glyph_cache_max_setter() {
        assert_eq!(glyph_cache_max(), GLYPH_CACHE_MAX);
        set_glyph_cache_max(16);
        assert_eq!(glyph_cache_max(), 16);
        set_glyph_cache_max(0);
        assert_eq!(glyph_cache_max(), 1);
        set_glyph_cache_max(GLYPH_CACHE_MAX);
    }

    #[test]
    fn snap_stems_merges_vertical_stem_but_keeps_diagonal() {
        // 3행 × 4열: 세로 줄기가 [0.5, 0.5]로 두 열에 번짐 → 한 열로.
        let w = 4;
        let mut cov = vec![0u8; 12];
        for r in 0..3 {
            cov[r * w + 1] = 128;
            cov[r * w + 2] = 127;
        }
        snap_stems(&mut cov, w, 3);
        for r in 0..3 {
            let row = &cov[r * w..(r + 1) * w];
            let on: Vec<usize> = (0..w).filter(|&c| row[c] > 0).collect();
            assert_eq!(on.len(), 1, "row {r}: {row:?}");
            assert!(row[on[0]] >= 250);
        }
        // 대각선(행마다 중심이 1px씩 이동)은 그대로.
        let mut diag = vec![0u8; 16];
        for r in 0..4 {
            diag[r * 4 + r] = 128;
            if r + 1 < 4 {
                diag[r * 4 + r + 1] = 127;
            }
        }
        let before = diag.clone();
        snap_stems(&mut diag, 4, 4);
        assert_eq!(diag, before);
    }
}

/// ★ 비트맵 컬러 이모지(nexa-clip T-18f 이식 · 192차) — Linux의 DejaVu + Noto Color Emoji가 있을 때만 돈다(없으면 건너뜀).
#[cfg(test)]
mod shaping_tests {
    use super::*;

    /// 전역 스위치(`TEXT_SHAPING`)를 켜고 끄는 시험들은 직렬로(병렬 실행에서 서로의 상태를 본다).
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// 시험 글꼴 = 이 기기에 있는 것(Windows 맑은 고딕 · Linux DejaVu) · 없으면 건너뜀.
    fn load() -> Option<Font> {
        for p in [
            "C:/Windows/Fonts/malgun.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
        ] {
            if let Ok(d) = std::fs::read(p) {
                if let Ok(f) = Font::from_bytes(d, 0) {
                    return Some(f);
                }
            }
        }
        None
    }

    /// 꺼짐·feature 없음 = `None`(호출자는 종전 경로) · 제어 문자 포함 = `None`.
    #[test]
    fn shape_is_none_when_off_or_control() {
        let _serial = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Some(f) = load() else { return };
        set_text_shaping(false);
        assert!(f.shape("abc", 14.0).is_none());
        set_text_shaping(true);
        assert!(f.shape("a\tb", 14.0).is_none());
        assert!(f.shape("", 14.0).is_none());
        set_text_shaping(false);
    }

    /// feature 켬: 라틴 "AV"는 글리프 2개 · 폭은 글자 단위 측정과 커닝만큼만 다르다(±2px) · cluster는 바이트 오프셋 단조.
    #[cfg(feature = "shaping")]
    #[test]
    fn shape_latin_matches_measure_within_kerning() {
        let _serial = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Some(f) = load() else { return };
        set_text_shaping(true);
        let g = f.shape("AV Wa", 16.0).expect("shaped");
        set_text_shaping(false);
        assert_eq!(g.len(), 5, "{g:?}");
        let plain = f.measure("AV Wa", 16.0);
        let shaped = measure_shaped(&g);
        assert!(
            (plain - shaped).abs() <= 2.5,
            "plain {plain} shaped {shaped}"
        );
        assert!(g.windows(2).all(|w| w[0].cluster <= w[1].cluster), "{g:?}");
        assert_eq!(g[0].cluster, 0);
        // 정수 스냅이면 전진 폭·오프셋이 전부 정수(자간 흔들림 방지).
        let prev = text_snap();
        set_text_snap(true);
        set_text_shaping(true);
        let gs = f.shape("데이터베이스 AV", 16.0).expect("snap");
        set_text_shaping(false);
        set_text_snap(prev);
        assert!(
            gs.iter()
                .all(|g| g.x_advance.fract() == 0.0 && g.x_offset.fract() == 0.0),
            "{gs:?}"
        );
    }

    /// feature 켬: 한글 완성형은 글자 수 = 글리프 수 · 조합형(초성+중성+종성 3개)은 글꼴이 조합하면 글리프가 줄어든다(≤ 3) ·
    /// 두 표기의 폭 차는 한 글자 폭 안(조합 미지원 글꼴도 통과).
    #[cfg(feature = "shaping")]
    #[test]
    fn shape_hangul_syllable_and_jamo() {
        let _serial = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let Some(f) = load() else { return };
        if !f.covers('한') {
            return;
        }
        set_text_shaping(true);
        let nfc = f.shape("한글", 16.0).expect("nfc");
        let nfd = f.shape("\u{1112}\u{1161}\u{11AB}", 16.0).expect("nfd");
        set_text_shaping(false);
        assert_eq!(nfc.len(), 2, "{nfc:?}");
        assert!(nfd.len() <= 3, "{nfd:?}");
        let one = f.measure("한", 16.0);
        assert!(
            measure_shaped(&nfd) <= one * 1.5 + 1.0,
            "{}",
            measure_shaped(&nfd)
        );
        // 그리기: 셰이핑 경로가 픽셀을 찍는다(비어 있지 않음).
        let mut buf = vec![0u32; 64 * 24];
        let mut sf = Surface::new(&mut buf, 64, 24);
        sf.fill(Color::from_rgb(255, 255, 255));
        let w = f.draw_shaped(
            &mut sf,
            2.0,
            18.0,
            16.0,
            Color::from_rgb(0, 0, 0),
            &nfc,
            (0, 0, 64, 24),
            TextStyle::PLAIN,
        );
        assert!(w > 0.0);
        assert!(
            buf.iter().any(|p| *p != buf[0]),
            "셰이핑 그리기가 아무것도 찍지 않음"
        );
    }
}

#[cfg(test)]
mod bitmap_glyph_tests {
    use super::*;

    const DEJAVU: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";
    const NOTO_EMOJI: &str = "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf";

    /// 윤곽 본(DejaVu) + 선택적 이모지 폴백. 파일이 없는 기기(다른 OS·최소 CI)는 `None` → 테스트 건너뜀.
    fn load(with_emoji: bool) -> Option<Font> {
        let mut font = Font::from_bytes(std::fs::read(DEJAVU).ok()?, 0).ok()?;
        if with_emoji {
            let data: &'static [u8] = Box::leak(std::fs::read(NOTO_EMOJI).ok()?.into_boxed_slice());
            font.push_fallback(data, 0).ok()?;
        }
        Some(font)
    }

    /// CBDT(PNG) 이모지가 **색으로** 그려지고, 폴백 판정·전진 폭이 일관된다.
    #[test]
    fn bitmap_emoji_draws_in_colour() {
        let (Some(plain), Some(font)) = (load(false), load(true)) else {
            eprintln!("건너뜀: DejaVu Sans 또는 Noto Color Emoji 없음");
            return;
        };
        let party = '\u{1F389}';
        assert!(!plain.covers(party), "윤곽 본만으로는 🎉가 없어야 한다");
        assert!(font.covers(party));
        assert!(font.has_glyph(party));
        assert!(!font.covers('\u{FFFFE}'));

        let size = 32.0;
        let ascii = "Hi ok";
        assert!((plain.measure(ascii, size) - font.measure(ascii, size)).abs() < f32::EPSILON);

        let (w, h) = (96usize, 64usize);
        let mut buf = vec![0u32; w * h];
        let mut surface = Surface::new(&mut buf, w, h);
        surface.fill(Color::from_rgb(255, 255, 255));
        let adv = font.draw_text_clipped(
            &mut surface,
            8.0,
            44.0,
            size,
            Color::from_rgb(0, 0, 0),
            "\u{1F389}",
            (0, 0, 96, 64),
        );
        assert!((adv - font.measure("\u{1F389}", size)).abs() < 0.01);
        assert!(adv > size * 0.5 && adv < size * 2.0, "전진 폭 {adv}");

        let (mut inked, mut coloured) = (0usize, 0usize);
        let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0usize, 0usize);
        let mut distinct = std::collections::HashSet::new();
        for (i, &px) in buf.iter().enumerate() {
            let (r, g, b) = ((px >> 16) & 0xff, (px >> 8) & 0xff, px & 0xff);
            if (r, g, b) == (255, 255, 255) {
                continue;
            }
            inked += 1;
            distinct.insert(px & 0x00ff_ffff);
            let (x, y) = (i % w, i / w);
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
            if r.max(g).max(b) - r.min(g).min(b) > 60 {
                coloured += 1;
            }
        }
        eprintln!(
            "🎉 @{size}px: 전진 {adv:.2} · 칠해진 픽셀 {inked} · 유채색 {coloured} · 서로 다른 색 {} · 경계 x {x0}..={x1} y {y0}..={y1}",
            distinct.len()
        );
        assert!(inked > 200, "칠해진 픽셀 {inked}");
        assert!(coloured > 100, "유채색 픽셀 {coloured}");
        assert!(distinct.len() > 16, "색 종류 {}", distinct.len());
        #[allow(clippy::cast_precision_loss)]
        {
            assert!(x0 >= 6 && (x1 as f32) <= 8.0 + adv + 2.0, "x {x0}..={x1}");
            assert!((y0 as f32) > 44.0 - size * 1.2 && (y1 as f32) < 44.0 + size * 0.5);
            assert!((y1 - y0) as f32 > size * 0.6, "높이 {}", y1 - y0);
        }

        let mut buf2 = vec![0u32; w * h];
        let mut s2 = Surface::new(&mut buf2, w, h);
        s2.fill(Color::from_rgb(255, 255, 255));
        font.draw_text(
            &mut s2,
            8.0,
            44.0,
            size,
            Color::from_rgb(0, 0, 0),
            "\u{1F389}",
        );
        assert!(
            buf == buf2,
            "draw_text와 draw_text_clipped 결과가 달라선 안 된다"
        );
    }

    /// 클립 밖에는 비트맵 글리프도 찍지 않는다(볼드·이탤릭 플래그는 무시).
    #[test]
    fn bitmap_emoji_respects_clip() {
        let Some(font) = load(true) else {
            return;
        };
        let (w, h) = (96usize, 64usize);
        let mut buf = vec![0u32; w * h];
        let mut surface = Surface::new(&mut buf, w, h);
        surface.fill(Color::from_rgb(255, 255, 255));
        font.draw_styled(
            &mut surface,
            8.0,
            44.0,
            32.0,
            Color::from_rgb(0, 0, 0),
            "\u{1F389}",
            (0, 0, 24, 30),
            TextStyle {
                bold: true,
                italic: true,
            },
            8.0,
        );
        let mut inside = 0usize;
        for (i, &px) in buf.iter().enumerate() {
            if px & 0x00ff_ffff == 0x00ff_ffff {
                continue;
            }
            let (x, y) = (i % w, i / w);
            assert!(x < 24 && y < 30, "클립 밖 픽셀 ({x},{y})");
            inside += 1;
        }
        assert!(inside > 0, "클립 안에는 그려져야 한다");
    }

    /// 윤곽 글꼴만 있을 때는 비트맵 경로가 아무것도 바꾸지 않는다(공백·.notdef 포함 · 3-OS 어디서나 돈다).
    #[test]
    fn outline_only_font_is_unchanged() {
        let Some(font) = load(false) else {
            return;
        };
        let (w, h) = (64usize, 32usize);
        let mut buf = vec![0u32; w * h];
        let mut surface = Surface::new(&mut buf, w, h);
        surface.fill(Color::from_rgb(255, 255, 255));
        let adv = font.draw_text(
            &mut surface,
            4.0,
            24.0,
            16.0,
            Color::from_rgb(0, 0, 0),
            "a b\u{1F389}",
        );
        assert!(adv > 0.0);
    }
}

#[cfg(test)]
mod invisible_code_tests {
    use super::*;

    fn load() -> Option<Font> {
        for p in [
            "C:/Windows/Fonts/malgun.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
        ] {
            if let Ok(d) = std::fs::read(p) {
                if let Ok(f) = Font::from_bytes(d, 0) {
                    return Some(f);
                }
            }
        }
        None
    }

    /// 코드 글 = `<0x` + 소문자 16진(앞 0 없음) + `>` — Sublime Text와 같은 꼴.
    #[test]
    fn label_is_lowercase_hex_without_padding() {
        let mut b = [0u8; 12];
        assert_eq!(invisible_code_label('\u{a0}', &mut b), "<0xa0>");
        assert_eq!(invisible_code_label('\u{200b}', &mut b), "<0x200b>");
        assert_eq!(invisible_code_label('\u{0}', &mut b), "<0x0>");
        assert_eq!(invisible_code_label('\u{feff}', &mut b), "<0xfeff>");
        assert_eq!(invisible_code_label('\u{10ffff}', &mut b), "<0x10ffff>");
    }

    /// 대상 = 줄바꿈 없는 공백 · 폭 없는 글자 · 제어 문자 · 다른 폭의 공백 / 아님 = 보통 공백 · 탭 · 줄바꿈 · 보이는 글자.
    #[test]
    fn which_chars_are_codes() {
        for c in [
            '\u{a0}', '\u{ad}', '\u{200b}', '\u{200d}', '\u{2028}', '\u{3000}', '\u{feff}',
            '\u{1}', '\u{7f}', '\u{85}',
        ] {
            assert!(is_invisible_code(c), "{:x}", c as u32);
        }
        for c in [
            ' ', '\t', '\n', '\r', 'a', '가', '\u{a1}', '-', '\u{2010}', '\u{3001}',
        ] {
            assert!(!is_invisible_code(c), "{:x}", c as u32);
        }
    }

    /// 켜면 그 글자의 폭 = 코드 글의 폭(글자는 하나) · 끄면 종전 폭 · 접두 폭을 글자 하나씩 이어 재도 통째로 잰 값과 같다 ·
    /// 스위치는 그리는 스레드의 것이라 되돌리면 흔적이 없다.
    #[test]
    fn width_follows_the_switch_and_composes() {
        let Some(f) = load() else { return };
        let off = f.measure("a\u{a0}b", 14.0);
        let prev = set_invisible_codes(true);
        assert!(!prev);
        let on = f.measure("a\u{a0}b", 14.0);
        let want = f.measure("a", 14.0) + f.measure("<0xa0>", 14.0) + f.measure("b", 14.0);
        assert!((on - want).abs() < 0.01, "{on} vs {want}");
        assert!(on > off + 1.0, "{on} vs {off}");
        let mut acc = 0f32;
        let mut buf = [0u8; 4];
        for c in "a\u{a0}b".chars() {
            acc += f.measure_from_styled(c.encode_utf8(&mut buf), 14.0, acc, false);
        }
        assert_eq!(acc.to_bits(), on.to_bits());
        assert!(has_invisible_code("x\u{200b}"));
        assert!(set_invisible_codes(false));
        assert!(!has_invisible_code("x\u{200b}"));
        assert_eq!(f.measure("a\u{a0}b", 14.0).to_bits(), off.to_bits());
    }

    /// 그리기 = 코드 글만큼 펜이 간다(측정과 같은 폭) · 켰을 때만 그 자리에 화소가 찍힌다.
    #[test]
    fn draw_advances_by_the_label_and_paints_it() {
        let Some(f) = load() else { return };
        let (w, h) = (200usize, 30usize);
        let ink = |codes: bool| {
            let mut px = vec![0xFFFF_FFFFu32; w * h];
            let prev = set_invisible_codes(codes);
            let adv = {
                let mut s = Surface::new(&mut px, w, h);
                f.draw_text_clipped(
                    &mut s,
                    2.0,
                    20.0,
                    14.0,
                    Color(0),
                    "\u{a0}",
                    (0, 0, w as i32, h as i32),
                )
            };
            let want = f.measure("\u{a0}", 14.0);
            set_invisible_codes(prev);
            assert!((adv - want).abs() < 0.01, "{adv} vs {want}");
            px.iter().filter(|p| **p != 0xFFFF_FFFF).count()
        };
        assert_eq!(ink(false), 0);
        assert!(ink(true) > 20);
    }
}
