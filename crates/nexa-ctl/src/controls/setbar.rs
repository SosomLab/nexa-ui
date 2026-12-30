//! 설정 창의 아래 막대와 카드 표시 판정 — nexa-dir3 `prefs_win` · nexa-sql 설정 창 · nexa-link `nlink-ui`가
//! 각자 갖고 있던 것을 공용 부품으로 올렸다(nexa-link 사용자 요청 2026-12-31).
//!
//! - [`SettingsBar`] = 왼쪽에 스위치 둘(고급 · 변경 — 글 폭에 맞는 너비) + 오른쪽 끝에 붙는 같은 폭의 버튼 줄.
//!   글은 호스트가 준다(i18n은 호스트 몫) · 버튼의 수와 차례도 호스트가 정한다(보통 내보내기 · 가져오기 ·
//!   JSON 편집 · 닫기). 창이 좁아 스위치와 겹치는 버튼은 놓지 않는다(놓이지 않은 버튼은 누를 수 없다).
//! - [`card_pass`] = 카드 하나를 보일지의 판정(순수) · [`PassTally`] = 그 결과를 세어 카드 위 안내 줄
//!   ([`SetNote`] — "고급 N개 숨김" · "바뀐 것이 없음")을 고른다 · [`paint_note`] = 그 줄을 그린다.
//! - 치수는 nexa-dir3 설정 창의 값이다: 막대 높이 28 · 버튼 96 · 사이 8(논리 px).

use super::{Button, Control, LabelSide, Switch};
use crate::draw::DrawCtx;
use crate::event::InputEvent;
use crate::geom::Rect;
use crate::theme::Theme;
use crate::widget::{Invalidations, Widget};

/// 막대의 높이(논리 px).
pub const BAR_H: i32 = 28;
/// 버튼 하나의 폭(논리 px).
pub const BAR_BTN_W: i32 = 96;
/// 버튼 사이(논리 px).
pub const BAR_GAP: i32 = 8;
/// 스위치의 글 뒤 여백 · 두 스위치 사이(논리 px).
const SWITCH_PAD: i32 = 8;
const SWITCH_GAP: i32 = 12;

/// 카드를 보일 것인가([`card_pass`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardPass {
    /// 보인다.
    Show,
    /// 고급 항목이고 고급 스위치가 꺼져 있다(안내 줄에 센다).
    HiddenAdvanced,
    /// "변경" 보기인데 바뀐 항목이 아니다.
    HiddenUnchanged,
}

/// 카드 표시 판정(순수): "변경"이 켜져 있으면 바뀐 키만 보이고 고급 여부는 보지 않는다 · 꺼져 있으면 고급 항목은
/// 고급 스위치가 켜져 있을 때만 보인다.
///
/// `in_changed_set` = 이 카드의 키가 "변경"을 켠 순간의 바뀐 키 집합에 있는가(호스트가 쥔다 — 켠 뒤에 값을
/// 기본값으로 되돌려도 보던 카드가 사라지지 않게 켜는 순간의 집합을 고정해 두는 것이 세 앱의 관례다).
pub const fn card_pass(
    changed_on: bool,
    in_changed_set: bool,
    adv_on: bool,
    is_adv: bool,
) -> CardPass {
    if changed_on {
        if in_changed_set {
            CardPass::Show
        } else {
            CardPass::HiddenUnchanged
        }
    } else if is_adv && !adv_on {
        CardPass::HiddenAdvanced
    } else {
        CardPass::Show
    }
}

/// 카드 위 안내 줄에 적을 것(글은 호스트가 제 언어로 적는다).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SetNote {
    /// 적을 것이 없다(줄이 자리를 잡지 않는다).
    None,
    /// 고급 항목 N개가 숨어 있다 — "고급을 켜세요".
    AdvancedHidden(usize),
    /// "변경" 보기인데 기본값과 다른 설정이 없다.
    NothingChanged,
}

/// 판정 결과를 센 것.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PassTally {
    /// 보이는 카드.
    pub shown: usize,
    /// 고급이라 숨은 카드.
    pub hidden_advanced: usize,
    /// 바뀌지 않아 숨은 카드.
    pub hidden_unchanged: usize,
}

impl PassTally {
    /// 판정들을 센다.
    pub fn of(passes: impl IntoIterator<Item = CardPass>) -> Self {
        let mut tally = Self::default();
        for pass in passes {
            match pass {
                CardPass::Show => tally.shown += 1,
                CardPass::HiddenAdvanced => tally.hidden_advanced += 1,
                CardPass::HiddenUnchanged => tally.hidden_unchanged += 1,
            }
        }
        tally
    }

    /// 안내 줄: "변경" 보기에 보일 것이 없으면 그것이 먼저, 아니면 숨은 고급 항목의 수.
    pub const fn note(&self, changed_on: bool) -> SetNote {
        if changed_on && self.shown == 0 {
            SetNote::NothingChanged
        } else if self.hidden_advanced > 0 {
            SetNote::AdvancedHidden(self.hidden_advanced)
        } else {
            SetNote::None
        }
    }
}

/// 안내 줄을 `row`의 맨 위에 흐린 글로 그리고, 그 줄이 차지한 높이(아래 여백까지 · 물리 px)를 돌려준다.
/// `text_h` = 지금 글꼴의 줄 높이. 글꼴은 호스트가 골라 둔다.
pub fn paint_note(
    ctx: &mut dyn DrawCtx,
    theme: &Theme,
    row: Rect,
    text_h: i32,
    scale: f32,
    text: &str,
) -> i32 {
    let px = |v: i32| scaled(v, scale);
    let line = Rect::new(row.x, row.y, row.w.max(1), text_h);
    ctx.push_clip(line);
    ctx.text(line.x + px(4), line.y + px(2), line, text, theme.text_dim);
    ctx.pop_clip();
    text_h + px(10)
}

#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
fn scaled(logical: i32, scale: f32) -> i32 {
    (logical as f32 * scale).round() as i32
}

/// 설정 창의 아래 막대 — 스위치 둘(고급 · 변경)과 버튼 줄.
///
/// 쓰는 차례: 그릴 때마다 [`place`](Self::place)(글 폭을 재야 해서 `DrawCtx`가 든다) → [`paint`](Self::paint) ·
/// 마우스 입력은 [`on_event`](Self::on_event) → [`take_advanced`](Self::take_advanced) ·
/// [`take_changed`](Self::take_changed) · [`take_clicked`](Self::take_clicked)로 거둔다 ·
/// 시각은 [`tick`](Self::tick).
pub struct SettingsBar {
    advanced: Switch,
    changed: Switch,
    buttons: Vec<Button>,
}

impl std::fmt::Debug for SettingsBar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsBar")
            .field("advanced", &self.advanced.is_on())
            .field("changed", &self.changed.is_on())
            .field("buttons", &self.buttons.len())
            .finish()
    }
}

impl SettingsBar {
    /// 스위치 둘의 글과 버튼들의 글(왼쪽에서 오른쪽 차례)로 만든다. 스위치는 둘 다 꺼져 있다.
    pub fn new(advanced: &str, changed: &str, buttons: &[&str]) -> Self {
        Self {
            advanced: Switch::new(advanced, false).with_label_side(LabelSide::Right),
            changed: Switch::new(changed, false).with_label_side(LabelSide::Right),
            buttons: buttons.iter().map(|label| Button::new(*label)).collect(),
        }
    }

    /// 글을 바꾼다(언어가 바뀌었을 때) — 버튼은 있는 만큼만 바꾼다. 켜짐 · 꺼짐은 그대로다.
    pub fn set_labels(&mut self, advanced: &str, changed: &str, buttons: &[&str]) {
        self.advanced.set_label(advanced);
        self.changed.set_label(changed);
        for (button, label) in self.buttons.iter_mut().zip(buttons) {
            button.set_label(*label);
        }
    }

    /// 막대의 높이(물리 px).
    pub fn height(scale: f32) -> i32 {
        scaled(BAR_H, scale)
    }

    /// 고급 스위치가 켜져 있는가.
    pub fn advanced(&self) -> bool {
        self.advanced.is_on()
    }

    /// 고급 스위치를 맞춘다(저장해 둔 값 — 알림은 나지 않는다).
    pub fn set_advanced(&mut self, on: bool) {
        self.advanced.set_on(on);
        let _ = self.advanced.take_toggled();
    }

    /// "변경" 스위치가 켜져 있는가.
    pub fn changed(&self) -> bool {
        self.changed.is_on()
    }

    /// "변경" 스위치를 맞춘다(알림은 나지 않는다).
    pub fn set_changed(&mut self, on: bool) {
        self.changed.set_on(on);
        let _ = self.changed.take_toggled();
    }

    /// 사용자가 고급 스위치를 눌렀으면 새 값(한 번만).
    pub fn take_advanced(&mut self) -> Option<bool> {
        self.advanced.take_toggled()
    }

    /// 사용자가 "변경" 스위치를 눌렀으면 새 값(한 번만).
    pub fn take_changed(&mut self) -> Option<bool> {
        self.changed.take_toggled()
    }

    /// 눌린 버튼의 차례(만들 때 준 글의 차례 · 한 번만).
    pub fn take_clicked(&mut self) -> Option<usize> {
        let mut clicked = None;
        for (i, button) in self.buttons.iter_mut().enumerate() {
            // 모두 거둔다(한 입력에 둘이 눌릴 수는 없지만 남겨 두지 않는다).
            if button.take_clicked() && clicked.is_none() {
                clicked = Some(i);
            }
        }
        clicked
    }

    /// 고급 스위치의 자리(마지막 [`place`](Self::place)).
    pub fn advanced_bounds(&self) -> Rect {
        self.advanced.bounds()
    }

    /// "변경" 스위치의 자리.
    pub fn changed_bounds(&self) -> Rect {
        self.changed.bounds()
    }

    /// `i`번째 버튼의 자리(놓이지 않았으면 빈 사각형 · 없는 차례면 `None`).
    pub fn button_bounds(&self, i: usize) -> Option<Rect> {
        self.buttons.get(i).map(Widget::bounds)
    }

    /// 버튼의 수.
    pub fn button_count(&self) -> usize {
        self.buttons.len()
    }

    /// `row`(막대 한 줄 — 높이는 보통 [`height`](Self::height))에 놓는다: 스위치는 왼쪽부터 글 폭만큼,
    /// 버튼은 오른쪽 끝에 붙여 같은 폭으로. 스위치와 겹치는 버튼은 놓지 않는다.
    pub fn place(&mut self, ctx: &mut dyn DrawCtx, row: Rect, scale: f32) {
        let px = |v: i32| scaled(v, scale);
        let mut inv = Invalidations::default();
        let mut x = row.x;
        for switch in [&mut self.advanced, &mut self.changed] {
            switch.set_scale(scale);
            let width = switch.wanted_width(ctx) + px(SWITCH_PAD);
            switch.set_bounds(Rect::new(x, row.y, width, row.h), &mut inv);
            x += width + px(SWITCH_GAP);
        }
        let (bw, gap) = (px(BAR_BTN_W), px(BAR_GAP));
        let n = i32::try_from(self.buttons.len()).unwrap_or(i32::MAX);
        let mut bx = row.right() - n * bw - (n - 1).max(0) * gap;
        for button in &mut self.buttons {
            button.set_scale(scale);
            let at = if bx >= x {
                Rect::new(bx, row.y, bw, row.h)
            } else {
                Rect::new(0, 0, 0, 0)
            };
            button.set_bounds(at, &mut inv);
            bx += bw + gap;
        }
    }

    /// 그린다(놓이지 않은 버튼은 그리지 않는다).
    pub fn paint(&self, ctx: &mut dyn DrawCtx, theme: &Theme) {
        self.advanced.paint(ctx, theme);
        self.changed.paint(ctx, theme);
        for button in &self.buttons {
            if button.bounds().w > 0 {
                button.paint(ctx, theme);
            }
        }
    }

    /// 마우스 입력을 넘긴다(키는 받지 않는다 — 막대의 것은 눌러서만 쓴다 · 누른 버튼에 포커스 테를 남기지 않는다).
    pub fn on_event(&mut self, ev: &InputEvent, inv: &mut Invalidations) {
        if !matches!(
            ev,
            InputEvent::MouseDown { .. }
                | InputEvent::MouseUp { .. }
                | InputEvent::MouseMove { .. }
        ) {
            return;
        }
        self.advanced.on_event(ev, inv);
        self.changed.on_event(ev, inv);
        for button in &mut self.buttons {
            if button.bounds().w > 0 {
                button.on_event(ev, inv);
            }
            button.set_focused(false);
        }
    }

    /// 버튼의 hover 페이드에 시각을 흘린다 — 다시 그려야 하면 `true`.
    pub fn tick(&mut self, now_ms: u64) -> bool {
        let mut moved = false;
        for button in &mut self.buttons {
            moved |= button.tick(now_ms);
        }
        moved
    }

    /// 움직이는 중인가(호스트가 시각을 계속 줄지).
    pub fn is_animating(&self) -> bool {
        self.buttons.iter().any(Button::is_animating)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::RecordCtx;

    fn click(bar: &mut SettingsBar, at: Rect) {
        let (x, y) = (at.x + at.w / 2, at.y + at.h / 2);
        let mut inv = Invalidations::default();
        bar.on_event(
            &InputEvent::MouseDown {
                x,
                y,
                shift: false,
                primary: false,
            },
            &mut inv,
        );
        bar.on_event(&InputEvent::MouseUp { x, y }, &mut inv);
    }

    /// 판정: 조건마다 결과를 혼자 바꾸는 쌍(MC/DC).
    #[test]
    fn card_pass_changed_view_ignores_advanced_and_advanced_hides_only_when_off() {
        assert_eq!(
            card_pass(false, false, false, true),
            CardPass::HiddenAdvanced
        );
        assert_eq!(card_pass(false, false, true, true), CardPass::Show);
        assert_eq!(card_pass(false, false, false, false), CardPass::Show);
        assert_eq!(
            card_pass(true, false, true, false),
            CardPass::HiddenUnchanged
        );
        assert_eq!(card_pass(true, true, false, true), CardPass::Show);
        assert_eq!(
            card_pass(true, false, false, true),
            CardPass::HiddenUnchanged
        );
        // 켜져 있지 않으면 집합은 보지 않는다.
        assert_eq!(
            card_pass(false, true, false, true),
            CardPass::HiddenAdvanced
        );
    }

    #[test]
    fn the_tally_picks_the_note() {
        let tally = PassTally::of([
            CardPass::Show,
            CardPass::HiddenAdvanced,
            CardPass::HiddenAdvanced,
            CardPass::HiddenUnchanged,
        ]);
        assert_eq!(
            (tally.shown, tally.hidden_advanced, tally.hidden_unchanged),
            (1, 2, 1)
        );
        assert_eq!(tally.note(false), SetNote::AdvancedHidden(2));
        assert_eq!(PassTally::of([CardPass::Show]).note(false), SetNote::None);
        // "변경" 보기에 보일 것이 없으면 그것이 먼저다.
        let none = PassTally::of([CardPass::HiddenUnchanged, CardPass::HiddenAdvanced]);
        assert_eq!(none.note(true), SetNote::NothingChanged);
        assert_eq!(none.note(false), SetNote::AdvancedHidden(1));
        assert_eq!(PassTally::default().note(false), SetNote::None);
    }

    #[test]
    fn switches_sit_left_buttons_right_and_each_reports_once() {
        let mut bar = SettingsBar::new(
            "Advanced",
            "Changed",
            &["Export", "Import", "Edit", "Close"],
        );
        let mut dc = RecordCtx::with_surface(900, 400);
        let row = Rect::new(12, 360, 876, SettingsBar::height(1.0));
        bar.place(&mut dc, row, 1.0);
        bar.paint(&mut dc, &Theme::light());
        for label in ["Advanced", "Changed", "Export", "Import", "Edit", "Close"] {
            assert!(dc.texts.iter().any(|(_, _, _, s)| s == label), "{label}");
        }
        // 스위치: 왼쪽 끝부터 · 서로 겹치지 않는다. 버튼: 같은 폭 · 사이 8 · 마지막이 오른쪽 끝.
        let (a, c) = (bar.advanced_bounds(), bar.changed_bounds());
        assert!(a.x == row.x && c.x >= a.right() && a.h == BAR_H);
        let rects: Vec<Rect> = (0..4).filter_map(|i| bar.button_bounds(i)).collect();
        assert_eq!(rects.len(), bar.button_count());
        assert_eq!(rects[3].right(), row.right());
        for pair in rects.windows(2) {
            assert_eq!(pair[1].x - pair[0].right(), BAR_GAP);
            assert_eq!(pair[0].w, BAR_BTN_W);
        }
        assert!(rects[0].x >= c.right());
        assert!(bar.button_bounds(4).is_none());
        // 누르면 한 번만 알린다.
        click(&mut bar, a);
        assert_eq!(bar.take_advanced(), Some(true));
        assert!(bar.advanced() && bar.take_advanced().is_none() && bar.take_changed().is_none());
        click(&mut bar, c);
        assert_eq!(bar.take_changed(), Some(true));
        click(&mut bar, rects[2]);
        assert_eq!(bar.take_clicked(), Some(2));
        assert!(bar.take_clicked().is_none());
        // 맞춰 넣은 값은 알림을 내지 않는다.
        bar.set_advanced(false);
        bar.set_changed(false);
        assert!(!bar.advanced() && !bar.changed());
        assert!(bar.take_advanced().is_none() && bar.take_changed().is_none());
        // 글만 바꾼다.
        bar.set_labels("고급", "변경", &["내보내기"]);
        let mut dc = RecordCtx::with_surface(900, 400);
        bar.place(&mut dc, row, 1.0);
        bar.paint(&mut dc, &Theme::light());
        assert!(dc.texts.iter().any(|(_, _, _, s)| s == "고급"));
        assert!(dc.texts.iter().any(|(_, _, _, s)| s == "Import"));
    }

    /// 좁은 창: 스위치와 겹치는 버튼은 놓이지 않고 눌리지도 않는다.
    #[test]
    fn buttons_that_would_cover_the_switches_are_not_placed() {
        let mut bar = SettingsBar::new(
            "Advanced",
            "Changed",
            &["Export", "Import", "Edit", "Close"],
        );
        let mut dc = RecordCtx::with_surface(420, 200);
        let row = Rect::new(12, 160, 396, SettingsBar::height(1.0));
        bar.place(&mut dc, row, 1.0);
        bar.paint(&mut dc, &Theme::light());
        let first = bar.button_bounds(0).expect("first");
        let last = bar.button_bounds(3).expect("last");
        assert!(first.w == 0 && last.w == BAR_BTN_W && last.right() == row.right());
        assert!(!dc.texts.iter().any(|(_, _, _, s)| s == "Export"));
        // 놓이지 않은 버튼이 있었을 자리를 눌러도(스위치 위) 버튼은 눌리지 않는다.
        let switch = bar.advanced_bounds();
        click(&mut bar, switch);
        assert!(bar.take_clicked().is_none() && bar.take_advanced() == Some(true));
        // 배율이 오르면 치수도 오른다.
        assert_eq!(SettingsBar::height(1.5), 42);
    }

    #[test]
    fn the_note_is_dim_and_reports_its_height() {
        let mut dc = RecordCtx::with_surface(400, 200);
        let theme = Theme::light();
        let used = paint_note(
            &mut dc,
            &theme,
            Rect::new(100, 12, 280, 60),
            16,
            1.0,
            "2 hidden",
        );
        assert_eq!(used, 26);
        let at = dc
            .texts
            .iter()
            .position(|(_, _, _, s)| s == "2 hidden")
            .expect("drawn");
        assert_eq!((dc.texts[at].0, dc.texts[at].1), (104, 14));
        assert_eq!(dc.text_colors[at], theme.text_dim);
    }
}
