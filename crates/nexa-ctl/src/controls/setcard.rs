//! **설정 카드** 부품 — 설정 창의 한 항목을 그리는 틀과 검색 판정(nexa-sql `prefs_win.rs`의 카드 · `query_hit`에서
//! 앱을 모르는 부분만 공용으로 · nexa-link 12-30 사용자 "공통 적용되지 않는 배치 · 디자인은 공통화").
//!
//! 카드 한 장 = 굵은 **이름**(오른쪽에 설정 **키**) → **설명**(폭에 맞춰 줄바꿈) → (있으면) **알림 줄** → 호스트의
//! 컨트롤 자리 → (있으면) **꼬리 줄**(`Default: …`). 값이 기본과 다르면 왼쪽에 강조선. 컨트롤 · 저장 · 값은 호스트의
//! 몫이다 — 여기는 자리와 글만 정한다: [`SetCard::measure`]로 높이를 재고 [`SetCard::paint`]가 그린 뒤 컨트롤을 놓을
//! 사각형을 돌려준다. 상태가 없어 그릴 때마다 만들어 쓴다.

use nexa_gfx::Color;

use crate::draw::{DrawCtx, FontSlot};
use crate::geom::Rect;
use crate::theme::Theme;

/// 검색어가 항목에 맞는가 — 공백으로 나눈 낱말이 **모두** 맞아야 한다(AND). 낱말 하나는 `short`(키 · 이름)나
/// `long`(설명 · 분류)에 대소문자 없이 들어 있거나, ASCII 낱말이면 `short`의 낱말 머리에서 시작하는 부분열
/// (`cfm` → **c**on**f**ir**m**)이면 맞는다. 빈 검색어는 모두 맞는다.
#[must_use]
pub fn query_hit(query: &str, short: &str, long: &str) -> bool {
    let short = short.to_lowercase();
    let long = long.to_lowercase();
    query.to_lowercase().split_whitespace().all(|word| {
        short.contains(word)
            || long.contains(word)
            || (word.is_ascii() && head_subseq(word, &short))
    })
}

/// `hay`의 어느 낱말 머리에서 시작해 `needle`의 글자가 차례로(건너뛰며) 그 낱말 안에 나오는가.
fn head_subseq(needle: &str, hay: &str) -> bool {
    hay.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .any(|word| {
            let mut rest = word.chars();
            let mut first = true;
            needle.chars().all(|n| {
                if std::mem::take(&mut first) {
                    rest.next() == Some(n)
                } else {
                    rest.any(|c| c == n)
                }
            })
        })
}

/// 글을 폭에 맞춰 낱말 단위로 나눈다(많아야 `max_lines`줄 — 넘는 것은 마지막 줄에 이어 붙는다). 빈 글 = 빈 목록.
pub fn wrap_words(
    text: &str,
    max_w: i32,
    max_lines: usize,
    width: &mut dyn FnMut(&str) -> i32,
) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        let full = lines.len() >= max_lines.max(1);
        match lines.last_mut() {
            Some(line) => {
                let longer = format!("{line} {word}");
                if full || width(&longer) <= max_w {
                    *line = longer;
                } else {
                    lines.push(word.to_owned());
                }
            }
            None => lines.push(word.to_owned()),
        }
    }
    lines
}

/// 알림 줄의 색조.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CardTone {
    /// 안내(흐린 글).
    #[default]
    Info,
    /// 됐다(녹색).
    Ok,
    /// 살펴볼 것(주황).
    Warn,
    /// 틀렸다 · 못 했다(빨강).
    Bad,
}

impl CardTone {
    fn color(self, th: &Theme) -> Color {
        match self {
            Self::Info => th.text_dim,
            Self::Ok => th.ok,
            Self::Warn => th.warn,
            Self::Bad => th.danger,
        }
    }
}

/// 카드 한 장에 적을 것.
#[derive(Clone, Copy, Debug, Default)]
pub struct SetCard<'a> {
    /// 이름(굵게).
    pub title: &'a str,
    /// 설정 키(오른쪽 위 · 비면 적지 않는다).
    pub key: &'a str,
    /// 설명(줄바꿈된다 · 비면 없다).
    pub desc: &'a str,
    /// 알림 줄(오류 · 상태 — 줄바꿈된다)과 그 색조.
    pub note: Option<(&'a str, CardTone)>,
    /// 꼬리 줄(`Default: …` · 비면 없다).
    pub tail: &'a str,
    /// 컨트롤 자리의 높이(px · 0 = 컨트롤 없음).
    pub control_h: i32,
    /// 키 오른쪽에 호스트가 놓을 것(복사 버튼)의 폭(px).
    pub key_room: i32,
    /// 값이 기본과 다르다 — 왼쪽에 강조선을 긋는다.
    pub changed: bool,
    /// 잠겼다 — 글을 흐리게 그린다.
    pub dimmed: bool,
}

/// [`SetCard::paint`]가 돌려주는 자리.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CardPlace {
    /// 카드 전체.
    pub card: Rect,
    /// 컨트롤을 놓을 줄(카드 안쪽 폭 전체 · 높이 = `control_h`). 컨트롤이 없으면 높이 0.
    pub control: Rect,
    /// 키 글의 자리(호스트가 그 오른쪽 `key_room`에 복사 버튼을 놓는다 · 키가 없으면 넓이 0).
    pub key: Rect,
}

/// 카드에 쓰는 치수(논리 px × 배율).
#[derive(Clone, Copy, Debug)]
struct Metrics {
    pad_x: i32,
    pad_y: i32,
    line: i32,
    gap: i32,
}

/// 설명 · 알림 줄의 줄 수 상한.
const MAX_LINES: usize = 6;

impl SetCard<'_> {
    fn metrics(dc: &mut dyn DrawCtx, scale: f32) -> Metrics {
        let px = |v: f32| (v * scale).round() as i32;
        Metrics {
            pad_x: px(14.0),
            pad_y: px(10.0),
            line: dc.text_height() + px(4.0),
            gap: px(6.0),
        }
    }

    /// 폭 `w`인 카드의 높이.
    pub fn measure(&self, dc: &mut dyn DrawCtx, w: i32, scale: f32) -> i32 {
        let m = Self::metrics(dc, scale);
        let inner = (w - 2 * m.pad_x).max(1);
        let mut lines = 1; // 이름
        lines += wrap_words(self.desc, inner, MAX_LINES, &mut |s| dc.text_width(s)).len() as i32;
        if let Some((note, _)) = self.note {
            lines += wrap_words(note, inner, MAX_LINES, &mut |s| dc.text_width(s)).len() as i32;
        }
        if !self.tail.is_empty() {
            lines += 1;
        }
        let control = if self.control_h > 0 {
            self.control_h + 2 * m.gap
        } else {
            0
        };
        2 * m.pad_y + lines * m.line + control
    }

    /// `(x, y)`에 폭 `w`로 그린다. `clip` = 글이 넘지 말아야 할 영역(목록 영역).
    pub fn paint(
        &self,
        dc: &mut dyn DrawCtx,
        th: &Theme,
        (x, y): (i32, i32),
        w: i32,
        scale: f32,
        clip: Rect,
    ) -> CardPlace {
        let px = |v: f32| (v * scale).round() as i32;
        let m = Self::metrics(dc, scale);
        let h = self.measure(dc, w, scale);
        let card = Rect::new(x, y, w, h);
        dc.fill_round_rect(card, px(6.0), th.panel_bg_alt);
        // 밝은 테마는 카드와 바탕의 색이 같다 — 가는 테두리로 카드의 끝을 보인다.
        dc.stroke_round_rect(card, px(6.0), th.border, 1.0);
        if self.changed {
            let bar = Rect::new(x, y + px(6.0), px(3.0), h - 2 * px(6.0));
            dc.fill_rect(bar, th.accent);
        }
        let text = if self.dimmed { th.text_dim } else { th.text };
        let inner = (w - 2 * m.pad_x).max(1);
        let left = x + m.pad_x;
        let mut cy = y + m.pad_y;
        // 이름(굵게) — 키가 있으면 그 앞에서 자른다.
        let mut key = Rect::default();
        let mut title_clip = Rect::new(left, cy, inner, m.line);
        if !self.key.is_empty() {
            let kw = dc.text_width(self.key);
            let kx = (x + w - m.pad_x - self.key_room - kw).max(left);
            key = Rect::new(kx, cy, kw, m.line);
            dc.text(kx, cy, clip, self.key, th.text_dim);
            title_clip.w = (kx - px(8.0) - left).max(0);
        }
        dc.select_font(FontSlot::Base, true);
        if let Some(c) = intersect(title_clip, clip) {
            dc.text(left, cy, c, self.title, text);
        }
        dc.select_font(FontSlot::Base, false);
        cy += m.line;
        for line in wrap_words(self.desc, inner, MAX_LINES, &mut |s| dc.text_width(s)) {
            dc.text(left, cy, clip, &line, th.text_dim);
            cy += m.line;
        }
        if let Some((note, tone)) = self.note {
            for line in wrap_words(note, inner, MAX_LINES, &mut |s| dc.text_width(s)) {
                dc.text(left, cy, clip, &line, tone.color(th));
                cy += m.line;
            }
        }
        let mut control = Rect::new(left, cy, inner, 0);
        if self.control_h > 0 {
            control = Rect::new(left, cy + m.gap, inner, self.control_h);
            cy += self.control_h + 2 * m.gap;
        }
        if !self.tail.is_empty() {
            dc.text(left, cy, clip, self.tail, th.text_dim);
        }
        CardPlace { card, control, key }
    }
}

/// 두 사각형이 겹치는 부분(없으면 `None`).
fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let r = a.right().min(b.right());
    let bt = a.bottom().min(b.bottom());
    (r > x && bt > y).then(|| Rect::new(x, y, r - x, bt - y))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::RecordCtx;

    #[test]
    fn a_query_needs_every_word_and_takes_substrings_and_word_heads() {
        let short = "ui.confirm_ms Confirmation time";
        let long = "How long a button waits · Behavior";
        assert!(query_hit("", short, long));
        assert!(query_hit("  confirm  ", short, long));
        assert!(query_hit("TIME behav", short, long), "case · both fields");
        assert!(query_hit("cfm", short, long), "word-head subsequence");
        assert!(!query_hit("onfx", short, long));
        assert!(!query_hit("confirm nothing", short, long), "AND");
        assert!(!query_hit("fm", "confirm", ""), "must start at a word head");
        assert!(query_hit("ms", short, long), "a later word of the key");
        // 한글은 부분 문자열로.
        assert!(query_hit("확인", "확인 시간", ""));
        assert!(!query_hit("ㅎ", "확인 시간", ""));
    }

    #[test]
    fn words_wrap_at_the_width_and_never_past_the_line_limit() {
        let mut w = |s: &str| s.chars().count() as i32;
        assert!(wrap_words("", 10, 3, &mut w).is_empty());
        assert_eq!(wrap_words("aa bb cc", 5, 3, &mut w), ["aa bb", "cc"]);
        assert_eq!(wrap_words("aa bb cc dd", 2, 2, &mut w), ["aa", "bb cc dd"]);
        assert_eq!(wrap_words("toolongword", 3, 2, &mut w), ["toolongword"]);
    }

    #[test]
    fn the_card_places_the_control_below_the_text_and_marks_a_changed_value() {
        let th = Theme::light();
        let mut dc = RecordCtx::with_surface(600, 400);
        let mut card = SetCard {
            title: "Theme",
            key: "ui.theme",
            desc: "Follow the system or pick one",
            control_h: 28,
            key_room: 24,
            tail: "Default: system",
            ..SetCard::default()
        };
        let clip = Rect::new(0, 0, 600, 400);
        let h = card.measure(&mut dc, 400, 1.0);
        let place = card.paint(&mut dc, &th, (10, 20), 400, 1.0, clip);
        assert_eq!(place.card, Rect::new(10, 20, 400, h));
        assert!(
            dc.strokes
                .iter()
                .any(|(r, _, c)| *r == place.card && *c == th.border),
            "the card has an outline (its fill can match the background)"
        );
        assert_eq!(place.control.h, 28);
        assert!(place.control.y > 20 && place.control.bottom() < 20 + h);
        assert!(place.key.w > 0 && place.key.right() + 24 <= 10 + 400);
        let bars = |dc: &RecordCtx| dc.fills.iter().filter(|(_, c)| *c == th.accent).count();
        assert_eq!(bars(&dc), 0, "no accent bar at the default");
        // 알림 줄이 붙으면 그만큼 길어지고 컨트롤이 내려간다 · 바뀐 값은 강조선.
        card.note = Some(("1000 to 30000", CardTone::Bad));
        card.changed = true;
        let mut dc = RecordCtx::with_surface(600, 400);
        assert!(card.measure(&mut dc, 400, 1.0) > h);
        let lower = card.paint(&mut dc, &th, (10, 20), 400, 1.0, clip);
        assert!(lower.control.y > place.control.y);
        assert_eq!(bars(&dc), 1);
        // 컨트롤이 없는 카드(읽기 전용)는 컨트롤 자리의 높이가 0이다.
        card.control_h = 0;
        let bare = card.paint(&mut dc, &th, (10, 20), 400, 1.0, clip);
        assert_eq!(bare.control.h, 0);
    }
}
