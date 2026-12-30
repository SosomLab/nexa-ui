//! 커스텀 컨트롤 툴킷 — **공통 베이스 + 개별 컨트롤**(DR-6 · 사용자 요청 08-08).
//!
//! OS 위젯을 쓰지 않고([DR-6]) 전 플랫폼 동일 UI를 그린다. 모든 컨트롤이 [`ControlBase`]를
//! **컴포지션**하고 [`Control`] 트레이트의 **기본 메서드**로 공통 기능을 상속한다(Rust엔 상속이
//! 없으므로 lib.rs가 말하는 `WidgetBase` 방식 — 베이스 필드 + 트레이트 기본 구현 전파).
//!
//! ## 모든 컨트롤이 공통으로 얻는 것
//!
//! - **포커스 링** — 선택(키보드 포커스) 시 **밝은 반투명 테두리**([`Theme::focus_ring`])로 식별.
//! - **창 활성 상태**(`active`) — 창이 포커스를 잃으면 강조색을 무채로 낮춘다(macOS 관례).
//! - **도움말** — `help` 상세 설명 + `show_help`(Y) → 컨트롤 옆 **"?" 배지**, 누르면 **툴팁**.
//!
//! 새 컨트롤 = [`ControlBase`] 필드 1개 + [`Control`] 구현 2줄(`base`/`base_mut`)이면 이 전부를
//! 물려받는다(확장 용이 — 사용자 요청).

pub mod busy;
pub mod button;
pub mod carousel;
pub mod checkbox;
pub mod colorpanel;
pub mod colorpick;
pub mod combo;
pub mod copybtn;
pub mod ctxmenu;
mod editmenu;
pub mod flash;
pub mod glyphs;
pub mod icondrop;
pub mod listedit;
pub mod palette;
pub mod posdrop;
pub mod posgrid;
pub mod progress;
pub mod pulldown;
pub mod radio;
pub mod scroll;
pub mod searchbox;
pub mod setbar;
pub mod setcard;
pub mod splitter;
pub mod statusbar;
pub mod svgicon;
pub mod switch;
pub mod tabbar;
pub mod textbox;
pub mod timeout_button;
pub mod toast;
pub mod toolbar;
pub mod tooldock;
pub mod tooltip;
pub mod tree;

pub use button::{
    default_click_guard_ms, set_default_click_guard_ms, Button, ButtonMode, ButtonTone, ImageFit,
};
pub use carousel::Carousel;
pub use checkbox::Checkbox;
pub use colorpanel::{rgba_from_hex, rgba_to_hex, ColorPanel};
pub use colorpick::ColorPicker;
pub use combo::{CheckCombo, Choose, ChoosePicker, Combo, ComboControl, ComboItem, PopupHit};
pub use copybtn::{
    CopyBtn, CopyLook, COPY_FEEDBACK_MS, COPY_FEEDBACK_MS_MAX, COPY_FEEDBACK_MS_MIN, COPY_PRESS_MS,
};
pub use ctxmenu::{menu_icons_enabled, set_menu_icons, ContextMenu, CtxItem, MenuIcon};
pub use editmenu::{set_edit_menu_decor, EditMenu, EditMenuAction, EditMenuCaps, EditMenuDecor};
pub use flash::{Flash, FlashTone};
pub use glyphs::{glyph, GlyphKind};
pub use icondrop::{IconDropItem, IconDropdown};
pub use listedit::ListEditor;
pub use palette::{
    fuzzy_score, rank, Palette, PaletteAction, PaletteItem, PaletteStrings, PALETTE_MAX_ROWS,
};
pub use posdrop::PositionDropdown;
pub use posgrid::PositionPicker;
pub use progress::{allocate_widths, SegItem, SegProgress, SegStatus, SEG_PALETTE};
pub use pulldown::{MenuBar, MenuDef, MenuEntry};
pub use radio::{RadioGroup, RadioOption};
pub use scroll::{
    fast_scroll, set_fast_scroll, FastScroll, HudStyle, ScrollAccel, ScrollBars, SpeedHud, TextHud,
};
pub use searchbox::{SearchBox, SearchEvent, SearchToggle};
pub use setbar::{card_pass, paint_note, CardPass, PassTally, SetNote, SettingsBar};
pub use setcard::{query_hit, wrap_words, CardPlace, CardTone, SetCard};
pub use splitter::{SplitAxis, SplitBand, SplitEvent, Splitter};
pub use statusbar::{StatusBar, StatusMarker, StatusPart, StatusSeg};
pub use switch::Switch;
pub use tooltip::Tooltip;
/// 스위치 켜짐 색(초록) — 다른 컨트롤의 "켜짐"을 스위치와 같은 색으로 맞출 때(134차 · 툴바 토글).
pub const SWITCH_ON: crate::theme::Color = switch::ON_GREEN;
pub use tabbar::{ScrollButtons, TabAction, TabBadge, TabBar};
pub use toast::{bar_remaining, life_alpha, ToastKind, Toasts};
pub mod pairs;
pub use busy::{busy_style, set_busy_style, BusyRing, BusyState, BusyStyle};
pub use pairs::{Pair, PairKind, PairOpts, PairTable};
pub use textbox::{
    diff_lines, hangul_app_compose, set_hangul_app_compose, AutoIndent, BracketOpts, DiffKind,
    EditCtxAction, IndentRules, LinkLine, LinkStyle, OccurrenceStyle, PreparedText, TextBox,
    WhitespaceMode, WhitespaceStyle,
};
pub use timeout_button::{FiredBy, TimeoutButton};
pub use toolbar::{DropClick, SoftStates, ToolIcon, ToolItem, ToolTone, Toolbar, DEFAULT_ICON};
pub use tooldock::{DockAction, DockLayout, DockSide, ToolDock, ToolGroup};
pub use tree::{FlatRow, GridColumn, TreeControl, TreeGrid, TreeModel, TreeNode, TreeView};

use crate::draw::{DrawCtx, FontSlot};
use crate::geom::{Point, Rect};

/// 컨트롤 크기 배율(체크·스위치·옵션박스 글리프 — 08-11 사용자 요청) —
/// f32 비트를 원자적으로 보관(스크롤바 숨김 지연과 같은 전역 설정 문법).
/// 기본 1.0(= 현재 크기) · 설정 `ui.control_size` s/m/l/xl → 0.8/1.0/1.3/1.6.
static CTL_SIZE_MULT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x3F80_0000); // 1.0f32 비트

/// 배율 지정(호스트 — 설정 적용·부팅 반영).
pub fn set_control_size_mult(m: f32) {
    CTL_SIZE_MULT.store(m.to_bits(), std::sync::atomic::Ordering::Relaxed);
}

/// 현재 배율.
#[must_use]
pub fn control_size_mult() -> f32 {
    f32::from_bits(CTL_SIZE_MULT.load(std::sync::atomic::Ordering::Relaxed))
}

/// 설정 코드(s/m/l/xl) → 배율. 미지 값은 기본 1.0(관용).
#[must_use]
pub fn control_size_mult_from_code(code: &str) -> f32 {
    match code {
        "s" => 0.8,
        "l" => 1.3,
        "xl" => 1.6,
        _ => 1.0,
    }
}

/// 컨트롤 내장 문자열 키(우클릭 편집 메뉴 — 08-14 라이브러리화 준비).
/// 컨트롤은 앱의 i18n을 모른다(DR-21 이음새) — 호스트가 부팅 시 공급자를 주입하고,
/// 미주입 기본은 영어다. 공급자가 앱 i18n의 `t()`를 부르면 언어 전환도 자동 반영된다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CtlMsg {
    /// 전체 선택.
    CtxSelectAll,
    /// 복사.
    CtxCopy,
    /// 잘라내기.
    CtxCut,
    /// 붙여넣기.
    CtxPaste,
}

/// 기본(영어) 라벨 — 라이브러리 단독 사용·주입 전 폴백.
fn ctl_label_default(m: CtlMsg) -> &'static str {
    match m {
        CtlMsg::CtxSelectAll => "Select All",
        CtlMsg::CtxCopy => "Copy",
        CtlMsg::CtxCut => "Cut",
        CtlMsg::CtxPaste => "Paste",
    }
}

/// 라벨 공급자(1회 주입 — `set_control_size_mult`와 같은 전역 설정 문법).
static CTL_LABELS: std::sync::OnceLock<fn(CtlMsg) -> &'static str> = std::sync::OnceLock::new();

/// 라벨 공급자 주입(호스트 부팅 1회 — 이후 호출은 무시).
pub fn set_ctl_labels(f: fn(CtlMsg) -> &'static str) {
    let _ = CTL_LABELS.set(f);
}

/// 현재 라벨(주입 공급자 → 기본 영어 순).
#[must_use]
pub fn ctl_label(m: CtlMsg) -> &'static str {
    CTL_LABELS.get().copied().unwrap_or(ctl_label_default)(m)
}

/// 논리 px에 컨트롤 크기 배율 적용(글리프 치수 전용 — 행 높이·여백은 그대로).
#[must_use]
pub fn ctl_size(logical: i32) -> i32 {
    #[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
    let v = (logical as f32 * control_size_mult()).round() as i32;
    v.max(1)
}
use crate::theme::{Color, Theme};

/// 선행 아이콘 변 크기(논리 px) — **콤보/Choose/트리/버튼 공용 단일 원천**(크기 드리프트 방지).
pub const LEADING_ICON: i32 = 13;

/// 외곽 테두리 설정 — 두께(논리 px · 소수 가능 예: 0.5)·색·투명도(0..=1). 두께 ≤0 = 없음(기본).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BorderSpec {
    /// 두께(논리 px). 0 이하면 그리지 않는다. 0.5 같은 소수도 허용(SDF AA 얇은 선).
    pub width: f32,
    /// 색.
    pub color: Color,
    /// 불투명도(0.0~1.0).
    pub alpha: f32,
}

impl Default for BorderSpec {
    fn default() -> Self {
        Self {
            width: 0.0,
            color: Color::from_rgb(0x36, 0x3C, 0x46),
            alpha: 1.0,
        }
    }
}

impl BorderSpec {
    /// (두께, 색, 투명도)로 만든다.
    #[must_use]
    pub fn new(width: f32, color: Color, alpha: f32) -> Self {
        Self {
            width,
            color,
            alpha: alpha.clamp(0.0, 1.0),
        }
    }
}

/// 가로 정렬 — **전 컨트롤 공통**([`ControlBase`] 상속 · 콘텐츠 배치 기준).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum HAlign {
    /// 왼쪽.
    Left,
    /// 가운데(기본 — 현행 시각 유지).
    #[default]
    Center,
    /// 오른쪽.
    Right,
}

/// 세로 정렬 — **전 컨트롤 공통**([`ControlBase`] 상속).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum VAlign {
    /// 위.
    Top,
    /// 세로 중앙(기본).
    #[default]
    Center,
    /// 아래.
    Bottom,
}

/// 라벨 위치 옵션 — 컨트롤 본체 기준(사용자 요청: 체크만/좌/우).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum LabelSide {
    /// 라벨 없음(컨트롤만).
    None,
    /// 왼쪽.
    Left,
    /// 오른쪽(기본 — 체크박스 관례).
    #[default]
    Right,
}

/// 모든 커스텀 컨트롤이 컴포지션하는 공통 상태.
#[derive(Clone, Debug)]
pub struct ControlBase {
    /// 컨트롤 경계(창 클라이언트 좌표).
    pub bounds: Rect,
    /// 배율(고DPI). 논리 → 물리 변환에 곱한다.
    pub scale: f32,
    /// 키보드 포커스(→ 포커스 링).
    pub focused: bool,
    /// 창 활성(→ 강조색 강도 · macOS 관례).
    pub active: bool,
    /// 사용 가능(기본 참). 거짓 = 흐리게 · 입력 무시(선택 항목이 없을 때의 Details/Delete 등 · nexa-sql 사용자 09-14).
    pub enabled: bool,
    /// 상세 설명(도움말 툴팁 내용).
    pub help: Option<String>,
    /// 도움말 기능 사용 여부(Y = "?" 배지 표시).
    pub show_help: bool,
    /// 툴팁이 현재 열려 있는가(런타임).
    pub help_open: bool,
    /// 콘텐츠 가로 정렬(전 컨트롤 상속 — 각 컨트롤이 배치에 반영).
    pub halign: HAlign,
    /// 콘텐츠 세로 정렬(전 컨트롤 상속).
    pub valign: VAlign,
    /// **직전 확정값**(전 컨트롤 공통 · 08-20 — 검증 실패 시 원복용).
    /// 값을 새로 확정하기 직전에 [`Control::note_value`]로 기록하고, 검증에
    /// 실패하면 [`Control::last_value`]로 되돌린다. 문자열 표현으로 통일한다
    /// (컨트롤마다 값 타입이 달라도 확정값은 전부 직렬화 가능 — 설정 레지스트리
    /// 규약과 동일).
    pub last_value: Option<String>,
}

impl Default for ControlBase {
    fn default() -> Self {
        Self {
            bounds: Rect::default(),
            scale: 1.0,
            focused: false,
            active: true,
            enabled: true,
            help: None,
            show_help: false,
            help_open: false,
            halign: HAlign::default(),
            valign: VAlign::default(),
            last_value: None,
        }
    }
}

/// 커스텀 컨트롤 공통 트레이트 — 기본 메서드로 포커스/활성/도움말을 **상속**시킨다.
///
/// 구현체는 [`Control::base`]/[`Control::base_mut`] 둘만 제공하면 나머지를 전부 물려받는다.
pub trait Control: crate::widget::Widget {
    /// 공통 베이스 참조(구현 필수).
    fn base(&self) -> &ControlBase;
    /// 공통 베이스 가변 참조(구현 필수).
    fn base_mut(&mut self) -> &mut ControlBase;

    /// 논리 → 물리 px(배율 적용).
    fn s(&self, logical: i32) -> i32 {
        (logical as f32 * self.base().scale).round() as i32
    }

    /// 키보드 포커스 지정.
    ///
    /// ⚠️ 도움말 툴팁은 여기서 닫지 않는다 — 바깥 클릭 닫기는 [`Control::handle_help_click`]이
    /// 담당한다. 호스트가 클릭마다 포커스를 재계산하는 구조에서 "?" 배지는 컨트롤 bounds
    /// 밖이라, 여기서 닫으면 "닫기→토글" 순서가 되어 재클릭 닫기가 영원히 무효화된다(08-09).
    /// 사용 가능 여부 — 거짓이면 컨트롤은 흐리게 그리고 입력을 무시한다(구현체가 존중).
    fn set_enabled(&mut self, on: bool) {
        self.base_mut().enabled = on;
        if !on {
            self.base_mut().focused = false;
        }
    }

    #[must_use]
    fn is_enabled(&self) -> bool {
        self.base().enabled
    }

    fn set_focused(&mut self, on: bool) {
        self.base_mut().focused = on;
    }
    /// 키보드 포커스 여부.
    fn is_focused(&self) -> bool {
        self.base().focused
    }
    /// 창 활성 지정(비활성 시 강조 무채화).
    fn set_active(&mut self, on: bool) {
        self.base_mut().active = on;
    }
    /// 창 활성 여부.
    fn is_active(&self) -> bool {
        self.base().active
    }
    /// 배율 지정.
    fn set_scale(&mut self, scale: f32) {
        self.base_mut().scale = scale.max(0.5);
    }

    /// 가로 정렬 지정(전 컨트롤 공통).
    fn set_halign(&mut self, a: HAlign) {
        self.base_mut().halign = a;
    }
    /// 가로 정렬.
    fn halign(&self) -> HAlign {
        self.base().halign
    }
    /// 세로 정렬 지정(전 컨트롤 공통).
    fn set_valign(&mut self, a: VAlign) {
        self.base_mut().valign = a;
    }
    /// 세로 정렬.
    fn valign(&self) -> VAlign {
        self.base().valign
    }

    /// 세로 정렬 y 계산 — `area` 안에 높이 `item_h` 항목을 [`VAlign`]대로 놓는다(여백 `pad`).
    fn align_y(&self, area: Rect, item_h: i32, pad: i32) -> i32 {
        match self.valign() {
            VAlign::Top => area.y + pad,
            VAlign::Center => area.y + (area.h - item_h) / 2,
            VAlign::Bottom => area.bottom() - pad - item_h,
        }
    }

    /// 도움말 내용 지정.
    fn set_help(&mut self, help: impl Into<String>) {
        self.base_mut().help = Some(help.into());
    }
    /// 도움말 기능 사용 여부(Y/N).
    fn set_show_help(&mut self, on: bool) {
        self.base_mut().show_help = on;
        if !on {
            self.base_mut().help_open = false;
        }
    }
    /// "?" 배지가 지금 그려지는가(도움말 사용 + 내용 있음).
    fn has_help_badge(&self) -> bool {
        self.base().show_help && self.base().help.is_some()
    }
    /// 툴팁 열림/닫힘 토글.
    fn toggle_help(&mut self) {
        let b = self.base_mut();
        b.help_open = !b.help_open;
    }

    /// 직전 확정값 기록(전 컨트롤 공통 · 08-20) — **새 값을 확정하기 직전에**
    /// 현재 값을 넘겨 직전값을 남긴다. 검증 실패 원복([`Control::last_value`])의
    /// 짝이며, 호스트의 커밋 경로가 부른다(컨트롤 내부 편집 중간값은 기록하지
    /// 않는다 — 직전값 = 마지막으로 **유효했던** 확정값).
    fn note_value(&mut self, v: impl Into<String>) {
        self.base_mut().last_value = Some(v.into());
    }
    /// 직전 확정값(검증 실패 시 원복 대상). 확정 이력이 없으면 None.
    fn last_value(&self) -> Option<&str> {
        self.base().last_value.as_deref()
    }

    /// 강조색(창 활성 = accent · 비활성 = 무채) — 컨트롤 공통 색 규칙.
    fn accent_now(&self, theme: &Theme) -> Color {
        if self.is_active() {
            theme.accent
        } else {
            theme.text_dim
        }
    }

    /// **포커스 링** — `around`(컨트롤 본체) 바깥에 밝은 반투명 테두리를 그린다(선택 식별).
    fn draw_focus_ring(&self, ctx: &mut dyn DrawCtx, theme: &Theme, around: Rect) {
        if !self.is_focused() {
            return;
        }
        let pad = self.s(2).max(2);
        let ring = Rect::new(
            around.x - pad,
            around.y - pad,
            around.w + pad * 2,
            around.h + pad * 2,
        );
        let radius = self.s(6);
        // 2px 테두리 · 50% 반투명(사용자 확정) — 선택 식별용 밝은 헤일로.
        ctx.stroke_round_rect_alpha(ring, radius, theme.focus_ring, self.s(2).max(2) as f32, 0.5);
    }

    /// "?" 배지 rect — `after`(컨트롤/라벨) 오른쪽에 붙인다.
    fn help_badge_rect(&self, after: Rect) -> Rect {
        let d = self.s(18);
        let gap = self.s(8);
        let cy = after.y + (after.h - d) / 2;
        Rect::new(after.right() + gap, cy, d, d)
    }

    /// "?" 배지를 그린다(도움말 사용 시). 툴팁이 열려 있으면 **눌린 상태로 반전** —
    /// 체크박스와 같은 밝은 파랑 채움 + 흰 "?"(직관적 식별 · 사용자 확정 08-09).
    fn draw_help_badge(&self, ctx: &mut dyn DrawCtx, theme: &Theme, badge: Rect) {
        if !self.has_help_badge() {
            return;
        }
        let open = self.base().help_open;
        if open {
            ctx.fill_ellipse(badge, self.accent_now(theme));
        } else {
            ctx.fill_ellipse(badge, theme.field_bg);
            ctx.stroke_round_rect(badge, badge.w / 2, theme.border, 1.0);
        }
        ctx.select_font(FontSlot::Status, false);
        let qw = ctx.text_width("?");
        let fg = if open {
            Color::from_rgb(255, 255, 255)
        } else {
            theme.text_dim
        };
        // "?"를 배지 정중앙에(가로·세로) — 상태 글꼴 높이 기준으로 세로 중앙 정렬.
        let ty = ctx.text_center_y(badge.y, badge.h);
        ctx.text(badge.x + (badge.w - qw) / 2, ty, badge, "?", fg);
    }

    /// "?" 클릭 처리 — 배지를 눌렀으면 툴팁 토글 후 `true`(소비). 배지 밖을 누르면 **열린 툴팁을
    /// 닫는다**(다른 영역·다른 컨트롤 클릭 시 자동 숨김) — 이벤트는 계속 흐르도록 `false`.
    fn handle_help_click(&mut self, x: i32, y: i32, badge: Rect) -> bool {
        if self.has_help_badge() && badge.contains(Point { x, y }) {
            self.toggle_help();
            true
        } else {
            if self.base().help_open {
                self.base_mut().help_open = false;
            }
            false
        }
    }

    /// 툴팁(말풍선)을 그린다 — **컨트롤 paint 맨 끝에** 호출(다른 내용 위에 겹침). `anchor` = "?" 배지.
    fn draw_help_tip(&self, ctx: &mut dyn DrawCtx, theme: &Theme, anchor: Rect) {
        if !(self.base().help_open && self.has_help_badge()) {
            return;
        }
        let Some(text) = self.base().help.as_deref() else {
            return;
        };
        let pad = self.s(10);
        let max_w = self.s(280);
        ctx.select_font(FontSlot::Status, false);
        let lines = wrap_text(ctx, text, max_w);
        let line_gap = self.s(18); // 줄 간격(줄 top 사이)
        let glyph_h = self.s(14); // 글자 시각 높이(상·하 여백 균등화 기준)
                                  // 텍스트 블록 높이 = (줄-1)*간격 + 마지막 줄 글자 높이 → 상·하 pad가 동일해진다.
        let block_h = (lines.len() as i32 - 1).max(0) * line_gap + glyph_h;
        let tip_h = block_h + pad * 2;
        let tip_w = max_w + pad * 2;
        let tip = Rect::new(anchor.x, anchor.bottom() + self.s(4), tip_w, tip_h);
        ctx.fill_round_rect(tip, self.s(8), theme.chrome_bg);
        ctx.stroke_round_rect(tip, self.s(8), theme.border, 1.0);
        ctx.select_font(FontSlot::Status, false);
        let mut ty = tip.y + pad;
        for line in &lines {
            ctx.text(tip.x + pad, ty, tip, line, theme.text);
            ty += line_gap;
        }
    }
}

/// 그리디 줄바꿈 — `max_w`(물리 px) 넘지 않게 공백 단위로 접는다(툴팁·설명 공용).
pub fn wrap_text(ctx: &mut dyn DrawCtx, text: &str, max_w: i32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        let trial = if cur.is_empty() {
            word.to_string()
        } else {
            format!("{cur} {word}")
        };
        if ctx.text_width(&trial) > max_w && !cur.is_empty() {
            lines.push(std::mem::take(&mut cur));
            cur = word.to_string();
        } else {
            cur = trial;
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }
    lines
}

/// 체크박스 글리프 — `box_r`에 그린다. `checked`/`active`(창 활성)로 모양이 갈린다.
pub fn draw_checkbox_glyph(
    ctx: &mut dyn DrawCtx,
    theme: &Theme,
    box_r: Rect,
    checked: bool,
    active: bool,
) {
    let radius = (box_r.w / 4).max(2);
    if !checked {
        ctx.fill_round_rect(box_r, radius, theme.field_bg);
        ctx.stroke_round_rect(box_r, radius, theme.border, 1.0);
        return;
    }
    // 체크: 창 활성 = accent 채움 + 흰 체크, 비활성 = 무채 체크(채움 없음 — macOS 관례).
    let (fill, tick) = if active {
        (theme.accent, Color::from_rgb(255, 255, 255))
    } else {
        (theme.field_bg, theme.text)
    };
    ctx.fill_round_rect(box_r, radius, fill);
    if !active {
        ctx.stroke_round_rect(box_r, radius, theme.border, 1.0);
    }
    let x = box_r.x;
    let y = box_r.y;
    let (w, h) = (box_r.w, box_r.h);
    let pts = [
        (x + w * 26 / 100, y + h * 52 / 100),
        (x + w * 43 / 100, y + h * 70 / 100),
        (x + w * 76 / 100, y + h * 30 / 100),
    ];
    ctx.polyline(&pts, tick, (box_r.w as f32 / 9.0).max(1.5));
}

/// 라디오 글리프 — 원 + (선택 시) 안쪽 점.
pub fn draw_radio_glyph(
    ctx: &mut dyn DrawCtx,
    theme: &Theme,
    r: Rect,
    selected: bool,
    active: bool,
) {
    if selected {
        let fill = if active { theme.accent } else { theme.field_bg };
        ctx.fill_ellipse(r, fill);
        if !active {
            ctx.stroke_round_rect(r, r.w / 2, theme.border, 1.0);
        }
        // 안쪽 점.
        let inset = r.w * 30 / 100;
        let dot = Rect::new(r.x + inset, r.y + inset, r.w - inset * 2, r.h - inset * 2);
        let dc = if active {
            Color::from_rgb(255, 255, 255)
        } else {
            theme.text
        };
        ctx.fill_ellipse(dot, dc);
    } else {
        ctx.fill_ellipse(r, theme.field_bg);
        ctx.stroke_round_rect(r, r.w / 2, theme.border, 1.0);
    }
}

/// 위/아래 이중 셰브론(⇕) — 콤보박스 오른쪽 표식.
pub fn draw_updown_chevrons(ctx: &mut dyn DrawCtx, theme: &Theme, area: Rect, color: Color) {
    let cx = area.x + area.w / 2;
    // 좌우로 조금 짧은 형태(사용자 확정 · w/5).
    let half = (area.w / 5).max(2);
    // 두 셰브론을 2px 더 가깝게(각 방향 1px씩 · 사용자 확정).
    let gap = (area.h / 8 - 1).max(1);
    let midy = area.y + area.h / 2;
    let up_tip = midy - gap - half;
    let dn_tip = midy + gap + half;
    let w = (area.w as f32 / 10.0).max(1.5);
    let _ = theme;
    // ▲
    ctx.polyline(
        &[
            (cx - half, up_tip + half),
            (cx, up_tip),
            (cx + half, up_tip + half),
        ],
        color,
        w,
    );
    // ▼
    ctx.polyline(
        &[
            (cx - half, dn_tip - half),
            (cx, dn_tip),
            (cx + half, dn_tip - half),
        ],
        color,
        w,
    );
}

/// 이미지를 `area` 안에 **비율 유지로 맞춘**(contain) 목적 rect — 여백은 남기고 잘리지 않는다.
/// 큰 이미지는 축소, 작은 이미지는 확대되어 중앙 정렬된다.
#[must_use]
pub fn image_fit_contain(area: Rect, iw: i32, ih: i32) -> Rect {
    if iw <= 0 || ih <= 0 {
        return area;
    }
    let s = (area.w as f32 / iw as f32).min(area.h as f32 / ih as f32);
    let (w, h) = ((iw as f32 * s) as i32, (ih as f32 * s) as i32);
    Rect::new(
        area.x + (area.w - w) / 2,
        area.y + (area.h - h) / 2,
        w.max(1),
        h.max(1),
    )
}

/// 이미지를 `area`를 **가득 채우도록**(cover) 비율 유지 확대한 목적 rect — 넘치는 부분은
/// 호출자가 `area`로 클립한다(이미지 버튼: 버튼 크기 유지 + 이미지 비율 + 잘림).
#[must_use]
pub fn image_fit_cover(area: Rect, iw: i32, ih: i32) -> Rect {
    if iw <= 0 || ih <= 0 {
        return area;
    }
    let s = (area.w as f32 / iw as f32).max(area.h as f32 / ih as f32);
    let (w, h) = ((iw as f32 * s) as i32, (ih as f32 * s) as i32);
    Rect::new(
        area.x + (area.w - w) / 2,
        area.y + (area.h - h) / 2,
        w.max(1),
        h.max(1),
    )
}

/// 체크 표식(✓) — `area` 안에 그린다(드롭다운 선택 행 등).
pub fn draw_check_mark(ctx: &mut dyn DrawCtx, area: Rect, color: Color) {
    let x = area.x;
    let y = area.y;
    let (w, h) = (area.w, area.h);
    let pts = [
        (x + w * 20 / 100, y + h * 52 / 100),
        (x + w * 42 / 100, y + h * 72 / 100),
        (x + w * 80 / 100, y + h * 28 / 100),
    ];
    ctx.polyline(&pts, color, (area.w as f32 / 9.0).max(1.5));
}

/// 아래 셰브론(∨) — 드롭다운/트리 접힘 표식. 좌우로 조금 짧은 형태(사용자 확정 · w/5).
pub fn draw_chevron_down(ctx: &mut dyn DrawCtx, area: Rect, color: Color) {
    draw_chevron_down_scaled(ctx, area, color, 1.0);
}

/// [`draw_chevron_down`] + 화면 배율 — 작은 칸(툴바 ▾ 8px)은 모양이 **하한**(반폭 2 · 굵기 1.5)으로 정해지는데, 하한이 물리 px이면
/// 2배 화면에서 배율만큼 커지지 않아 납작하고 가늘게 보인다(맥 Retina `ˇ` 꼴 · nexa-sql 10-04). 하한을 논리 px로 보고 배율을 곱한다.
pub fn draw_chevron_down_scaled(ctx: &mut dyn DrawCtx, area: Rect, color: Color, scale: f32) {
    let cx = area.x + area.w / 2;
    let cy = area.y + area.h / 2;
    let half = (area.w / 5).max((2.0 * scale).round() as i32);
    let w = (area.w as f32 / 10.0).max(1.5 * scale);
    ctx.polyline(
        &[
            (cx - half, cy - half / 2),
            (cx, cy + half / 2),
            (cx + half, cy - half / 2),
        ],
        color,
        w,
    );
}

/// ★ 셸 아이콘이 없거나 아직 안 온 파일/폴더의 자체 그림(16px · 폴더 = 호박색 탭 폴더 · 파일 = 회색 종이 + 접힌 모서리).
/// nexa-dlg 파일 대화상자와 nexa-sql 프로젝트 탐색기가 같은 그림을 쓴다(둘째 사용처 → 부품 · 09-22).
pub fn fallback_file_icon(is_dir: bool) -> crate::IconImage {
    const N: u32 = 16;
    let mut rgba = vec![0u8; (N * N * 4) as usize];
    let mut put = |x: u32, y: u32, c: [u8; 4]| {
        let i = ((y * N + x) * 4) as usize;
        rgba[i..i + 4].copy_from_slice(&c);
    };
    if is_dir {
        let body = [0xE8, 0xB8, 0x4A, 0xFF];
        let dark = [0xC9, 0x96, 0x2E, 0xFF];
        for y in 3..14 {
            for x in 1..15 {
                let tab = y < 5 && x > 7;
                if !tab {
                    put(
                        x,
                        y,
                        if y == 3 || y == 13 || x == 1 || x == 14 {
                            dark
                        } else {
                            body
                        },
                    );
                }
            }
        }
    } else {
        let paper = [0xF4, 0xF4, 0xF4, 0xFF];
        let edge = [0x9A, 0x9A, 0x9A, 0xFF];
        for y in 1..15 {
            for x in 3..13 {
                let fold = x > 9 && y < 4 && (x - 9) > (3 - y);
                if fold {
                    continue;
                }
                let border = y == 1
                    || y == 14
                    || x == 3
                    || x == 12
                    || (x > 9 && y < 5 && (x - 9) == (4 - y));
                put(x, y, if border { edge } else { paper });
            }
        }
    }
    crate::IconImage::from_rgba(N, N, rgba)
}

/// 오른쪽 셰브론(›) — 트리 접힘 표식. 아래 셰브론(∨)과 같은 세트 크기(h/5 · 사용자 확정).
/// ★ 펼침/접힘 셰브론(nexa-dir2 파일 그리드와 같은 모양 · 꺾임 **90°** · 사용자 09-15 "dir2 모양 그대로").
/// `area` 한 변 = 글꼴 높이 정도 · 다리 길이 = 변의 0.32 · `expanded` = ∨ · 아니면 ›. 색은 호출자(접힘 = 흐림 · 펼침/hover = 본문).
pub fn draw_chevron_90(ctx: &mut dyn DrawCtx, area: Rect, color: Color, expanded: bool) {
    draw_chevron_90_in(ctx, area, color, expanded, None);
}

/// [`draw_chevron_90`]에 클립 — 부분적으로 보이는 행(스크롤로 반쯤 잘린 행)에서도 보이는 부분만 그린다(nexa-sql 09-19).
pub fn draw_chevron_90_in(
    ctx: &mut dyn DrawCtx,
    area: Rect,
    color: Color,
    expanded: bool,
    clip: Option<Rect>,
) {
    let cx = area.x + area.w / 2;
    let cy = area.y + area.h / 2;
    let len = (area.w as f32 * 0.32).max(3.0);
    let half_t = 45.0_f32.to_radians();
    let a = (len * half_t.cos()).round() as i32;
    let b = (len * half_t.sin()).round() as i32;
    let w = (area.w as f32 / 10.0).max(1.5);
    let pts = if expanded {
        [
            (cx - b, cy - a / 2),
            (cx, cy + a - a / 2),
            (cx + b, cy - a / 2),
        ]
    } else {
        [
            (cx - a / 2, cy - b),
            (cx + a - a / 2, cy),
            (cx - a / 2, cy + b),
        ]
    };
    match clip {
        Some(c) => ctx.polyline_clipped(&pts, color, w, c),
        None => ctx.polyline(&pts, color, w),
    }
}

pub fn draw_chevron_right(ctx: &mut dyn DrawCtx, area: Rect, color: Color) {
    let cx = area.x + area.w / 2;
    let cy = area.y + area.h / 2;
    let half = (area.h / 5).max(2);
    let w = (area.w as f32 / 10.0).max(1.5);
    ctx.polyline(
        &[
            (cx - half / 2, cy - half),
            (cx + half / 2, cy),
            (cx - half / 2, cy + half),
        ],
        color,
        w,
    );
}

/// 측정 전용 [`DrawCtx`] **테스트 백엔드** — 그리기는 no-op, `text_width` = 문자수 ×
/// 7(결정적). 라이브러리 밖(다운스트림 위젯 테스트)에서도 쓰라고 **공개**한다
/// (08-14 분리 — `#[cfg(test)]`는 크레이트 경계를 넘지 못한다).
#[derive(Debug, Default, Clone, Copy)]
pub struct ProbeCtx;

impl DrawCtx for ProbeCtx {
    fn fill_rect(&mut self, _r: Rect, _c: Color) {}
    fn text_opaque(&mut self, _x: i32, _y: i32, _clip: Rect, _t: &str, _f: Color, _b: Color) {}
    fn text(&mut self, _x: i32, _y: i32, _clip: Rect, _t: &str, _f: Color) {}
    fn text_width(&mut self, text: &str) -> i32 {
        text.chars().count() as i32 * 7
    }
}

/// ★ **기록형** [`DrawCtx`] 테스트 백엔드(nexa-dir3 CI-104 · 10-03) — 채움·글·클립·둥근 사각형을 모아 두고 단언한다.
/// 종전에는 시험마다 기록 구조체를 새로 썼다(`tree.rs` `Rec` · `textbox.rs` `RecCtx` · …) — 공용으로 올린다.
/// 글자 폭 = 글자수 × 7(결정적 · [`ProbeCtx`]와 같다) · `surface_size`는 지정 가능(팝업 클램프 시험).
/// 픽셀은 비교하지 않는다(글꼴 래스터는 OS마다 다르다) — **사각형·문자열·클립**이 판정 대상이다.
#[derive(Debug, Default, Clone)]
pub struct RecordCtx {
    /// `fill_rect`(알파 채움 포함) 호출 — (rect, color).
    pub fills: Vec<(Rect, Color)>,
    /// `text`/`text_opaque` 호출 — (x, y, clip, 문자열).
    pub texts: Vec<(i32, i32, Rect, String)>,
    /// `texts`와 같은 순서의 글자색(구문 색 시험 · nexa-sql 11-14 접힌 줄의 주석색).
    pub text_colors: Vec<Color>,
    /// `text`/`text_opaque`에 넘어온 클립 전부(순서대로).
    pub clips: Vec<Rect>,
    /// `fill_round_rect`(알파 포함) — (rect, radius, color).
    pub round_rects: Vec<(Rect, i32, Color)>,
    /// `stroke_round_rect`(알파 포함) — (rect, radius, color).
    pub strokes: Vec<(Rect, i32, Color)>,
    /// `polyline`(클립 포함) 호출 수.
    pub polylines: usize,
    /// `image`/`image_scaled` 호출 — 그려진 사각형.
    pub images: Vec<Rect>,
    /// `fill_triangle` 호출 — (a, b, c, 색)(231차 · 그리드 정렬 표시 도형 시험).
    pub triangles: Vec<RecordedTriangle>,
    /// 표면 크기(`None` = 모름).
    pub surface: Option<(i32, i32)>,
    /// 글자 높이(기본 16).
    pub line_h: i32,
    /// `select_font`/`select_font_styled`/`select_font_sized` 호출 — (슬롯, 굵게, 기울임) 순서대로(10-03 UIC-313 장식 시험).
    pub fonts: Vec<(FontSlot, bool, bool)>,
}

/// 기록된 삼각형(세 꼭짓점 + 색 · 231차).
pub type RecordedTriangle = ((i32, i32), (i32, i32), (i32, i32), Color);

impl RecordCtx {
    /// 표면 크기를 아는 기록기(팝업·툴팁 클램프 시험).
    #[must_use]
    pub fn with_surface(w: i32, h: i32) -> Self {
        RecordCtx {
            surface: Some((w, h)),
            line_h: 16,
            ..RecordCtx::default()
        }
    }

    /// 기록 전부 비우기(한 기록기로 여러 프레임을 볼 때).
    pub fn clear(&mut self) {
        self.fills.clear();
        self.texts.clear();
        self.clips.clear();
        self.round_rects.clear();
        self.strokes.clear();
        self.polylines = 0;
        self.images.clear();
        self.fonts.clear();
    }

    /// 그려진 문자열 전부(순서대로).
    pub fn strings(&self) -> impl Iterator<Item = &str> + '_ {
        self.texts.iter().map(|(_, _, _, s)| s.as_str())
    }

    /// 이 문자열(부분 일치)을 그렸는가.
    #[must_use]
    pub fn drew_text(&self, needle: &str) -> bool {
        self.strings().any(|s| s.contains(needle))
    }

    /// 모든 사각형(채움·둥근·테두리·이미지)이 `bounds` 안인가 — "표면 밖 그리기 0" 판정.
    #[must_use]
    pub fn all_inside(&self, bounds: Rect) -> bool {
        let inside = |r: &Rect| {
            r.is_empty()
                || (r.x >= bounds.x
                    && r.y >= bounds.y
                    && r.right() <= bounds.right()
                    && r.bottom() <= bounds.bottom())
        };
        self.fills.iter().all(|(r, _)| inside(r))
            && self.round_rects.iter().all(|(r, _, _)| inside(r))
            && self.strokes.iter().all(|(r, _, _)| inside(r))
            && self.images.iter().all(inside)
            && self.clips.iter().all(inside)
    }
}

impl DrawCtx for RecordCtx {
    fn surface_size(&self) -> Option<(i32, i32)> {
        self.surface
    }
    fn select_font(&mut self, slot: FontSlot, bold: bool) {
        self.fonts.push((slot, bold, false));
    }
    fn select_font_styled(&mut self, slot: FontSlot, bold: bool, italic: bool) {
        self.fonts.push((slot, bold, italic));
    }
    fn select_font_sized(&mut self, slot: FontSlot, bold: bool, _delta_px: f32) {
        self.fonts.push((slot, bold, false));
    }
    fn select_font_sized_styled(
        &mut self,
        slot: FontSlot,
        bold: bool,
        italic: bool,
        _delta_px: f32,
    ) {
        self.fonts.push((slot, bold, italic));
    }
    fn fill_rect(&mut self, r: Rect, c: Color) {
        self.fills.push((r, c));
    }
    fn text_opaque(&mut self, x: i32, y: i32, clip: Rect, t: &str, f: Color, b: Color) {
        self.fills.push((clip, b));
        self.clips.push(clip);
        self.texts.push((x, y, clip, t.to_string()));
        self.text_colors.push(f);
    }
    fn text(&mut self, x: i32, y: i32, clip: Rect, t: &str, f: Color) {
        self.clips.push(clip);
        self.texts.push((x, y, clip, t.to_string()));
        self.text_colors.push(f);
    }
    fn text_width(&mut self, text: &str) -> i32 {
        text.chars().count() as i32 * 7
    }
    fn text_height(&mut self) -> i32 {
        if self.line_h > 0 {
            self.line_h
        } else {
            16
        }
    }
    fn fill_round_rect(&mut self, rect: Rect, radius: i32, color: Color) {
        self.round_rects.push((rect, radius, color));
    }
    fn fill_triangle(&mut self, a: (i32, i32), b: (i32, i32), c: (i32, i32), color: Color) {
        self.triangles.push((a, b, c, color));
    }
    fn stroke_round_rect(&mut self, rect: Rect, radius: i32, color: Color, _width: f32) {
        self.strokes.push((rect, radius, color));
    }
    fn polyline(&mut self, _pts: &[(i32, i32)], _color: Color, _width: f32) {
        self.polylines += 1;
    }
    fn image(&mut self, x: i32, y: i32, img: &crate::theme::IconImage, _clip: Rect) {
        self.images
            .push(Rect::new(x, y, img.w as i32, img.h as i32));
    }
    fn image_scaled(&mut self, dst: Rect, _img: &crate::theme::IconImage, _clip: Rect) {
        self.images.push(dst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_respects_max_width() {
        let mut ctx = ProbeCtx;
        let lines = wrap_text(&mut ctx, "aa bb cc dd ee ff", 21);
        assert!(lines.len() > 1, "여러 줄로 접힘: {lines:?}");
        for l in &lines {
            // 단어 하나로는 넘칠 수 있으나, 공백을 포함한 줄은 상한 이내.
            assert!(ctx.text_width(l) <= 21 || !l.contains(' '));
        }
    }

    #[test]
    fn label_side_default_is_right() {
        assert_eq!(LabelSide::default(), LabelSide::Right);
    }

    /// 기록기: 채움·글·클립이 순서대로 남고 · `all_inside`가 표면 밖 사각형을 잡는다 · `clear`로 비운다.
    #[test]
    fn record_ctx_collects_and_judges_bounds() {
        let mut rec = RecordCtx::with_surface(100, 50);
        assert_eq!(rec.surface_size(), Some((100, 50)));
        rec.fill_rect(Rect::new(0, 0, 10, 10), Color(0xFF000000));
        rec.text(2, 2, Rect::new(0, 0, 50, 16), "hello", Color(0xFFFFFFFF));
        rec.text_opaque(
            2,
            20,
            Rect::new(0, 20, 50, 16),
            "월드",
            Color(0xFFFFFFFF),
            Color(0xFF101010),
        );
        assert_eq!(rec.fills.len(), 2, "text_opaque는 배경 채움도 남긴다");
        assert_eq!(rec.texts.len(), 2);
        assert_eq!(rec.clips.len(), 2);
        assert!(rec.drew_text("hell") && rec.drew_text("월드") && !rec.drew_text("x"));
        assert_eq!(rec.text_width("월드"), 14);
        assert!(rec.all_inside(Rect::new(0, 0, 100, 50)));
        rec.fill_round_rect(Rect::new(90, 40, 20, 20), 4, Color(0));
        assert!(
            !rec.all_inside(Rect::new(0, 0, 100, 50)),
            "표면 밖 둥근 사각형"
        );
        rec.clear();
        assert!(rec.fills.is_empty() && rec.texts.is_empty() && rec.round_rects.is_empty());
    }
}
