//! **탭 바** — `nexa-dir2/crates/nexa-gui/src/widgets/tabbar.rs` 이식(사용자 요청 09-14 · U-2).
//!
//! 도메인 비종속: 제목·잠금·핀 목록만 알고, 동작은 [`TabAction`]으로 호스트에 통지
//! ([`TabBar::take_action`] 1회성). 두 배치 모드:
//!
//! - **단일행**(기본 · 편집기 탭): 폭을 넘치면 오른쪽에 ◀ ▶ 스크롤 버튼이 나타나고 띠가
//!   스크롤된다(휠·가로 휠 포함). 활성 탭이 바뀌면 다음 페인트에서 **보이도록 스크롤**한다.
//! - **다중행**([`TabBar::set_multiline`] · Golden식): 폭을 넘치면 다음 줄로 접는다.
//!   줄 수는 paint가 측정·캐시([`TabBar::lines`])하고 호스트가
//!   [`TabBar::take_lines_changed`]를 보고 재레이아웃한다(텍스트 측정은 paint에서만 가능).
//!
//! 공통: 활성 탭 = 패널 배경 + 상단 accent 줄(dir2 규약) · hover/pressed =
//! [`State`] 상태 레이어 · 닫기(×) = hover·활성 탭에만 표시(잠긴 탭은 자물쇠) ·
//! 드래그 재정렬(대상 탭 중간점 통과 시 [`TabAction::Move`]) · 우클릭 = [`TabAction::Context`].
//! 가운데 클릭 닫기는 [`InputEvent`]에 버튼 구분이 없어 호스트가 [`TabBar::middle_down`]을 부른다.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::{draw_chevron_right, image_fit_contain, Control, ControlBase};
use crate::draw::{DrawCtx, FontSlot};
use crate::event::{InputEvent, WHEEL_DELTA};
use crate::geom::{Point, Rect};
use crate::theme::{Color, IconImage, Theme};
use crate::tokens::{hover_alpha, space, State};
use crate::widget::{Invalidations, Widget};

/// 호스트가 수행할 탭 동작(dir2 변형 그대로).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TabAction {
    /// 탭 전환(본체 클릭).
    Switch(usize),
    /// 탭 닫기(× · 가운데 클릭). 마지막 탭·잠긴 탭은 나오지 않는다.
    Close(usize),
    /// 새 탭([+]).
    New,
    /// 드래그 재정렬 — `from` 탭을 `to` 위치로. 호스트가 반영(`set_tabs`)하면 연속 드래그.
    Move {
        /// 잡은 탭.
        from: usize,
        /// 목적지.
        to: usize,
    },
    /// 탭 우클릭(컨텍스트 메뉴는 호스트가 표시 — 잠금/핀/복제/닫기).
    Context(usize),
    /// 탭 앞 표식([`TabBadge`]) 좌클릭 — 호스트가 그 탭의 상태 메뉴를 연다(nexa-sql Private 세션).
    Badge(usize),
    /// 탭 앞 표식 우클릭(탭 본체 우클릭 [`TabAction::Context`]와 구별).
    BadgeContext(usize),
}

/// 단일행 탭 바가 넘칠 때 ◀ ▶ 스크롤 버튼의 자리(129차 · nexa-dir3 사용자 10-03).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ScrollButtons {
    /// 둘 다 오른쪽 끝(기본 · 종전).
    #[default]
    End,
    /// 둘 다 왼쪽 끝.
    Start,
    /// ◀ = 왼쪽 끝 · ▶ = 오른쪽 끝.
    Split,
}

/// 탭 제목 **앞**의 표식 — 이미지 버튼 모양(둥근 상자 + 플러그 글리프 · hover/눌림 상태 레이어).
/// 탭마다 다른 상태(예: 탭 전용 DB 세션)를 한눈에 구별하게 한다(nexa-sql 09-18).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum TabBadge {
    /// 표식 없음(폭도 차지하지 않는다).
    #[default]
    None,
    /// 전용 연결됨 — 연결됨 색의 글자 **P**.
    Link,
    /// 끊김/미연결 — 흐린 플러그 + 사선.
    LinkOff,
    /// 공유 연결됨 — 연결됨 색의 글자 **S**.
    Shared,
}

/// 히트 존.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Zone {
    /// 탭 `i` — `true`면 닫기(×) 상자 위.
    Tab(usize, bool),
    /// 탭 `i`의 앞 표식([`TabBadge`]) 위.
    Badge(usize),
    /// [+] 새 탭.
    Plus,
    /// ◀ 스크롤(단일행 넘침).
    Left,
    /// ▶ 스크롤(단일행 넘침).
    Right,
    /// ▾ 탭 목록(단일행 넘침 · [`TabBar::set_list_button`]을 켠 호스트만).
    List,
}

/// 페인트가 채우고 히트 테스트가 읽는 배치 캐시(창 클라이언트 좌표 · 스크롤 반영).
#[derive(Debug, Default, Clone)]
struct Layout {
    tabs: Vec<Rect>,
    plus: Rect,
    /// 탭이 보이는 띠(단일행 넘침 = 버튼 제외 · 그 외 = bounds).
    strip: Rect,
    /// 단일행 콘텐츠 총 폭(탭 + [+]).
    content_w: i32,
    left_btn: Rect,
    right_btn: Rect,
    /// ▾ 탭 목록 버튼(단일행 넘침 + 켬일 때만 · 늘 오른쪽 끝).
    list_btn: Rect,
}

/// 기본 한 줄 높이(논리 px).
const DEFAULT_ROW_H: i32 = 28;
/// 드래그 시작 임계(px — 가로/세로 공통).
const DRAG_THRESHOLD: i32 = 8;
/// 탭 최대 폭(논리 px) — 긴 제목은 잘린다.
const MAX_TAB_W: i32 = 240;
/// 닫기(×)/자물쇠 상자 한 변(논리 px).
const CLOSE_BOX: i32 = 16;
/// 핀 표식 지름(논리 px).
/// 고정 표식(압정) 한 변 — 종전 점(6)은 압정으로 바꾸니 너무 작았다(nexa-sql 10-06).
const PIN_MARK: i32 = 9;
/// 앞 표식([`TabBadge`]) 상자 한 변(논리 px).
const BADGE_BOX: i32 = 18;
/// 탭 아이콘 상자 한 변(논리 px · dir2 탭 아이콘 16).
const ICON_BOX: i32 = 16;
/// 휠 1노치당 스크롤(논리 px).
const WHEEL_STEP: i32 = 48;

/// 탭 바 컨트롤.
#[derive(Debug)]
pub struct TabBar {
    base: ControlBase,
    titles: Vec<String>,
    /// 탭별 잠금(닫기 제외). titles와 인덱스 정렬(부족분 = false).
    locked: Vec<bool>,
    /// 탭별 고정(핀 그룹 앞 정렬은 호스트 몫).
    pinned: Vec<bool>,
    /// ★ **묶인 탭**(동시 편집 · 사용자 09-22): 활성이 아니어도 상단 accent 줄을 그린다 — 나란히 열린 칸의 탭이
    /// 어느 것들인지 탭 줄에서 보이게. 인덱스 정렬 · 부족분 = false.
    group: Vec<bool>,
    /// ★ 탭별 **미저장**(Sublime식 · nexa-sql 09-28): 닫기 상자 자리에 구분색 **동그라미** · 그 위에 마우스를 올리면 같은 색 × · 인덱스 정렬 · 부족분 = false.
    dirty: Vec<bool>,
    /// 닫기 상자를 **늘** 보이나(기본 true · nexa-sql 09-28 설정 `editor.tab_close_show`) · false = 활성/hover/미저장 탭에서만.
    close_always: bool,
    /// 탭별 상단 줄 색 덮어쓰기(활성·묶인 탭 · None = `accent` → 테마) — 편집기 탭 유형별 색(nexa-sql 09-23).
    tab_colors: Vec<Option<Color>>,
    /// ★ 탭별 **제목 글자 색** 덮어쓰기(None = 활성 text · 비활성 text_dim) — 미저장 탭을 포커스가 없어도 이름으로
    /// 알아보게(nexa-sql 09-28 "포커스가 없을 때는 구분이 안 된다 · 탭 이름 텍스트에도 색 표시"). 인덱스 정렬 · 부족분 = None.
    title_colors: Vec<Option<Color>>,
    /// 탭별 앞 표식(부족분 = None).
    badges: Vec<TabBadge>,
    /// ★ 탭별 **아이콘**(폴더·드라이브 · dir2 GUI-040 · nexa-dir3 103차 10-03) — 제목 앞 [`ICON_BOX`] 정사각에 contain. 부족분 = None.
    icons: Vec<Option<Rc<IconImage>>>,
    /// ★ 탭별 **툴팁 글**(전체 경로 · dir2 GUI-046) — 표시는 호스트([`TabBar::hover_tip`] → `draw_tooltip`). 부족분 = 없음.
    tips: Vec<String>,
    active: usize,
    multiline: bool,
    /// 단일행 넘침일 때 ◀ ▶ 버튼 자리(129차).
    scroll_buttons: ScrollButtons,
    /// 단일행 넘침일 때 ▾ 탭 목록 버튼을 둘지(기본 끔 = 종전 배치 그대로).
    list_button: bool,
    /// ▾ 를 눌렀다 뗌(1회성 · 호스트가 [`TabBar::take_list_request`]로 수거해 목록 메뉴를 연다).
    list_req: bool,
    show_new: bool,
    /// 마지막 탭도 닫을 수 있는가(기본 false — dir2 규약).
    close_last: bool,
    row_h: i32,
    pad_x: i32,
    /// 탭 최소 폭(논리 px · 0 = 없음 — 제목이 짧아도 이 폭은 지킨다 · nexa-dir3 사용자 10-09 `tabs.min_width`).
    min_w: i32,
    /// 닫기(×) 상자 뒤 여백(논리 px · `None` = 왼쪽 여백의 40 % = 기본). nexa-dir3 사용자 10-09 "× 뒤 여백을 40 %로" + 설정 키.
    close_pad: Option<i32>,
    /// 활성 탭 상단 줄·핀 점의 색 덮어쓰기(None = `theme.accent`) — 편집기 탭과 결과 탭을 색으로 구별(nexa-sql 09-17).
    accent: Option<Color>,
    hover: Option<Zone>,
    /// 프레스 중인 버튼 존(×·[+]·◀▶ — 해제 시 같은 존이면 동작).
    pressed: Option<Zone>,
    /// 드래그 재정렬: (잡은 탭, 프레스 좌표, 임계 통과 여부).
    drag: Option<(usize, Point, bool)>,
    /// ★ 드래그 **고스트**(nexa-sql 사용자 09-21 "어떤 탭이 이동하고 있는지 — 결과 그리드의 컬럼 이동처럼"): 지금 포인터 자리 +
    /// 잡은 점의 탭 왼쪽 기준 오프셋(고스트가 손 아래 그대로). 잡은 탭의 제자리(= 놓일 자리)는 자리 표시로 칠한다.
    drag_cur: Point,
    drag_grab_dx: i32,
    pending: Option<TabAction>,
    /// 마지막 탭 본체 클릭의 수식키(shift · primary) — 호스트가 `Switch`를 받을 때 읽는다(nexa-sql 동시 편집 09-22).
    last_mods: (bool, bool),
    /// 단일행 스크롤 오프셋(물리 px) — paint가 클램프한다.
    scroll_x: Cell<i32>,
    /// 다음 페인트에서 활성 탭이 보이도록 스크롤(1회성).
    ensure_active: Cell<bool>,
    layout: RefCell<Layout>,
    lines: Cell<usize>,
    lines_changed: Cell<bool>,
}

impl Default for TabBar {
    fn default() -> Self {
        Self::new()
    }
}

impl TabBar {
    /// 빈 탭 바(단일행 · [+] 표시 · 줄 높이 28 · 좌우 여백 [`space::S`]).
    #[must_use]
    pub fn new() -> Self {
        Self {
            base: ControlBase::default(),
            titles: Vec::new(),
            locked: Vec::new(),
            pinned: Vec::new(),
            group: Vec::new(),
            dirty: Vec::new(),
            close_always: true,
            tab_colors: Vec::new(),
            title_colors: Vec::new(),
            badges: Vec::new(),
            icons: Vec::new(),
            tips: Vec::new(),
            active: 0,
            multiline: false,
            scroll_buttons: ScrollButtons::End,
            list_button: false,
            list_req: false,
            show_new: true,
            close_last: false,
            row_h: DEFAULT_ROW_H,
            pad_x: space::S,
            min_w: 0,
            close_pad: None,
            accent: None,
            hover: None,
            pressed: None,
            drag: None,
            drag_cur: Point { x: 0, y: 0 },
            drag_grab_dx: 0,
            pending: None,
            last_mods: (false, false),
            scroll_x: Cell::new(0),
            ensure_active: Cell::new(true),
            layout: RefCell::new(Layout::default()),
            lines: Cell::new(1),
            lines_changed: Cell::new(false),
        }
    }

    /// 탭 목록·활성 인덱스 교체. 활성 탭은 다음 페인트에서 보이도록 스크롤된다.
    pub fn set_tabs(&mut self, titles: Vec<String>, active: usize, inv: &mut Invalidations) {
        self.titles = titles;
        self.active = active.min(self.titles.len().saturating_sub(1));
        self.hover = None;
        self.pressed = None;
        self.ensure_active.set(true);
        inv.push(self.base.bounds);
    }

    /// 활성 탭 변경(제목 유지) — 다음 페인트에서 보이도록 스크롤.
    pub fn set_active(&mut self, active: usize, inv: &mut Invalidations) {
        let a = active.min(self.titles.len().saturating_sub(1));
        if a != self.active || !self.titles.is_empty() {
            self.active = a;
            self.ensure_active.set(true);
            inv.push(self.base.bounds);
        }
    }

    /// 활성 탭 인덱스.
    #[must_use]
    pub fn active(&self) -> usize {
        self.active
    }

    /// 탭 수.
    #[must_use]
    pub fn len(&self) -> usize {
        self.titles.len()
    }

    /// 탭이 없는가.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.titles.is_empty()
    }

    /// 탭별 잠금 표시 갱신(잠긴 탭 = 닫기 불가 · 자물쇠 표식).
    pub fn set_locked(&mut self, locked: Vec<bool>, inv: &mut Invalidations) {
        if self.locked != locked {
            self.locked = locked;
            inv.push(self.base.bounds);
        }
    }

    /// 탭별 고정 표시 갱신(핀 점 표식).
    /// 탭별 **묶임**(동시 편집의 칸에 든 탭 = 상단 줄 표시). 바뀔 때만 무효화.
    pub fn set_group(&mut self, group: Vec<bool>, inv: &mut Invalidations) {
        if self.group != group {
            self.group = group;
            inv.push(self.base.bounds);
        }
    }

    /// 닫기 상자 표시 규칙(09-28): `true` = 늘 보임(기본) · `false` = 활성/hover/미저장 탭에서만. 바뀔 때만 무효화.
    pub fn set_close_always(&mut self, on: bool, inv: &mut Invalidations) {
        if self.close_always != on {
            self.close_always = on;
            inv.push(self.base.bounds);
        }
    }

    /// 탭별 미저장 표시(Sublime식 · 09-28): 닫기 상자 자리에 구분색 동그라미 · hover = 같은 색 ×. 바뀔 때만 무효화.
    pub fn set_dirty(&mut self, dirty: Vec<bool>, inv: &mut Invalidations) {
        if self.dirty != dirty {
            self.dirty = dirty;
            inv.push(self.base.bounds);
        }
    }

    fn is_dirty(&self, i: usize) -> bool {
        self.dirty.get(i).copied().unwrap_or(false)
    }

    /// 탭별 상단 줄 색(활성 탭·묶인 탭 모두 자기 색 · None = 바 공통 `set_accent` → 테마 accent). 바뀔 때만 무효화.
    pub fn set_tab_colors(&mut self, colors: Vec<Option<Color>>, inv: &mut Invalidations) {
        if self.tab_colors != colors {
            self.tab_colors = colors;
            inv.push(self.base.bounds);
        }
    }

    /// 탭별 제목 글자 색(None = 기본: 활성 `text` · 비활성 `text_dim`). 창 비활성이어도 그대로 쓴다(그때가 바로 구분이
    /// 필요한 순간). 바뀔 때만 무효화.
    pub fn set_title_colors(&mut self, colors: Vec<Option<Color>>, inv: &mut Invalidations) {
        if self.title_colors != colors {
            self.title_colors = colors;
            inv.push(self.base.bounds);
        }
    }

    /// 탭 `i`의 제목 글자 색 덮어쓰기(호스트가 준 것 · 없으면 None) — 호스트 시험용.
    #[must_use]
    pub fn title_color(&self, i: usize) -> Option<Color> {
        self.title_colors.get(i).copied().flatten()
    }

    /// 탭 `i`에 지정된 줄 색(호스트가 `set_tab_colors`로 준 것 · 없으면 None) — 호스트 시험용.
    #[must_use]
    pub fn tab_color(&self, i: usize) -> Option<Color> {
        self.tab_colors.get(i).copied().flatten()
    }

    /// 탭 `i`의 줄 색 — 탭별 색 > 바 공통 > 테마 accent · 창 비활성 = text_dim.
    fn tab_accent_of(&self, i: usize, theme: &Theme) -> Color {
        if !self.is_active() {
            return theme.text_dim;
        }
        self.tab_colors
            .get(i)
            .copied()
            .flatten()
            .or(self.accent)
            .unwrap_or(theme.accent)
    }

    /// 탭 `i`가 묶여 있는가(동시 편집 칸).
    #[must_use]
    pub fn is_grouped(&self, i: usize) -> bool {
        self.group.get(i).copied().unwrap_or(false)
    }

    pub fn set_pinned(&mut self, pinned: Vec<bool>, inv: &mut Invalidations) {
        if self.pinned != pinned {
            self.pinned = pinned;
            inv.push(self.base.bounds);
        }
    }

    /// 탭별 앞 표식 교체(인덱스 정렬 · 부족분 = None). 바뀔 때만 무효화.
    pub fn set_badges(&mut self, badges: Vec<TabBadge>, inv: &mut Invalidations) {
        if self.badges != badges {
            self.badges = badges;
            self.ensure_active.set(true);
            inv.push(self.base.bounds);
        }
    }

    /// ★ 탭별 아이콘(인덱스 정렬 · 부족분 = None · 같으면 무효화 없음). 폭은 다음 그리기에서 다시 잰다.
    pub fn set_icons(&mut self, icons: Vec<Option<Rc<IconImage>>>, inv: &mut Invalidations) {
        let same = self.icons.len() == icons.len()
            && self.icons.iter().zip(&icons).all(|(a, b)| match (a, b) {
                (None, None) => true,
                (Some(x), Some(y)) => Rc::ptr_eq(x, y),
                _ => false,
            });
        if !same {
            self.icons = icons;
            self.ensure_active.set(true);
            inv.push(self.base.bounds);
        }
    }

    /// 탭 `i`의 아이콘.
    #[must_use]
    pub fn icon(&self, i: usize) -> Option<&Rc<IconImage>> {
        self.icons.get(i).and_then(Option::as_ref)
    }

    /// ★ 탭별 툴팁 글(인덱스 정렬 · 빈 글 = 없음). 그리기에 영향 없어 무효화하지 않는다.
    pub fn set_tips(&mut self, tips: Vec<String>) {
        self.tips = tips;
    }

    /// 탭 `i`의 툴팁 글(없으면 `""`).
    #[must_use]
    pub fn tip(&self, i: usize) -> &str {
        self.tips.get(i).map_or("", String::as_str)
    }

    /// hover 중인 탭의 툴팁 — `(탭, 글, 탭 사각형)`. 글이 비었거나 탭 위가 아니면 None. 지연·그리기는 호스트(툴바와 같은 규약).
    #[must_use]
    pub fn hover_tip(&self) -> Option<(usize, &str, Rect)> {
        let Some(Zone::Tab(i, _)) = self.hover else {
            return None;
        };
        let tip = self.tip(i);
        if tip.is_empty() {
            return None;
        }
        let r = self.layout.borrow().tabs.get(i).copied()?;
        Some((i, tip, r))
    }

    /// 탭 `i`의 앞 표식.
    #[must_use]
    pub fn badge(&self, i: usize) -> TabBadge {
        self.badges.get(i).copied().unwrap_or_default()
    }

    /// 탭 `i`의 표식 상자(창 좌표 · 표식이 없거나 아직 그린 적 없으면 None) — 호스트가 메뉴를 붙일 자리.
    #[must_use]
    pub fn badge_rect_of(&self, i: usize) -> Option<Rect> {
        if self.badge(i) == TabBadge::None {
            return None;
        }
        let cell = self.layout.borrow().tabs.get(i).copied()?;
        Some(self.badge_rect(cell))
    }

    /// 단일행 넘침일 때 ◀ ▶ 버튼 자리(129차 · 기본 [`ScrollButtons::End`] = 종전). 다중행에서는 쓰이지 않는다.
    pub fn set_scroll_buttons(&mut self, place: ScrollButtons) {
        if self.scroll_buttons != place {
            self.scroll_buttons = place;
            self.ensure_active.set(true);
        }
    }

    /// 지금 ◀ ▶ 버튼 자리.
    #[must_use]
    pub fn scroll_buttons(&self) -> ScrollButtons {
        self.scroll_buttons
    }

    /// ★ 단일행 넘침일 때 오른쪽 끝에 ▾ **탭 목록** 버튼을 둔다(기본 끔 = 종전 배치 · nexa-sql T-96). 탭이 다 들어가면(또는 다중행이면)
    /// 버튼은 없다. 누르면 [`TabBar::take_list_request`]가 버튼 사각형을 한 번 준다 — 목록 메뉴는 호스트가 띄운다
    /// ([`TabAction`]을 늘리지 않는다 = 다른 호스트의 `match`를 건드리지 않게).
    pub fn set_list_button(&mut self, on: bool) {
        if self.list_button != on {
            self.list_button = on;
            self.ensure_active.set(true);
        }
    }

    /// ▾ 가 눌렸으면 그 버튼 사각형(1회성 · 호스트가 그 아래에 탭 목록 메뉴를 연다).
    pub fn take_list_request(&mut self) -> Option<Rect> {
        std::mem::take(&mut self.list_req).then(|| self.layout.borrow().list_btn)
    }

    /// 지금 ▾ 버튼 자리(없으면 None — 넘치지 않음 · 다중행 · 끔). 마지막 페인트 기준.
    #[must_use]
    pub fn list_button_rect(&self) -> Option<Rect> {
        let r = self.layout.borrow().list_btn;
        (!r.is_empty()).then_some(r)
    }

    /// 다중행 모드(true = 폭 초과 시 줄바꿈 · false = 단일행 + ◀▶ 스크롤).
    /// 호스트가 [`TabBar::preferred_height`]로 재레이아웃(`set_bounds`)한다.
    pub fn set_multiline(&mut self, on: bool) {
        if self.multiline != on {
            self.multiline = on;
            self.scroll_x.set(0);
            self.ensure_active.set(true);
            self.lines_changed.set(true);
        }
    }

    /// 다중행 모드 여부.
    #[must_use]
    pub fn is_multiline(&self) -> bool {
        self.multiline
    }

    /// [+] 새 탭 버튼 표시 여부(기본 true).
    pub fn set_show_new(&mut self, on: bool) {
        self.show_new = on;
    }

    /// 마지막 탭도 닫을 수 있게(기본 false — 마지막 탭 × 클릭은 전환).
    pub fn set_close_last(&mut self, on: bool) {
        self.close_last = on;
    }

    /// 한 줄 높이·좌우 여백(논리 px) 지정.
    /// 활성 탭 강조색 덮어쓰기(None = 테마 accent). 창이 비활성이면 여전히 흐린 색.
    pub fn set_accent(&mut self, c: Option<Color>) {
        self.accent = c;
    }

    /// 활성 탭 줄 색 — 덮어쓰기 > 테마 accent · 창 비활성 = text_dim.
    fn tab_accent(&self, theme: &Theme) -> Color {
        if self.is_active() {
            self.accent.unwrap_or(theme.accent)
        } else {
            theme.text_dim
        }
    }

    pub fn set_metrics(&mut self, row_h: i32, pad_x: i32, inv: &mut Invalidations) {
        self.row_h = row_h.max(1);
        self.pad_x = pad_x.max(0);
        inv.push(self.base.bounds);
    }

    /// 탭 최소 폭(논리 px · 0 = 없음). 최대 폭(240)을 넘기면 최대 폭으로.
    pub fn set_min_width(&mut self, px: i32, inv: &mut Invalidations) {
        self.min_w = px.clamp(0, MAX_TAB_W);
        inv.push(self.base.bounds);
    }

    /// 닫기(×) 상자 뒤 여백(논리 px) — `None` = 왼쪽 여백의 40 %(기본 · [`Self::pad_right`]).
    pub fn set_close_pad(&mut self, px: Option<i32>, inv: &mut Invalidations) {
        self.close_pad = px.map(|p| p.max(0));
        inv.push(self.base.bounds);
    }

    /// 한 줄 높이(논리 px).
    #[must_use]
    pub fn row_height(&self) -> i32 {
        self.row_h
    }

    /// 권장 높이(논리 px) = 줄 수 × 줄 높이. 단일행은 항상 1줄 · 다중행은 마지막
    /// 페인트가 측정한 [`TabBar::lines`](첫 페인트 전 = 1).
    #[must_use]
    pub fn preferred_height(&self) -> i32 {
        let rows = if self.multiline { self.lines() } else { 1 };
        rows as i32 * self.row_h
    }

    /// 마지막 페인트가 계산한 필요 줄 수(≥1).
    #[must_use]
    pub fn lines(&self) -> usize {
        self.lines.get().max(1)
    }

    /// 줄 수 변경 표지 수거(1회성) — `true`면 호스트가 재레이아웃해야 한다.
    pub fn take_lines_changed(&self) -> bool {
        self.lines_changed.replace(false)
    }

    /// 호스트가 수거할 탭 동작(1회성).
    pub fn take_action(&mut self) -> Option<TabAction> {
        self.pending.take()
    }

    /// 마지막 탭 본체 클릭의 수식키 `(shift, primary)` — `Switch`와 함께 읽는다(Shift = 연속 · primary = 개별 선택).
    #[must_use]
    pub fn last_click_mods(&self) -> (bool, bool) {
        self.last_mods
    }

    /// 탭 본체 히트(× 상자 포함) — 호스트의 더블클릭 라우팅용.
    #[must_use]
    pub fn tab_index_at(&self, x: i32, y: i32) -> Option<usize> {
        match self.zone_at(x, y) {
            Some(Zone::Tab(i, _) | Zone::Badge(i)) => Some(i),
            _ => None,
        }
    }

    /// 마지막 페인트 기준 탭 `i`의 rect(스크롤 반영 · 잘림 전).
    #[must_use]
    pub fn tab_rect(&self, i: usize) -> Option<Rect> {
        self.layout.borrow().tabs.get(i).copied()
    }

    /// 탭 바 안 빈 공간(탭·[+]·◀▶ 밖) 판정 — 더블클릭 = 새 탭 등.
    #[must_use]
    pub fn empty_area_at(&self, x: i32, y: i32) -> bool {
        self.base.bounds.contains(Point { x, y }) && self.zone_at(x, y).is_none()
    }

    /// **가운데 클릭** = 탭 닫기. [`InputEvent`]에 버튼 구분이 없어 호스트가 부른다.
    pub fn middle_down(&mut self, x: i32, y: i32, inv: &mut Invalidations) {
        if let Some(Zone::Tab(i, _)) = self.zone_at(x, y) {
            if self.can_close(i) {
                self.pending = Some(TabAction::Close(i));
                inv.push(self.base.bounds);
            }
        }
    }

    /// 진행 중 탭 드래그(임계 통과분만) — 호스트의 패널 간 이동 판정용.
    #[must_use]
    pub fn dragging(&self) -> Option<usize> {
        self.drag.and_then(|(i, _, started)| started.then_some(i))
    }

    /// 드래그 상태 강제 해제(호스트가 이동을 수행한 뒤 — 인덱스 무효화 방어).
    pub fn cancel_drag(&mut self) {
        self.drag = None;
    }

    /// 프레스된 탭(드래그 시작 전 후보 포함) — 호스트의 ESC 취소 스냅샷용.
    #[must_use]
    pub fn pressed_tab(&self) -> Option<usize> {
        self.drag.map(|(i, _, _)| i)
    }

    /// 호스트 주도 드래그 시작(패널 간 이양) — 탭 `index`를 잡은 상태(임계 통과 취급).
    pub fn begin_drag(&mut self, index: usize, x: i32, y: i32) {
        self.drag = Some((index, Point { x, y }, true));
        self.drag_cur = Point { x, y };
        self.drag_grab_dx = self.layout.borrow().tabs.get(index).map_or(0, |r| r.w / 2);
    }

    /// 단일행 스크롤 오프셋(물리 px · 마지막 페인트 기준).
    #[must_use]
    pub fn scroll_x(&self) -> i32 {
        self.scroll_x.get()
    }

    /// 단일행 띠를 `dx`(물리 px · 양수 = 오른쪽 내용 보기)만큼 스크롤 — 마지막 페인트의
    /// 범위로 클램프. 다중행에서는 무시.
    pub fn scroll_by(&mut self, dx: i32, inv: &mut Invalidations) {
        if self.multiline || dx == 0 {
            return;
        }
        let max = self.max_scroll();
        let v = (self.scroll_x.get() + dx).clamp(0, max);
        if v != self.scroll_x.get() {
            self.scroll_x.set(v);
            inv.push(self.base.bounds);
        }
    }

    fn max_scroll(&self) -> i32 {
        let lay = self.layout.borrow();
        (lay.content_w - lay.strip.w).max(0)
    }

    fn is_locked(&self, i: usize) -> bool {
        self.locked.get(i).copied().unwrap_or(false)
    }

    fn is_pinned(&self, i: usize) -> bool {
        self.pinned.get(i).copied().unwrap_or(false)
    }

    fn can_close(&self, i: usize) -> bool {
        i < self.titles.len() && !self.is_locked(i) && (self.titles.len() > 1 || self.close_last)
    }

    /// 앞 표식 상자 — 탭 왼쪽 여백 안쪽(핀 점보다 앞).
    fn badge_rect(&self, cell: Rect) -> Rect {
        let d = self.s(BADGE_BOX).min(cell.h.max(1));
        Rect::new(cell.x + self.s(self.pad_x), cell.y + (cell.h - d) / 2, d, d)
    }

    /// 닫기 상자 뒤 오른쪽 여백 = 왼쪽 여백의 40%(nexa-sql 사용자 10-09 "닫기 버튼 뒤 공백이 넓다 → 40% 수준으로") — × 상자 자체에
    /// 안쪽 여백이 있어 그 만큼이면 충분하다.
    /// 182차: `set_close_pad(Some(px))`로 호스트가 지정하면 그 값(배율 적용).
    fn pad_right(&self) -> i32 {
        match self.close_pad {
            Some(p) => self.s(p),
            None => (self.s(self.pad_x) * 2 + 2) / 5,
        }
    }

    /// 닫기(×)/자물쇠 상자 — 탭 오른쪽 여백 안쪽.
    fn close_rect(&self, cell: Rect) -> Rect {
        let d = self.s(CLOSE_BOX);
        Rect::new(
            cell.right() - self.pad_right() - d,
            cell.y + (cell.h - d) / 2,
            d,
            d,
        )
    }

    fn zone_at(&self, x: i32, y: i32) -> Option<Zone> {
        let p = Point { x, y };
        if !self.base.bounds.contains(p) {
            return None;
        }
        let lay = self.layout.borrow();
        if lay.left_btn.contains(p) {
            return Some(Zone::Left);
        }
        if lay.right_btn.contains(p) {
            return Some(Zone::Right);
        }
        if lay.list_btn.contains(p) {
            return Some(Zone::List);
        }
        if !lay.strip.contains(p) {
            return None;
        }
        for (i, r) in lay.tabs.iter().enumerate() {
            if r.w > 0 && r.contains(p) {
                if self.badge(i) != TabBadge::None && self.badge_rect(*r).contains(p) {
                    return Some(Zone::Badge(i));
                }
                let close = !self.is_locked(i) && self.close_rect(*r).contains(p);
                return Some(Zone::Tab(i, close));
            }
        }
        if lay.plus.w > 0 && lay.plus.contains(p) {
            return Some(Zone::Plus);
        }
        None
    }

    /// ◀/▶ 한 단계 — 부분적으로 가려진 다음/이전 탭을 온전히 드러낸다.
    fn scroll_step(&mut self, dir: Zone, inv: &mut Invalidations) {
        let (target, max) = {
            let lay = self.layout.borrow();
            let strip = lay.strip;
            let cur = self.scroll_x.get();
            let max = (lay.content_w - strip.w).max(0);
            let t = match dir {
                Zone::Right => lay
                    .tabs
                    .iter()
                    .find(|r| r.right() > strip.right())
                    .map_or(max, |r| cur + (r.right() - strip.right())),
                _ => lay
                    .tabs
                    .iter()
                    .rev()
                    .find(|r| r.x < strip.x)
                    .map_or(0, |r| cur - (strip.x - r.x)),
            };
            (t, max)
        };
        self.scroll_x.set(target.clamp(0, max));
        inv.push(self.base.bounds);
    }

    /// 드래그 중 재정렬 판정 — 대상 탭의 x 중간점을 통과한 순간에만 스냅(dir2 QA 07-14).
    /// 다중행에서 아래 줄 = 항상 뒤 인덱스라 중간점 규칙이 그대로 성립.
    fn drag_move(&mut self, x: i32, y: i32, inv: &mut Invalidations) {
        let Some((from, press, started)) = self.drag else {
            return;
        };
        let begun =
            started || (x - press.x).abs() > DRAG_THRESHOLD || (y - press.y).abs() > DRAG_THRESHOLD;
        if !begun {
            return;
        }
        // 고스트는 포인터를 따라다닌다 — 움직일 때마다 다시 그린다(탭 줄 한 줄 · 값싸다).
        if self.drag_cur != (Point { x, y }) {
            self.drag_cur = Point { x, y };
            inv.push(self.base.bounds);
        }
        if let Some(Zone::Tab(to, _)) = self.zone_at(x, y) {
            let crossed = to != from && {
                let r = self.layout.borrow().tabs[to];
                let mid = r.x + r.w / 2;
                (to > from && x >= mid) || (to < from && x <= mid)
            };
            if crossed {
                self.pending = Some(TabAction::Move { from, to });
                self.drag = Some((to, Point { x, y }, true));
                inv.push(self.base.bounds);
                return;
            }
        }
        if !started {
            self.drag = Some((from, press, true));
            inv.push(self.base.bounds);
        }
    }

    /// 정사각 `r`의 모서리를 잇는 ×(미저장 점과 같은 크기 · 09-28).
    fn draw_x_in(ctx: &mut dyn DrawCtx, r: Rect, color: Color) {
        let w = (r.w as f32 / 6.0).max(1.2);
        ctx.polyline(&[(r.x, r.y), (r.right(), r.bottom())], color, w);
        ctx.polyline(&[(r.right(), r.y), (r.x, r.bottom())], color, w);
    }

    fn draw_lock_glyph(&self, ctx: &mut dyn DrawCtx, r: Rect, color: Color) {
        // 몸통(아래 절반 채움) + 걸쇠(위 ∩ 꺾은선).
        let bw = (r.w / 2).max(4);
        let bh = (r.h * 3 / 8).max(3);
        let body = Rect::new(r.x + (r.w - bw) / 2, r.y + r.h / 2, bw, bh);
        ctx.fill_round_rect(body, (bw / 5).max(1), color);
        let inset = (bw / 4).max(1);
        let top = body.y - (r.h / 4).max(2);
        ctx.polyline(
            &[
                (body.x + inset, body.y),
                (body.x + inset, top),
                (body.right() - inset, top),
                (body.right() - inset, body.y),
            ],
            color,
            (r.w as f32 / 11.0).max(1.2),
        );
    }

    /// 앞 표식 — 둥근 상자(버튼 바탕) + 플러그 글리프(두 갈래 · 몸통 · 선). 끊김 = 흐림 + 사선.
    fn draw_badge(&self, ctx: &mut dyn DrawCtx, r: Rect, kind: TabBadge, theme: &Theme, st: State) {
        // 바탕은 늘 둥근 사각형(nexa-sql 09-18) · 연결됨 = "연결됨 색"(Switch 켜짐 초록)의 글자 **S**(공유)/**P**(전용) ·
        // 끊김/미연결 = 흐린 플러그 + 사선(그대로).
        let on = kind != TabBadge::LinkOff;
        // ★ 끊김/미연결 배지의 **그림**(플러그 + 사선)만 80 %(nexa-sql 사용자 10-12 "배경은 그대로 · 안의 아이콘만 80 %"):
        //   바탕 둥근 사각형·히트 영역·탭 폭은 그대로, 도형만 가운데로 줄인다 — 글자 배지(S/P)보다 도형이 커 보이던 것을 맞춘다.
        let glyph = {
            let w = (r.w * 4 / 5).max(4);
            let h = (r.h * 4 / 5).max(4);
            Rect::new(r.x + (r.w - w) / 2, r.y + (r.h - h) / 2, w, h)
        };
        let radius = (r.w / 4).max(2);
        // 색(nexa-sql 09-19): **S 공유 = 초록**(연결됨 · 평상시 상태 · Switch 켜짐과 같은 뜻) · **P 전용 = 강조색(파랑)**(예외적·격리된
        // 연결 = "이 탭만 다르다"는 신호 · 탭 강조선과 같은 계열) · 끊김/미연결 = 흐림 · 끊김 확인은 호스트가 빨강으로 따로 알린다.
        // ★ P = **늘 강조색**(nexa-sql 사용자 10-13 "탐색기 연결 행의 P 칩과 같은 두 색" — 종전 `tab_accent`는 탭 바 비활성이면
        //   흐린 회색 · 탭별 선 색을 따라가 칩과 달라 보였다).
        let color = match kind {
            TabBadge::Shared => super::switch::ON_GREEN,
            TabBadge::Link => theme.accent,
            TabBadge::LinkOff | TabBadge::None => theme.text_dim,
        };
        ctx.fill_round_rect_alpha(r, radius, color, if on { 0.16 } else { 0.10 });
        if st.overlay_alpha() > 0.0 {
            ctx.fill_round_rect_alpha(r, radius, theme.text, st.overlay_alpha());
        }
        if on {
            let letter = if kind == TabBadge::Link { "P" } else { "S" };
            // 글자 = 보통 굵기(nexa-sql 사용자 10-13 "Bold 해제").
            ctx.select_font(FontSlot::Base, false);
            let tw = ctx.text_width(letter);
            let ty = ctx.text_center_y(r.y, r.h);
            ctx.text(r.x + (r.w - tw) / 2, ty, r, letter, color);
            return;
        }
        // 아래 도형은 줄인 사각형 기준(바탕은 위에서 원래 `r`로 이미 그렸다).
        let r = glyph;
        let w = (r.w as f32 / 11.0).max(1.2);
        let cx = r.x + r.w / 2;
        let bw = (r.w * 4 / 9).max(5);
        let bh = (r.h / 4).max(3);
        let body = Rect::new(cx - bw / 2, r.y + r.h * 3 / 8, bw, bh);
        // 두 갈래(위) · 몸통 · 선(아래).
        let prong = (r.h / 5).max(2);
        let off = (bw / 4).max(1);
        ctx.polyline(&[(cx - off, body.y), (cx - off, body.y - prong)], color, w);
        ctx.polyline(&[(cx + off, body.y), (cx + off, body.y - prong)], color, w);
        ctx.fill_round_rect(body, (bh / 3).max(1), color);
        let neck = Rect::new(
            cx - (bw / 4).max(1),
            body.bottom(),
            (bw / 2).max(2),
            (r.h / 10).max(1),
        );
        ctx.fill_rect(neck, color);
        ctx.polyline(
            &[(cx, neck.bottom()), (cx, r.bottom() - (r.h / 8).max(1))],
            color,
            w,
        );
        let m = (r.w / 5).max(2);
        ctx.polyline(
            &[(r.x + m, r.bottom() - m), (r.right() - m, r.y + m)],
            theme.text_dim,
            w,
        );
    }

    fn draw_plus_glyph(&self, ctx: &mut dyn DrawCtx, r: Rect, color: Color) {
        let cx = r.x + r.w / 2;
        let cy = r.y + r.h / 2;
        let half = (r.h / 5).max(3);
        let w = (r.h as f32 / 14.0).max(1.2);
        ctx.polyline(&[(cx - half, cy), (cx + half, cy)], color, w);
        ctx.polyline(&[(cx, cy - half), (cx, cy + half)], color, w);
    }

    fn draw_chevron_left(&self, ctx: &mut dyn DrawCtx, area: Rect, color: Color) {
        let cx = area.x + area.w / 2;
        let cy = area.y + area.h / 2;
        let half = (area.h / 5).max(2);
        let w = (area.w as f32 / 10.0).max(1.5);
        ctx.polyline(
            &[
                (cx + half / 2, cy - half),
                (cx - half / 2, cy),
                (cx + half / 2, cy + half),
            ],
            color,
            w,
        );
    }

    /// 배치 계산(paint 전반부) — 폭 측정·줄바꿈/스크롤 클램프. 반환 = (배치, 줄 수).
    fn compute_layout(&self, ctx: &mut dyn DrawCtx) -> (Layout, usize) {
        let b = self.base.bounds;
        let pad = self.s(self.pad_x);
        let gap = self.s(space::XS);
        let close = self.s(CLOSE_BOX);
        let mark = self.s(PIN_MARK);
        let badge = self.s(BADGE_BOX);
        let lh = if self.multiline {
            self.s(self.row_h).clamp(1, b.h.max(1))
        } else {
            b.h.max(1)
        };
        let max_w = self.s(MAX_TAB_W).min(b.w).max(1);
        let min_w = self.s(self.min_w).min(max_w);
        let pad_r = self.pad_right();
        let widths: Vec<i32> = self
            .titles
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let m = if self.is_pinned(i) { mark + gap } else { 0 };
                let bd = if self.badge(i) == TabBadge::None {
                    0
                } else {
                    badge + gap
                };
                let ic = if self.icon(i).is_some() {
                    self.s(ICON_BOX) + gap
                } else {
                    0
                };
                (pad + ic + bd + m + ctx.text_width(t) + gap + close + pad_r)
                    .max(min_w)
                    .min(max_w)
            })
            .collect();
        let plus_w = if self.show_new { lh } else { 0 };

        let mut lay = Layout::default();
        let mut rows = 1usize;
        if self.multiline {
            lay.strip = b;
            lay.content_w = b.w;
            let mut x = b.x;
            let mut row = 0i32;
            for &w in &widths {
                if x + w > b.right() && x > b.x {
                    row += 1;
                    x = b.x;
                }
                lay.tabs.push(Rect::new(x, b.y + row * lh, w, lh));
                x += w;
            }
            if plus_w > 0 {
                if x + plus_w > b.right() && x > b.x {
                    row += 1;
                    x = b.x;
                }
                lay.plus = Rect::new(x, b.y + row * lh, plus_w, lh);
            }
            rows = row as usize + 1;
            self.scroll_x.set(0);
        } else {
            let content = widths.iter().sum::<i32>() + plus_w;
            lay.content_w = content;
            let mut strip = Rect::new(b.x, b.y, b.w, lh);
            if content > b.w {
                // ▾ 탭 목록(켬일 때만): 늘 오른쪽 끝 한 칸 — 나머지 폭을 종전 규칙(◀ ▶ 자리)대로 나눈다.
                let bw = lh.min(b.w / if self.list_button { 3 } else { 2 });
                let b = if self.list_button {
                    lay.list_btn = Rect::new(b.right() - bw, b.y, bw, lh);
                    Rect::new(b.x, b.y, b.w - bw, b.h)
                } else {
                    b
                };
                strip.w = (b.w - bw * 2).max(0);
                // ◀ ▶ 자리(129차): 오른쪽 끝(기본) · 왼쪽 끝 · 양 끝(◀ 왼쪽 · ▶ 오른쪽).
                match self.scroll_buttons {
                    ScrollButtons::End => {
                        lay.left_btn = Rect::new(strip.right(), b.y, bw, lh);
                        lay.right_btn = Rect::new(strip.right() + bw, b.y, bw, lh);
                    }
                    ScrollButtons::Start => {
                        lay.left_btn = Rect::new(b.x, b.y, bw, lh);
                        lay.right_btn = Rect::new(b.x + bw, b.y, bw, lh);
                        strip.x = b.x + bw * 2;
                    }
                    ScrollButtons::Split => {
                        lay.left_btn = Rect::new(b.x, b.y, bw, lh);
                        strip.x = b.x + bw;
                        lay.right_btn = Rect::new(strip.right(), b.y, bw, lh);
                    }
                }
            }
            lay.strip = strip;
            let max_scroll = (content - strip.w).max(0);
            let mut scroll = self.scroll_x.get();
            if self.ensure_active.take() {
                if let Some(&aw) = widths.get(self.active) {
                    let ax: i32 = widths.iter().take(self.active).sum();
                    if ax < scroll {
                        scroll = ax;
                    } else if ax + aw > scroll + strip.w {
                        scroll = ax + aw - strip.w;
                    }
                }
            }
            scroll = scroll.clamp(0, max_scroll);
            self.scroll_x.set(scroll);
            let mut x = strip.x - scroll;
            for &w in &widths {
                lay.tabs.push(Rect::new(x, b.y, w, lh));
                x += w;
            }
            if plus_w > 0 {
                lay.plus = Rect::new(x, b.y, plus_w, lh);
            }
        }
        (lay, rows)
    }
}

/// `inner`가 `clip` 안에 완전히 들어가는가(클립 없는 폴리라인 글리프 보호).
/// 압정(Pin) 아이콘 — 머리(둥근 원) + 어깨(가로 막대) + 바늘(아래로 가늘게). 도형으로(글꼴 글리프 X · 3-OS 동일) · `r` = 정사각형 자리.
fn draw_pin(ctx: &mut dyn DrawCtx, r: Rect, color: Color) {
    let g = r.w.max(6);
    let x0 = r.x;
    let y0 = r.y;
    // 머리: 위쪽 가운데 둥근 원(지름 g/2).
    let head = (g / 2).max(3);
    ctx.fill_ellipse(Rect::new(x0 + (g - head) / 2, y0, head, head), color);
    // 어깨: 머리 아래 가로 막대(폭 g·높이 1~2).
    let bar_h = (g / 6).max(1);
    let bar_y = y0 + head - bar_h / 2;
    ctx.fill_rect(Rect::new(x0 + g / 8, bar_y, g - g / 4, bar_h), color);
    // 바늘: 어깨 아래 가운데에서 바닥까지(폭 1~2).
    let nw = (g / 6).max(1);
    ctx.fill_rect(
        Rect::new(
            x0 + (g - nw) / 2,
            bar_y + bar_h,
            nw,
            (y0 + g - (bar_y + bar_h)).max(1),
        ),
        color,
    );
}

fn fully_inside(inner: Rect, clip: Rect) -> bool {
    !inner.is_empty()
        && inner.x >= clip.x
        && inner.y >= clip.y
        && inner.right() <= clip.right()
        && inner.bottom() <= clip.bottom()
}

impl Control for TabBar {
    fn base(&self) -> &ControlBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut ControlBase {
        &mut self.base
    }
}

impl Widget for TabBar {
    fn bounds(&self) -> Rect {
        self.base.bounds
    }

    fn set_bounds(&mut self, bounds: Rect, inv: &mut Invalidations) {
        if self.base.bounds != bounds {
            let old = self.base.bounds;
            self.base.bounds = bounds;
            self.ensure_active.set(true);
            inv.push(old.union(&bounds));
        }
    }

    fn on_event(&mut self, ev: &InputEvent, inv: &mut Invalidations) {
        match *ev {
            InputEvent::MouseDown {
                x,
                y,
                shift,
                primary,
            } => match self.zone_at(x, y) {
                Some(Zone::Tab(i, close)) => {
                    if close && self.can_close(i) {
                        // × 프레스 — 해제 시 같은 상자면 닫기.
                        self.pressed = Some(Zone::Tab(i, true));
                    } else {
                        // ★ 탭 전환은 **뗄 때**(nexa-sql 09-28 "다른 프로그램처럼 Up에서") — 같은 탭 위에서 뗐거나 드래그(재정렬)가
                        //   시작됐을 때만. 여기서는 수식키와 드래그 후보만 기억한다.
                        self.last_mods = (shift, primary);
                        // 본체 프레스 = 드래그 재정렬 후보.
                        self.drag = Some((i, Point { x, y }, false));
                        self.drag_cur = Point { x, y };
                        self.drag_grab_dx = self.layout.borrow().tabs.get(i).map_or(0, |r| x - r.x);
                    }
                    inv.push(self.base.bounds);
                }
                Some(z @ Zone::Badge(_)) => {
                    // 표식 프레스 — 해제 시 같은 표식이면 동작(탭 전환·드래그 아님).
                    self.pressed = Some(z);
                    inv.push(self.base.bounds);
                }
                Some(z @ (Zone::Plus | Zone::Left | Zone::Right | Zone::List)) => {
                    self.pressed = Some(z);
                    if matches!(z, Zone::Left | Zone::Right) {
                        self.scroll_step(z, inv);
                    }
                    inv.push(self.base.bounds);
                }
                None => {}
            },
            InputEvent::MouseUp { x, y } => {
                // 탭 본체를 눌렀다 뗌: 같은 탭 위에서 뗐으면 전환 · 다른 곳에서 뗐으면 아무것도 없음(버튼 규칙) ·
                // 드래그(재정렬)가 시작됐으면 옮긴 탭을 활성으로(다른 도구와 같다). 호스트 주도 드래그(`begin_drag`)는 호스트가 `cancel_drag`로 정리.
                if let Some((i, _, started)) = self.drag.take() {
                    let over = self.zone_at(x, y);
                    if started || matches!(over, Some(Zone::Tab(j, _)) if j == i) {
                        self.pending = Some(TabAction::Switch(i));
                    }
                    inv.push(self.base.bounds);
                }
                if let Some(p) = self.pressed.take() {
                    let over = self.zone_at(x, y);
                    match (p, over) {
                        (Zone::Tab(i, true), Some(Zone::Tab(j, true))) if i == j => {
                            if self.can_close(i) {
                                self.pending = Some(TabAction::Close(i));
                            }
                        }
                        (Zone::Badge(i), Some(Zone::Badge(j))) if i == j => {
                            self.pending = Some(TabAction::Badge(i));
                        }
                        (Zone::Plus, Some(Zone::Plus)) => self.pending = Some(TabAction::New),
                        (Zone::List, Some(Zone::List)) => self.list_req = true,
                        _ => {}
                    }
                    inv.push(self.base.bounds);
                }
            }
            InputEvent::RightDown { x, y } => match self.zone_at(x, y) {
                Some(Zone::Tab(i, _)) => self.pending = Some(TabAction::Context(i)),
                Some(Zone::Badge(i)) => self.pending = Some(TabAction::BadgeContext(i)),
                _ => {}
            },
            // 가운데 버튼 = 닫기(103차 — `InputEvent::MiddleDown`이 생겨 호스트가 `middle_down`을 따로 부르지 않아도 된다).
            InputEvent::MiddleDown { x, y } => self.middle_down(x, y, inv),
            InputEvent::MouseMove { x, y } => {
                if self.drag.is_some() {
                    self.drag_move(x, y, inv);
                    return;
                }
                let hover = self.zone_at(x, y);
                if hover != self.hover {
                    self.hover = hover;
                    inv.push(self.base.bounds);
                }
            }
            InputEvent::Wheel { delta } => {
                // 세로 휠: 위 = 왼쪽 내용 보기(브라우저 관례).
                let step = self.s(WHEEL_STEP);
                self.scroll_by(-delta * step / WHEEL_DELTA, inv);
            }
            InputEvent::HWheel { delta } => {
                let step = self.s(WHEEL_STEP);
                self.scroll_by(delta * step / WHEEL_DELTA, inv);
            }
            _ => {}
        }
    }

    fn paint(&self, ctx: &mut dyn DrawCtx, theme: &Theme) {
        let b = self.base.bounds;
        if b.is_empty() {
            *self.layout.borrow_mut() = Layout::default();
            return;
        }
        ctx.select_font(FontSlot::Base, false);
        ctx.fill_rect(b, theme.chrome_bg);
        let (lay, rows) = self.compute_layout(ctx);
        let strip = lay.strip;
        let pad = self.s(self.pad_x);
        let gap = self.s(space::XS);
        let mark = self.s(PIN_MARK);
        let drag_idx = self.dragging();
        let hover_tab = match self.hover {
            Some(Zone::Tab(i, c)) => Some((i, c)),
            Some(Zone::Badge(i)) => Some((i, false)),
            _ => None,
        };

        for (i, cell) in lay.tabs.iter().enumerate() {
            let clip = cell.intersection(&strip);
            if clip.is_empty() {
                continue;
            }
            let active = i == self.active;
            let hover = hover_tab.is_some_and(|(h, _)| h == i);
            let hover_close = hover_tab == Some((i, true));
            let locked = self.is_locked(i);
            if drag_idx == Some(i) {
                // 잡은 탭의 제자리(= 놓일 자리 · 라이브 미리보기) = 자리 표시만 — 본체는 고스트로 포인터 아래(맨 마지막에 그린다).
                ctx.fill_rect(clip, theme.chrome_bg);
                ctx.fill_rect_alpha(clip, theme.accent, 0.12);
                for edge in [
                    Rect::new(cell.x, cell.y, 1, cell.h),
                    Rect::new(cell.right() - 1, cell.y, 1, cell.h),
                ] {
                    let e = edge.intersection(&clip);
                    if !e.is_empty() {
                        ctx.fill_rect(e, theme.accent);
                    }
                }
                continue;
            }
            if active {
                ctx.fill_rect(clip, theme.panel_bg);
                if hover {
                    ctx.fill_rect_alpha(clip, theme.text, hover_alpha(true, 1.0));
                }
                let line = Rect::new(cell.x, cell.y, cell.w, self.s(2).max(1)).intersection(&clip);
                if !line.is_empty() {
                    ctx.fill_rect(line, self.tab_accent_of(i, theme));
                }
            } else {
                ctx.state_layer(
                    clip,
                    theme.text,
                    State::of(false, hover, drag_idx == Some(i), true),
                );
                let inset = self.s(space::S);
                let sep = Rect::new(cell.right() - 1, cell.y + inset, 1, cell.h - inset * 2)
                    .intersection(&clip);
                if !sep.is_empty() {
                    ctx.fill_rect(sep, theme.border);
                }
                // 묶인 탭(동시 편집 칸) = 활성 탭과 같은 상단 줄(사용자 09-22 "동시에 선택된 탭은 Focus 선").
                if self.is_grouped(i) {
                    let line =
                        Rect::new(cell.x, cell.y, cell.w, self.s(2).max(1)).intersection(&clip);
                    if !line.is_empty() {
                        // 묶인 탭도 **자기** 탭 색(사용자 09-23 "원래 자기 탭 색").
                        ctx.fill_rect(line, self.tab_accent_of(i, theme));
                    }
                }
            }
            // 아이콘(폴더·드라이브) + 앞 표식(이미지 버튼) + 핀 점 표식 + 제목.
            let mut tx = cell.x + pad;
            if let Some(img) = self.icon(i) {
                let isz = self.s(ICON_BOX).min(cell.h.max(1));
                let boxr = Rect::new(tx, cell.y + (cell.h - isz) / 2, isz, isz);
                if fully_inside(boxr, clip) {
                    let fit = image_fit_contain(boxr, img.w as i32, img.h as i32);
                    ctx.image_scaled(fit, img, clip);
                }
                tx += isz + gap;
            }
            let bkind = self.badge(i);
            if bkind != TabBadge::None {
                let br = self.badge_rect(*cell);
                if fully_inside(br, clip) {
                    let z = Zone::Badge(i);
                    let st = State::of(false, self.hover == Some(z), self.pressed == Some(z), true);
                    self.draw_badge(ctx, br, bkind, theme, st);
                }
                tx += br.w + gap;
            }
            let cr = self.close_rect(*cell);
            // 고정 표식은 제목 **뒤**(공백 1칸 뒤 · 압정 아이콘 · nexa-sql 사용자 10-06 — 종전 제목 앞 동그라미는 "무슨 뜻인지"
            //   읽히지 않았다) → 제목 자리는 표식 폭만큼 줄인다.
            let pin_w = if self.is_pinned(i) { mark + gap } else { 0 };
            let text_clip =
                Rect::new(tx, cell.y, cr.x - gap - tx - pin_w, cell.h).intersection(&clip);
            if !text_clip.is_empty() {
                // 제목 색: 호스트 덮어쓰기(미저장 탭 등) > 활성 text · 비활성 text_dim.
                let fg =
                    self.title_color(i)
                        .unwrap_or(if active { theme.text } else { theme.text_dim });
                let ty = ctx.text_center_y(cell.y, cell.h);
                ctx.text(tx, ty, text_clip, &self.titles[i], fg);
            }
            if self.is_pinned(i) {
                let tw = ctx.text_width(&self.titles[i]).min(text_clip.w.max(0));
                let pr = Rect::new(tx + tw + gap, cell.y + (cell.h - mark) / 2, mark, mark);
                if fully_inside(pr, clip) {
                    draw_pin(ctx, pr, self.tab_accent(theme));
                }
            }
            // 닫기 상자(Sublime식 · nexa-sql 09-28): 잠김 = 자물쇠 · **미저장 = 구분색 동그라미**(상자 hover면 같은 색 ×) ·
            //   저장할 것 없음 = hover/활성 때 구분색 ×. 구분색 = 그 탭의 줄 색(새 탭 = 경고색 · 파일 = 강조색 · 미리보기 = 미리보기색).
            if fully_inside(cr, clip) {
                let ind = self.tab_accent_of(i, theme);
                let dirty = self.is_dirty(i);
                // 점과 × = **같은 크기**(점 지름 = 상자의 2/5 · × 도 그 정사각 안에 · 사용자 09-28 "크기 차이가 심하다").
                let d = (cr.w * 2 / 5).max(4);
                let inner = Rect::new(cr.x + (cr.w - d) / 2, cr.y + (cr.h - d) / 2, d, d);
                if locked {
                    self.draw_lock_glyph(ctx, cr, theme.text_dim);
                } else if dirty && !hover_close {
                    ctx.fill_ellipse(inner, ind);
                } else if self.close_always || hover || active || dirty {
                    let pressed = self.pressed == Some(Zone::Tab(i, true));
                    let st = State::of(false, hover_close, pressed, true);
                    if st.overlay_alpha() > 0.0 {
                        // hover 배경 원도 점 크기에 맞춰(사방 3px 여유).
                        let pad = (d / 2).max(3);
                        let bg = Rect::new(inner.x - pad, inner.y - pad, d + pad * 2, d + pad * 2);
                        ctx.fill_round_rect_alpha(bg, bg.w / 2, ind, st.overlay_alpha());
                    }
                    // × 는 점보다 조금 작게(사용자 09-28 "더 작은 닫기 버튼") — 점 지름의 80 % 정사각.
                    let xd = (d * 4 / 5).max(4);
                    let xr = Rect::new(inner.x + (d - xd) / 2, inner.y + (d - xd) / 2, xd, xd);
                    Self::draw_x_in(ctx, xr, ind);
                }
            }
        }

        // [+] 새 탭.
        let plus_clip = lay.plus.intersection(&strip);
        if fully_inside(lay.plus, plus_clip) {
            let st = State::of(
                false,
                self.hover == Some(Zone::Plus),
                self.pressed == Some(Zone::Plus),
                true,
            );
            ctx.state_layer(lay.plus, theme.text, st);
            self.draw_plus_glyph(ctx, lay.plus, theme.text_dim);
        }

        // ◀ ▶ (단일행 넘침) — 띠 밖으로 나간 탭을 덮고 그린다.
        if !lay.left_btn.is_empty() {
            // 버튼 바탕 + 띠 쪽 가장자리 구분선(End = 묶음 왼쪽 · Start = 묶음 오른쪽 · Split = 각 버튼의 띠 쪽).
            ctx.fill_rect(lay.left_btn, theme.chrome_bg);
            ctx.fill_rect(lay.right_btn, theme.chrome_bg);
            let (lb, rb) = (lay.left_btn, lay.right_btn);
            let edges: [Option<i32>; 2] = match self.scroll_buttons {
                ScrollButtons::End => [Some(lb.x), None],
                ScrollButtons::Start => [Some(rb.right() - 1), None],
                ScrollButtons::Split => [Some(lb.right() - 1), Some(rb.x)],
            };
            for x in edges.into_iter().flatten() {
                ctx.fill_rect(Rect::new(x, lb.y, 1, lb.h), theme.border);
            }
            let scroll = self.scroll_x.get();
            let max = (lay.content_w - strip.w).max(0);
            for (z, r, enabled) in [
                (Zone::Left, lay.left_btn, scroll > 0),
                (Zone::Right, lay.right_btn, scroll < max),
            ] {
                let st = State::of(
                    false,
                    self.hover == Some(z),
                    self.pressed == Some(z),
                    enabled,
                );
                ctx.state_layer(r, theme.text, st);
                let c = if enabled { theme.text } else { theme.text_dim };
                if z == Zone::Left {
                    self.draw_chevron_left(ctx, r, c);
                } else {
                    draw_chevron_right(ctx, r, c);
                }
            }
        }

        // ▾ 탭 목록(단일행 넘침 + 켬) — ◀ ▶ 와 같은 바탕 · 상태 레이어 · 아래 화살표.
        if !lay.list_btn.is_empty() {
            let r = lay.list_btn;
            ctx.fill_rect(r, theme.chrome_bg);
            if self.scroll_buttons != ScrollButtons::End {
                ctx.fill_rect(Rect::new(r.x, r.y, 1, r.h), theme.border);
            }
            let st = State::of(
                false,
                self.hover == Some(Zone::List),
                self.pressed == Some(Zone::List),
                true,
            );
            ctx.state_layer(r, theme.text, st);
            let (cx, cy) = (r.x + r.w / 2, r.y + r.h / 2);
            let half = (r.h / 5).max(2);
            ctx.polyline(
                &[
                    (cx - half, cy - half / 2),
                    (cx, cy + half / 2),
                    (cx + half, cy - half / 2),
                ],
                theme.text,
                (r.w as f32 / 10.0).max(1.5),
            );
        }

        ctx.fill_rect(Rect::new(b.x, b.bottom() - 1, b.w, 1), theme.border);
        // ★ 드래그 고스트 — 포인터 x를 따라가고(띠 안으로 클램프) 세로는 잡은 탭이 지금 놓인 줄 · 탭 줄 층의 맨 마지막.
        if let Some(cell) = drag_idx.and_then(|i| lay.tabs.get(i).copied()) {
            let i = drag_idx.unwrap_or(0);
            let gx = (self.drag_cur.x - self.drag_grab_dx)
                .clamp(strip.x, (strip.right() - cell.w).max(strip.x));
            let g = Rect::new(gx, cell.y, cell.w, cell.h);
            ctx.fill_rect(g, theme.panel_bg);
            for edge in [
                Rect::new(g.x, g.y, g.w, 1),
                Rect::new(g.x, g.bottom() - 1, g.w, 1),
                Rect::new(g.x, g.y, 1, g.h),
                Rect::new(g.right() - 1, g.y, 1, g.h),
            ] {
                ctx.fill_rect(edge, self.tab_accent(theme));
            }
            if let Some(title) = self.titles.get(i) {
                let ty = ctx.text_center_y(g.y, g.h);
                let inner = Rect::new(g.x + 1, g.y + 1, (g.w - 2).max(0), (g.h - 2).max(0));
                ctx.text(g.x + pad, ty, inner, title, theme.text);
            }
        }
        *self.layout.borrow_mut() = lay;
        if self.lines.replace(rows) != rows {
            self.lines_changed.set(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::ProbeCtx;

    /// ProbeCtx: 글자 폭 7 · 글자 높이 16. pad 8 · gap 4 · 닫기 상자 16.
    fn bar_sized(
        titles: &[&str],
        active: usize,
        w: i32,
        h: i32,
        multiline: bool,
    ) -> (TabBar, Invalidations) {
        let mut inv = Invalidations::default();
        let mut t = TabBar::new();
        t.set_multiline(multiline);
        t.set_bounds(Rect::new(0, 0, w, h), &mut inv);
        t.set_tabs(
            titles.iter().map(|s| (*s).to_string()).collect(),
            active,
            &mut inv,
        );
        t.paint(&mut ProbeCtx, &Theme::dark());
        (t, inv)
    }

    fn bar(titles: &[&str], active: usize) -> (TabBar, Invalidations) {
        bar_sized(titles, active, 600, 28, false)
    }

    /// 182차(nexa-dir3 사용자 10-09): 최소 폭 = 짧은 제목도 그 폭 · 최대 폭 상한 · × 뒤 여백 = `set_close_pad`(기본 = pad_x) —
    /// 줄이면 탭 폭도 그만큼 줄고 × 상자는 오른쪽 끝에 붙는다.
    #[test]
    fn min_width_and_close_pad() {
        let (mut t, mut inv) = bar(&["a", "bb"], 0);
        let w0 = t.tab_rect(0).unwrap().w;
        t.set_min_width(120, &mut inv);
        t.paint(&mut ProbeCtx, &Theme::dark());
        assert_eq!(t.tab_rect(0).unwrap().w, 120, "짧은 제목 = 최소 폭");
        assert_eq!(t.tab_rect(1).unwrap().w, 120);
        t.set_min_width(9999, &mut inv);
        t.paint(&mut ProbeCtx, &Theme::dark());
        assert_eq!(t.tab_rect(0).unwrap().w, MAX_TAB_W, "최대 폭 상한");
        t.set_min_width(0, &mut inv);
        t.set_close_pad(Some(2), &mut inv);
        t.paint(&mut ProbeCtx, &Theme::dark());
        let r = t.tab_rect(0).unwrap();
        let def = (space::S * 2 + 2) / 5;
        assert_eq!(
            r.w,
            w0 - (def - 2),
            "× 뒤 여백 기본(40 %) → 2 = 폭 그 차이만큼"
        );
        assert_eq!(
            t.close_rect(r).right(),
            r.right() - 2,
            "× 상자가 오른쪽 끝 2 px 안쪽"
        );
        t.set_close_pad(None, &mut inv);
        t.paint(&mut ProbeCtx, &Theme::dark());
        assert_eq!(t.tab_rect(0).unwrap().w, w0, "None = 기본(40 %)");
    }

    /// ★ dir2 탭 기능(GUI-040·046 · nexa-dir3 103차): 아이콘이 탭 폭을 넓히고 제목 앞에 그려진다 · 툴팁은 hover 중인 탭에서만 ·
    /// `MiddleDown` 사건으로 닫힌다 · 같은 아이콘 재설정 = 무효화 없음.
    #[test]
    fn icons_tips_and_middle_click() {
        use crate::controls::RecordCtx;
        let (mut t, _) = bar(&["a", "b"], 0);
        let w_plain = t.tab_rect(0).unwrap().w;
        let img = Rc::new(IconImage::swatch(16, (0, 0, 255)));
        let mut inv = Invalidations::default();
        t.set_icons(vec![Some(Rc::clone(&img)), None], &mut inv);
        assert!(!inv.is_empty());
        let mut inv2 = Invalidations::default();
        t.set_icons(vec![Some(Rc::clone(&img)), None], &mut inv2);
        assert!(inv2.is_empty(), "같은 아이콘 = 무효화 없음");
        let mut rec = RecordCtx::with_surface(600, 28);
        t.paint(&mut rec, &Theme::dark());
        let r0 = t.tab_rect(0).unwrap();
        let r1 = t.tab_rect(1).unwrap();
        assert_eq!(r0.w, w_plain + 16 + 4, "아이콘 상자 + 간격");
        assert_eq!(r1.w, w_plain, "아이콘 없는 탭은 그대로");
        assert_eq!(rec.images.len(), 1, "아이콘 하나");
        assert!(rec.images[0].x >= r0.x && rec.images[0].right() <= r0.right());
        assert!(t.icon(0).is_some() && t.icon(1).is_none() && t.icon(9).is_none());
        // 툴팁: hover 중인 탭 + 글이 있을 때만.
        t.set_tips(vec!["C:/work/a".into(), String::new()]);
        assert_eq!(t.tip(0), "C:/work/a");
        assert_eq!(t.hover_tip(), None, "hover 없음");
        t.on_event(
            &InputEvent::MouseMove {
                x: r0.x + 4,
                y: r0.y + 4,
            },
            &mut inv,
        );
        assert_eq!(
            t.hover_tip().map(|(i, s, r)| (i, s.to_string(), r)),
            Some((0, "C:/work/a".to_string(), r0))
        );
        t.on_event(
            &InputEvent::MouseMove {
                x: r1.x + 4,
                y: r1.y + 4,
            },
            &mut inv,
        );
        assert_eq!(t.hover_tip(), None, "빈 글 = 없음");
        // 가운데 클릭 = 닫기(탭 2개 · 잠기지 않음).
        t.on_event(
            &InputEvent::MiddleDown {
                x: r1.x + 4,
                y: r1.y + 4,
            },
            &mut inv,
        );
        assert_eq!(t.take_action(), Some(TabAction::Close(1)));
    }

    /// 미저장 점(09-28): 바뀔 때만 무효화 · 부족분 = false.
    #[test]
    fn dirty_marks_invalidate_only_on_change() {
        let (mut t, _) = bar(&["a", "b"], 0);
        let mut inv = Invalidations::default();
        t.set_dirty(vec![true], &mut inv);
        assert!(!inv.is_empty());
        assert!(t.is_dirty(0) && !t.is_dirty(1));
        let mut inv2 = Invalidations::default();
        t.set_dirty(vec![true], &mut inv2);
        assert!(inv2.is_empty());
        t.paint(&mut ProbeCtx, &Theme::dark());
    }

    /// 탭별 제목 글자 색 덮어쓰기(nexa-sql 09-28 미저장 탭): 바뀔 때만 무효화 · 부족분 = None · 비활성 탭에도 적용(조회).
    #[test]
    fn title_colors_override_and_invalidate_only_on_change() {
        let (mut t, _) = bar(&["a", "b", "c"], 0);
        let mut inv = Invalidations::default();
        assert_eq!(t.title_color(1), None);
        t.set_title_colors(vec![None, Some(Color(0x00FF_8800))], &mut inv);
        assert!(!inv.is_empty(), "첫 설정 = 무효화");
        assert_eq!(t.title_color(0), None);
        assert_eq!(t.title_color(1), Some(Color(0x00FF_8800)));
        assert_eq!(t.title_color(2), None, "부족분 = None");
        let mut inv2 = Invalidations::default();
        t.set_title_colors(vec![None, Some(Color(0x00FF_8800))], &mut inv2);
        assert!(inv2.is_empty(), "같은 값 = 무효화 없음");
        t.paint(&mut ProbeCtx, &Theme::dark());
    }

    fn down(t: &mut TabBar, inv: &mut Invalidations, x: i32, y: i32) {
        t.on_event(
            &InputEvent::MouseDown {
                x,
                y,
                shift: false,
                primary: false,
            },
            inv,
        );
    }

    fn up(t: &mut TabBar, inv: &mut Invalidations, x: i32, y: i32) {
        t.on_event(&InputEvent::MouseUp { x, y }, inv);
    }

    fn mv(t: &mut TabBar, inv: &mut Invalidations, x: i32, y: i32) {
        t.on_event(&InputEvent::MouseMove { x, y }, inv);
    }

    fn click(t: &mut TabBar, inv: &mut Invalidations, x: i32, y: i32) {
        down(t, inv, x, y);
        up(t, inv, x, y);
    }

    fn center(r: Rect) -> (i32, i32) {
        (r.x + r.w / 2, r.y + r.h / 2)
    }

    fn close_center(t: &TabBar, i: usize) -> (i32, i32) {
        center(t.close_rect(t.tab_rect(i).unwrap()))
    }

    #[test]
    fn click_switches_close_box_closes_and_plus_creates() {
        let (mut t, mut inv) = bar(&["alpha", "beta"], 0);
        // 탭0 폭 = 8+35+4+16+3 = 66(오른쪽 여백 = 왼쪽의 40% · 10-09) · 탭1 = 59 · [+] = 28.
        assert_eq!(t.tab_rect(0), Some(Rect::new(0, 0, 66, 28)));
        assert_eq!(t.tab_rect(1), Some(Rect::new(66, 0, 59, 28)));
        click(&mut t, &mut inv, 10, 14);
        assert_eq!(t.take_action(), Some(TabAction::Switch(0)));
        let (cx, cy) = close_center(&t, 1);
        click(&mut t, &mut inv, cx, cy);
        assert_eq!(t.take_action(), Some(TabAction::Close(1)));
        let (px, py) = center(t.layout.borrow().plus);
        click(&mut t, &mut inv, px, py);
        assert_eq!(t.take_action(), Some(TabAction::New));
        click(&mut t, &mut inv, 500, 14);
        assert_eq!(t.take_action(), None);
        assert!(t.empty_area_at(500, 14));
    }

    #[test]
    fn close_release_outside_cancels() {
        let (mut t, mut inv) = bar(&["alpha", "beta"], 0);
        let (cx, cy) = close_center(&t, 1);
        down(&mut t, &mut inv, cx, cy);
        assert_eq!(t.take_action(), None, "프레스만으로 닫지 않는다");
        up(&mut t, &mut inv, 10, 14);
        assert_eq!(t.take_action(), None);
    }

    #[test]
    fn last_tab_close_box_switches_instead() {
        let (mut t, mut inv) = bar(&["only"], 0);
        let (cx, cy) = close_center(&t, 0);
        click(&mut t, &mut inv, cx, cy);
        assert_eq!(
            t.take_action(),
            Some(TabAction::Switch(0)),
            "마지막 탭은 닫기 불가"
        );
        t.set_close_last(true);
        click(&mut t, &mut inv, cx, cy);
        assert_eq!(t.take_action(), Some(TabAction::Close(0)));
    }

    #[test]
    fn locked_tab_is_not_closable_but_switches() {
        let (mut t, mut inv) = bar(&["alpha", "beta"], 0);
        t.set_locked(vec![false, true], &mut inv);
        let (cx, cy) = close_center(&t, 1);
        click(&mut t, &mut inv, cx, cy);
        assert_eq!(t.take_action(), Some(TabAction::Switch(1)));
        t.middle_down(cx, cy, &mut inv);
        assert_eq!(t.take_action(), None, "가운데 클릭도 잠긴 탭은 무시");
    }

    #[test]
    fn middle_click_closes_and_right_click_reports_context() {
        let (mut t, mut inv) = bar(&["alpha", "beta"], 0);
        t.middle_down(10, 14, &mut inv);
        assert_eq!(t.take_action(), Some(TabAction::Close(0)));
        t.on_event(&InputEvent::RightDown { x: 80, y: 14 }, &mut inv);
        assert_eq!(t.take_action(), Some(TabAction::Context(1)));
    }

    #[test]
    fn hover_tracks_tabs_and_close_box() {
        let (mut t, mut inv) = bar(&["alpha", "beta"], 0);
        mv(&mut t, &mut inv, 80, 14);
        assert_eq!(t.hover, Some(Zone::Tab(1, false)));
        assert_eq!(t.tab_index_at(80, 14), Some(1));
        let (cx, cy) = close_center(&t, 1);
        mv(&mut t, &mut inv, cx, cy);
        assert_eq!(t.hover, Some(Zone::Tab(1, true)));
        mv(&mut t, &mut inv, 80, 50);
        assert_eq!(t.hover, None);
    }

    /// 앞 표식(nexa-sql Private 세션): 폭을 차지하고 · 좌클릭 = Badge · 우클릭 = BadgeContext · 본체는 종전대로.
    #[test]
    fn badge_reserves_width_and_reports_clicks() {
        let (mut t, mut inv) = bar(&["a", "b"], 0);
        let w0 = t.tab_rect(1).unwrap().w;
        t.set_badges(vec![TabBadge::None, TabBadge::Link], &mut inv);
        t.paint(&mut ProbeCtx, &Theme::dark());
        assert!(t.tab_rect(1).unwrap().w > w0, "표식 폭만큼 넓어진다");
        assert_eq!(t.badge_rect_of(0), None);
        let br = t.badge_rect_of(1).unwrap();
        let (bx, by) = (br.x + br.w / 2, br.y + br.h / 2);
        t.on_event(&InputEvent::RightDown { x: bx, y: by }, &mut inv);
        assert_eq!(t.take_action(), Some(TabAction::BadgeContext(1)));
        down(&mut t, &mut inv, bx, by);
        assert_eq!(
            t.take_action(),
            None,
            "프레스만으로는 동작 없음(탭 전환도 아님)"
        );
        up(&mut t, &mut inv, bx, by);
        assert_eq!(t.take_action(), Some(TabAction::Badge(1)));
        assert_eq!(t.tab_index_at(bx, by), Some(1));
        // 표식 밖 본체 우클릭은 종전 Context.
        let cell = t.tab_rect(1).unwrap();
        t.on_event(
            &InputEvent::RightDown {
                x: cell.right() - 30,
                y: by,
            },
            &mut inv,
        );
        assert_eq!(t.take_action(), Some(TabAction::Context(1)));
    }

    #[test]
    fn pinned_tab_reserves_mark_width() {
        let (mut t, mut inv) = bar(&["alpha", "beta"], 0);
        t.set_pinned(vec![true, false], &mut inv);
        t.paint(&mut ProbeCtx, &Theme::dark());
        assert_eq!(t.tab_rect(0).map(|r| r.w), Some(66 + PIN_MARK + 4));
    }

    #[test]
    fn single_line_fits_without_scroll_buttons() {
        let (t, _) = bar(&["alpha", "beta"], 0);
        let lay = t.layout.borrow();
        assert!(lay.left_btn.is_empty() && lay.right_btn.is_empty());
        assert_eq!(lay.strip, Rect::new(0, 0, 600, 28));
        assert_eq!(t.preferred_height(), DEFAULT_ROW_H);
        assert_eq!(t.lines(), 1);
    }

    /// ◀ ▶ 자리 3가지(129차): 버튼·띠 rect · 히트 · 활성 탭이 띠 안 · 기본 = 오른쪽 끝(종전).
    #[test]
    fn scroll_buttons_placement_start_and_split() {
        let titles: Vec<String> = (0..8).map(|i| format!("tab-{i}")).collect();
        let refs: Vec<&str> = titles.iter().map(String::as_str).collect();
        let (mut t, mut inv) = bar_sized(&refs, 7, 200, 28, false);
        assert_eq!(t.scroll_buttons(), ScrollButtons::End);
        let mut rec = crate::RecordCtx::with_surface(200, 28);
        let mut rects = |t: &mut TabBar, place| {
            t.set_scroll_buttons(place);
            rec.clear();
            t.paint(&mut rec, &Theme::dark());
            let lay = t.layout.borrow();
            (lay.strip, lay.left_btn, lay.right_btn)
        };
        let (strip, lb, rb) = rects(&mut t, ScrollButtons::Start);
        assert_eq!(
            (strip, lb, rb),
            (
                Rect::new(56, 0, 144, 28),
                Rect::new(0, 0, 28, 28),
                Rect::new(28, 0, 28, 28)
            )
        );
        let r7 = t.tab_rect(7).unwrap();
        assert!(r7.x >= strip.x && r7.right() <= strip.right(), "{r7:?}");
        let (strip, lb, rb) = rects(&mut t, ScrollButtons::Split);
        assert_eq!(
            (strip, lb, rb),
            (
                Rect::new(28, 0, 144, 28),
                Rect::new(0, 0, 28, 28),
                Rect::new(172, 0, 28, 28)
            )
        );
        let r7 = t.tab_rect(7).unwrap();
        assert!(r7.x >= strip.x && r7.right() <= strip.right(), "{r7:?}");
        // 왼쪽 버튼 클릭 = 뒤로 스크롤(자리와 무관하게 같은 동작).
        let before = t.scroll_x();
        t.on_event(
            &InputEvent::MouseDown {
                x: 10,
                y: 14,
                shift: false,
                primary: false,
            },
            &mut inv,
        );
        t.on_event(&InputEvent::MouseUp { x: 10, y: 14 }, &mut inv);
        assert!(t.scroll_x() < before, "{} → {}", before, t.scroll_x());
        let (strip, lb, _) = rects(&mut t, ScrollButtons::End);
        assert_eq!((strip.x, lb.x), (0, 144));
    }

    /// ▾ 탭 목록 버튼(nexa-sql T-96): 기본 끔 = 종전 배치 · 켜면 단일행 넘침에서만 오른쪽 끝 한 칸(◀ ▶ 는 그 왼쪽) ·
    /// 눌렀다 떼면 요청 한 번(사각형) · 밖에서 떼면 없음 · 탭이 다 들어가면/다중행이면 버튼 없음 · TabAction 은 내지 않는다.
    #[test]
    fn list_button_only_on_single_line_overflow_and_reports_once() {
        let titles: Vec<String> = (0..8).map(|i| format!("tab-{i}")).collect();
        let refs: Vec<&str> = titles.iter().map(String::as_str).collect();
        let (mut t, mut inv) = bar_sized(&refs, 7, 200, 28, false);
        assert_eq!(t.list_button_rect(), None, "기본 끔");
        t.set_list_button(true);
        t.paint(&mut ProbeCtx, &Theme::dark());
        let (strip, lb, rb) = {
            let lay = t.layout.borrow();
            (lay.strip, lay.left_btn, lay.right_btn)
        };
        let list = t.list_button_rect().expect("넘침 + 켬 = 버튼");
        assert_eq!(list, Rect::new(172, 0, 28, 28), "오른쪽 끝 한 칸");
        assert_eq!(
            (lb, rb),
            (Rect::new(116, 0, 28, 28), Rect::new(144, 0, 28, 28))
        );
        assert_eq!(strip, Rect::new(0, 0, 200 - 84, 28));
        let r7 = t.tab_rect(7).unwrap();
        assert!(r7.right() <= strip.right(), "활성 탭은 띠 안: {r7:?}");
        // 눌렀다 뗌 = 요청 한 번 · 탭 동작은 없다.
        t.on_event(
            &InputEvent::MouseDown {
                x: 180,
                y: 10,
                shift: false,
                primary: false,
            },
            &mut inv,
        );
        assert_eq!(t.take_list_request(), None, "누른 순간에는 아직");
        t.on_event(&InputEvent::MouseUp { x: 180, y: 10 }, &mut inv);
        assert_eq!(t.take_list_request(), Some(list));
        assert_eq!(t.take_list_request(), None, "1회성");
        assert_eq!(t.take_action(), None);
        // 밖에서 떼면 없음.
        t.on_event(
            &InputEvent::MouseDown {
                x: 180,
                y: 10,
                shift: false,
                primary: false,
            },
            &mut inv,
        );
        t.on_event(&InputEvent::MouseUp { x: 20, y: 10 }, &mut inv);
        assert_eq!(t.take_list_request(), None);
        let _ = t.take_action();
        // 탭이 다 들어가면 버튼 없음.
        let (mut t, _) = bar_sized(&["a", "b"], 0, 400, 28, false);
        t.set_list_button(true);
        t.paint(&mut ProbeCtx, &Theme::dark());
        assert_eq!(t.list_button_rect(), None);
        // 다중행이면 넘침이 없으니 버튼 없음.
        let (mut t, _) = bar_sized(&refs, 7, 200, 28, true);
        t.set_list_button(true);
        t.paint(&mut ProbeCtx, &Theme::dark());
        assert_eq!(t.list_button_rect(), None);
    }

    #[test]
    fn single_line_overflow_scrolls_to_keep_active_visible() {
        let titles: Vec<String> = (0..8).map(|i| format!("tab-{i}")).collect();
        let refs: Vec<&str> = titles.iter().map(String::as_str).collect();
        // 탭 폭 = 8+35+4+16+8 = 71 × 8 + [+] 28 = 596 > 200 → 넘침.
        let (mut t, mut inv) = bar_sized(&refs, 7, 200, 28, false);
        let (strip, lb, rb) = {
            let lay = t.layout.borrow();
            (lay.strip, lay.left_btn, lay.right_btn)
        };
        assert_eq!(
            strip,
            Rect::new(0, 0, 200 - 56, 28),
            "◀▶ 만큼 띠가 줄어든다"
        );
        assert_eq!(lb, Rect::new(144, 0, 28, 28));
        assert_eq!(rb, Rect::new(172, 0, 28, 28));
        let r7 = t.tab_rect(7).unwrap();
        assert!(
            r7.x >= strip.x && r7.right() <= strip.right(),
            "활성 탭 7이 띠 안에 온전히: {r7:?}"
        );
        assert!(t.scroll_x() > 0);
        assert_eq!(t.tab_index_at(r7.x + 5, 14), Some(7));
        let r0 = t.tab_rect(0).unwrap();
        assert!(r0.right() <= strip.x, "탭0은 띠 왼쪽으로 밀려난다: {r0:?}");
        assert_eq!(
            t.tab_index_at(r0.x + 5, 14),
            None,
            "왼쪽으로 밀려난 탭은 히트 불가"
        );

        // 활성 → 0: 다음 페인트에서 맨 앞으로.
        t.set_active(0, &mut inv);
        t.paint(&mut ProbeCtx, &Theme::dark());
        assert_eq!(t.scroll_x(), 0);
        assert_eq!(t.tab_rect(0).map(|r| r.x), Some(strip.x));

        // ▶ 클릭 = 부분 가려진 다음 탭(탭2 [132,198))을 온전히 드러낸다 → 198-144 = 54.
        let (bx, by) = center(rb);
        click(&mut t, &mut inv, bx, by);
        assert_eq!(t.scroll_x(), 54);
        t.paint(&mut ProbeCtx, &Theme::dark());
        assert_eq!(t.tab_rect(2).map(|r| r.right()), Some(strip.right()));
        // ◀ 클릭 = 왼쪽으로 가려진 마지막 탭(탭0)을 드러낸다 → 0.
        let (bx, by) = center(lb);
        click(&mut t, &mut inv, bx, by);
        assert_eq!(t.scroll_x(), 0);
        assert!(t.take_action().is_none(), "버튼은 동작을 만들지 않는다");

        // 휠: 위 노치 1 = 왼쪽(이미 0 → 그대로) · 아래 노치 1 = 48px 오른쪽.
        t.on_event(
            &InputEvent::Wheel {
                delta: -WHEEL_DELTA,
            },
            &mut inv,
        );
        assert_eq!(t.scroll_x(), 48);
        t.on_event(
            &InputEvent::HWheel {
                delta: -WHEEL_DELTA,
            },
            &mut inv,
        );
        assert_eq!(t.scroll_x(), 0);
        // 과대 스크롤은 페인트 범위로 클램프.
        t.scroll_by(10_000, &mut inv);
        assert_eq!(
            t.scroll_x(),
            556 - 144,
            "탭 8개 × 5px 줄어든 내용 폭(10-09)"
        );
    }

    #[test]
    fn multiline_wraps_into_rows_and_preferred_height_grows() {
        // 탭 폭 = 71 · [+] = 28. 폭 150 = 줄당 2탭 → 4탭 = 2줄 + [+]는 3번째 줄.
        let (t, _) = bar_sized(&["alpha", "betaa", "gamma", "delta"], 0, 150, 90, true);
        assert_eq!(t.lines(), 3, "2탭×2줄 + [+] 줄");
        assert!(t.take_lines_changed(), "1→3줄 변경 표지");
        assert!(!t.take_lines_changed(), "표지는 1회성");
        assert_eq!(t.preferred_height(), 3 * DEFAULT_ROW_H);
        assert_eq!(t.tab_rect(2), Some(Rect::new(0, 28, 66, 28)));
        assert_eq!(t.tab_index_at(10, 30), Some(2));
        assert_eq!(t.tab_index_at(10, 5), Some(0));
        assert_eq!(t.scroll_x(), 0, "다중행은 스크롤 없음");
        assert!(t.layout.borrow().left_btn.is_empty());
    }

    #[test]
    fn multiline_toggle_marks_lines_changed() {
        let (mut t, _) = bar(&["alpha", "beta"], 0);
        assert!(!t.take_lines_changed());
        t.set_multiline(true);
        assert!(t.is_multiline());
        assert!(t.take_lines_changed(), "모드 전환 = 재레이아웃 신호");
    }

    /// 드래그 고스트(nexa-sql 09-21): 임계를 넘으면 포인터를 따라 다시 그리고(무효화) · 잡은 점의 오프셋을 기억한다 ·
    /// 놓으면 드래그가 끝난다(고스트도 사라진다).
    #[test]
    fn drag_ghost_follows_the_pointer() {
        let (mut t, mut inv) = bar_sized(&["alpha", "beta", "gamma"], 0, 600, 28, false);
        t.paint(&mut ProbeCtx, &crate::theme::Theme::dark());
        let r = t.tab_rect(1).expect("tab");
        t.on_event(
            &InputEvent::MouseDown {
                x: r.x + 10,
                y: r.y + 5,
                shift: false,
                primary: false,
            },
            &mut inv,
        );
        assert_eq!(t.drag_grab_dx, 10, "잡은 점 = 탭 왼쪽에서 10px");
        assert_eq!(t.dragging(), None, "임계 전");
        let mut inv2 = Invalidations::default();
        t.on_event(
            &InputEvent::MouseMove {
                x: r.x + 40,
                y: r.y + 5,
            },
            &mut inv2,
        );
        assert_eq!(t.dragging(), Some(1));
        assert_eq!(t.drag_cur.x, r.x + 40);
        assert!(!inv2.is_empty(), "고스트가 움직였으니 다시 그린다");
        // 그려도 죽지 않는다(자리 표시 + 고스트 경로).
        t.paint(&mut ProbeCtx, &crate::theme::Theme::dark());
        t.on_event(
            &InputEvent::MouseUp {
                x: r.x + 40,
                y: r.y + 5,
            },
            &mut inv,
        );
        assert_eq!(t.dragging(), None);
    }

    #[test]
    fn host_drag_handoff_api() {
        let (mut t, mut inv) = bar(&["alpha", "beta"], 0);
        down(&mut t, &mut inv, 10, 14);
        assert_eq!(t.pressed_tab(), Some(0), "프레스 = 후보");
        assert_eq!(t.dragging(), None, "임계 전 = 미시작");
        mv(&mut t, &mut inv, 30, 14);
        assert_eq!(t.dragging(), Some(0), "임계 통과 = 시작");
        t.cancel_drag();
        assert_eq!(t.pressed_tab(), None, "취소 = 소거");
        t.begin_drag(1, 100, 14);
        assert_eq!(t.dragging(), Some(1), "호스트 주도 시작(이양)");
    }

    #[test]
    fn drag_reorder_single_line_emits_move_on_midpoint() {
        let (mut t, mut inv) = bar(&["alpha", "beta", "gamma"], 0);
        down(&mut t, &mut inv, 10, 14);
        assert_eq!(
            t.take_action(),
            None,
            "누름만으로는 전환하지 않는다(09-28 · 뗄 때)"
        );
        // 탭1 = [71,135) 중간 103. 중간 전은 무동작.
        mv(&mut t, &mut inv, 90, 14);
        assert_eq!(t.take_action(), None);
        mv(&mut t, &mut inv, 110, 14);
        assert_eq!(t.take_action(), Some(TabAction::Move { from: 0, to: 1 }));
        // 호스트가 반영하면 잡은 인덱스 = 목적지 → 연속 드래그.
        assert_eq!(t.dragging(), Some(1));
        up(&mut t, &mut inv, 110, 14);
        assert_eq!(t.dragging(), None);
        assert_eq!(
            t.take_action(),
            Some(TabAction::Switch(1)),
            "드래그로 옮긴 탭이 활성"
        );
    }

    /// ★ 탭 전환은 뗄 때(09-28 nexa-sql "다른 프로그램처럼 Up에서"): 같은 탭 위에서 뗌 = 전환 · 다른 탭 위에서 뗌 = 없음(임계 안 움직임).
    #[test]
    fn switch_happens_on_release_over_same_tab_only() {
        let (mut t, mut inv) = bar(&["alpha", "beta", "gamma"], 0);
        let r1 = t.tab_rect(1).unwrap();
        let (cx, cy) = center(r1);
        down(&mut t, &mut inv, cx, cy);
        assert_eq!(t.take_action(), None);
        up(&mut t, &mut inv, cx + 1, cy);
        assert_eq!(t.take_action(), Some(TabAction::Switch(1)));
        // 눌렀다가 탭 바 밖에서 뗌 = 전환 없음(임계 미만이라 드래그도 아님).
        down(&mut t, &mut inv, cx, cy);
        up(&mut t, &mut inv, cx, cy + 200);
        assert_eq!(t.take_action(), None);
    }

    #[test]
    fn drag_moves_across_lines() {
        // 폭 150 = 줄당 2탭: 0줄=[탭0,탭1] · 1줄=[탭2,탭3].
        let (mut t, mut inv) = bar_sized(&["alpha", "betaa", "gamma", "delta"], 0, 150, 90, true);
        down(&mut t, &mut inv, 10, 5);
        assert_eq!(t.take_action(), None);
        mv(&mut t, &mut inv, 40, 30);
        assert_eq!(
            t.take_action(),
            Some(TabAction::Move { from: 0, to: 2 }),
            "아래 줄로 드래그 이동"
        );
        mv(&mut t, &mut inv, 20, 5);
        assert_eq!(t.take_action(), Some(TabAction::Move { from: 2, to: 0 }));
        up(&mut t, &mut inv, 20, 5);
    }

    #[test]
    fn set_tabs_clamps_active_and_empty_bar_is_inert() {
        let (mut t, mut inv) = bar(&["alpha"], 5);
        assert_eq!(t.active(), 0);
        assert_eq!(t.len(), 1);
        t.set_tabs(Vec::new(), 0, &mut inv);
        t.paint(&mut ProbeCtx, &Theme::dark());
        assert!(t.is_empty());
        // 빈 바에도 [+]는 남는다(맨 앞) · 그 밖은 무동작.
        click(&mut t, &mut inv, 10, 14);
        assert_eq!(t.take_action(), Some(TabAction::New));
        click(&mut t, &mut inv, 100, 14);
        assert_eq!(t.take_action(), None);
        t.middle_down(10, 14, &mut inv);
        assert_eq!(t.take_action(), None);
    }
}
