//! 장식 층 — 글자 범위에 얹는 표시(채움 · 밑줄 · 물결 · 외곽선)의 **순수 모델**(nexa-sql docs/131 · T-166 ②).
//!
//! 호스트(확장)는 층 하나를 통째로 넘기고([`Decorations::set`]), 본문이 바뀌면 이 모델이 **변경 기록의 글자 좌표**로 범위를
//! 옮긴다([`Decorations::sync`]) — 확장을 다시 부르지 않는다. 그리기는 위젯 몫이고 여기는 "이 줄과 겹치는 범위"만 답한다.
//!
//! 편집을 따라가는 규칙:
//! - 범위 **앞**의 변경 = 길이 차만큼 민다 · 범위 **뒤**의 변경 = 그대로
//! - 범위 **안에 걸친** 변경 = 그 범위를 버린다(틀린 자리에 남는 것보다 사라지는 쪽 · 호스트가 다음 계산에서 다시 준다)
//! - 범위의 시작 · 끝에 딱 붙은 순수 삽입 = 범위 밖(범위가 늘어나지 않는다)
//! - 통째 교체(세대가 다름) · 기록이 넘쳐 버려짐 = 전 층 삭제

use super::textbuf::{LineChange, TextBuf};
use nexa_gfx::Color;

/// 층 수 상한 · 한 층의 범위 수 상한(넘는 요청은 앞에서부터만 받는다).
pub const DECO_LAYERS_MAX: usize = 32;
pub const DECO_SPANS_MAX: usize = 20_000;

/// 표시 모양.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecoKind {
    /// 반투명 둥근 채움.
    Fill,
    /// 글자 아래 실선.
    Underline,
    /// 글자 아래 물결.
    Squiggly,
    /// 둥근 테두리.
    Outline,
}

/// 색 — 이름(테마가 답한다 · 밝은/어두운 테마에서 함께 바뀐다) 또는 고정 색(알파 = 채움에만).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecoColor {
    Accent,
    Warn,
    Danger,
    Ok,
    Muted,
    Comment,
    String,
    Keyword,
    Number,
    Function,
    Type,
    /// 고정 색 · 알파(0~255 · 채움의 진하기 — 이름 색은 기본 진하기).
    Rgba(Color, u8),
}

impl DecoColor {
    /// 이름 → 색 종류(모르는 이름 = `None`).
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "accent" => Self::Accent,
            "warn" => Self::Warn,
            "danger" => Self::Danger,
            "ok" => Self::Ok,
            "muted" => Self::Muted,
            "comment" => Self::Comment,
            "string" => Self::String,
            "keyword" => Self::Keyword,
            "number" => Self::Number,
            "function" => Self::Function,
            "type" => Self::Type,
            _ => return None,
        })
    }

    /// 덤프 · 시험용 이름(고정 색 = `#rrggbbaa`).
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Accent => "accent".into(),
            Self::Warn => "warn".into(),
            Self::Danger => "danger".into(),
            Self::Ok => "ok".into(),
            Self::Muted => "muted".into(),
            Self::Comment => "comment".into(),
            Self::String => "string".into(),
            Self::Keyword => "keyword".into(),
            Self::Number => "number".into(),
            Self::Function => "function".into(),
            Self::Type => "type".into(),
            Self::Rgba(c, a) => {
                let (r, g, b) = c.rgb();
                format!("#{r:02x}{g:02x}{b:02x}{a:02x}")
            }
        }
    }
}

/// 층 하나의 스타일.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecoStyle {
    pub kind: DecoKind,
    pub color: DecoColor,
}

/// 층 하나 — 열쇠 · 스타일 · 시작 순으로 정렬된 비겹침 범위 `[from, to)`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecoLayer {
    pub key: String,
    pub style: DecoStyle,
    pub spans: Vec<(usize, usize)>,
}

/// 한 편집기의 장식 층 묶음.
#[derive(Clone, Debug, Default)]
pub struct Decorations {
    layers: Vec<DecoLayer>,
    /// 범위가 맞는 본문의 (통째 교체 세대, 변경 기록 번호).
    epoch: u64,
    seq: u64,
}

/// 범위 목록을 정리한다 — 빈 범위 · 본문 밖은 버리고(끝은 자른다) 시작 순으로 놓고 겹치면 합친다 · 상한까지만.
fn normalize(mut spans: Vec<(usize, usize)>, len: usize) -> Vec<(usize, usize)> {
    spans.retain(|&(a, e)| e > a && a < len);
    for s in &mut spans {
        s.1 = s.1.min(len);
    }
    spans.sort_unstable();
    let mut out: Vec<(usize, usize)> = Vec::with_capacity(spans.len().min(DECO_SPANS_MAX));
    for (a, e) in spans {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = last.1.max(e),
            _ => {
                if out.len() >= DECO_SPANS_MAX {
                    break;
                }
                out.push((a, e));
            }
        }
    }
    out
}

/// 변경 한 건을 범위 목록에 적용한다(정렬 유지). 순수.
fn apply_change(spans: &mut Vec<(usize, usize)>, c: LineChange) {
    let (at, del_end) = (c.at, c.at + c.del);
    let delta = c.ins as isize - c.del as isize;
    // 변경이 닿지 않는 앞쪽(끝 ≤ at)은 그대로 — 정렬돼 있으므로 이분 탐색으로 건너뛴다.
    let first = spans.partition_point(|&(_, e)| e <= at);
    let mut keep = first;
    for i in first..spans.len() {
        let (a, e) = spans[i];
        if a >= del_end {
            // 변경 뒤(순수 삽입이 시작점에 붙은 경우 포함) = 민다.
            spans[keep] = (
                (a as isize + delta).max(0) as usize,
                (e as isize + delta).max(0) as usize,
            );
            keep += 1;
        }
        // 그 밖 = 변경이 범위에 걸쳤다 → 버린다.
    }
    spans.truncate(keep);
}

impl Decorations {
    /// 장식이 하나도 없는가(페인트 · 편집 경로의 빠른 길).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.layers.is_empty()
    }

    /// 층들(덤프 · 시험 · 그리기).
    #[must_use]
    pub fn layers(&self) -> &[DecoLayer] {
        &self.layers
    }

    /// 전 층의 범위 수.
    #[must_use]
    pub fn span_count(&self) -> usize {
        self.layers.iter().map(|l| l.spans.len()).sum()
    }

    /// 열쇠가 `prefix`로 시작하는 층들의 범위 수(확장 하나의 몫을 세는 데 쓴다).
    #[must_use]
    pub fn span_count_of(&self, prefix: &str) -> usize {
        self.layers
            .iter()
            .filter(|l| l.key.starts_with(prefix))
            .map(|l| l.spans.len())
            .sum()
    }

    /// 본문의 지금 판에 맞춘다 — 그 사이의 변경을 차례로 적용한다. 달라진 것이 있으면 `true`.
    pub fn sync(&mut self, buf: &TextBuf) -> bool {
        if self.layers.is_empty() {
            self.epoch = buf.epoch();
            self.seq = buf.change_seq();
            return false;
        }
        if self.epoch == buf.epoch() && self.seq == buf.change_seq() {
            return false;
        }
        let changes: Option<Vec<LineChange>> = if self.epoch == buf.epoch() {
            buf.changes_since(self.seq).map(Iterator::collect)
        } else {
            None
        };
        match changes {
            Some(list) => {
                for c in list {
                    for l in &mut self.layers {
                        apply_change(&mut l.spans, c);
                    }
                }
                self.layers.retain(|l| !l.spans.is_empty());
            }
            None => self.layers.clear(),
        }
        self.epoch = buf.epoch();
        self.seq = buf.change_seq();
        true
    }

    /// 층 `key`를 통째로 바꾼다(빈 목록 = 층 삭제) — 좌표는 본문의 **지금 판** 기준. 바뀌었으면 `true`.
    pub fn set(
        &mut self,
        buf: &TextBuf,
        key: &str,
        style: DecoStyle,
        spans: Vec<(usize, usize)>,
    ) -> bool {
        self.sync(buf);
        let spans = normalize(spans, buf.len());
        let at = self.layers.iter().position(|l| l.key == key);
        match (at, spans.is_empty()) {
            (Some(i), true) => {
                self.layers.remove(i);
                true
            }
            (None, true) => false,
            (Some(i), false) => {
                let l = &mut self.layers[i];
                if l.style == style && l.spans == spans {
                    return false;
                }
                l.style = style;
                l.spans = spans;
                true
            }
            (None, false) => {
                if self.layers.len() >= DECO_LAYERS_MAX {
                    return false;
                }
                self.layers.push(DecoLayer {
                    key: key.to_string(),
                    style,
                    spans,
                });
                true
            }
        }
    }

    /// 열쇠가 `prefix`로 시작하는 층을 전부 지운다(빈 접두 = 전부). 지운 것이 있으면 `true`.
    pub fn clear(&mut self, prefix: &str) -> bool {
        let n = self.layers.len();
        self.layers.retain(|l| !l.key.starts_with(prefix));
        self.layers.len() != n
    }

    /// 층 `layer`에서 `[from, to)`와 겹치는 범위들(정렬 순 · 이분 탐색으로 시작점을 찾는다).
    pub fn overlapping(
        layer: &DecoLayer,
        from: usize,
        to: usize,
    ) -> impl Iterator<Item = (usize, usize)> + '_ {
        let first = layer.spans.partition_point(|&(_, e)| e <= from);
        layer.spans[first..]
            .iter()
            .copied()
            .take_while(move |&(a, _)| a < to)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ST: DecoStyle = DecoStyle {
        kind: DecoKind::Fill,
        color: DecoColor::Warn,
    };

    fn spans_of(d: &Decorations, key: &str) -> Vec<(usize, usize)> {
        d.layers()
            .iter()
            .find(|l| l.key == key)
            .map(|l| l.spans.clone())
            .unwrap_or_default()
    }

    #[test]
    fn set_normalizes_and_replaces() {
        let b = TextBuf::from_string("0123456789".into());
        let mut d = Decorations::default();
        assert!(d.set(&b, "k", ST, vec![(6, 8), (1, 3), (2, 4), (5, 5), (9, 99)]));
        assert_eq!(spans_of(&d, "k"), vec![(1, 4), (6, 8), (9, 10)]);
        // 같은 내용 = 바뀐 것 없음 · 빈 목록 = 층 삭제.
        assert!(!d.set(&b, "k", ST, vec![(1, 4), (6, 8), (9, 10)]));
        assert!(d.set(&b, "k", ST, Vec::new()));
        assert!(d.is_empty());
        assert!(!d.set(&b, "k", ST, vec![(20, 30)]));
    }

    #[test]
    fn spans_follow_edits() {
        let mut b = TextBuf::from_string("ab TODO cd TODO ef".into());
        let mut d = Decorations::default();
        d.set(&b, "k", ST, vec![(3, 7), (11, 15)]);
        // 앞에 넣기 = 둘 다 밀린다.
        b.splice(0, 0, "xx");
        assert!(d.sync(&b));
        assert_eq!(spans_of(&d, "k"), vec![(5, 9), (13, 17)]);
        // 두 범위 사이를 지우기 = 뒤만 당겨진다.
        b.splice(9, 2, "");
        d.sync(&b);
        assert_eq!(spans_of(&d, "k"), vec![(5, 9), (11, 15)]);
        // 시작 경계에 붙은 삽입 = 범위 밖(밀린다) · 끝 경계에 붙은 삽입 = 범위 밖(그대로).
        b.splice(5, 0, "_");
        d.sync(&b);
        assert_eq!(spans_of(&d, "k"), vec![(6, 10), (12, 16)]);
        b.splice(10, 0, "!");
        d.sync(&b);
        assert_eq!(spans_of(&d, "k"), vec![(6, 10), (13, 17)]);
        // 범위 안을 고치면 그 범위만 사라진다.
        b.splice(7, 1, "0");
        d.sync(&b);
        assert_eq!(spans_of(&d, "k"), vec![(13, 17)]);
        // 범위를 걸쳐 지우기 = 사라지고 층도 없어진다.
        b.splice(12, 3, "");
        d.sync(&b);
        assert!(d.is_empty());
    }

    #[test]
    fn whole_replace_and_overflow_drop_everything() {
        let mut b = TextBuf::from_string("hello world".into());
        let mut d = Decorations::default();
        d.set(&b, "k", ST, vec![(0, 5)]);
        b.set_string("other".into());
        assert!(d.sync(&b));
        assert!(d.is_empty());
        d.set(&b, "k", ST, vec![(0, 5)]);
        for _ in 0..600 {
            b.splice(0, 0, "z");
        }
        d.sync(&b);
        assert!(d.is_empty(), "기록이 넘치면 전부 버린다");
    }

    #[test]
    fn clear_by_prefix_and_overlap_query() {
        let b = TextBuf::from_string("0123456789012345678901234567890".into());
        let mut d = Decorations::default();
        d.set(&b, "ext1:a", ST, vec![(0, 2), (4, 6), (10, 12), (20, 25)]);
        d.set(&b, "ext1:b", ST, vec![(1, 2)]);
        d.set(&b, "ext2:a", ST, vec![(3, 4)]);
        assert_eq!(d.span_count(), 6);
        assert_eq!(d.span_count_of("ext1:"), 5);
        let l = &d.layers()[0];
        let got: Vec<_> = Decorations::overlapping(l, 5, 11).collect();
        assert_eq!(got, vec![(4, 6), (10, 12)]);
        assert_eq!(Decorations::overlapping(l, 6, 10).count(), 0);
        assert!(d.clear("ext1:"));
        assert_eq!(d.layers().len(), 1);
        assert!(!d.clear("ext1:"));
        assert!(d.clear(""));
    }

    /// 무작위 편집을 단순 모델(글자마다 표식을 들고 다니는 벡터)과 견준다.
    #[test]
    fn random_edits_match_a_simple_model() {
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut rnd = |n: usize| -> usize {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n.max(1) as u64) as usize
        };
        for round in 0..200 {
            let text: String = (0..40).map(|i| char::from(b'a' + (i % 26) as u8)).collect();
            let mut b = TextBuf::from_string(text);
            // 모델: 글자마다 (범위 번호 또는 없음) · 범위가 깨졌는지.
            let spans = vec![(2, 6), (10, 11), (15, 22), (30, 40)];
            let mut model: Vec<Option<usize>> = vec![None; 40];
            for (i, &(a, e)) in spans.iter().enumerate() {
                for m in &mut model[a..e] {
                    *m = Some(i);
                }
            }
            let mut dead = vec![false; spans.len()];
            let mut d = Decorations::default();
            d.set(&b, "k", ST, spans.clone());
            for _ in 0..(1 + rnd(6)) {
                let len = b.len();
                let pos = rnd(len + 1);
                let del = rnd((len - pos).min(4) + 1);
                let ins = rnd(4);
                // 걸친 범위 = 지운 글자가 범위 안이거나, 삽입 자리가 범위의 **안쪽**(양옆이 같은 범위).
                for i in model[pos..pos + del].iter().flatten() {
                    dead[*i] = true;
                }
                if pos > 0 && pos < len {
                    if let (Some(l), Some(r)) = (model[pos - 1], model[pos]) {
                        if l == r && (ins > 0 || del > 0) {
                            dead[l] = true;
                        }
                    }
                }
                model.splice(pos..pos + del, std::iter::repeat_n(None, ins));
                b.splice(pos, del, &"#".repeat(ins));
                d.sync(&b);
            }
            let mut want: Vec<(usize, usize)> = Vec::new();
            for (i, _) in spans.iter().enumerate() {
                if dead[i] {
                    continue;
                }
                let at: Vec<usize> = model
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| **m == Some(i))
                    .map(|(p, _)| p)
                    .collect();
                if let (Some(a), Some(e)) = (at.first(), at.last()) {
                    want.push((*a, *e + 1));
                }
            }
            assert_eq!(spans_of(&d, "k"), want, "round {round}");
        }
    }
}
