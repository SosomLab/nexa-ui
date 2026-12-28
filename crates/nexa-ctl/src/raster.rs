//! CPU 래스터 백엔드 — [`DrawCtx`]를 `nexa-gfx` 위에 구현(ADR-0001 B안의 실체).
//!
//! 원본(nexa-dir2)의 백엔드는 GDI/DirectWrite였다 — **같은 어휘를 우리 래스터라이저로 다시
//! 구현**하는 것이 이식의 핵심이다(위젯 코드는 백엔드를 모른다). AA 도형은 픽셀별
//! **부호 거리(SDF) 커버리지**로 그린다 — 1비트 리전 클립을 쓰지 않는다([docs/12 §B] `behind`
//! 함정의 근본 해소: 우리는 배경 위 진짜 블렌드가 된다).

use crate::draw::{DrawCtx, FontSlot};
use crate::geom::Rect;
use crate::theme::{Color, FontPrefs, SlotFont};
use nexa_gfx::{Font, Surface, TextStyle};

/// [`Surface`] + [`Font`] 위의 [`DrawCtx`] 구현체.
/// 슬롯별 글꼴 **페이스** 묶음 — 없는 슬롯은 [`FontSet::base`]로 폴백한다.
///
/// 크기·굵기는 [`FontPrefs`]가, **얼굴은 여기가** 정한다. 고정폭 슬롯([`FontSet::mono`])은
/// 숫자 폭이 변해 화면이 떨리는 것을 막는 자리다(사용자 요청 08-09).
#[allow(missing_debug_implementations)]
pub struct FontSet<'f> {
    /// 기본 얼굴(항상 있어야 한다 — 나머지의 폴백).
    pub base: &'f Font,
    /// 사용자 목록.
    pub peerlist: Option<&'f Font>,
    /// 대화 본문.
    pub message: Option<&'f Font>,
    /// 상태바.
    pub status: Option<&'f Font>,
    /// 고정폭(시각·수치 표시).
    pub mono: Option<&'f Font>,
}

impl<'f> FontSet<'f> {
    /// 기본 얼굴 하나로 만든다(전 슬롯 동일).
    #[must_use]
    pub fn single(base: &'f Font) -> Self {
        Self {
            base,
            peerlist: None,
            message: None,
            status: None,
            mono: None,
        }
    }

    /// 슬롯의 얼굴(없으면 기본).
    #[must_use]
    pub fn face(&self, slot: FontSlot) -> &'f Font {
        match slot {
            FontSlot::Base | FontSlot::Menu | FontSlot::Dialog => Some(self.base), // 메뉴·대화상자 얼굴은 RasterCtx 확장(`with_area_fonts`)
            FontSlot::PeerList => self.peerlist,
            FontSlot::Message => self.message,
            FontSlot::Status => self.status,
            FontSlot::Mono => self.mono,
        }
        .unwrap_or(self.base)
    }
}

#[allow(missing_debug_implementations)]
pub struct RasterCtx<'s, 'b, 'f> {
    surface: &'s mut Surface<'b>,
    fonts: FontSet<'f>,
    /// 현재 슬롯의 얼굴(select_font가 갱신).
    font: &'f Font,
    /// 영역별 글꼴 설정(사용자 설정).
    prefs: FontPrefs,
    /// 메뉴 · 대화상자 얼굴/크기 확장(232차 · [`Self::with_area_fonts`] · [`Self::with_area_prefs`]) — `FontSet`/`FontPrefs`는 소비자가
    /// 리터럴로 만들어 필드를 늘릴 수 없어 따로 둔다. `None` = Base와 같다.
    area_faces: [Option<&'f Font>; 2],
    area_prefs: [Option<SlotFont>; 2],
    /// 현재 선택된 슬롯 글꼴(select_font로 전환).
    cur: SlotFont,
    /// 배율(고DPI — FR-U-6). 크기에 곱한다. 좌표는 이미 물리 px(호출자 몫).
    scale: f32,
    /// 광학 크기 보정(고정폭 전용 · 08-10) — 같은 px에서 숫자가 차지하는 높이를
    /// 기본 얼굴과 일치시키는 배수(Consolas는 숫자가 커서 <1.0). 다른 슬롯은 1.0.
    mono_mult: f32,
    /// 탭 원점(화면 x) — [`DrawCtx::set_tab_origin`].
    tab_origin: Option<i32>,
    /// 이번 프레임의 캐럿 표시 위상(08-13 — 깜빡임). 호스트가 시각·포커스로 주입.
    caret_on: bool,
    /// 이번 페인트에서 **누군가 `caret_on()`을 물었다**(= 깜빡이는 캐럿을 그리는 컨트롤이 있다 · 포커스된 TextBox 등).
    /// 호스트가 캐럿 틱 재페인트를 **이 창에만** 걸 때 쓴다(nexa-beep 10-10: 틱마다 목록 창 전체 재도색 = 유휴 CPU 2%).
    caret_asked: std::cell::Cell<bool>,
    /// 클립 스택(UIC-310 · 10-03 nexa-dir3 T-31) — `push_clip`은 꼭대기와 **교차**해 쌓고, 모든 그리기는
    /// 꼭대기 사각형 밖을 건드리지 않는다. 비어 있으면 종전과 같다(표면 전체).
    clips: Vec<Rect>,
}

impl<'s, 'b, 'f> RasterCtx<'s, 'b, 'f> {
    /// 표면과 폰트로 컨텍스트를 만든다(기본 슬롯 = Base).
    ///
    /// ★ **`scale`은 선택이 아니라 필수다**(08-27 macOS 회귀 정정).
    ///
    /// 예전에는 기본값 1.0으로 만들고 `with_scale()`로 얹는 구조였는데,
    /// 그 한 줄을 빠뜨리면 **레이아웃만 2배가 되고 글자는 1배로 남는다** —
    /// Retina에서 *"빈 줄만 큼직하고 글씨는 깨알"* 이 된다. Windows(배율 1.0)에서는
    /// 우연히 맞아 보여서 **한쪽 OS에서만 조용히 틀리는** 종류의 버그였다.
    /// 인자로 만들면 잊을 수가 없다.
    pub fn new(surface: &'s mut Surface<'b>, font: &'f Font, scale: f32) -> Self {
        Self::with_font_set(surface, FontSet::single(font), scale)
    }

    /// 슬롯별 얼굴을 가진 컨텍스트(기본 슬롯 = Base).
    pub fn with_font_set(surface: &'s mut Surface<'b>, fonts: FontSet<'f>, scale: f32) -> Self {
        let prefs = FontPrefs::default();
        let font = fonts.base;
        Self {
            surface,
            fonts,
            font,
            prefs,
            cur: prefs.base,
            scale: scale.max(0.5),
            mono_mult: 1.0,
            area_faces: [None, None],
            area_prefs: [None, None],
            tab_origin: None,
            caret_on: true,
            caret_asked: std::cell::Cell::new(false),
            clips: Vec::new(),
        }
    }

    /// 지금 유효한 클립(스택 꼭대기 · 없으면 None = 표면 전체).
    #[must_use]
    pub fn clip_top(&self) -> Option<Rect> {
        self.clips.last().copied()
    }

    /// 클립 스택 깊이(시험 · 짝 맞춤 점검).
    #[must_use]
    pub fn clip_depth(&self) -> usize {
        self.clips.len()
    }

    /// `rect`를 현재 클립으로 자른 사각형(클립이 없으면 그대로 · 교차가 없으면 빈 사각형).
    fn clipped(&self, rect: Rect) -> Rect {
        match self.clips.last() {
            Some(c) => rect.intersection(c),
            None => rect,
        }
    }

    /// 이번 프레임의 캐럿 표시 위상 지정(깜빡임 — 호스트가 시각·포커스로 계산).
    #[must_use]
    pub fn with_caret_on(mut self, on: bool) -> Self {
        self.caret_on = on;
        self
    }

    /// 이번 페인트 동안 `caret_on()`이 한 번이라도 불렸는가 — 깜빡임 틱 재페인트가 필요한 창인지의 근거
    /// (안 불렸으면 캐럿을 그리는 컨트롤이 없다 = 위상이 바뀌어도 화면 불변).
    #[must_use]
    pub fn caret_asked(&self) -> bool {
        self.caret_asked.get()
    }

    /// 사용자 글꼴 설정 지정.
    #[must_use]
    pub fn with_fonts(mut self, prefs: FontPrefs) -> Self {
        self.prefs = prefs;
        self.cur = prefs.base;
        self
    }

    /// 메뉴 · 대화상자 **얼굴**(232차 · nexa-dir3 영역별 글꼴): `None` = Base 얼굴. [`FontSlot::Menu`] · [`FontSlot::Dialog`]가 쓴다.
    #[must_use]
    pub fn with_area_fonts(mut self, menu: Option<&'f Font>, dialog: Option<&'f Font>) -> Self {
        self.area_faces = [menu, dialog];
        self
    }

    /// 메뉴 · 대화상자 **크기/장식**(232차): `None` = Base 설정과 같다.
    #[must_use]
    pub fn with_area_prefs(mut self, menu: Option<SlotFont>, dialog: Option<SlotFont>) -> Self {
        self.area_prefs = [menu, dialog];
        self
    }

    /// 그리는 중간에 글꼴 설정 교체(한 창 안에서 본문과 푸터의 크기가 다를 때 · nexa-sql 로그 창 09-16).
    /// 현재 선택은 새 설정의 Base로 돌아간다.
    pub fn set_fonts(&mut self, prefs: FontPrefs) {
        self.prefs = prefs;
        self.cur = prefs.base;
        self.font = self.fonts.face(FontSlot::Base);
    }

    /// 지금 배율(호스트가 위젯과 같은 값을 쓰는지 확인할 때).
    #[must_use]
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// 현재 슬롯의 물리 픽셀 크기.
    fn px_size(&self) -> f32 {
        self.cur.size * self.scale
    }

    fn cur_style(&self) -> TextStyle {
        TextStyle {
            bold: self.cur.bold,
            italic: self.cur.italic,
        }
    }

    fn clip_of(rect: Rect) -> (i32, i32, i32, i32) {
        (rect.x, rect.y, rect.right(), rect.bottom())
    }

    /// rect 영역을 픽셀별 SDF 커버리지로 채운다.
    fn coverage_fill(&mut self, rect: Rect, color: Color, dist: impl Fn(f32, f32) -> f32) {
        self.coverage_fill_alpha(rect, color, 1.0, dist);
    }

    /// [`Self::coverage_fill`]의 불투명도 변형 — 커버리지에 `alpha`를 곱한다(반투명 테두리).
    fn coverage_fill_alpha(
        &mut self,
        rect: Rect,
        color: Color,
        alpha: f32,
        dist: impl Fn(f32, f32) -> f32,
    ) {
        let a = alpha.clamp(0.0, 1.0);
        for py in rect.y..rect.bottom() {
            for px in rect.x..rect.right() {
                // 픽셀 중심 기준 거리 → 커버리지(0.5px 폭 안티에일리어싱).
                let d = dist(px as f32 + 0.5, py as f32 + 0.5);
                let cov = (0.5 - d).clamp(0.0, 1.0) * a;
                if cov > 0.0 {
                    self.surface.blend_px(px, py, color, cov);
                }
            }
        }
    }
}

/// 커버리지 채움(픽셀 중심 SDF · 0.5px 안티에일리어싱 · `alpha` 곱) — `rect` 안만 순회.
fn cov_fill(
    s: &mut Surface<'_>,
    rect: Rect,
    color: Color,
    alpha: f32,
    dist: &dyn Fn(f32, f32) -> f32,
) {
    for py in rect.y..rect.bottom() {
        for px in rect.x..rect.right() {
            let d = dist(px as f32 + 0.5, py as f32 + 0.5);
            let cov = (0.5 - d).clamp(0.0, 1.0) * alpha;
            if cov > 0.0 {
                s.blend_px(px, py, color, cov);
            }
        }
    }
}

/// 단색 띠 — 불투명이면 메모리 채움 · 반투명이면 픽셀 블렌드(`cov_fill`의 커버리지 1과 같은 식).
fn solid_band(s: &mut Surface<'_>, rect: Rect, color: Color, alpha: f32) {
    if rect.w <= 0 || rect.h <= 0 {
        return;
    }
    // ★ 반투명도 행 단위 경로(nexa-gfx `fill_rect_alpha` — 전경 1회 분해·행 인덱스)로 — 픽셀마다
    //   `blend_px`(경계 검사·클램프·채널 클로저)를 부르던 것이 **잠긴 설정 카드 한 장(≈240k px)에 10ms**
    //   (nexa-beep PERF-8 · 10-20 mac 실측 · 프레임 29ms의 1/3). 불투명은 `fill_rect` 그대로.
    s.fill_rect_alpha(rect.x, rect.y, rect.w as u32, rect.h as u32, color, alpha);
}

/// 유효 모서리 반경(정수 · 사각형 절반을 넘지 않게).
fn round_r(rect: Rect, radius: i32) -> i32 {
    radius.min(rect.w / 2).min(rect.h / 2).max(0)
}

/// 사각형의 SDF 클로저(중심 좌표계).
fn round_sdf(rect: Rect, r: i32) -> impl Fn(f32, f32) -> f32 + Copy {
    let (cx, cy) = (
        rect.x as f32 + rect.w as f32 / 2.0,
        rect.y as f32 + rect.h as f32 / 2.0,
    );
    let (hw, hh) = (rect.w as f32 / 2.0, rect.h as f32 / 2.0);
    let r = (r as f32).min(hw).min(hh).max(0.0);
    move |x: f32, y: f32| round_rect_sdf(x, y, cx, cy, hw, hh, r)
}

/// ★ 라운드 채움 — 안쪽은 단색 띠 · SDF는 네 모서리 r×r만(09-16 계측: 편집기 배경 전면 SDF가 프레임의 80% = 5ms).
///   직선 변은 픽셀 경계에 정확히 놓여 커버리지가 안 1 · 밖 0이므로 전면 SDF 결과와 픽셀 단위로 같다(테스트).
///   `clip`(클립 스택 꼭대기)이 있으면 띠·모서리 순회 영역을 그 안으로 자른다 — 모양(SDF)은 원래 `rect` 기준 그대로.
fn rr_fill(
    s: &mut Surface<'_>,
    rect: Rect,
    radius: i32,
    color: Color,
    alpha: f32,
    clip: Option<Rect>,
) {
    if rect.is_empty() {
        return;
    }
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.0 {
        return;
    }
    let cut = |r: Rect| clip.map_or(r, |c| r.intersection(&c));
    let r = round_r(rect, radius);
    let (x, y, w, h) = (rect.x, rect.y, rect.w, rect.h);
    if r <= 0 {
        solid_band(s, cut(rect), color, a);
        return;
    }
    // 가운데 가로 띠(전폭) + 위/아래 띠의 가운데(모서리 제외) — 겹침 없음(반투명도 한 번만).
    solid_band(s, cut(Rect::new(x, y + r, w, h - 2 * r)), color, a);
    solid_band(s, cut(Rect::new(x + r, y, w - 2 * r, r)), color, a);
    solid_band(s, cut(Rect::new(x + r, y + h - r, w - 2 * r, r)), color, a);
    let sdf = round_sdf(rect, r);
    for c in [
        Rect::new(x, y, r, r),
        Rect::new(x + w - r, y, r, r),
        Rect::new(x, y + h - r, r, r),
        Rect::new(x + w - r, y + h - r, r, r),
    ] {
        cov_fill(s, cut(c), color, a, &sdf);
    }
}

/// ★ 라운드 외곽선 — 커버리지는 경계에서 `half_w + 0.5`px 안에만 있으므로 가장자리 띠 4개만 순회한다(안쪽 가운데는 건너뜀).
///   `clip`은 [`rr_fill`]과 같은 뜻(순회 영역만 자른다).
#[allow(clippy::too_many_arguments)]
fn rr_stroke(
    s: &mut Surface<'_>,
    rect: Rect,
    radius: i32,
    color: Color,
    width: f32,
    alpha: f32,
    clip: Option<Rect>,
) {
    if rect.is_empty() {
        return;
    }
    let cut = |r: Rect| clip.map_or(r, |c| r.intersection(&c));
    let r = round_r(rect, radius);
    let half_w = width / 2.0;
    let pad = half_w.ceil() as i32 + 1;
    let area = Rect::new(
        rect.x - pad,
        rect.y - pad,
        rect.w + pad * 2,
        rect.h + pad * 2,
    );
    let band = pad * 2 + r.max(1);
    let sdf = round_sdf(rect, r);
    let stroke = move |x: f32, y: f32| sdf(x, y).abs() - half_w;
    let (x, y, w, h) = (area.x, area.y, area.w, area.h);
    if band * 2 >= w || band * 2 >= h {
        cov_fill(s, cut(area), color, alpha, &stroke);
        return;
    }
    for b in [
        Rect::new(x, y, w, band),
        Rect::new(x, y + h - band, w, band),
        Rect::new(x, y + band, band, h - 2 * band),
        Rect::new(x + w - band, y + band, band, h - 2 * band),
    ] {
        cov_fill(s, cut(b), color, alpha, &stroke);
    }
}

/// 라운드 사각형 SDF — 중심 좌표계, 반코너 반경 `r`.
fn round_rect_sdf(x: f32, y: f32, cx: f32, cy: f32, hw: f32, hh: f32, r: f32) -> f32 {
    let qx = (x - cx).abs() - (hw - r);
    let qy = (y - cy).abs() - (hh - r);
    let ax = qx.max(0.0);
    let ay = qy.max(0.0);
    (ax * ax + ay * ay).sqrt() + qx.max(qy).min(0.0) - r
}

/// 텍스트를 (폴백 필요 여부, 연속 구간)으로 나눈다 — 글리프 폴백용(08-10).
/// 공백은 앞 구간에 붙인다(구간 난립 방지 — 공백 폭 차이는 미세해 무시).
fn split_runs(text: &str, has: impl Fn(char) -> bool) -> Vec<(bool, String)> {
    let mut out: Vec<(bool, String)> = Vec::new();
    for c in text.chars() {
        if c == ' ' {
            if let Some((_, run)) = out.last_mut() {
                run.push(c);
                continue;
            }
        }
        let fb = !has(c);
        match out.last_mut() {
            Some((lf, run)) if *lf == fb => run.push(c),
            _ => out.push((fb, c.to_string())),
        }
    }
    out
}

/// 점-선분 거리.
fn seg_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (dx, dy) = (bx - ax, by - ay);
    let len2 = dx * dx + dy * dy;
    let t = if len2 <= f32::EPSILON {
        0.0
    } else {
        (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0)
    };
    let (ex, ey) = (ax + t * dx - px, ay + t * dy - py);
    (ex * ex + ey * ey).sqrt()
}

impl DrawCtx for RasterCtx<'_, '_, '_> {
    fn surface_size(&self) -> Option<(i32, i32)> {
        Some((self.surface.width() as i32, self.surface.height() as i32))
    }

    fn caret_on(&self) -> bool {
        self.caret_asked.set(true);
        self.caret_on
    }

    fn select_font(&mut self, slot: FontSlot, bold: bool) {
        self.cur = match slot {
            FontSlot::Base => self.prefs.base,
            FontSlot::Menu => self.area_prefs[0].unwrap_or(self.prefs.base),
            FontSlot::Dialog => self.area_prefs[1].unwrap_or(self.prefs.base),
            FontSlot::PeerList => self.prefs.peerlist,
            FontSlot::Message => self.prefs.message,
            FontSlot::Status => self.prefs.status,
            // 고정폭은 별도 크기 설정이 없다(얼굴만 지정). 크기는 **Status를 따른다** —
            // 쓰이는 곳이 보조 정보 줄(설명문 13px 사이)이라 Base(16px)면 혼자 커 보인다
            // (사용자 지적 08-10 — Consolas 밀도까지 겹쳐 차이가 도드라졌다).
            FontSlot::Mono => self.prefs.status,
        };
        self.font = match slot {
            FontSlot::Menu => self.area_faces[0].unwrap_or(self.fonts.base),
            FontSlot::Dialog => self.area_faces[1].unwrap_or(self.fonts.base),
            _ => self.fonts.face(slot),
        };
        // 광학 크기 보정 — 같은 px라도 고정폭 숫자는 본문보다 커 보인다(사용자 지적
        // 08-10 2차: px를 맞춰도 차이가 심하다). 숫자 '0'의 실측 외곽 높이 비로 맞춘다.
        self.mono_mult = if matches!(slot, FontSlot::Mono)
            && !core::ptr::eq(self.font as *const Font, self.fonts.base as *const Font)
        {
            (self.fonts.base.digit_height(100.0) / self.font.digit_height(100.0)).clamp(0.75, 1.15)
        } else {
            1.0
        };
        // 인자 bold는 슬롯 설정 위 강제 볼드(예: 강조 라벨).
        self.cur.bold |= bold;
    }

    fn select_font_styled(&mut self, slot: FontSlot, bold: bool, italic: bool) {
        self.select_font(slot, bold);
        // 인자 italic은 슬롯 설정 위 강제 기울임(faux — `TextStyle.italic`).
        self.cur.italic |= italic;
    }

    fn select_font_sized_styled(
        &mut self,
        slot: FontSlot,
        bold: bool,
        italic: bool,
        delta_px: f32,
    ) {
        self.select_font_sized(slot, bold, delta_px);
        self.cur.italic |= italic;
    }

    fn select_font_sized(&mut self, slot: FontSlot, bold: bool, delta_px: f32) {
        self.select_font(slot, bold);
        // 증분은 슬롯 크기 **위에** 얹는다 — 사용자가 글꼴 크기를 키우면 제목도 같이 큰다.
        self.cur.size = (self.cur.size + delta_px).max(1.0);
    }

    fn push_clip(&mut self, rect: Rect) {
        let r = self.clipped(rect);
        self.clips.push(r);
    }

    fn pop_clip(&mut self) {
        self.clips.pop();
    }

    fn fill_rect(&mut self, rect: Rect, color: Color) {
        let rect = self.clipped(rect);
        if rect.is_empty() {
            return;
        }
        self.surface.fill_rect(
            rect.x,
            rect.y,
            rect.w.max(0) as u32,
            rect.h.max(0) as u32,
            color,
        );
    }

    fn text_opaque(&mut self, x: i32, y: i32, clip: Rect, text: &str, fg: Color, bg: Color) {
        self.fill_rect(clip, bg);
        self.text(x, y, clip, text, fg);
    }

    fn fill_triangle(&mut self, a: (i32, i32), b: (i32, i32), c: (i32, i32), color: Color) {
        let (a, b, c) = (
            (a.0 as f32, a.1 as f32),
            (b.0 as f32, b.1 as f32),
            (c.0 as f32, c.1 as f32),
        );
        // 세 반평면의 부호 거리 — 무게중심에서 부호를 재 감김 방향을 정규화한다.
        let edge = |p: (f32, f32), q: (f32, f32), x: f32, y: f32| {
            let (ex, ey) = (q.0 - p.0, q.1 - p.1);
            let len = (ex * ex + ey * ey).sqrt().max(f32::EPSILON);
            ((x - p.0) * ey - (y - p.1) * ex) / len
        };
        let cx = (a.0 + b.0 + c.0) / 3.0;
        let cy = (a.1 + b.1 + c.1) / 3.0;
        let s = if edge(a, b, cx, cy) < 0.0 { -1.0 } else { 1.0 };
        let rect = Rect::new(
            a.0.min(b.0).min(c.0).floor() as i32 - 1,
            a.1.min(b.1).min(c.1).floor() as i32 - 1,
            (a.0.max(b.0).max(c.0) - a.0.min(b.0).min(c.0)).ceil() as i32 + 2,
            (a.1.max(b.1).max(c.1) - a.1.min(b.1).min(c.1)).ceil() as i32 + 2,
        );
        let rect = self.clipped(rect);
        if rect.is_empty() {
            return;
        }
        // 내부 = 세 거리 모두 양수(정규화 후) → dist = -(최솟값): 내부 음수·외부 양수.
        self.coverage_fill(rect, color, move |x, y| {
            -(s * edge(a, b, x, y))
                .min(s * edge(b, c, x, y))
                .min(s * edge(c, a, x, y))
        });
    }

    fn set_tab_origin(&mut self, x: Option<i32>) {
        self.tab_origin = x;
    }

    fn text(&mut self, x: i32, y: i32, clip: Rect, text: &str, fg: Color) {
        let clip = self.clipped(clip);
        if clip.is_empty() {
            return;
        }
        let size = self.px_size();
        let origin = self.tab_origin.map_or(x as f32, |o| o as f32);
        // 광학 보정 — 슬롯 얼굴(고정폭)은 보정 크기로, 폴백(기본 얼굴)은 명목 크기로.
        let own = size * self.mono_mult;
        // ★ T-11 셰이핑(스파이크 · UI 텍스트 한정): **기본(비례) 글꼴**이고 스위치가 켜져 있으면 rustybuzz 배치로 — 고정폭 슬롯(편집기·그리드)은
        //   `self.font != base`라 자동 제외 · 탭·제어 문자가 섞인 글은 `shape`가 `None` → 종전 경로.
        if core::ptr::eq(self.font, self.fonts.base) && nexa_gfx::text::text_shaping() {
            if let Some(run) = self.font.shape(text, own) {
                let baseline = y as f32 + self.font.ascent(own);
                self.font.draw_shaped(
                    self.surface,
                    x as f32,
                    baseline,
                    own,
                    fg,
                    &run,
                    Self::clip_of(clip),
                    self.cur_style(),
                );
                return;
            }
        }
        // 슬롯 얼굴에 없는 글자는 **기본 얼굴로 폴백**(08-10 — 고정폭 Consolas에 한글이
        // 없어 두부(□)가 나던 문제. 베이스라인은 공유 = 줄이 안 흔들린다).
        if core::ptr::eq(self.font, self.fonts.base) || text.chars().all(|c| self.font.has_glyph(c))
        {
            let baseline = y as f32 + self.font.ascent(own);
            self.font.draw_styled(
                self.surface,
                x as f32,
                baseline,
                own,
                fg,
                text,
                Self::clip_of(clip),
                self.cur_style(),
                origin,
            );
            return;
        }
        let baseline = y as f32 + self.font.ascent(own).max(self.fonts.base.ascent(size));
        let mut fx = x as f32;
        for (fallback, run) in split_runs(text, |c| self.font.has_glyph(c)) {
            let (f, s): (&Font, f32) = if fallback {
                (self.fonts.base, size)
            } else {
                (self.font, own)
            };
            f.draw_styled(
                self.surface,
                fx,
                baseline,
                s,
                fg,
                &run,
                Self::clip_of(clip),
                self.cur_style(),
                origin,
            );
            fx += f.measure_from_styled(&run, s, fx - origin, self.cur.bold);
        }
    }

    fn text_width(&mut self, text: &str) -> i32 {
        let size = self.px_size();
        let own = size * self.mono_mult;
        // ★ T-11 셰이핑: 그리기와 같은 조건에서 같은 배치로 잰다(라벨 폭 · 중앙 정렬이 어긋나지 않게).
        if core::ptr::eq(self.font, self.fonts.base) && nexa_gfx::text::text_shaping() {
            if let Some(run) = self.font.shape(text, own) {
                return nexa_gfx::text::measure_shaped(&run).ceil() as i32;
            }
        }
        if core::ptr::eq(self.font, self.fonts.base) || text.chars().all(|c| self.font.has_glyph(c))
        {
            return self
                .font
                .measure_from_styled(text, own, 0.0, self.cur.bold)
                .ceil() as i32;
        }
        // 런을 이어 재되 탭 정지점은 문자열 시작(원점 0)부터 — 런 시작 위치를 넘긴다(접기 순서는 종전과 동일).
        let mut acc = 0f32;
        for (fallback, run) in split_runs(text, |c| self.font.has_glyph(c)) {
            acc += if fallback {
                self.fonts
                    .base
                    .measure_from_styled(&run, size, acc, self.cur.bold)
            } else {
                self.font.measure_from_styled(&run, own, acc, self.cur.bold)
            };
        }
        acc.ceil() as i32
    }

    /// 단일 패스 누적 폭(08-14 성능) — [`Self::text_width`]의 두 경로(기본·폴백 런)를
    /// **같은 f32 접기 순서·같은 자리의 ceil**로 복제한다: 접두사 `i`의 결과가
    /// `text_width(&text[..i])`와 **비트 동일**해야 캐럿·선택 좌표가 어긋나지 않는다
    /// (값 동일 = 기능 불변의 근거 · 종전 O(n²) 접두사 재측정을 O(n)으로).
    fn text_prefix_widths(&mut self, text: &str, out: &mut Vec<i32>) {
        self.text_prefix_widths_from(text, 0, out);
    }

    /// 탭만 시작 자리(`start_rel`)를 본다 — 그 밖의 글자 폭은 자리와 무관하다. `start_rel` = 0이면 더하는 값 · 순서가 종전과 같다
    /// (`0.0 + x` = `x`) → 접두사 폭 계약(비트 동일) 그대로.
    fn text_prefix_widths_from(&mut self, text: &str, start_rel: i32, out: &mut Vec<i32>) {
        out.clear();
        out.push(0);
        let start = start_rel as f32;
        let size = self.px_size();
        let own = size * self.mono_mult;
        let mut buf = [0u8; 4];
        if core::ptr::eq(self.font, self.fonts.base) || text.chars().all(|c| self.font.has_glyph(c))
        {
            // 빠른 경로 — measure()와 같은 문자 순서의 f32 누적 · 접두사마다 ceil.
            // ★ 같은 글자의 전진 폭은 한 번만 잰다(nexa-sql T-555 · 32 MB 한 줄 = 글자마다 cmap 조회 + 전진 폭 계산을 3천만 번 하던 것):
            //   탭이 아닌 글자의 폭은 펜 자리(`sum`)와 무관하다(`measure_from_styled`가 탭에만 자리를 쓴다) → 이 호출 안에서만 외워 둔다
            //   (ASCII = 배열 · 그 밖 = 맵 · 글꼴 · 크기 · 굵기가 호출 동안 고정). 더하는 값과 순서가 같아 결과는 비트 동일.
            let bold = self.cur.bold;
            let mut ascii = [f32::NAN; 128];
            let mut other: Option<std::collections::HashMap<char, f32>> = None;
            let mut sum = 0f32;
            for c in text.chars() {
                let adv = if c == '\t' {
                    self.font
                        .measure_from_styled(c.encode_utf8(&mut buf), own, start + sum, bold)
                } else if (c as u32) < 128 {
                    let slot = &mut ascii[c as usize];
                    if slot.is_nan() {
                        *slot =
                            self.font
                                .measure_from_styled(c.encode_utf8(&mut buf), own, 0.0, bold);
                    }
                    *slot
                } else {
                    let font = self.font;
                    *other
                        .get_or_insert_with(std::collections::HashMap::new)
                        .entry(c)
                        .or_insert_with(|| {
                            font.measure_from_styled(c.encode_utf8(&mut buf), own, 0.0, bold)
                        })
                };
                sum += adv;
                out.push(sum.ceil() as i32);
            }
            return;
        }
        // 폴백 경로 — split_runs의 런 구획(공백은 앞 런에 붙음)과 합산 접기 순서를
        // 접두사 자리마다 복제: 접두사 폭 = (완료 런들의 좌측 접기) + 진행 런 부분합.
        let (mut completed, mut run_sum) = (0f32, 0f32);
        let mut cur_fb: Option<bool> = None;
        for c in text.chars() {
            let fb = if c == ' ' && cur_fb.is_some() {
                cur_fb.unwrap_or(false) // 공백 = 현재 런 유지(split_runs 규칙)
            } else {
                !self.font.has_glyph(c)
            };
            if cur_fb != Some(fb) {
                if cur_fb.is_some() {
                    completed += run_sum; // 런 종결 = sum() 좌측 접기와 동일
                }
                run_sum = 0.0;
                cur_fb = Some(fb);
            }
            let at = start + (completed + run_sum);
            run_sum += if fb {
                self.fonts.base.measure_from_styled(
                    c.encode_utf8(&mut buf),
                    size,
                    at,
                    self.cur.bold,
                )
            } else {
                self.font
                    .measure_from_styled(c.encode_utf8(&mut buf), own, at, self.cur.bold)
            };
            out.push((completed + run_sum).ceil() as i32);
        }
    }

    fn text_ascent(&mut self) -> i32 {
        let size = self.px_size();
        if (self.mono_mult - 1.0).abs() > f32::EPSILON {
            return self.fonts.base.ascent(size).ceil() as i32;
        }
        self.font.ascent(size).ceil() as i32
    }

    fn text_height(&mut self) -> i32 {
        if (self.mono_mult - 1.0).abs() > f32::EPSILON {
            // 고정폭 줄엔 한글 폴백(기본 얼굴·명목 크기)이 섞인다 — 그 기준으로 센터링.
            return self.fonts.base.text_box_height(self.px_size()).ceil() as i32;
        }
        self.font.text_box_height(self.px_size()).ceil() as i32
    }

    fn glyph_center_y(&mut self, text: &str, y: i32, h: i32) -> i32 {
        let size = self.px_size() * self.mono_mult;
        let asc = self.font.ascent(size);
        match text.chars().next().and_then(|c| self.font.ink_v(c, size)) {
            // 기준선 = y_top + ascent · 잉크 가운데 = 기준선 + (위 + 아래)/2 → 칸 가운데에 맞춘다.
            Some((top, bottom)) => {
                (y as f32 + h as f32 / 2.0 - asc - (top + bottom) / 2.0).round() as i32
            }
            None => y + (h - self.text_height()) / 2,
        }
    }

    fn text_center_y(&mut self, y: i32, h: i32) -> i32 {
        // 잉크 가운데: 기준선 = 행 가운데 + 숫자 높이/2 → top = 기준선 − 어센트. 글꼴·OS가 달라도 같은 자리.
        let size = self.px_size();
        let f = if (self.mono_mult - 1.0).abs() > f32::EPSILON {
            self.fonts.base
        } else {
            self.font
        };
        let (asc, cap) = (f.ascent(size), f.digit_height(size));
        (y as f32 + h as f32 / 2.0 + cap / 2.0 - asc).round() as i32
    }

    fn text_digit_height(&mut self) -> i32 {
        let size = self.px_size();
        let f = if (self.mono_mult - 1.0).abs() > f32::EPSILON {
            self.fonts.base
        } else {
            self.font
        };
        f.digit_height(size).round() as i32
    }

    fn image(&mut self, x: i32, y: i32, img: &crate::theme::IconImage, clip: Rect) {
        let clip = self.clipped(clip);
        if clip.is_empty() {
            return;
        }
        self.surface.blend_image(x, y, img, Self::clip_of(clip));
    }

    fn image_scaled(&mut self, dst: Rect, img: &crate::theme::IconImage, clip: Rect) {
        let clip = self.clipped(clip);
        if clip.is_empty() {
            return;
        }
        self.surface
            .blend_image_scaled(dst.x, dst.y, dst.w, dst.h, img, Self::clip_of(clip));
    }

    fn draw_image_hint(&mut self, rect: Rect, hint: &str) {
        if rect.is_empty() || hint.is_empty() {
            return;
        }
        // 표시 상자에 맞춘 축소본만 캐시(178차 — 4K 사진을 원본 RGBA로 들고 있던 힙 누적 제거).
        #[allow(clippy::cast_sign_loss)]
        let Some(img) = image_cache::get_fit(hint, rect.w.max(0) as u32, rect.h.max(0) as u32) else {
            return;
        };
        // 비율 유지 가운데(축소만 · 작은 그림은 원본 크기).
        let (iw, ih) = (img.w as f32, img.h as f32);
        let k = (rect.w as f32 / iw).min(rect.h as f32 / ih).min(1.0);
        let (dw, dh) = (
            ((iw * k).round() as i32).max(1),
            ((ih * k).round() as i32).max(1),
        );
        let dst = Rect::new(
            rect.x + (rect.w - dw) / 2,
            rect.y + (rect.h - dh) / 2,
            dw,
            dh,
        );
        let clip = self.clipped(rect);
        if clip.is_empty() {
            return;
        }
        self.surface
            .blend_image_scaled(dst.x, dst.y, dst.w, dst.h, &img, Self::clip_of(clip));
    }

    fn fill_ellipse(&mut self, rect: Rect, color: Color) {
        if rect.is_empty() {
            return;
        }
        let (cx, cy) = (
            rect.x as f32 + rect.w as f32 / 2.0,
            rect.y as f32 + rect.h as f32 / 2.0,
        );
        let (rx, ry) = (rect.w as f32 / 2.0, rect.h as f32 / 2.0);
        let area = self.clipped(rect);
        self.coverage_fill(area, color, move |x, y| {
            // 근사 SDF — 정규화 거리에 짧은 반경을 곱한다(원에 가까울수록 정확).
            let nx = (x - cx) / rx;
            let ny = (y - cy) / ry;
            ((nx * nx + ny * ny).sqrt() - 1.0) * rx.min(ry)
        });
    }

    fn stroke_ellipse(&mut self, rect: Rect, color: Color, width: f32) {
        if rect.is_empty() || width <= 0.0 {
            return;
        }
        let (cx, cy) = (
            rect.x as f32 + rect.w as f32 / 2.0,
            rect.y as f32 + rect.h as f32 / 2.0,
        );
        let (rx, ry) = (rect.w as f32 / 2.0, rect.h as f32 / 2.0);
        let area = self.clipped(rect);
        self.coverage_fill(area, color, move |x, y| {
            let nx = (x - cx) / rx;
            let ny = (y - cy) / ry;
            let d = ((nx * nx + ny * ny).sqrt() - 1.0) * rx.min(ry); // 음수 = 안쪽
                                                                     // 가장자리 안쪽 width 밴드(-width..0) — 링 SDF.
            (d + width / 2.0).abs() - width / 2.0
        });
    }

    fn fill_pie(&mut self, rect: Rect, start_deg: f32, sweep_deg: f32, color: Color) {
        if rect.is_empty() || sweep_deg <= 0.0 {
            return;
        }
        let (cx, cy) = (
            rect.x as f32 + rect.w as f32 / 2.0,
            rect.y as f32 + rect.h as f32 / 2.0,
        );
        let (rx, ry) = (rect.w as f32 / 2.0, rect.h as f32 / 2.0);
        // 12시 = 0° · 시계 방향(화면 좌표는 y가 아래로 큰다) — 각도의 단위 방향.
        let dir = |deg: f32| {
            let r = deg.to_radians();
            (r.sin(), -r.cos())
        };
        let (sx, sy) = dir(start_deg);
        let (ex, ey) = dir(start_deg + sweep_deg.min(180.0));
        let area = self.clipped(rect);
        self.coverage_fill(area, color, move |x, y| {
            let (px, py) = (x - cx, y - cy);
            let nx = px / rx;
            let ny = py / ry;
            let de = ((nx * nx + ny * ny).sqrt() - 1.0) * rx.min(ry);
            // 시작 변의 안쪽 = 시계쪽(외적 양수) · 끝 변의 안쪽 = 반시계쪽 —
            // 부호 거리(음수 = 안)로 뒤집어 타원 SDF와 max 교집합.
            let d0 = -(sx * py - sy * px);
            let d1 = ex * py - ey * px;
            de.max(d0).max(d1)
        });
    }

    fn fill_round_rect(&mut self, rect: Rect, radius: i32, color: Color) {
        let clip = self.clip_top();
        rr_fill(self.surface, rect, radius, color, 1.0, clip);
    }

    fn fill_rect_alpha(&mut self, rect: Rect, color: Color, alpha: f32) {
        let rect = self.clipped(rect);
        if rect.w <= 0 || rect.h <= 0 {
            return;
        }
        self.surface
            .fill_rect_alpha(rect.x, rect.y, rect.w as u32, rect.h as u32, color, alpha);
    }

    fn fill_round_rect_alpha(&mut self, rect: Rect, radius: i32, color: Color, alpha: f32) {
        let clip = self.clip_top();
        rr_fill(self.surface, rect, radius, color, alpha, clip);
    }

    fn stroke_round_rect(&mut self, rect: Rect, radius: i32, color: Color, width: f32) {
        let clip = self.clip_top();
        rr_stroke(self.surface, rect, radius, color, width, 1.0, clip);
    }

    fn stroke_round_rect_alpha(
        &mut self,
        rect: Rect,
        radius: i32,
        color: Color,
        width: f32,
        alpha: f32,
    ) {
        let clip = self.clip_top();
        rr_stroke(self.surface, rect, radius, color, width, alpha, clip);
    }

    fn polyline(&mut self, pts: &[(i32, i32)], color: Color, width: f32) {
        let clip = self.clip_top();
        self.polyline_in(pts, color, width, clip);
    }

    fn polyline_clipped(&mut self, pts: &[(i32, i32)], color: Color, width: f32, clip: Rect) {
        let clip = self.clipped(clip);
        self.polyline_in(pts, color, width, Some(clip));
    }
}

impl RasterCtx<'_, '_, '_> {
    fn polyline_in(&mut self, pts: &[(i32, i32)], color: Color, width: f32, clip: Option<Rect>) {
        if pts.len() < 2 {
            return;
        }
        let half_w = width / 2.0;
        for seg in pts.windows(2) {
            let (a, b) = (seg[0], seg[1]);
            let pad = half_w.ceil() as i32 + 1;
            let x0 = a.0.min(b.0) - pad;
            let y0 = a.1.min(b.1) - pad;
            let mut area = Rect::new(x0, y0, (a.0.max(b.0) + pad) - x0, (a.1.max(b.1) + pad) - y0);
            if let Some(c) = clip {
                area = area.intersection(&c);
                if area.w <= 0 || area.h <= 0 {
                    continue;
                }
            }
            let (ax, ay, bx, by) = (a.0 as f32, a.1 as f32, b.0 as f32, b.1 as f32);
            self.coverage_fill(area, color, move |x, y| {
                seg_dist(x, y, ax, ay, bx, by) - half_w
            });
        }
    }
}

/// 경로 힌트 → 디코드된 이미지 캐시(스레드 로컬 · 실패도 기억해 매 프레임 재디코드를 막는다).
/// 파일이 바뀌면(mtime·길이) 다시 읽는다 — 미리보기 임시 파일은 내용 해시 이름이라 사실상 불변.
///
/// ★ **178차(nexa-dir3 10-08 "메모리 점검")**: 종전 = 원본 해상도 RGBA를 32장까지 보관(4K 사진 1장 = 33 MB · 도크에서 사진을 볼 때마다
/// 힙 +35 MB가 쌓여 떠나도 · 유휴 트림 뒤에도 안 돌아왔다). 지금은
/// - [`get_fit`]: **표시 상자에 맞춰 축소한 사본만** 보관(상자보다 작은 그림은 원본) — 도크 그림 1장 ≈ 1 MB. 더 큰 상자가 오면 다시 디코드.
/// - **바이트 예산**([`set_budget`] · 기본 [`DEFAULT_BUDGET`]) — 넘으면 **오래 안 쓴 것부터**(LRU) 버린다. 개수 상한([`MAX`])도 LRU.
/// - 호스트 계측·정리: [`bytes`] · [`evict_to`] · [`clear`].
pub mod image_cache {
    use crate::theme::IconImage;
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    /// 항목 수 상한(넘으면 LRU부터).
    pub const MAX: usize = 32;
    /// 디코드 허용 픽셀 상한(폭 × 높이).
    pub const MAX_PIXELS: usize = 16 * 1024 * 1024;
    /// 기본 바이트 예산(보관 RGBA 합) — 도크/창 그림 몇 장이면 충분하다.
    pub const DEFAULT_BUDGET: usize = 16 * 1024 * 1024;

    type Stamp = (u64, u64);

    struct Slot {
        stamp: Stamp,
        /// 보관 그림(디코드 실패 = None · 실패도 기억).
        img: Option<Rc<IconImage>>,
        /// 원본 크기(폭, 높이) — `img`가 축소본이면 이보다 크다.
        full: (u32, u32),
        /// 마지막 사용 시각(단조 카운터 · LRU).
        used: u64,
    }

    struct Cache {
        map: HashMap<String, Slot>,
        tick: u64,
        budget: usize,
    }

    thread_local! {
        static CACHE: RefCell<Cache> = RefCell::new(Cache { map: HashMap::new(), tick: 0, budget: DEFAULT_BUDGET });
    }

    fn stamp(path: &str) -> Stamp {
        std::fs::metadata(path)
            .map(|m| {
                let t = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_millis() as u64);
                (t, m.len())
            })
            .unwrap_or((0, 0))
    }

    fn img_bytes(img: &Option<Rc<IconImage>>) -> usize {
        img.as_ref().map_or(0, |i| i.rgba.len())
    }

    /// 원본 `(w, h)`를 상자 `(max_w, max_h)` 안에 **비율 유지 · 축소만**(0 = 그 축 제한 없음) — 순수.
    #[must_use]
    pub fn fit_size(full: (u32, u32), max_w: u32, max_h: u32) -> (u32, u32) {
        let (w, h) = full;
        if w == 0 || h == 0 || (max_w == 0 && max_h == 0) {
            return full;
        }
        #[allow(clippy::cast_precision_loss)]
        let kw = if max_w == 0 {
            1.0
        } else {
            max_w as f32 / w as f32
        };
        #[allow(clippy::cast_precision_loss)]
        let kh = if max_h == 0 {
            1.0
        } else {
            max_h as f32 / h as f32
        };
        let k = kw.min(kh).min(1.0);
        if (k - 1.0).abs() < f32::EPSILON {
            return full;
        }
        #[allow(
            clippy::cast_precision_loss,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss
        )]
        (
            ((w as f32 * k).round() as u32).max(1),
            ((h as f32 * k).round() as u32).max(1),
        )
    }

    fn evict_locked(c: &mut Cache, keep: usize, except: Option<&str>) {
        loop {
            let total: usize = c.map.values().map(|s| img_bytes(&s.img)).sum();
            let too_many = c.map.len() > MAX;
            if (total <= keep && !too_many) || c.map.is_empty() {
                break;
            }
            // 오래 안 쓴 것부터(방금 넣은 것은 남긴다).
            let victim = c
                .map
                .iter()
                .filter(|(k, _)| except != Some(k.as_str()))
                .min_by_key(|(_, s)| s.used)
                .map(|(k, _)| k.clone());
            match victim {
                Some(k) => {
                    c.map.remove(&k);
                }
                None => break,
            }
        }
    }

    /// 경로의 이미지 **원본 크기**(없거나 디코드 실패 = None) — 작은 그림(아이콘)용. 큰 그림을 표시 상자에 그릴 때는 [`get_fit`].
    pub fn get(path: &str) -> Option<Rc<IconImage>> {
        get_fit(path, 0, 0)
    }

    /// 경로의 이미지를 `(max_w, max_h)` 상자에 **맞춰 축소한 사본**(0 = 제한 없음 · 상자보다 작은 그림은 원본). 캐시에 같은 파일의
    /// 사본이 있고 그 크기가 이 상자에 맞는 결과와 같거나(또는 원본이면) 그대로 돌려준다 · 더 큰 상자면 다시 디코드해 교체.
    pub fn get_fit(path: &str, max_w: u32, max_h: u32) -> Option<Rc<IconImage>> {
        let st = stamp(path);
        let hit = CACHE.with(|c| {
            let mut c = c.borrow_mut();
            c.tick += 1;
            let tick = c.tick;
            let s = c.map.get_mut(path)?;
            if s.stamp != st {
                return None;
            }
            let ok = match &s.img {
                None => true,
                Some(img) => {
                    let is_full = (img.w, img.h) == s.full;
                    is_full || (img.w, img.h) == fit_size(s.full, max_w, max_h)
                }
            };
            if ok {
                s.used = tick;
                Some(s.img.clone())
            } else {
                None
            }
        });
        if let Some(img) = hit {
            return img;
        }
        // 미스 = 지금 이 스레드에서 디코드(종전 그대로). 큰 그림은 호스트가 [`decode_fit`]를 워커에서 돌려 [`put`]으로 미리 넣는다(216차).
        let d = decode_fit(path, max_w, max_h);
        put(path, d)
    }

    /// 캐시에 `(max_w, max_h)` 상자에 맞는 사본이 **이미 있는가**(디코드 없음 · 216차 — 호스트가 워커 디코드를 걸지 판단).
    #[must_use]
    pub fn has_fit(path: &str, max_w: u32, max_h: u32) -> bool {
        let st = stamp(path);
        CACHE.with(|c| {
            let c = c.borrow();
            c.map.get(path).is_some_and(|s| {
                s.stamp == st
                    && match &s.img {
                        None => true,
                        Some(img) => {
                            (img.w, img.h) == s.full
                                || (img.w, img.h) == fit_size(s.full, max_w, max_h)
                        }
                    }
            })
        })
    }

    /// 어느 스레드에서나 돌릴 수 있는 디코드 결과(216차 · nexa-dir3 10-18 "마우스 선택이 느림" = 도크 사진 디코드가 UI 스레드를 막음).
    /// `put`으로 UI 스레드 캐시에 넣는다. 파일 스탬프를 함께 들고 있어 그 사이 바뀐 파일은 다음 `get_fit`이 다시 디코드한다.
    #[derive(Debug)]
    pub struct Decoded {
        stamp: Stamp,
        img: Option<IconImage>,
        full: (u32, u32),
    }

    impl Decoded {
        /// 디코드 성공 여부(실패도 캐시에 "실패"로 남긴다 — 매 프레임 재시도 방지).
        #[must_use]
        pub fn is_ok(&self) -> bool {
            self.img.is_some()
        }
        /// 원본 크기(실패 = (0, 0)).
        #[must_use]
        pub fn full(&self) -> (u32, u32) {
            self.full
        }
    }

    /// 파일을 읽어 `(max_w, max_h)` 상자에 맞춰 축소한 사본을 만든다(캐시 무접촉 · `Send`). 호스트 워커용.
    #[must_use]
    pub fn decode_fit(path: &str, max_w: u32, max_h: u32) -> Decoded {
        let stamp = stamp(path);
        let decoded = std::fs::read(path)
            .ok()
            .and_then(|b| nexa_gfx::image::decode(&b, MAX_PIXELS).ok());
        let full = decoded.as_ref().map_or((0, 0), |i| (i.w, i.h));
        let img = decoded.map(|i| {
            let (fw, fh) = fit_size(full, max_w, max_h);
            if (fw, fh) == full {
                i
            } else {
                i.resized(fw, fh)
            }
        });
        Decoded { stamp, img, full }
    }

    /// 디코드 결과를 캐시에 넣는다(UI 스레드 · LRU/예산 적용) — 돌려주는 값 = 보관된 그림.
    pub fn put(path: &str, d: Decoded) -> Option<Rc<IconImage>> {
        CACHE.with(|c| {
            let mut c = c.borrow_mut();
            c.tick += 1;
            let tick = c.tick;
            let img = d.img.map(Rc::new);
            c.map.insert(
                path.to_string(),
                Slot {
                    stamp: d.stamp,
                    img: img.clone(),
                    full: d.full,
                    used: tick,
                },
            );
            let budget = c.budget;
            evict_locked(&mut c, budget, Some(path));
            img
        })
    }

    /// 캐시 비우기(시험 · 테마 전환 뒤 재렌더 · 호스트 [힙 정리]).
    pub fn clear() {
        CACHE.with(|c| c.borrow_mut().map.clear());
    }

    /// 보관 바이트 합이 `keep` 이하가 되도록 **오래 안 쓴 것부터** 버린다(호스트 유휴 트림 · 0 = 전부).
    pub fn evict_to(keep: usize) {
        CACHE.with(|c| evict_locked(&mut c.borrow_mut(), keep, None));
    }

    /// 바이트 예산(보관 RGBA 합 상한) — 넘으면 넣을 때 LRU부터 버린다.
    pub fn set_budget(bytes: usize) {
        CACHE.with(|c| {
            let mut c = c.borrow_mut();
            c.budget = bytes;
            evict_locked(&mut c, bytes, None);
        });
    }

    /// 지금 보관 중인 RGBA 바이트 합(호스트 메모리 창 계측).
    #[must_use]
    pub fn bytes() -> usize {
        CACHE.with(|c| c.borrow().map.values().map(|s| img_bytes(&s.img)).sum())
    }

    /// 캐시 항목 수(시험).
    #[must_use]
    pub fn len() -> usize {
        CACHE.with(|c| c.borrow().map.len())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// 32bpp top-down BMP(디코더가 읽는 형식) — 시험용 그림 파일.
        fn write_bmp(path: &std::path::Path, w: u32, h: u32) {
            let n = (w * h * 4) as usize;
            let mut f = Vec::with_capacity(54 + n);
            f.extend_from_slice(b"BM");
            f.extend_from_slice(&((54 + n) as u32).to_le_bytes());
            f.extend_from_slice(&[0; 4]);
            f.extend_from_slice(&54u32.to_le_bytes());
            f.extend_from_slice(&40u32.to_le_bytes());
            f.extend_from_slice(&(w as i32).to_le_bytes());
            f.extend_from_slice(&(-(h as i32)).to_le_bytes());
            f.extend_from_slice(&1u16.to_le_bytes());
            f.extend_from_slice(&32u16.to_le_bytes());
            f.extend_from_slice(&[0; 24]);
            for _ in 0..(w * h) {
                f.extend_from_slice(&[10, 20, 30, 255]);
            }
            std::fs::write(path, f).unwrap();
        }

        fn tmp(name: &str) -> std::path::PathBuf {
            let d = std::env::temp_dir().join(format!("nexa-ctl-imgcache-{}", std::process::id()));
            std::fs::create_dir_all(&d).unwrap();
            d.join(name)
        }

        #[test]
        fn fit_size_shrinks_only_and_keeps_aspect() {
            assert_eq!(fit_size((4000, 2000), 400, 400), (400, 200));
            assert_eq!(fit_size((4000, 2000), 0, 500), (1000, 500));
            assert_eq!(fit_size((100, 50), 400, 400), (100, 50), "작은 그림은 원본");
            assert_eq!(fit_size((4000, 2000), 0, 0), (4000, 2000), "제한 없음");
            assert_eq!(fit_size((0, 0), 10, 10), (0, 0));
        }

        /// 상자 맞춤: 큰 그림은 축소본만 보관(바이트 ≪ 원본) · 같은 상자 = 재사용 · 더 큰 상자 = 재디코드 · 원본 요청은 원본 ·
        /// 예산 초과 = 오래된 것부터 · evict_to(0) = 전부.
        #[test]
        fn fit_cache_keeps_scaled_copy_and_evicts_lru() {
            clear();
            set_budget(DEFAULT_BUDGET);
            let a = tmp("a.bmp");
            let b = tmp("b.bmp");
            write_bmp(&a, 800, 400);
            write_bmp(&b, 800, 400);
            let pa = a.to_string_lossy().to_string();
            let pb = b.to_string_lossy().to_string();
            let s = get_fit(&pa, 200, 200).unwrap();
            assert_eq!((s.w, s.h), (200, 100));
            assert_eq!(bytes(), 200 * 100 * 4, "축소본만 보관");
            let again = get_fit(&pa, 200, 200).unwrap();
            assert!(Rc::ptr_eq(&s, &again), "같은 상자 = 캐시 적중");
            let bigger = get_fit(&pa, 400, 400).unwrap();
            assert_eq!((bigger.w, bigger.h), (400, 200), "더 큰 상자 = 재디코드");
            let full = get(&pa).unwrap();
            assert_eq!((full.w, full.h), (800, 400), "원본 요청 = 원본");
            let full2 = get_fit(&pa, 200, 200).unwrap();
            assert!(
                Rc::ptr_eq(&full, &full2),
                "원본이 있으면 작은 상자도 원본을 쓴다(그릴 때 축소)"
            );
            // 예산: 두 번째 그림을 넣으면 예산을 넘겨 오래된 a가 나간다.
            set_budget(800 * 400 * 4 + 1024);
            let _ = get_fit(&pb, 0, 0).unwrap();
            assert_eq!(len(), 1, "예산 초과 = LRU(a) 퇴출");
            assert!(bytes() <= 800 * 400 * 4 + 1024);
            evict_to(0);
            assert_eq!(len(), 0);
            assert_eq!(bytes(), 0);
            set_budget(DEFAULT_BUDGET);
            let _ = std::fs::remove_file(&a);
            let _ = std::fs::remove_file(&b);
        }
    }
}

#[cfg(test)]
mod round_rect_tests {
    use super::*;

    /// 전면 SDF(종전 구현) — 비교 기준.
    fn full_fill(
        buf: &mut [u32],
        w: usize,
        h: usize,
        rect: Rect,
        radius: i32,
        color: Color,
        alpha: f32,
    ) {
        let mut s = Surface::new(buf, w, h);
        let sdf = round_sdf(rect, round_r(rect, radius));
        cov_fill(&mut s, rect, color, alpha, &sdf);
    }

    #[allow(clippy::too_many_arguments)]
    fn full_stroke(
        buf: &mut [u32],
        w: usize,
        h: usize,
        rect: Rect,
        radius: i32,
        color: Color,
        width: f32,
        alpha: f32,
    ) {
        let mut s = Surface::new(buf, w, h);
        let sdf = round_sdf(rect, round_r(rect, radius));
        let half = width / 2.0;
        let pad = half.ceil() as i32 + 1;
        let area = Rect::new(
            rect.x - pad,
            rect.y - pad,
            rect.w + pad * 2,
            rect.h + pad * 2,
        );
        cov_fill(&mut s, area, color, alpha, &move |x, y| {
            sdf(x, y).abs() - half
        });
    }

    /// 영역 분해 결과 = 전면 SDF 결과(픽셀 단위 동일) — 채움·외곽선 · 불투명/반투명 · 반경 0·작은 사각형·전체 화면.
    #[test]
    fn region_split_matches_full_sdf() {
        let (w, h) = (120usize, 80usize);
        let bg = 0xFF20_3040u32;
        let color = Color::from_rgb(200, 120, 40);
        for (rect, radius) in [
            (Rect::new(10, 10, 90, 50), 6),
            (Rect::new(3, 5, 40, 12), 3),
            (Rect::new(20, 20, 30, 30), 0),
            (Rect::new(0, 0, 120, 80), 8),
            (Rect::new(30, 30, 9, 9), 20),
            (Rect::new(50, 40, 2, 2), 1),
        ] {
            for alpha in [1.0f32, 0.5] {
                let mut a = vec![bg; w * h];
                let mut b = vec![bg; w * h];
                rr_fill(
                    &mut Surface::new(&mut a, w, h),
                    rect,
                    radius,
                    color,
                    alpha,
                    None,
                );
                full_fill(&mut b, w, h, rect, radius, color, alpha);
                assert_eq!(a, b, "fill {rect:?} r={radius} a={alpha}");
                for width in [1.0f32, 2.0, 3.0] {
                    let mut a = vec![bg; w * h];
                    let mut b = vec![bg; w * h];
                    rr_stroke(
                        &mut Surface::new(&mut a, w, h),
                        rect,
                        radius,
                        color,
                        width,
                        alpha,
                        None,
                    );
                    full_stroke(&mut b, w, h, rect, radius, color, width, alpha);
                    assert_eq!(a, b, "stroke {rect:?} r={radius} w={width} a={alpha}");
                }
            }
        }
    }
}

#[cfg(test)]
mod clip_tests {
    use super::*;
    use crate::theme::IconImage;

    const BG: u32 = 0xFF10_2030;

    /// 클립 밖은 한 픽셀도 바뀌지 않고 안에는 뭔가 그려졌는가.
    fn assert_only_inside(buf: &[u32], w: usize, clip: Rect, what: &str) {
        let mut inside_changed = false;
        for (i, px) in buf.iter().enumerate() {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            let inside = x >= clip.x && x < clip.right() && y >= clip.y && y < clip.bottom();
            if inside {
                inside_changed |= *px != BG;
            } else {
                assert_eq!(*px, BG, "{what}: 클립 밖 ({x},{y})이 바뀜");
            }
        }
        assert!(inside_changed, "{what}: 클립 안에 아무것도 안 그려짐");
    }

    /// `rr_fill`/`rr_stroke`의 clip = 전면 그리기 뒤 클립 밖을 배경으로 되돌린 결과와 픽셀 단위로 같다.
    #[test]
    fn round_rect_clip_equals_masked_full() {
        let (w, h) = (60usize, 40usize);
        let color = Color::from_rgb(220, 90, 30);
        let rect = Rect::new(5, 5, 50, 30);
        let clip = Rect::new(12, 8, 20, 25);
        for alpha in [1.0f32, 0.4] {
            let mut a = vec![BG; w * h];
            let mut b = vec![BG; w * h];
            rr_fill(
                &mut Surface::new(&mut a, w, h),
                rect,
                8,
                color,
                alpha,
                Some(clip),
            );
            rr_fill(&mut Surface::new(&mut b, w, h), rect, 8, color, alpha, None);
            mask(&mut b, w, clip);
            assert_eq!(a, b, "fill a={alpha}");
            let mut a = vec![BG; w * h];
            let mut b = vec![BG; w * h];
            rr_stroke(
                &mut Surface::new(&mut a, w, h),
                rect,
                8,
                color,
                2.0,
                alpha,
                Some(clip),
            );
            rr_stroke(
                &mut Surface::new(&mut b, w, h),
                rect,
                8,
                color,
                2.0,
                alpha,
                None,
            );
            mask(&mut b, w, clip);
            assert_eq!(a, b, "stroke a={alpha}");
        }
    }

    fn mask(buf: &mut [u32], w: usize, clip: Rect) {
        for (i, px) in buf.iter_mut().enumerate() {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            if !(x >= clip.x && x < clip.right() && y >= clip.y && y < clip.bottom()) {
                *px = BG;
            }
        }
    }

    /// 접두 폭은 접두사마다 `text_width`와 같다(전진 폭을 외워 쓰는 빠른 경로 포함 · 탭 · 한글 폴백 · 되풀이 글자 · 굵게) —
    /// 시스템 글꼴이 없으면 건너뜀(nexa-sql T-555).
    #[test]
    fn prefix_widths_equal_text_width_of_every_prefix() {
        let texts = [
            "SELECT a,\tb FROM t WHERE x = 'aaa'\t-- 주석 가나다 aaa",
            "{\"k\":\"v\",\"한글\":[1,2,3],\"k\":\"v\"}\t\t끝",
            "",
            "\t",
        ];
        for loaded in [nexa_font::ui_font(None), nexa_font::mono_font(None)]
            .into_iter()
            .flatten()
        {
            let mut buf = vec![BG; 16];
            let mut s = Surface::new(&mut buf, 4, 4);
            let mut ctx = RasterCtx::new(&mut s, &loaded.font, 1.0);
            for bold in [false, true] {
                ctx.select_font_styled(FontSlot::Base, bold, false);
                for text in texts {
                    let mut w = Vec::new();
                    ctx.text_prefix_widths(text, &mut w);
                    assert_eq!(w.len(), text.chars().count() + 1);
                    let ends = text
                        .char_indices()
                        .map(|(i, _)| i)
                        .chain(std::iter::once(text.len()));
                    for (k, b) in ends.enumerate() {
                        assert_eq!(
                            w[k],
                            ctx.text_width(&text[..b]),
                            "bold={bold} {text:?} k={k}"
                        );
                    }
                }
            }
        }
    }

    /// 시작 자리를 준 접두 폭(nexa-sql T-588 ⓐ): 시작 0 = `text_prefix_widths`와 같은 값 · 글을 아무 글자 경계에서 잘라 뒤쪽을
    /// "앞쪽 폭에서 시작"으로 재면 줄 전체로 잰 것과 1px 안에서 같다(탭이 줄 시작 기준 정지점에 선다 — 조각 시작을 원점으로 재면
    /// 탭 폭만큼 틀린다). 시스템 글꼴이 없으면 건너뜀.
    #[test]
    fn prefix_widths_from_keep_tab_stops_of_the_line() {
        let texts = [
            "SELECT a,\tb FROM t WHERE x = 'aaa'\t-- 주석 가나다 aaa\tz",
            "ab\tc\t\t가\td",
            "\t\t",
        ];
        for loaded in [nexa_font::ui_font(None), nexa_font::mono_font(None)]
            .into_iter()
            .flatten()
        {
            let mut buf = vec![BG; 16];
            let mut s = Surface::new(&mut buf, 4, 4);
            let mut ctx = RasterCtx::new(&mut s, &loaded.font, 1.0);
            let tabw = ctx.text_width("\t");
            let mut stale = 0;
            for text in texts {
                let (mut w, mut from0, mut tail) = (Vec::new(), Vec::new(), Vec::new());
                ctx.text_prefix_widths(text, &mut w);
                ctx.text_prefix_widths_from(text, 0, &mut from0);
                assert_eq!(w, from0, "{text:?}");
                for (k, (b, _)) in text.char_indices().enumerate() {
                    ctx.text_prefix_widths_from(&text[b..], w[k], &mut tail);
                    for (i, v) in tail.iter().enumerate() {
                        assert!(
                            (w[k] + v - w[k + i]).abs() <= 1,
                            "{text:?} k={k} i={i}: {} + {v} != {}",
                            w[k],
                            w[k + i]
                        );
                    }
                    // 대조: 조각 시작을 원점으로 재면(종전) 어긋나는 자리가 실제로 있다.
                    ctx.text_prefix_widths(&text[b..], &mut tail);
                    stale += tail
                        .iter()
                        .enumerate()
                        .filter(|(i, v)| (w[k] + **v - w[k + i]).abs() > 1)
                        .count();
                }
            }
            assert!(tabw <= 2 || stale > 0, "대조군이 어긋나지 않는다");
        }
    }

    /// `select_font_styled`의 italic은 슬롯 설정 위 강제 · 다음 `select_font`가 슬롯 설정으로 되돌린다(시스템 글꼴 없으면 건너뜀).
    #[test]
    fn select_font_styled_forces_italic_until_next_select() {
        let Some(loaded) = nexa_font::ui_font(None) else {
            return;
        };
        let mut buf = vec![BG; 16];
        let mut s = Surface::new(&mut buf, 4, 4);
        let mut ctx = RasterCtx::new(&mut s, &loaded.font, 1.0);
        assert!(!ctx.cur.italic && !ctx.cur.bold);
        ctx.select_font_styled(FontSlot::Base, true, true);
        assert!(ctx.cur.italic && ctx.cur.bold);
        ctx.select_font(FontSlot::Base, false);
        assert!(!ctx.cur.italic && !ctx.cur.bold, "슬롯 설정으로 복귀");
        ctx.select_font_styled(FontSlot::Status, false, false);
        assert!(!ctx.cur.italic);
    }

    /// 모든 그리기 어휘가 클립 스택 꼭대기를 지킨다 · 중첩은 교차 · pop은 복원(시스템 글꼴이 없으면 건너뜀).
    #[test]
    fn push_clip_bounds_every_primitive() {
        let Some(loaded) = nexa_font::ui_font(None) else {
            eprintln!("시스템 UI 글꼴 없음 — 건너뜀");
            return;
        };
        let font = &loaded.font;
        let (w, h) = (48usize, 48usize);
        let full = Rect::new(0, 0, 48, 48);
        let clip = Rect::new(10, 12, 16, 14);
        let red = Color::from_rgb(255, 0, 0);
        let img = IconImage {
            w: 48,
            h: 48,
            rgba: vec![255u8; 48 * 48 * 4],
        };
        type Op = fn(&mut RasterCtx<'_, '_, '_>, Rect, Color, &IconImage);
        let ops: [(&str, Op); 12] = [
            ("fill_rect", |c, r, k, _| c.fill_rect(r, k)),
            ("fill_rect_alpha", |c, r, k, _| c.fill_rect_alpha(r, k, 0.5)),
            ("fill_round_rect", |c, r, k, _| c.fill_round_rect(r, 6, k)),
            ("stroke_round_rect", |c, r, k, _| {
                c.stroke_round_rect(Rect::new(r.x + 15, r.y + 15, 20, 20), 4, k, 3.0)
            }),
            ("fill_ellipse", |c, r, k, _| c.fill_ellipse(r, k)),
            ("stroke_ellipse", |c, r, k, _| {
                c.stroke_ellipse(Rect::new(r.x + 12, r.y + 12, 24, 24), k, 3.0)
            }),
            ("fill_pie", |c, r, k, _| c.fill_pie(r, 0.0, 270.0, k)),
            ("fill_triangle", |c, r, k, _| {
                c.fill_triangle((r.x, r.y), (r.right(), r.y), (r.x, r.bottom()), k)
            }),
            ("polyline", |c, r, k, _| {
                c.polyline(
                    &[(r.x, r.y), (r.right(), r.bottom()), (r.right(), r.y)],
                    k,
                    3.0,
                )
            }),
            ("text", |c, r, k, _| {
                c.text(r.x, r.y, r, "MMMMMMMM\nMMMM", k)
            }),
            ("text_opaque", |c, r, k, _| {
                c.text_opaque(r.x, r.y, r, "MMMM", k, Color::from_rgb(0, 255, 0))
            }),
            ("image", |c, r, _, i| c.image(r.x, r.y, i, r)),
        ];
        for (name, op) in ops {
            let mut buf = vec![BG; w * h];
            {
                let mut s = Surface::new(&mut buf, w, h);
                let mut ctx = RasterCtx::new(&mut s, font, 1.0);
                ctx.push_clip(clip);
                op(&mut ctx, full, red, &img);
                ctx.pop_clip();
                assert_eq!(ctx.clip_depth(), 0, "{name}: pop 뒤 깊이");
            }
            assert_only_inside(&buf, w, clip, name);
        }
        // 중첩 = 교차 · pop = 바로 아래 클립으로 복원 · 빈 교차 = 아무것도 안 그림.
        let mut buf = vec![BG; w * h];
        {
            let mut s = Surface::new(&mut buf, w, h);
            let mut ctx = RasterCtx::new(&mut s, font, 1.0);
            ctx.push_clip(clip);
            ctx.push_clip(Rect::new(20, 0, 48, 48));
            assert_eq!(ctx.clip_top(), Some(Rect::new(20, 12, 6, 14)));
            ctx.fill_rect(full, red);
            ctx.pop_clip();
            assert_eq!(ctx.clip_top(), Some(clip));
            ctx.push_clip(Rect::new(40, 40, 8, 8));
            assert!(ctx.clip_top().is_some_and(|r| r.is_empty()));
            ctx.fill_rect(full, Color::from_rgb(0, 0, 255));
            ctx.pop_clip();
            ctx.pop_clip();
            assert_eq!(ctx.clip_top(), None);
        }
        assert_only_inside(&buf, w, Rect::new(20, 12, 6, 14), "nested");
        // 클립이 없으면 종전과 같이 표면 전체.
        let mut buf = vec![BG; w * h];
        {
            let mut s = Surface::new(&mut buf, w, h);
            let mut ctx = RasterCtx::new(&mut s, font, 1.0);
            ctx.fill_rect(full, red);
        }
        assert!(buf.iter().all(|p| *p != BG));
    }

    /// 영역 글꼴(232차): 지정 없음 = Menu/Dialog가 Base 크기·얼굴과 같다 · 지정하면 그 크기(얼굴은 같은 글꼴로 대리 확인).
    #[test]
    fn area_fonts_fall_back_to_base_and_apply_when_given() {
        let Some(loaded) = nexa_font::ui_font(None) else {
            return;
        };
        let mut buf = vec![BG; 16];
        let mut s = Surface::new(&mut buf, 4, 4);
        let prefs = FontPrefs::with_base(14.0);
        {
            let mut ctx = RasterCtx::new(&mut s, &loaded.font, 1.0).with_fonts(prefs);
            ctx.select_font(FontSlot::Menu, false);
            assert_eq!(ctx.cur.size, 14.0, "지정 없음 = Base");
            ctx.select_font(FontSlot::Dialog, false);
            assert_eq!(ctx.cur.size, 14.0);
            assert!(core::ptr::eq(
                ctx.font as *const Font,
                &loaded.font as *const Font
            ));
        }
        let mut s = Surface::new(&mut buf, 4, 4);
        let mut ctx = RasterCtx::new(&mut s, &loaded.font, 1.0)
            .with_fonts(prefs)
            .with_area_prefs(Some(SlotFont::plain(11.0)), Some(SlotFont::plain(18.0)))
            .with_area_fonts(Some(&loaded.font), None);
        ctx.select_font(FontSlot::Menu, false);
        assert_eq!(ctx.cur.size, 11.0);
        ctx.select_font(FontSlot::Dialog, true);
        assert_eq!((ctx.cur.size, ctx.cur.bold), (18.0, true));
        ctx.select_font(FontSlot::Base, false);
        assert_eq!(ctx.cur.size, 14.0, "Base는 그대로");
    }
}

#[cfg(test)]
mod image_cache_fit_tests {
    use super::image_cache;

    /// 216차: `decode_fit`(스레드 무관) → `put` → `has_fit`/`get_fit`가 디코드 없이 맞춘다 · 다른 상자 크기 = 미스 · 없는 파일 = 실패도 캐시.
    #[test]
    fn decode_fit_then_put_serves_get_fit_without_decoding() {
        let dir = std::env::temp_dir().join(format!("nexa-ctl-imgfit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // 40×20 32bpp top-down BMP(인코더 없이 바이트로).
        let png: Vec<u8> = {
            let (w, h) = (40u32, 20u32);
            let row = (w * 4) as usize;
            let size = 54 + row * h as usize;
            let mut b = Vec::with_capacity(size);
            b.extend_from_slice(b"BM");
            b.extend_from_slice(&(size as u32).to_le_bytes());
            b.extend_from_slice(&0u32.to_le_bytes());
            b.extend_from_slice(&54u32.to_le_bytes());
            b.extend_from_slice(&40u32.to_le_bytes());
            b.extend_from_slice(&(w as i32).to_le_bytes());
            b.extend_from_slice(&(-(h as i32)).to_le_bytes());
            b.extend_from_slice(&1u16.to_le_bytes());
            b.extend_from_slice(&32u16.to_le_bytes());
            b.extend_from_slice(&0u32.to_le_bytes());
            b.extend_from_slice(&((row * h as usize) as u32).to_le_bytes());
            b.extend_from_slice(&[0u8; 16]);
            for _ in 0..(w * h) {
                b.extend_from_slice(&[0x40, 0x80, 0xC0, 0xFF]);
            }
            b
        };
        let p = dir.join("a.bmp");
        std::fs::write(&p, &png).unwrap();
        let key = p.to_string_lossy().into_owned();
        image_cache::clear();
        assert!(!image_cache::has_fit(&key, 20, 20));
        let d = std::thread::spawn({
            let key = key.clone();
            move || image_cache::decode_fit(&key, 20, 20)
        })
        .join()
        .unwrap();
        assert!(d.is_ok() && d.full() == (40, 20));
        let img = image_cache::put(&key, d).expect("img");
        assert_eq!((img.w, img.h), (20, 10), "상자에 맞춘 축소본");
        assert!(image_cache::has_fit(&key, 20, 20));
        assert!(
            !image_cache::has_fit(&key, 40, 40),
            "더 큰 상자 = 미스(다시 디코드)"
        );
        let again = image_cache::get_fit(&key, 20, 20).expect("hit");
        assert!(std::rc::Rc::ptr_eq(&again, &img), "디코드 없이 같은 사본");
        let nope = image_cache::decode_fit(&dir.join("none.bmp").to_string_lossy(), 10, 10);
        assert!(!nope.is_ok());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
