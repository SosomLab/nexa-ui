//! **복사 버튼** 부품(nexa-sql `copybtn.rs` 09-23을 공용으로 — nexa-link 12-30 · 사용자 "nexa-ui 기준"): 누르면 ① 눌리는 효과(120 ms)
//! → ② 체크 표시 + 녹색(`theme.ok`) → ③ 복귀 시간(호스트 설정 `ui.copy_feedback_ms` · 기본 2초)이 지나면 복사 아이콘으로 돌아온다.
//!
//! 클립보드는 모른다 — 호스트가 실제로 복사한 **뒤에** [`CopyBtn::press`]를 부른다(실패한 복사에 체크가 뜨지 않게).
//! 자체 타이머 · 스레드 없음: 그리기는 `now`로 순수하게 판정하고, 움직이는 동안 [`CopyBtn::next_tick`]이 다음에 다시 그릴 시각을 준다.
//! 아이콘 = [`glyph`]`(GlyphKind::Copy)`와 [`draw_check_mark`](앱 전용 아이콘 묶음에 기대지 않는다).

use std::time::{Duration, Instant};

use crate::controls::{draw_check_mark, glyph, GlyphKind};
use crate::draw::DrawCtx;
use crate::geom::{Point, Rect};
use crate::theme::{IconImage, Theme};

/// 눌리는 효과 길이(ms).
pub const COPY_PRESS_MS: u64 = 120;
/// 기본 복귀 시간(ms).
pub const COPY_FEEDBACK_MS: u64 = 2000;
/// 복귀 시간의 범위(ms) — 호스트의 설정 검증도 이 값을 쓴다.
pub const COPY_FEEDBACK_MS_MIN: u64 = 300;
/// 복귀 시간의 상한(ms).
pub const COPY_FEEDBACK_MS_MAX: u64 = 10_000;

/// 지금의 모습.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CopyLook {
    /// 평상시(복사 아이콘).
    Idle,
    /// 눌림(안으로 들어감).
    Pressed,
    /// 체크 · 녹색(0 = 방금 · 1 = 복귀 직전).
    Done(f32),
}

/// 복사 버튼 하나.
#[derive(Clone, Debug)]
pub struct CopyBtn {
    rect: Rect,
    hover: bool,
    pressed_at: Option<Instant>,
    feedback: Duration,
    /// 아이콘 옆에 적는 낱말(비면 아이콘만).
    label: String,
}

impl Default for CopyBtn {
    fn default() -> Self {
        Self::new()
    }
}

impl CopyBtn {
    /// 새 버튼(복귀 시간 = 기본).
    #[must_use]
    pub fn new() -> Self {
        Self {
            rect: Rect::default(),
            hover: false,
            pressed_at: None,
            feedback: Duration::from_millis(COPY_FEEDBACK_MS),
            label: String::new(),
        }
    }

    /// 아이콘 옆에 낱말을 적는다 — 아이콘과 낱말이 한 버튼이다(한 줄에 무엇을 복사하는지 다른 버튼이 둘 이상일 때).
    /// 빈 글 = 아이콘만(기본).
    pub fn set_label(&mut self, label: impl Into<String>) {
        self.label = label.into();
    }

    /// 낱말.
    #[must_use]
    pub fn label(&self) -> &str {
        &self.label
    }

    /// 높이 `h`인 버튼에 맞는 넓이 — 아이콘만이면 정사각, 낱말이 있으면 아이콘 + 낱말 + 안쪽 여백.
    pub fn width_for(&self, dc: &mut dyn DrawCtx, h: i32, scale: f32) -> i32 {
        if self.label.is_empty() {
            return h;
        }
        let px = |v: f32| (v * scale).round() as i32;
        h + dc.text_width(&self.label) + px(8.0)
    }

    /// 복귀 시간(범위 밖은 범위로 당긴다).
    pub fn set_feedback_ms(&mut self, ms: u64) {
        self.feedback = Duration::from_millis(ms.clamp(COPY_FEEDBACK_MS_MIN, COPY_FEEDBACK_MS_MAX));
    }

    /// 자리를 정한다(넓이 0 = 그리지 않고 누를 수도 없다).
    pub fn set_rect(&mut self, r: Rect) {
        self.rect = r;
    }

    /// 지금의 자리.
    #[must_use]
    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// 이 점이 버튼 위인가.
    #[must_use]
    pub fn hit(&self, p: Point) -> bool {
        self.rect.w > 0 && self.rect.h > 0 && self.rect.contains(p)
    }

    /// hover 갱신 — 바뀌었으면 `true`(다시 그린다).
    pub fn set_hover(&mut self, on: bool) -> bool {
        let changed = on != self.hover;
        self.hover = on;
        changed
    }

    /// 복사가 됐다 — 눌림 → 체크 → 복귀의 시계를 시작한다.
    pub fn press(&mut self, now: Instant) {
        self.pressed_at = Some(now);
    }

    /// `now`의 모습.
    #[must_use]
    pub fn look(&self, now: Instant) -> CopyLook {
        let Some(t0) = self.pressed_at else {
            return CopyLook::Idle;
        };
        let el = now.saturating_duration_since(t0);
        if el < Duration::from_millis(COPY_PRESS_MS) {
            CopyLook::Pressed
        } else if el < self.feedback {
            CopyLook::Done(el.as_secs_f32() / self.feedback.as_secs_f32())
        } else {
            CopyLook::Idle
        }
    }

    /// 움직이는 중이면 다음에 다시 그릴 시각(눌림 = 매 프레임 · 체크 = 끝나는 시각) · 평상시 `None`.
    #[must_use]
    pub fn next_tick(&self, now: Instant) -> Option<Instant> {
        let t0 = self.pressed_at?;
        match self.look(now) {
            CopyLook::Idle => None,
            CopyLook::Pressed => Some(now + Duration::from_millis(16)),
            CopyLook::Done(_) => Some(t0 + self.feedback),
        }
    }

    /// 그리기 — `alpha` = 담는 쪽의 투명도 · `scale` = 화면 배율. 상자(옅은 배경 + 테두리) + 아이콘.
    pub fn paint(&self, dc: &mut dyn DrawCtx, th: &Theme, alpha: f32, scale: f32, now: Instant) {
        let r = self.rect;
        if r.w <= 0 || r.h <= 0 {
            return;
        }
        let px = |v: f32| (v * scale).round() as i32;
        let look = self.look(now);
        let (bg_color, bg_alpha, border, icon_color, icon_px, inset) = match look {
            CopyLook::Idle => (
                th.text,
                if self.hover { 0.16 } else { 0.06 },
                th.border,
                if self.hover { th.text } else { th.text_dim },
                16.0,
                0,
            ),
            // 눌림 = 배경 진하게 · 아이콘 작게 · 1px 아래로(안으로 들어가는 느낌).
            CopyLook::Pressed => (th.text, 0.30, th.text_dim, th.text, 13.0, px(1.0)),
            // 체크 = 녹색 배경(처음 진하다가 옅어짐) + 녹색 테두리 + 녹색 체크(복사 아이콘의 75%).
            CopyLook::Done(p) => (th.ok, 0.32 * (1.0 - 0.6 * p), th.ok, th.ok, 12.0, 0),
        };
        dc.fill_round_rect_alpha(r, px(3.0), bg_color, bg_alpha * alpha);
        dc.stroke_round_rect_alpha(r, px(3.0), border, 1.0, alpha);
        // 낱말이 있으면 아이콘은 왼쪽의 정사각 칸에, 낱말은 그 오른쪽에(같은 색 — 체크일 때 함께 녹색).
        let cell = if self.label.is_empty() {
            r.w
        } else {
            r.h.min(r.w)
        };
        let sz = px(icon_px)
            .min((cell - px(2.0)).max(1))
            .min((r.h - px(2.0)).max(1));
        let at = Rect::new(r.x + (cell - sz) / 2, r.y + (r.h - sz) / 2 + inset, sz, sz);
        if !self.label.is_empty() {
            let ty = r.y + (r.h - dc.text_height()) / 2 + inset;
            dc.text(r.x + cell, ty, r, &self.label, icon_color);
        }
        if matches!(look, CopyLook::Done(_)) {
            draw_check_mark(dc, at, icon_color);
        } else {
            let ic = glyph(GlyphKind::Copy);
            let img = IconImage::from_alpha_tinted(ic.w, ic.h, &ic.alpha, icon_color.rgb());
            dc.image_scaled(at, &img, r);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 누름 → 120 ms 눌림 → 체크(진척 0→1) → 복귀 시간 뒤 평상시 · 다음 틱 시각 · 설정 범위.
    #[test]
    fn press_then_check_then_back() {
        let mut b = CopyBtn::new();
        b.set_feedback_ms(2000);
        let t0 = Instant::now();
        assert_eq!(b.look(t0), CopyLook::Idle);
        assert_eq!(b.next_tick(t0), None);
        b.press(t0);
        assert_eq!(b.look(t0), CopyLook::Pressed);
        assert_eq!(b.look(t0 + Duration::from_millis(119)), CopyLook::Pressed);
        assert!(matches!(b.look(t0 + Duration::from_millis(120)), CopyLook::Done(p) if p < 0.1));
        assert!(matches!(b.look(t0 + Duration::from_millis(1900)), CopyLook::Done(p) if p > 0.9));
        assert_eq!(
            b.next_tick(t0 + Duration::from_millis(500)),
            Some(t0 + Duration::from_millis(2000))
        );
        assert_eq!(b.look(t0 + Duration::from_millis(2000)), CopyLook::Idle);
        assert_eq!(b.next_tick(t0 + Duration::from_millis(2000)), None);
        b.set_feedback_ms(10);
        assert_eq!(b.feedback, Duration::from_millis(COPY_FEEDBACK_MS_MIN));
        b.set_feedback_ms(99_999);
        assert_eq!(b.feedback, Duration::from_millis(COPY_FEEDBACK_MS_MAX));
    }

    /// 낱말이 붙으면 넓이가 아이콘 칸 + 낱말만큼 늘고, 없으면 정사각이다.
    #[test]
    fn a_label_widens_the_button() {
        let mut b = CopyBtn::new();
        let mut dc = crate::controls::RecordCtx::with_surface(200, 100);
        assert_eq!(b.width_for(&mut dc, 20, 1.0), 20);
        b.set_label("full");
        assert_eq!(b.label(), "full");
        let w = dc.text_width("full");
        assert_eq!(b.width_for(&mut dc, 20, 1.0), 20 + w + 8);
    }

    /// hover는 바뀔 때만 알리고, 자리가 없는 버튼은 눌리지 않는다.
    #[test]
    fn hover_reports_change_only_and_an_empty_button_is_never_hit() {
        let mut b = CopyBtn::new();
        assert!(!b.hit(Point { x: 0, y: 0 }));
        b.set_rect(Rect::new(10, 10, 20, 20));
        assert!(b.hit(Point { x: 15, y: 15 }) && !b.hit(Point { x: 5, y: 5 }));
        assert!(b.set_hover(true));
        assert!(!b.set_hover(true));
        assert!(b.set_hover(false));
    }
}
