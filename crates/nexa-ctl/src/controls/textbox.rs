//! 텍스트 박스 — **placeholder** · char 단위 편집(캐럿·선택 [`EditState`]) · 포커스 링 · 도움말.
//!
//! 공통 기능은 [`Control`] 기본 메서드로 상속([`super`]).

use super::{image_fit_contain, Control, ControlBase};
use crate::draw::{DrawCtx, FontSlot};
use crate::edit::{
    CharSeq, DecoColor, DecoKind, DecoLayer, DecoStyle, Decorations, EditCommand, EditKey,
    EditState, TextBuf,
};
use crate::event::{InputEvent, Key};
use crate::geom::{Point, Rect};
use crate::theme::{Color, IconImage, Theme};
use crate::widget::{Invalidations, Widget};
use std::rc::Rc;

/// 텍스트 박스 컨트롤.
/// 공백 표시 범위 — Sublime `draw_white_space`(none · selection · all).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WhitespaceMode {
    None,
    #[default]
    Selection,
    All,
}

/// 공백 표시 스타일 — 표시할 글자(공백·탭·줄끝 · `'\0'` = 표시 안 함) · 색(None = 테마 `text_dim`) · 불투명도(0.0~1.0).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WhitespaceStyle {
    pub mode: WhitespaceMode,
    pub space: char,
    pub tab: char,
    pub eol: char,
    pub color: Option<Color>,
    pub alpha: f32,
}

/// 동일 출현 캐시의 열쇠: (본문 판 · 주 선택 시작 · 끝 · 첫 행 · 끝 행 · 가로 스크롤 · 본문 폭 · 접기).
type OccKey = (u64, usize, usize, usize, usize, i32, i32, bool);

/// 동일 출현 캐시 한 칸: 열쇠와 그때 찾은 출현(버퍼 좌표 · 시작 순).
type OccCached = (OccKey, Rc<Vec<(usize, usize)>>);

/// 한 번의 그리기에서 찾는 동일 출현 수의 상한(넘으면 거기서 멈춘다).
const OCC_MAX_HITS: usize = 2000;

/// 한 화면 행(`row` = 그 행의 글 · 버퍼 자리 `ls` 부터)에 **걸친** 바늘 출현을 `out` 에 덧붙인다(버퍼 좌표 · 겹치지 않게 앞에서부터).
/// 행 안에서 시작하는 출현 + 앞 행에서 시작해 이 행으로 넘어온 출현 하나(여러 줄 바늘 = 바늘 안 줄바꿈 자리로만 후보를 잡는다 ·
/// 접힌 행의 이어진 조각(`mid_row`)은 앞 `n-1` 글자 전부가 후보). 본문을 글로 만들지 않는다(`TextBuf::starts_with_at`).
fn occ_scan_row(
    buf: &crate::edit::TextBuf,
    nd: &[char],
    nl: &[usize],
    row: impl Iterator<Item = char>,
    ls: usize,
    mid_row: bool,
    out: &mut Vec<(usize, usize)>,
) {
    let n = nd.len();
    let mut skip_to = 0usize;
    if ls > 0 && n > 1 {
        let pre = if buf.starts_with_at(ls - 1, &['\n']) {
            // 줄 첫머리: 넘어온 출현은 바늘의 줄바꿈이 `ls - 1` 에 놓인다.
            nl.iter()
                .rev()
                .filter(|&&k| k + 1 < n && k < ls)
                .map(|&k| ls - 1 - k)
                .find(|&i| buf.starts_with_at(i, nd))
        } else if mid_row {
            (ls.saturating_sub(n - 1)..ls).find(|&i| buf.starts_with_at(i, nd))
        } else {
            None
        };
        if let Some(i) = pre {
            out.push((i, i + n));
            skip_to = i + n - ls;
        }
    }
    for (k, ch) in row.enumerate() {
        if out.len() >= OCC_MAX_HITS {
            break;
        }
        if k >= skip_to && ch == nd[0] && buf.starts_with_at(ls + k, nd) {
            out.push((ls + k, ls + k + n));
            skip_to = k + n;
        }
    }
}

/// 동일 출현 외곽선 스타일(nexa-sql `editor.occurrence_*` · 사용자 09-17 "1px 선 · 글에 안 겹치게 1px 여백 · 색+투명도").
/// 상자 = 글자 상자 좌우 2px 확장(1px 여백 + 1px 선) · 세로 = 행 전체 + 1(위/아래 행의 상자가 **선을 공유**해
/// 떨어지거나 2px가 되지 않는다 · Sublime). 선 색은 배경에 알파를 미리 섞어 불투명으로 그린다(겹친 선이 진해지지 않게).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OccurrenceStyle {
    /// 둥근 사각형(false = 사각형).
    pub round: bool,
    /// 선 색(None = 테마 `accent`) · 알파 0 = 선 없음.
    pub line: Option<Color>,
    pub line_alpha: f32,
    /// 선 두께 px(0 = 선 없음).
    pub width: i32,
    /// 배경 색(None 또는 알파 0 = 투명).
    pub fill: Option<Color>,
    pub fill_alpha: f32,
}

impl Default for OccurrenceStyle {
    fn default() -> Self {
        OccurrenceStyle {
            round: false,
            line: None,
            line_alpha: 0.7,
            width: 1,
            fill: None,
            fill_alpha: 0.0,
        }
    }
}

/// ★ 객체 링크 밑줄 모양(nexa-sql T-256 · 94차 · 사용자 09-29 "물결·솔리드·대시 물결·점").
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LinkLine {
    #[default]
    Solid,
    Dashed,
    Dotted,
    Wavy,
    WavyDashed,
}

/// 객체 링크 밑줄 스타일(정상/미확인 각각) — 색 `None` = 테마(정상 = `accent` · 미확인 = `danger`) · 두께 px(0 = 밑줄 없음).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkStyle {
    pub color: Option<Color>,
    pub width: i32,
    pub line: LinkLine,
}

impl Default for LinkStyle {
    fn default() -> Self {
        LinkStyle {
            color: None,
            width: 1,
            line: LinkLine::Solid,
        }
    }
}

/// Auto indent 설정(nexa-sql docs/49 · Sublime `auto_indent`/`smart_indent`/`indent_to_bracket`/`trim_automatic_white_space`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AutoIndent {
    /// Enter = 현재 줄 들여쓰기 유지.
    pub enabled: bool,
    /// 열림 뒤 증가 · 닫는 토큰 입력 시 감소 · 괄호 사이 indentOutdent.
    pub smart: bool,
    /// 닫히지 않은 괄호 다음 열에 정렬(증가보다 우선).
    pub to_bracket: bool,
    /// 자동으로 넣은 공백만 남은 줄에서 떠나면 비운다.
    pub trim: bool,
}

impl Default for AutoIndent {
    fn default() -> Self {
        AutoIndent {
            enabled: true,
            smart: true,
            to_bracket: false,
            trim: true,
        }
    }
}

/// 들여쓰기 규칙 세트(docs/49 §2 `editor.indent_rules`) — 괄호 + 증가/감소 키워드(대소문자 무시).
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct IndentRules {
    pub open: Vec<char>,
    pub close: Vec<char>,
    pub increase_words: Vec<&'static str>,
    pub decrease_words: Vec<&'static str>,
}

impl IndentRules {
    /// 괄호만.
    #[must_use]
    pub fn brackets() -> Self {
        IndentRules {
            open: vec!['(', '[', '{'],
            close: vec![')', ']', '}'],
            increase_words: Vec::new(),
            decrease_words: Vec::new(),
        }
    }

    /// SQL/PLSQL/T-SQL 블록.
    #[must_use]
    pub fn sql() -> Self {
        IndentRules {
            open: vec!['(', '[', '{'],
            close: vec![')', ']', '}'],
            increase_words: vec![
                "BEGIN",
                "THEN",
                "ELSE",
                "ELSIF",
                "LOOP",
                "DECLARE",
                "IS",
                "AS",
                "CASE",
                "EXCEPTION",
                "DO",
            ],
            decrease_words: vec!["END", "ELSE", "ELSIF", "WHEN", "EXCEPTION", "UNTIL"],
        }
    }

    /// 규칙 없음(유지만).
    #[must_use]
    pub fn none() -> Self {
        IndentRules::default()
    }

    fn pair_of(&self, open: char) -> Option<char> {
        self.open
            .iter()
            .position(|&o| o == open)
            .and_then(|i| self.close.get(i).copied())
    }
}

/// 레인보우 괄호·자동 닫기 옵션(nexa-sql docs/51 · 설정 `rainbow.*`).
#[derive(Clone, Debug, PartialEq)]
pub struct BracketOpts {
    /// 깊이 색 · 짝 없음 · 현재 쌍 강조를 그린다.
    pub rainbow: bool,
    pub pairs: super::pairs::PairOpts,
    /// 짝 없는 괄호를 danger로.
    pub unmatched: bool,
    /// 현재 쌍 강조: 0 = 끔 · 1 = 캐럿이 괄호 옆일 때 · 2 = 감싸는 쌍도.
    pub match_mode: u8,
    /// 깊이 색(비면 테마 `rainbow`).
    pub colors: Vec<Color>,
    /// 자동 닫기·감싸기·건너뛰기(편집 코어).
    pub auto_close: bool,
    /// 이 크기(글자 수)를 넘는 문서는 스캔하지 않는다.
    pub max_chars: usize,
}

impl Default for BracketOpts {
    fn default() -> Self {
        BracketOpts {
            rainbow: true,
            pairs: super::pairs::PairOpts::default(),
            unmatched: true,
            match_mode: 1,
            colors: Vec::new(),
            auto_close: true,
            max_chars: 2 << 20,
        }
    }
}

/// 줄 변경 유형(기준선 대비 · 거터 띠).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffKind {
    /// 기준선에 없던 줄(엔터·붙여넣기로 추가).
    Added,
    /// 기준선의 줄이 같은 자리에서 내용이 바뀜.
    Modified,
    /// 이 줄 **위**에서 기준선의 줄이 사라짐(쐐기 표시).
    DeletedAbove,
}

/// 자동 들여쓰기 판정용 **코드 자리**(nexa-sql T-115 · docs/49 §5): 줄(캐럿 앞 부분)의 글자마다 "문자열·줄 주석 밖인가" +
/// 줄 주석이 시작하는 바이트 자리(없으면 줄 길이). 문자열 = `'…'` · `"…"`(같은 따옴표로 닫힘 · `''`는 닫고 다시 여는 것으로
/// 같은 결과) · 줄 주석 = 문자열 밖의 `--`. 여는/닫는 따옴표 자신은 코드가 아니다. 줄을 넘는 문자열·블록 주석은 보지 않는다
/// (한 줄만 보는 싼 판정 — 강조 토큰을 쓰지 않는다).
#[must_use]
pub fn indent_code_mask(line: &str) -> (Vec<bool>, usize) {
    let mut mask = Vec::with_capacity(line.len());
    let mut quote: Option<char> = None;
    let mut comment_at: Option<usize> = None;
    let mut prev_dash = false;
    for (bi, ch) in line.char_indices() {
        if comment_at.is_some() {
            mask.push(false);
            continue;
        }
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                }
                mask.push(false);
                prev_dash = false;
            }
            None if ch == '\'' || ch == '"' => {
                quote = Some(ch);
                mask.push(false);
                prev_dash = false;
            }
            None if ch == '-' && prev_dash => {
                // 앞의 `-`부터 주석 — 그 글자도 코드가 아니다.
                comment_at = Some(bi - 1);
                if let Some(last) = mask.last_mut() {
                    *last = false;
                }
                mask.push(false);
            }
            None => {
                prev_dash = ch == '-';
                mask.push(true);
            }
        }
    }
    (mask, comment_at.unwrap_or(line.len()))
}

/// 줄 단위 디프(nexa-sql 사용자 09-17 "수정/추가 식별"): 공통 앞·뒤 제거 → 가운데는 LCS(상한 `LCS_CAP`) → 정렬 정합에서
/// (옛 줄 소비 + 새 줄 소비) 쌍 = `Modified` · 새 줄만 = `Added` · 옛 줄만 = 다음 새 줄에 `DeletedAbove`. 상한을 넘으면 가운데 전부 `Modified`.
pub fn diff_lines(base: &[String], cur: &[&str]) -> Vec<(usize, DiffKind)> {
    diff_lines_hint(base, cur, None)
}

/// [`diff_lines`] + **편집 위치 힌트**(현재 줄 · 0 기준): 같은 줄이 이어진 곳(빈 줄 묶음 · 반복 줄)에 넣거나 지우면 diff는 어느
/// 자리를 골라도 같으므로, 공통 앞부분을 최대로 잘라내면 표시가 묶음의 **끝**에 붙는다(사용자 09-23: 123행 뒤에 Enter → 표시가
/// 129행). 순수 삽입/삭제일 때 변경 창을 힌트 줄까지 **위로 밀어**(git의 slider 휴리스틱) 편집한 자리에 표시가 붙게 한다.
pub fn diff_lines_hint(
    base: &[String],
    cur: &[&str],
    hint: Option<usize>,
) -> Vec<(usize, DiffKind)> {
    diff_seq_hint(base, cur, hint)
}

/// 줄 해시 — `str::lines()`와 같은 줄 정의(끝의 `\r`은 뗀다). 기준선·현재 줄 둘 다 이 값으로 비교한다(T-145).
#[must_use]
pub fn line_hash(line: &str) -> u64 {
    let s = line.strip_suffix('\r').unwrap_or(line);
    let mut h = crate::edit::Hash64::new();
    h.write(s.as_bytes());
    h.finish()
}

/// ★ T-145: 현재 본문의 줄 해시 캐시 — [`TextBuf::changes_since`]의 소비자(`hl_states_lines`·`line_widths_max`와 같은 꼴).
#[derive(Default, Debug)]
struct LineHashCache {
    epoch: u64,
    seq: u64,
    /// 버퍼의 모든 줄(마지막 빈 줄 포함) 해시.
    hashes: Vec<u64>,
    ready: bool,
}

impl LineHashCache {
    /// 변경 기록을 따라 바뀐 줄만 다시 해시(기록이 끊겼거나 통째 교체면 전부).
    fn sync(&mut self, buf: &crate::edit::TextBuf) {
        let hash_line = |i: usize| line_hash(&buf.line_text(i));
        let changes = (self.ready && self.epoch == buf.epoch())
            .then(|| buf.changes_since(self.seq))
            .flatten();
        match changes {
            Some(list) => {
                for ch in list {
                    let first = ch.first.min(self.hashes.len());
                    let end = (first + ch.removed).min(self.hashes.len());
                    let fresh: Vec<u64> = (first..first + ch.inserted).map(hash_line).collect();
                    self.hashes.splice(first..end, fresh);
                }
                // 기록은 믿되 길이가 어긋났으면(있을 수 없는 일) 전부 다시.
                if self.hashes.len() != buf.line_count() {
                    self.hashes = (0..buf.line_count()).map(hash_line).collect();
                }
            }
            None => {
                self.hashes = (0..buf.line_count()).map(hash_line).collect();
            }
        }
        self.ready = true;
        self.epoch = buf.epoch();
        self.seq = buf.change_seq();
    }

    /// `str::lines()`가 보는 줄 수 — 본문이 `\n`으로 끝나면 버퍼의 마지막 빈 줄은 줄이 아니다.
    fn logical_len(&self, buf: &crate::edit::TextBuf) -> usize {
        let n = self.hashes.len();
        if n > 0 && buf.line_text(n - 1).is_empty() {
            n - 1
        } else {
            n
        }
    }
}

/// [`diff_lines_hint`]의 일반형 — 줄 글(`String`/`&str`)이든 줄 해시(`u64`)든 같은 알고리즘(T-145).
pub fn diff_seq_hint<A, B>(base: &[A], cur: &[B], hint: Option<usize>) -> Vec<(usize, DiffKind)>
where
    A: PartialEq<B> + PartialEq,
    B: PartialEq,
{
    const LCS_CAP: usize = 1500;
    let mut out: Vec<(usize, DiffKind)> = Vec::new();
    let n = base.len();
    let m = cur.len();
    let mut pre = 0;
    while pre < n && pre < m && base[pre] == cur[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < n - pre && suf < m - pre && base[n - 1 - suf] == cur[m - 1 - suf] {
        suf += 1;
    }
    if let Some(h) = hint {
        // 순수 삽입(cur만 남음) 또는 순수 삭제(base만 남음): 창을 한 줄 위로 옮겨도 diff가 같은 동안(창 바로 앞 줄 == 창 마지막 줄) 민다.
        let (la, lb) = (n - suf - pre, m - suf - pre);
        if la == 0 && lb > 0 {
            while pre > h && pre > 0 && cur[pre - 1] == cur[pre + lb - 1] {
                pre -= 1;
                suf += 1;
            }
        } else if lb == 0 && la > 0 {
            while pre > h && pre > 0 && base[pre - 1] == base[pre + la - 1] {
                pre -= 1;
                suf += 1;
            }
        }
    }
    let (a0, a1, b0, b1) = (pre, n - suf, pre, m - suf);
    if a0 == a1 && b0 == b1 {
        return out;
    }
    if a0 == a1 {
        out.extend((b0..b1).map(|i| (i, DiffKind::Added)));
        return out;
    }
    if b0 == b1 {
        if b0 < m {
            out.push((b0, DiffKind::DeletedAbove));
        } else if m > 0 {
            out.push((m - 1, DiffKind::DeletedAbove));
        }
        return out;
    }
    let (la, lb) = (a1 - a0, b1 - b0);
    if la > LCS_CAP || lb > LCS_CAP {
        // ★ T-117: 상한 초과 = Myers 정합으로 같은 줄을 살린다(종전 = 구간 전체 Modified — 큰 파일에서 멀리 떨어진 두 곳만
        //   고쳐도 사이 수천 줄이 "수정됨"으로 칠해졌다). 입력마다 도는 길이라 차이 수 상한은 작게 — 넘으면 종전대로 뭉갠다.
        const MYERS_MAX_D: usize = 256;
        let Some(mt) = crate::merge3::match_seq(&base[a0..a1], &cur[b0..b1], MYERS_MAX_D) else {
            out.extend((b0..b1).map(|i| (i, DiffKind::Modified)));
            return out;
        };
        // 같은 줄 사이의 틈마다: 옛 줄 수만큼 새 줄 = Modified · 남는 새 줄 = Added · 옛 줄이 더 많으면 다음 같은 줄에 DeletedAbove.
        let mut j = 0usize;
        let mut gap_a = 0usize;
        let mark_gap = |out: &mut Vec<(usize, DiffKind)>, j0: usize, j1: usize, gap_a: usize| {
            for (k, y) in (j0..j1).enumerate() {
                let kind = if k < gap_a {
                    DiffKind::Modified
                } else {
                    DiffKind::Added
                };
                out.push((b0 + y, kind));
            }
            gap_a > j1 - j0
        };
        for hit in &mt {
            match hit {
                Some(jm) => {
                    if mark_gap(&mut out, j, *jm, gap_a) {
                        out.push((b0 + jm, DiffKind::DeletedAbove));
                    }
                    gap_a = 0;
                    j = jm + 1;
                }
                None => gap_a += 1,
            }
        }
        if mark_gap(&mut out, j, lb, gap_a) {
            let at = if b1 < m { b1 } else { m.saturating_sub(1) };
            out.push((at, DiffKind::DeletedAbove));
        }
        out.sort_by_key(|(l, _)| *l);
        out.dedup_by_key(|(l, _)| *l);
        return out;
    }
    // LCS 표(u16 · (la+1)×(lb+1)).
    let w = lb + 1;
    let mut dp = vec![0u16; (la + 1) * w];
    for i in (0..la).rev() {
        for j in (0..lb).rev() {
            dp[i * w + j] = if base[a0 + i] == cur[b0 + j] {
                dp[(i + 1) * w + j + 1] + 1
            } else {
                dp[(i + 1) * w + j].max(dp[i * w + j + 1])
            };
        }
    }
    let (mut i, mut j) = (0usize, 0usize);
    let mut pending_del = 0usize;
    while i < la || j < lb {
        if i < la && j < lb && base[a0 + i] == cur[b0 + j] {
            if pending_del > 0 {
                out.push((b0 + j, DiffKind::DeletedAbove));
                pending_del = 0;
            }
            i += 1;
            j += 1;
        } else if i < la && j < lb && dp[(i + 1) * w + j] == dp[i * w + j + 1] {
            // 둘 다 소비 = 수정.
            out.push((b0 + j, DiffKind::Modified));
            i += 1;
            j += 1;
        } else if j < lb && (i >= la || dp[i * w + j + 1] >= dp[(i + 1) * w + j]) {
            out.push((
                b0 + j,
                if pending_del > 0 {
                    pending_del -= 1;
                    DiffKind::Modified
                } else {
                    DiffKind::Added
                },
            ));
            j += 1;
        } else {
            pending_del += 1;
            i += 1;
        }
    }
    if pending_del > 0 {
        let at = if b1 < m { b1 } else { m.saturating_sub(1) };
        out.push((at, DiffKind::DeletedAbove));
    }
    out.sort_by_key(|(l, _)| *l);
    out.dedup_by_key(|(l, _)| *l);
    out
}

impl Default for WhitespaceStyle {
    fn default() -> Self {
        WhitespaceStyle {
            mode: WhitespaceMode::Selection,
            space: '·',
            tab: '→',
            eol: '\0',
            color: None,
            alpha: 0.4,
        }
    }
}

/// 연속 클릭(더블·트리플) 최대 간격(ms · OS 기본 500).
pub const DOUBLE_CLICK_MS: u64 = 500;

#[derive(Debug)]
pub struct TextBox {
    base: ControlBase,
    /// 포커스 링 표시 여부(기본 켬). 편집기처럼 거의 항상 포커스인 상자는 끈다(nexa-sql 사용자 09-16 "매번 눈에 띄어 불편").
    focus_ring: bool,
    /// ★ 진행 표시 링(혜성 · [`crate::controls::busy`] · 10-07): 호스트가 `set_busy`로 상태만 알리면 상자가 그린다 — 모든 상자가 상속.
    busy: crate::controls::busy::BusyRing,
    /// 호스트가 자기 틀 둘레에 그린다(`busy_ring()`) → 상자는 안 그림(필터 틀처럼 상자를 틀 안에 품는 경우).
    busy_host_paint: bool,
    edit: EditState,
    placeholder: String,
    /// 선행 이미지 아이콘(옵션 · 투명 배경 RGBA). 있으면 placeholder·캐럿이 그 뒤로 밀린다.
    image: Option<Rc<IconImage>>,
    /// Enter 확정 1회성 보고.
    committed: bool,
    /// 내용 변경 1회성 보고.
    changed: bool,
    /// 값이 있으면 우측에 ×(지우기) 버튼 표시(클릭 = 초기화 · 사용자 요청 08-09).
    clearable: bool,
    /// ★ 포커스가 없어도 **고정 빔**(흐린 색)을 그린다(nexa-sql 11-11 "실제 포커스만 깜빡 · 나머지는 빔") — 편집기·대화 작성 상자용.
    idle_caret: bool,
    /// 텍스트 시작 x(페인트가 기록 — 클릭 좌표를 글자 위치로 바꾸는 근거).
    text_x: std::cell::Cell<i32>,
    /// 각 문자 경계의 누적 폭(페인트가 실측해 기록 · 폰트를 모르는 이벤트 경로가 쓴다).
    caret_xs: std::cell::RefCell<Vec<i32>>,
    /// 드래그 선택 중.
    dragging: bool,
    /// 멀티라인 드래그 중 마지막 포인터 자리 · 마지막 자동 걸음의 시각(ms) — 포인터가 **영역 위/아래 밖에 가만히 있어도**
    /// [`Self::tick`]이 같은 자리로 걸음을 되풀이한다(VS Code·Sublime · nexa-sql T-158). 새 타이머·스레드 0.
    drag_at: Option<(i32, i32)>,
    /// ★ 더블/트리플 클릭 뒤 드래그의 단위(Sublime/VS Code · nexa-sql 사용자 11-10): 처음 고른 단어/줄 묶음 `(a, b)`를 앵커로 두고
    ///   캐럿이 간 자리의 묶음까지 넓힌다(`apply_drag_unit`). 놓으면 `None`.
    drag_unit: Option<(DragUnit, usize, usize)>,
    drag_step_ms: u64,
    /// 열(블록) 선택 모드 — 호스트가 Alt+Shift 상태를 밀어 준다(`set_column_mode`).
    column_mode: bool,
    /// 열 선택 드래그 시작점(위젯 좌표) — 드래그 동안 줄마다 같은 x 구간을 선택한다.
    col_anchor: Option<(i32, i32)>,
    /// 마지막 클릭 (캐럿 인덱스, 연속 횟수) — 더블·트리플 판정.
    /// `MouseDown`에는 시각이 없어 **같은 위치 + 무개입**(사이에 키 입력 없음)으로
    /// 연속을 판정한다(시각 주입은 M3-1e). 위치가 다르면 새 체인 = 캐럿 이동만.
    last_click: (usize, u8),
    /// 마지막 MouseDown 시각 — 연속 클릭은 [`DOUBLE_CLICK_MS`] 안에서만 잇는다(nexa-sql 09-15:
    /// 같은 자리를 한참 뒤에 다시 누르면 더블클릭(단어 선택)이 돼 드래그 선택이 시작되지 않던 결함).
    last_click_at: Option<std::time::Instant>,
    /// 가로 스크롤(px · ① 08-13) — 텍스트가 폭을 넘으면 **캐럿이 항상 보이게**
    /// 페인트가 조정한다(셀: 페인트는 &self).
    hscroll: std::cell::Cell<i32>,
    /// IME 조합 중 문자열(08-13) — 캐럿 자리에 밑줄로 끼워 그린다. 확정 전에도
    /// 지금 치는 글자가 보여야 한다(대화 입력과 동일한 경험 — 호스트가 배선).
    /// 우클릭 편집 메뉴(08-13 전수 검사 — 대화 입력에만 있고 일반 필드엔 없었다).
    ctx_menu: super::EditMenu,
    /// 우클릭 편집 메뉴를 `paint`에서 그리지 않고 컨테이너의 팝업 층(`paint_popup`)에만 맡긴다(토스트·카드 위 · nexa-sql 09-22).
    popup_deferred: bool,
    /// 메뉴에서 고른 클립보드 행동(1회성) — OS 클립보드는 호스트 몫이라 요청만 남긴다.
    edit_ctx: Option<EditCtxAction>,
    /// 붙여넣기 항목 활성 근거(호스트가 우클릭 시점에 1회 주입 — 대화 입력과 동일).
    clip_has_text: bool,
    /// 허용 문자 필터(08-22 공용 — Combo 직접 입력 위임의 재료): Some(f)면 f가
    /// 거짓인 문자를 **타이핑·붙여넣기 모두**에서 버린다(경로가 달라도 규칙은 하나).
    char_filter: Option<fn(char) -> bool>,
    /// 최대 문자 수(0 = 무제한 · 기본) — 타이핑·붙여넣기 공통 상한.
    max_chars: usize,
    /// 멀티라인(소개글) 모드(08-17) — Enter가 확정 대신 개행, 세로 여러 줄 렌더.
    /// 단일 라인 경로는 이 플래그가 꺼져 있어 종전 그대로다.
    multiline: bool,
    /// 멀티라인 위 여백(논리 px · 기본 8 · 아래 여백은 4 고정) — 한 줄 상자를 세로 가운데에 맞추려는 호스트가 줄인다
    /// (nexa-sql 조건 바 10-07 = 4 → 28px 상자에 20px 행이 가운데).
    ml_pad_y: i32,
    /// ★ 줄 간격 방식 + 호스트가 알려 준 글꼴 크기(논리 px · 배수 계산용 · 220차).
    line_spacing: LineSpacing,
    font_px: f32,
    /// 멀티라인 줄 높이 **실측**(마지막 그리기 · 물리 px) = `max(20×배율, 글꼴 상자 + 4)` — 글꼴이 커지면 줄도 커진다
    /// (종전 상수 20×배율 = 큰 글꼴에서 글자가 줄보다 커짐 · nexa-sql 10-07 글꼴 크기 조절). 그리기 전엔 0(= 20×배율).
    ml_lh: std::cell::Cell<i32>,
    /// ★ 마스킹(●) — 비밀 값 표시용(09-03 동기화 패스프레이즈). 값·편집은 불변,
    ///   **표시 문자열만** 바꾼다(캐럿·히트테스트는 같은 마스킹 문자열을 재서 일관).
    masked: bool,
    /// ★ 멀티라인 **줄 바꿈**(09-02 사용자 요청 — 편집 시트 Alt+Z 토글). 표시 레이아웃만
    ///   접는다 — 세로 이동(↑↓)·Home/End는 **논리 줄** 기준 유지(1단 · 시각 줄 nav는 후속).
    wrap: bool,
    /// 멀티라인 세로 스크롤(첫 보이는 논리 줄 인덱스 · 캐럿을 따라간다).
    vscroll: std::cell::Cell<usize>,
    /// ★ 줄 배경 색조(논리 줄 index → (색, 알파) · 비면 없음 · nexa-sql diff 뷰어 10-09): 본문 뒤 · 선택 반전 앞에 칠한다.
    row_tints: Vec<Option<(Color, f32)>>,
    /// 멀티라인 가로 스크롤(px · 캐럿 열을 따라간다 · 08-17 드래그 자동 스크롤).
    mhscroll: std::cell::Cell<i32>,
    /// 사용자가 휠/바로 스크롤했다(08-18) — 참이면 paint가 캐럿을 따라가지 않고
    /// vscroll/mhscroll을 그대로 존중(자유 스크롤). 편집(캐럿 이동) 시 거짓으로 리셋.
    ml_user_scrolled: bool,
    /// ★ 전체 선택(⌘/Ctrl+A · 메뉴)의 화면 위치(nexa-sql 09-30 · 사용자 "기본은 현재 위치 유지"): 참 = 캐럿은 끝으로 가되 **화면은
    ///   그대로**(자유 스크롤 상태) · 거짓 = 종전(캐럿을 따라 끝으로 스크롤). 부품 기본 = 거짓(종전 동작).
    select_all_keep_view: bool,
    /// **바뀜 표시**(nexa-sql 접속 폼 09-19): 저장본과 다른 칸 = 왼쪽 안쪽 2px 강조 띠(편집기 줄 변경 표시와 같은 어휘).
    modified: bool,
    /// 경고 띠(빠진 필수 칸 · nexa-sql 09-19) — `modified`보다 우선 · 색 = `theme.warn`.
    warning: bool,
    /// 휠의 줄 단위 반올림에서 남은 px(다음 휠 사건에 이월 · 트랙패드 느린 스크롤 · 09-16).
    ml_wheel_rem: std::cell::Cell<i32>,
    /// 줄 경계 스냅(행 단위 스크롤 모드).
    scroll_snap: bool,
    /// 줄 주석 접두(`--` · `#` · `//` — 문법이 준다 · 주석 토글).
    line_comment: Option<String>,
    /// 찾기 일치 구간(전부 · 호스트가 갱신) — 반투명 채움으로 표시(nexa-sql T-73 · 09-16).
    find_marks: Vec<(usize, usize)>,
    /// ★ 장식 층(호스트 · 확장이 넣는 글자 범위 표시 · nexa-sql docs/131) — 편집을 따라 움직인다(변경 기록의 글자 좌표 · 페인트 전 sync).
    decos: std::cell::RefCell<Decorations>,
    /// ★ 객체 링크 구간(호스트가 Ctrl을 누르는 동안 넣음 · nexa-sql T-256 09-29) — (시작, 끝, 카탈로그 확인됨) · 밑줄 스타일은
    ///   `link_style`(정상, 미확인) · `link_hot` = 커서 아래 하나(글자도 링크 색).
    link_marks: Vec<(usize, usize, bool)>,
    link_hot: Option<(usize, usize)>,
    link_style: (LinkStyle, LinkStyle),
    /// 찾기 범위(선택 범위에서 찾기 · 호스트가 켤 때의 선택) — 은은한 채움으로 표시(VS Code Find in Selection · 09-16).
    find_scope: Option<(usize, usize)>,
    /// 줄번호 거터(멀티라인 · 09-14 nexa-sql 편집기). 폭은 페인트가 재서 캐시한다.
    line_numbers: bool,
    /// 줄번호 오른쪽 **표시 띠**(Golden식 · 3px 색 막대 자리 4px + 첫 글자 앞 2px 여백 · nexa-sql 09-16).
    gutter_marks: bool,
    /// 첫 글자 앞 추가 여백(논리 px · 기본 0 · nexa-sql `editor.text_pad_left` 3).
    text_inset: i32,
    /// ★ 셀 편집 모드(nexa-sql 그리드 09-26): 둥근 틀·테두리 없이 셀 배경만 · 글자 시작 x = `bounds.x + pad`(그리드 셀 여백과 같게) ·
    ///   세로는 셀과 같은 잉크 중앙(`text_center_y`) — 편집에 들어가도 글자가 그 자리에 그대로 보인다.
    cell_pad: Option<i32>,
    /// 우클릭 편집 메뉴가 펼쳐질 영역(호스트가 창 전체를 주면 `place_popup`이 위로 뒤집는다 · nexa-sql 10-13 결과 행수 상자).
    /// `None` = 상자 아래 140px(종전 · 창 안쪽 상자용).
    menu_host: Option<Rect>,
    /// 논리 줄(0부터)별 표시 색 — 북마크·오류·변경 등 호스트가 정한다.
    line_marks: Vec<(usize, Color)>,
    /// 거터 라벨(줄 → 짧은 글 · 예 북마크 니모닉 숫자) — 줄번호 왼쪽에 accent 상자로(nexa-sql docs/69 U-2 · 09-22).
    gutter_labels: Vec<(usize, String)>,
    /// 미니맵 표식(논리 줄 → 색) — 오류 줄(`minimap_errors`)과 같은 방식으로 오른쪽 가장자리 점(북마크 · nexa-sql docs/69 U-2).
    minimap_marks: Vec<(usize, Color)>,
    /// ★ T-110 3-4(nexa-sql 10-31): 섹션 헤더(논리 줄 → 라벨) — 띠의 그 줄 자리에 작은 글자(VS Code 1.85 section headers).
    minimap_sections: Vec<(usize, String)>,
    /// 줄 끝 인라인 라벨(논리 줄 → 흐린 글) — 본문 뒤에 여백을 두고 `text_dim`으로(북마크 라벨 · 편집 대상 아님).
    inline_labels: Vec<(usize, String)>,
    /// ★ 저장 기준선(마지막 저장/열기 시점의 줄들) — 있으면 거터 띠에 줄 변경 유형을 그린다(nexa-sql 사용자 09-17 · Sublime mini_diff/VS Code).
    ///   T-145(10-25): 줄 글이 아니라 **줄 해시**(8 B/줄 · 종전 = 본문 사본)만 둔다 — 비교는 해시 배열끼리.
    baseline: Option<Vec<u64>>,
    /// ★ T-145: 현재 본문의 줄 해시(변경 기록 `changes_since`의 소비자 · 바뀐 줄만 다시 해시) — 종전엔 리비전마다 본문 전체를
    ///   문자열로 다시 만들어 줄로 나눴다(4만 줄 입력 1회 ≈ 11 ms 중 4.8 ms).
    diff_cur: std::cell::RefCell<LineHashCache>,
    /// 기준선 대비 줄 변경(논리 줄 0 기준 · 정렬) — `DiffKind`. 편집 때마다 `diff_dirty`로 다시 계산(페인트에서).
    diff_marks: std::cell::RefCell<Vec<(usize, DiffKind)>>,
    /// 줄 변경 표시를 마지막으로 계산한 본문 세대(`EditState::rev`) — 사건 경로를 지나지 않는 편집(명령·호스트 호출)도
    /// 페인트 때 세대 비교로 잡는다(사용자 09-23: 줄 복제 명령 뒤 표시가 안 뜸).
    diff_rev: std::cell::Cell<u64>,
    diff_dirty: std::cell::Cell<bool>,
    /// ★ 둘째 기준선 = 버전 관리 HEAD 본문(nexa-sql docs/46 2-3 · 10-30): 저장본 기준선(`baseline`)과 별개 · 미니맵 안쪽 열에만 그린다
    ///   (추가 = ok · 수정 = accent · 위에서 삭제 = danger) · 호스트가 `git show HEAD:./file`을 배경에서 받아 넣는다.
    git_baseline: Option<Vec<u64>>,
    git_marks: std::cell::RefCell<Vec<(usize, DiffKind)>>,
    git_rev: std::cell::Cell<u64>,
    git_dirty: std::cell::Cell<bool>,
    /// 괄호 쌍 표(docs/51 · 편집마다 무효 · 페인트/명령에서 재계산) + 옵션 + 우클릭 메뉴 추가 항목(호스트).
    pair_table: std::cell::RefCell<Option<super::pairs::PairTable>>,
    pairs_dirty: std::cell::Cell<bool>,
    /// ★ T-145: 쌍 표를 만든 시점의 본문 세대·변경 번호 — 그 뒤 변경 기록의 최소 줄 앞 체크포인트에서 증분 재스캔.
    pairs_journal: std::cell::Cell<(u64, u64)>,
    /// 쌍 표를 마지막으로 만든 본문 세대(`diff_rev`와 같은 뜻).
    pairs_rev: std::cell::Cell<u64>,
    bracket_opts: BracketOpts,
    menu_extras: Vec<super::ctxmenu::CtxItem>,
    /// 들여쓰기(nexa-sql 09-15 · docs/31): 탭 폭(칸) · Tab 키 = 공백(다음 탭 정지까지) 여부.
    tab_size: u8,
    indent_spaces: bool,
    /// 탭/공백 들여쓰기 = 정지점(다음 탭 폭 배수 열까지 · 기본) 또는 절대(늘 탭 폭) — nexa-sql `editor.tab_stops`(사용자 09-16).
    tab_stops: bool,
    /// ★ 보이지 않는 글자(U+00A0 · 폭 없는 공백 · 제어 문자 …)를 `<0xa0>` 꼴 코드로 그린다(멀티라인 · nexa-sql
    ///   `editor.invisible_codes`). 글자는 하나인 채 코드 글 폭을 차지한다 — 캐럿·선택·클릭은 한 글자 단위.
    invisible_codes: bool,
    gutter_px: std::cell::Cell<i32>,
    /// 멀티라인 스크롤바(08-18 · 대화 입력창과 동일 컨트롤 · 상하+좌우 · 자동 숨김).
    ml_bars: super::ScrollBars,
    /// 멀티라인 콘텐츠 크기 (content_w, content_h) px — paint가 실측해 캐시하고
    /// on_event(폰트 못 재는 경로)가 스크롤바 계산에 쓴다.
    ml_content: std::cell::Cell<(i32, i32)>,
    /// 스크롤바에 넘기는 가로 내용 폭 = `max_hs + 뷰포트 폭` — paint가 한 번 정하고 on_event가 **같은 값**을 쓴다(09-22: 두 곳이 다른
    /// 공식이라 휠은 거터 폭만큼 끝에 못 미치고 썸 범위는 줄 끝 너머 빈 곳까지였다).
    ml_bars_w: std::cell::Cell<i32>,
    /// 단일행 가로 범위(총 px, 가용 px) — paint가 캐시 · 휠 가로 스크롤 클램프(nexa-sql 사용자 09-17).
    sl_range: std::cell::Cell<(i32, i32)>,
    /// 멀티라인 클릭→캐럿 변환용 줄 배치(페인트가 남긴다).
    line_lay: std::cell::RefCell<Vec<MlLine>>,
    /// `line_lay`를 만든 본문 세대(`EditState::rev`) — 낡은 배치로는 좌표를 주지 않는다(nexa-sql 09-24 자동/수동 팝업 위치 불일치).
    lay_rev: std::cell::Cell<u64>,
    /// ★ 긴 줄의 접두 폭 캐시(nexa-sql T-182 · 11-29 실측: 줄바꿈 없는 1 MB 한 줄 = 다시 그릴 때마다 0.23초 — 캐럿 줄과 그 줄
    /// 그리기가 페인트마다 줄 전체의 글자 폭을 다시 쟀다). 열쇠가 같으면 다시 재지 않는다 · 긴 줄([`LONG_LINE`] 이상)만 · 몇 개만 둔다.
    long_w: std::cell::RefCell<Vec<(LongKey, Rc<LongTab>)>>,
    /// 긴 줄을 보이는 구간만 그린다(늘 켬 · 시험이 끈 것과 대조한다).
    long_window: bool,
    /// 미니맵이 긴 줄의 **앞머리만** 토큰화한다(늘 켬 · 시험이 끈 것과 화소를 대조한다).
    mm_long_cut: bool,
    /// ★ 세로 이동의 **목표 x**(Sublime `xpos` · nexa-sql 사용자 09-19): ↑/↓를 연달아 누르는 동안 처음 출발한 시각 열을
    /// 기억해, 빈 줄·짧은 줄을 지나도 긴 줄에서 다시 그 열로 돌아온다. 다른 캐럿 이동·편집이면 비운다.
    goal_x: Option<i32>,
    /// ★ 한글 **앱 조합기**([`set_hangul_app_compose`] · nexa-sql T-139): 호스트가 IME를 끄고 raw 자모를 보내는 환경(macOS 한글
    /// 입력 소스)에서 상자가 직접 음절을 조합한다 — 조합 중 글자는 기존 preedit 표시를 그대로 쓴다.
    hangul: crate::hangul::Composer,
    /// 뒤늦은 시스템 IME 확정 버리기(nexa-sql 11-16): 이 상자가 조합 글을 **먼저** 본문에 넣었거나([`Self::commit_preedit`])
    /// 호스트가 조합 중에 글을 갈아 끼웠을 때([`Self::set_text`]) 그 조합 글 · 시각 · 무장 여부. OS가 뒤따라 보내는 같은 확정
    /// (`set_preedit("")` 뒤의 `Char`들)을 한 번 버려 두 번 들어가거나 비운 상자에 되살아나지 않게 한다 — 호스트는 손댈 것이 없다.
    ime_late: Option<(std::collections::VecDeque<char>, std::time::Instant, bool)>,
    /// 목표 열(글자 수) — 배치가 없을 때(아직 안 그렸음 · 테스트)의 대체 기준.
    goal_col: Option<usize>,
    /// ★ 단일 행 hover 페이드(회색 계열 · `Slow` 1초 · nexa-sql 사용자 09-14) — 멀티라인(편집기)은 제외.
    hover: crate::tokens::Fade,
    /// 구문 강조(멀티라인 · 옵션) — 줄 단위 스팬을 색으로 그린다.
    highlighter: Option<Rc<dyn crate::highlight::Highlighter>>,
    /// 세로 안내선(글자 열 · 예 `[80]` · 여러 개) — 멀티라인 고정폭에서 그린다.
    rulers: Vec<usize>,
    /// 안내선 표시 여부(설정 `editor.rulers_show`).
    rulers_show: bool,
    /// 안내선 색(None = 테마 경계선) · 투명도(0~1 · 기본 0.25 — 종전 불투명 경계선은 너무 진했다 · nexa-sql 09-16).
    ruler_color: Option<Color>,
    ruler_alpha: f32,
    /// ★ 선택한 글과 같은 다른 출현을 외곽선으로(Sublime · nexa-sql 09-16) — 선택된 출현은 채움 그대로.
    occurrence_hl: bool,
    occ_style: OccurrenceStyle,
    /// 동일 출현 바늘의 상한(글자 수)과 여러 줄 선택 허용([`Self::set_occurrence_limits`] · 기본 200 · 한 줄만).
    occ_max: usize,
    occ_multiline: bool,
    /// 동일 출현 캐시 — 열쇠(본문 판 · 주 선택 · 보이는 행 범위 · 가로 스크롤 · 폭 · 접기)가 같으면 다시 찾지 않는다.
    occ_cache: std::cell::RefCell<Option<OccCached>>,
    /// 동일 출현을 실제로 찾은 그리기 수(캐시가 먹으면 그대로 · 시험 · 진단).
    occ_scans: std::cell::Cell<u64>,
    auto_indent: AutoIndent,
    indent_rules: IndentRules,
    /// 자동 들여쓰기만 넣어 둔 줄의 시작 인덱스(이탈 시 비움 · 사용자가 글자를 치면 해제).
    auto_ws_line: Option<usize>,
    /// 닫는 토큰 내어쓰기를 이미 한 줄(같은 줄 두 번 방지).
    outdented_line: Option<usize>,
    /// 공백 문자 표시(설정 `editor.whitespace*`).
    whitespace: WhitespaceStyle,
    /// ★ 미니맵(Sublime식 · nexa-sql T-97 · 사용자 09-16) — 멀티라인일 때만 본문 오른쪽(스크롤바 안쪽)에 세로 띠.
    minimap: bool,
    /// 미니맵 폭(논리 px · 기본 [`MINIMAP_DEFAULT_WIDTH`]).
    minimap_w: i32,
    /// ★ 좁은 창 자동 숨김(nexa-sql T-110 2-5 · 10-30): 본문 열 수가 이보다 작으면 미니맵을 그리지 않는다(설정 값은 그대로) · 0 = 규칙 없음.
    minimap_min_cols: usize,
    /// 미니맵 픽셀 캐시 — 창(띠에 보이는 행 범위)·텍스트 해시·폭·배율·테마 색이 키. 매 프레임은 블릿만.
    minimap_cache: std::cell::RefCell<Option<MinimapCache>>,
    /// **본문 문자열 + 논리 줄 표 캐시**(세대 `edit.rev` 열쇠 · nexa-sql 09-19 메모리 점검: 3.6 MB·4만 줄에서 매 프레임
    /// 본문 전체를 `String`으로 다시 모으고 줄을 다시 나누던 것 → 편집이 없으면 그대로 쓴다). 조합(preedit) 중에는 쓰지 않는다.
    ml_text_cache: std::cell::RefCell<Option<MlTextCache>>,
    /// **구문 강조의 줄 시작 상태 캐시**(블록 주석 이어짐) — 종전에는 매 프레임 0번 줄부터 화면 첫 줄까지 다시 토큰화했다
    /// (캐럿이 4만 줄째면 프레임당 87 ms). 줄 해시로 "앞에서부터 같은 줄 수"를 알아내 **바뀐 줄부터만** 다시 계산한다.
    hl_state_cache: std::cell::RefCell<HlStateCache>,
    /// **표시 행별 폭 캐시** — 종전에는 글자 하나를 칠 때마다 전 줄을 폰트 엔진으로 다시 쟀다(4만 줄 = 키당 200 ms).
    /// 줄 해시로 앞·뒤의 같은 행을 살리고 **바뀐 가운데 행만** 다시 잰다.
    row_width_cache: std::cell::RefCell<RowWidthCache>,
    /// 줄별 접기 자리(접는 모드 — 변경 기록으로 바뀐 줄만 다시 잰다 · [`WrapCache`]).
    wrap_cache: std::cell::RefCell<WrapCache>,
    /// 줄 시작 구문 상태(접지 않는 모드 — 변경 기록으로 갱신).
    line_hl_cache: std::cell::RefCell<LineHlCache>,
    /// 표시 행 해시(세대·접기 열쇠별 1회 계산 · 폭 캐시와 구문 상태 캐시가 같이 쓴다).
    row_hash_cache: std::cell::RefCell<RowHashSlot>,
    /// 캐시 재생성 횟수(테스트·진단 — 텍스트 변경 없이는 늘지 않아야 한다).
    minimap_builds: std::cell::Cell<u32>,
    /// 미니맵 열쇠의 `tail`을 정하는 장부: (버퍼 세대, 본 변경 번호, 지금 값) — 페인트가 변경 기록을 읽어 창 안 줄이 바뀌었으면 고친다.
    minimap_tail: std::cell::Cell<(u64, u64, u64)>,
    /// 미니맵 띠 위치(마지막 페인트 실측 · 히트 테스트 근거 · 꺼져 있으면 빈 Rect).
    minimap_rect: std::cell::Cell<Rect>,
    /// 미니맵 배치(마지막 페인트 실측): (띠 자체 스크롤 px, 행 높이 px, 표시 행 총수, 본문 보이는 행 수).
    minimap_lay: std::cell::Cell<(i32, i32, usize, usize)>,
    /// 미니맵 뷰포트 상자 hover 페이드(버튼과 같은 `Fast` · 기존 부품).
    minimap_hover: crate::tokens::Fade,
    /// ★ T-110 3-2(nexa-sql 10-31 · docs/46): 행당 px(1~3 · 0 = 자동 = 문서 전체가 띠에 들어가는 가장 큰 배율 · 기본 2).
    minimap_scale: u8,
    /// ★ T-110 3-3: 띠를 거터 **오른쪽·본문 왼쪽**에(기본 = 오른쪽 가장자리).
    minimap_left: bool,
    /// ★ T-110 3-1(nexa-sql 10-31): 자동 숨김 — 마우스 이동·휠 뒤 [`MINIMAP_AUTOHIDE_MS`] 동안만 띠를 그린다(자리는 유지 = 본문이 흔들리지 않음).
    minimap_autohide: bool,
    minimap_activity: std::cell::Cell<Option<std::time::Instant>>,
    /// ★ 260차(nexa-sql T-78 · D-54): 선택 블록 투명도(1.0 = 불투명 종전 · 1 미만 = 반투명 워시 · 글자는 그대로 위에).
    sel_alpha: f32,
    /// 미니맵 드래그 중(클릭 위치를 뷰포트 가운데로 · 따라감).
    minimap_drag: bool,
    /// 뷰포트 상자 — 색(None = Sublime식 회색 `0x808080`) · 알파(None = 0.18 · hover +0.10) · 테두리(기본 없음 · 사용자 09-17).
    minimap_box: (Option<Color>, Option<f32>, bool),
    /// 미니맵 마크(nexa-sql docs/46 1순위): 오류 논리 줄(0 기준) · 찾기 결과 띠 표시 여부 · 뷰포트 hover 때만 · 클릭 = 클릭한 글로.
    minimap_errors: Vec<usize>,
    minimap_find: bool,
    /// ★ 저장 뒤 수정 줄(nexa-sql docs/46 2-4 · 10-30): 기준선(`set_baseline`) 대비 `diff_marks`를 미니맵 왼쪽 가장자리에(추가 = ok · 수정 = warn ·
    /// 위에서 삭제 = danger 가는 선) — 거터 diff 띠와 같은 원천 · 기본 끔.
    minimap_diff: bool,
    /// ★ git 변경 줄(docs/46 2-3 · 10-30): 둘째 기준선(`git_baseline`) 대비 변경을 미니맵 왼쪽 **안쪽** 열에(저장 diff 열 오른쪽) · 기본 끔.
    minimap_git: bool,
    /// ★ git 변경 줄을 **거터 띠**에도(nexa-sql docs/19 §2 M3 · C-1 · 11-06): 저장 diff 띠 오른쪽에 둘째 띠(추가 = ok · 수정 = accent ·
    /// 위에서 삭제 = danger 쐐기) · 켜면 띠 폭을 늘려 둔다(기준선이 생겨도 본문이 안 밀리게) · 기본 끔.
    git_gutter: bool,
    minimap_viewport_hover: bool,
    minimap_click_text: bool,
    /// 본문 텍스트 가용 폭(마지막 페인트 실측 · 테스트).
    ml_avail: std::cell::Cell<i32>,
}

/// ★ T-110 3-1: 자동 숨김 표시 시간(ms · 마지막 마우스 이동·휠 뒤).
pub const MINIMAP_AUTOHIDE_MS: u64 = 1200;

/// 미니맵 기본 폭(논리 px).
/// 09-17 nexa-sql 사용자 "미니맵 크기를 지금의 2배로" → 80 → 160.
pub const MINIMAP_DEFAULT_WIDTH: i32 = 160;

/// 멀티라인 줄 높이 바닥(논리 px · 배율 전). ★ 220차(10-21 · nexa-sql 134차 사용자 "글꼴을 줄여도 줄 간격이 그대로"): 종전 20은 글꼴 상자
/// 16px(≈ 12pt) 아래에서 간격을 고정했다 → 처음 12로 내렸으나 8 px 글꼴에서 12가 다시 걸려(8 × 1.2 = 10 < 12 · 사용자 "8 px 줄 간격이 글자
/// 높이만큼") **8**(VS Code `lineHeight` 최솟값과 같음)로 — 이제 바닥은 안전망일 뿐 보통 글꼴 범위(8~40 px)에선 비율이 그대로다. 줄 번호·캐럿·
/// 히트 테스트·북마크 니모닉 상자(세로 = lh−2)·미니맵 창 비율은 전부 같은 `lh`를 쓰므로 함께 맞춰진다. 방식 = [`LineSpacing`] · 계산 =
/// [`line_h_for`].
pub const MIN_LINE_H: i32 = 8;

/// ★ 멀티라인 줄 간격 방식(220차 · nexa-sql 134차 10-21 사용자 "16 px 기준 글꼴 크기별 비율 · Word/PPT·Sublime·VS Code·IntelliJ 방식 조사" ·
/// nexa-sql docs/118). 값은 **논리 px**(배율 전).
/// - `Auto` = 종전(글꼴 상자 + 4 · 바닥 [`MIN_LINE_H`]) — 설정을 안 받는 상자(조건 바 등)의 기본.
/// - `Multiple(k)` = **글꼴 px × k**(IntelliJ "Line height" · Word/PPT "배수" · VS Code `lineHeight` < 8). 16 px × 1.2 = 19.
/// - `Exact(px)` = 고정(Word "고정" · PPT "정확히" · VS Code ≥ 8 px).
/// - `AtLeast(px)` = 최소(Word "최소") — 글꼴 상자가 더 크면 상자.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum LineSpacing {
    #[default]
    Auto,
    Multiple(f32),
    Exact(i32),
    AtLeast(i32),
}

/// 멀티라인 줄 높이(물리 px) — `text_h` = 그리기 컨텍스트의 글꼴 상자(물리 px) · `font_px` = 호스트가 알려 준 글꼴 크기(논리 px · 모르면 0 =
/// `Auto`로 처리) · `scale` = 배율. 바닥 = `MIN_LINE_H`×배율(어느 방식이든 그 아래로는 안 내려간다 · 글리프 겹침 방지). 순수 함수.
#[must_use]
pub fn line_h_for(spacing: LineSpacing, text_h: i32, font_px: f32, scale: f32) -> i32 {
    let s = |v: f32| (v * scale).round() as i32;
    let floor = s(MIN_LINE_H as f32);
    let natural = text_h + s(4.0);
    let lh = match spacing {
        LineSpacing::Multiple(k) if font_px > 0.0 && k > 0.0 => s(font_px * k),
        LineSpacing::Exact(px) if px > 0 => s(px as f32),
        LineSpacing::AtLeast(px) if px > 0 => s(px as f32).max(text_h),
        _ => natural,
    };
    lh.max(floor)
}
/// 미니맵이 한 번에 래스터하는 행 상한 — 띠에 보이는 행만 그리므로 창 높이가 정하지만, 거대한 창에서도 시간이
/// 튀지 않게 상한을 둔다(넘는 행은 빈 칸).
pub const MINIMAP_MAX_LINES: usize = 4000;
/// 미니맵 글자 불투명도(공백 제외).
/// 드래그 자동 스크롤의 걸음 간격(ms) — 포인터가 영역 밖에 멈춰 있을 때(T-158 · 초당 20걸음 × 거리 비례 1~12줄).
const AUTOSCROLL_STEP_MS: u64 = 50;
const MINIMAP_ALPHA: f32 = 0.62;

/// **미리 준비한 본문**(nexa-sql 09-20 · 큰 파일 열기): 편집 버퍼([`TextBuf`] = 본문 + 줄 표)를 **UI 스레드 밖에서** 만들어
/// [`TextBox::set_prepared`]로 옮겨 넣는다(`Send`). 문자열의 바이트를 그대로 본문으로 쓰므로 사본이 없고, 줄 표를 만드는
/// 한 번 훑기(65 MB ≈ 0.1초)만 작업 스레드의 몫이다 — 그동안 다른 탭의 편집·실행이 멎지 않는다.
#[derive(Debug)]
pub struct PreparedText {
    buf: TextBuf,
}

impl PreparedText {
    /// `text` = 줄끝이 LF로 정규화된 본문(호스트 계약 · [`TextBox::set_text`]에 넣던 그 문자열).
    #[must_use]
    pub fn new(text: String) -> Self {
        Self {
            buf: TextBuf::from_string(text),
        }
    }

    /// 논리 줄 수(빈 본문 = 1).
    #[must_use]
    pub fn lines(&self) -> usize {
        self.buf.line_count()
    }

    /// 글자 수.
    #[must_use]
    pub fn len_chars(&self) -> usize {
        self.buf.len()
    }

    /// 본문 바이트 수(UTF-8).
    #[must_use]
    pub fn len_bytes(&self) -> usize {
        self.buf.len_bytes()
    }

    /// 본문 문자열(호스트가 저장본 사본·기준선을 만들 때 — 갭이 없는 새 버퍼라 빌려 준다).
    #[must_use]
    pub fn text(&self) -> std::borrow::Cow<'_, str> {
        self.buf.slice(0, self.buf.len())
    }
}

/// (본문 세대 · (wrap, 접는 폭) · 표시 행 해시) — **접기(wrap) 모드 전용**(행이 줄과 다르다).
type RowHashSlot = (u64, (bool, i32), Rc<Vec<u64>>);

/// 본문 문자열(세대별 · [`TextBox::ml_text_cache`]) — **접기(wrap) 모드 · 줄 변경 표시 · 괄호 표**처럼 본문 전체를
/// 문자열로 봐야 하는 곳만 쓴다. 보통의(접지 않는) 그리기는 버퍼의 줄 표에서 보이는 줄만 꺼낸다(T-142).
#[derive(Debug)]
struct MlTextCache {
    rev: u64,
    text: Rc<String>,
}

/// 구문 강조 줄 시작 상태 캐시([`TextBox::hl_state_cache`]).
#[derive(Debug, Default)]
struct HlStateCache {
    /// 열쇠: (본문 세대 · 강조기 주소 · wrap · 접는 폭) — 세대만 다르면 줄 해시로 앞부분을 살린다.
    rev: u64,
    hl_id: usize,
    wrap_key: (bool, i32),
    /// 표시 행마다의 내용 해시(세대가 바뀌었을 때 "앞에서부터 같은 행 수"를 재는 데 쓴다).
    hashes: Vec<u64>,
    /// `states[i]` = i번째 표시 행을 시작할 때의 상태. `states.len()`까지만 계산돼 있다(필요한 만큼 늘린다).
    states: Vec<u32>,
    /// 진단·테스트: 지금까지 토큰화한 행 수(캐시가 듣는지 본다).
    scanned: u64,
}

/// **줄별 폭 캐시**([`TextBox::row_width_cache`] · 접지 않는 모드) — 버퍼의 변경 기록으로 **바뀐 줄만** 다시 잰다.
/// 종전에는 편집마다 전 행을 해시해(70만 줄 ≈ 8 ms + 본문 재조립 150 ms) 바뀐 가운데를 찾았다.
#[derive(Debug, Default)]
struct RowWidthCache {
    /// 버퍼의 통째 교체 세대 · 소비한 변경 기록 번호.
    epoch: u64,
    seq: u64,
    /// 글꼴 열쇠 = "0"의 폭.
    key: i32,
    /// 줄마다의 폭(-1 = 아직 안 잼).
    widths: Vec<i32>,
    max: i32,
    /// 진단·테스트: 지금까지 폰트 엔진으로(또는 지름길로) 잰 줄 수.
    measured: u64,
}

/// **줄별 접기 자리 캐시**([`TextBox::wrap_cache`] · 접는 모드 · nexa-sql 사용자 11-21 "줄바꿈을 켜면 큰 파일 타이핑이 밀린다") —
/// 종전에는 그릴 때마다 **모든 논리 줄**의 글자 폭을 폰트 엔진으로 재고 접었다(2 MB · 7,800줄 = 프레임당 약 220 ms · 캐럿
/// 깜빡임만 있어도). 줄마다 "행이 끝나는 글자 자리" 목록을 들고, 버퍼의 변경 기록으로 **바뀐 줄만** 다시 잰다
/// ([`RowWidthCache`]와 같은 규칙 · `(epoch, seq)` 소비자 · 열쇠 = 접는 폭 + 글꼴).
#[derive(Debug, Default)]
struct WrapCache {
    epoch: u64,
    seq: u64,
    /// (접는 폭 px, 글꼴 열쇠 = "0"의 폭).
    key: (i32, i32),
    /// 논리 줄마다: 행이 끝나는 글자 자리(줄 시작 기준 · 마지막 = 줄 길이) · `None` = 아직 안 잼.
    breaks: Vec<Option<Rc<[u32]>>>,
    /// 폰트 엔진으로 접은 줄 수 누계(진단·시험 — 본문이 그대로면 늘지 않아야 한다).
    measured: u64,
}

/// 줄 시작 구문 상태 캐시(접지 않는 모드 · [`TextBox::line_hl_cache`]) — 변경 기록의 첫 줄 뒤만 버린다.
#[derive(Debug, Default)]
struct LineHlCache {
    epoch: u64,
    seq: u64,
    hl_id: usize,
    /// `states[i]` = i번째 줄을 시작할 때의 상태. `states.len()`까지만 계산돼 있다.
    states: Vec<u32>,
    /// 조합 중 글자를 끼워 계산한 줄(조합이 끝나면 그 줄부터 다시).
    composed: Option<usize>,
    scanned: u64,
    /// 긴 줄([`LONG_LINE`] 이상)의 끝 상태와 줄 안 표식 — 그 줄 안의 편집 한 건은 바뀐 조각만 다시 훑는다(몇 개만 둔다).
    long: Vec<LongEnd>,
    /// 긴 줄을 **처음부터** 훑은 횟수(시험 · 진단 — 조각으로 끝난 편집은 세지 않는다).
    long_full: u64,
}

/// 줄 안 표식 사이의 최소 간격(글자) — 괄호 쌍 표의 줄 안 체크포인트와 같은 값.
const HL_MARK_CHARS: usize = 16_384;
/// 줄 상태 캐시가 드는 긴 줄 항목 수 상한.
const HL_LONG_MAX: usize = 8;

/// 긴 줄 하나의 **끝 구문 상태**와 줄 안 표식(nexa-sql T-555 아) — 버퍼의 글(조합 글 없음) 기준. 표식 = 주석 · 문자열 밖이고
/// 바로 앞 글자가 공백 · 탭(그 앞은 백슬래시가 아님)인 자리 = 그 자리의 상태는 0이고, 조각 스캔을 지원하는 강조기
/// ([`crate::highlight::Highlighter::fragment_scan`])는 거기서 다시 토큰화해도 줄 전체를 토큰화한 결과의 뒤쪽과 같다. 그 줄 안의
/// 편집 한 건은 편집 앞 표식부터 편집 뒤 표식까지의 조각만 훑어, 조각 끝이 깨끗하면(상태 0 · 마지막 구간이 주석 · 문자열 아님)
/// 줄 끝 상태는 옛 값 그대로다.
#[derive(Debug, Clone)]
struct LongEnd {
    line: usize,
    /// 줄을 시작할 때의 상태 · 끝냈을 때의 상태.
    start: u32,
    end: u32,
    /// 줄의 글자 수 · 바이트 수.
    chars: usize,
    bytes: usize,
    /// 표식 (줄 안 글자 오프셋, 바이트 오프셋) — 오름차순. 조각 스캔을 지원하지 않거나 줄 전체가 구분자 줄이면 비어 있다.
    marks: Vec<(usize, usize)>,
    /// 조각으로 이어 훑어도 되는 줄인가(조각 스캔 지원 + 구분자 줄 아님).
    frag: bool,
}

impl LongEnd {
    /// `spans`(= `text`의 구조 스팬 · `text`는 줄 안 (글자 `base_c`, 바이트 `base_b`)에서 시작)에서 표식 자리를 `out`에 덧붙인다.
    /// 직전 표식(`last`)에서 [`HL_MARK_CHARS`] 이상 떨어진 자리만 · 조각의 첫 글자 자리는 보지 않는다(앞 글자를 모른다).
    fn collect(
        text: &str,
        spans: &[(usize, crate::highlight::TokenKind)],
        (base_c, base_b): (usize, usize),
        mut last: usize,
        out: &mut Vec<(usize, usize)>,
    ) -> usize {
        use crate::highlight::TokenKind;
        let mut it = spans.iter();
        let (mut left, mut plain) = (0usize, true);
        // 앞 글자 · 그 앞 글자 · 앞 글자가 주석 · 문자열 밖인가.
        let (mut p1, mut p2, mut p1_plain) = ('\0', '\0', false);
        let mut n = 0usize;
        for (i, (bi, ch)) in text.char_indices().enumerate() {
            while left == 0 {
                match it.next() {
                    Some(&(len, kind)) => {
                        left = len;
                        plain = !matches!(kind, TokenKind::Comment | TokenKind::Str);
                    }
                    None => {
                        left = usize::MAX;
                        plain = true;
                    }
                }
            }
            if i > 0
                && base_c + i >= last + HL_MARK_CHARS
                && p1_plain
                && matches!(p1, ' ' | '\t')
                && p2 != '\\'
            {
                last = base_c + i;
                out.push((base_c + i, base_b + bi));
            }
            (p2, p1, p1_plain) = (p1, ch, plain);
            left -= 1;
            n = i + 1;
        }
        n
    }

    /// 줄 전체를 `start` 상태에서 훑는다.
    fn scan(
        h: &dyn crate::highlight::Highlighter,
        line: usize,
        text: &str,
        start: u32,
        spans: &mut Vec<(usize, crate::highlight::TokenKind)>,
    ) -> Self {
        let mut end = start;
        spans.clear();
        h.structure_spans(text, &mut end, spans);
        let frag = h.fragment_scan() && !h.is_delimiter_line(text);
        let mut marks = Vec::new();
        let chars = if frag {
            Self::collect(text, spans, (0, 0), 0, &mut marks)
        } else {
            text.chars().count()
        };
        Self {
            line,
            start,
            end,
            chars,
            bytes: text.len(),
            marks,
            frag,
        }
    }

    /// 이 줄 안에서 글자 `at`부터 `del`글자를 지우고 `ins`글자를 넣은 뒤(`text` = 새 글)의 항목 — 조각만 훑어 정할 수 있을 때.
    /// `None` = 처음부터 다시 훑어야 한다(조각 스캔 미지원 · 새 글이 구분자 줄 · 길이 불일치 · 조각 끝이 깨끗하지 않음).
    fn edited(
        &self,
        h: &dyn crate::highlight::Highlighter,
        text: &str,
        (at, del, ins): (usize, usize, usize),
        spans: &mut Vec<(usize, crate::highlight::TokenKind)>,
    ) -> Option<Self> {
        use crate::highlight::TokenKind;
        if !self.frag || at + del > self.chars || h.is_delimiter_line(text) {
            return None;
        }
        let chars = self.chars + ins - del;
        // 바이트 차이(뒤 표식의 새 바이트 자리).
        let (nb, ob) = (text.len(), self.bytes);
        // 편집 앞의 마지막 표식(없으면 줄 시작 = 줄의 시작 상태에서).
        let k0 = self.marks.partition_point(|m| m.0 <= at);
        let (c0, b0, st0) = match k0.checked_sub(1).map(|k| self.marks[k]) {
            Some((c, b)) => (c, b, 0u32),
            None => (0, 0, self.start),
        };
        // 편집 뒤의 첫 표식 — 새 글에서도 앞 글자가 공백 · 탭이고 그 앞이 백슬래시가 아닌 것.
        let bytes = text.as_bytes();
        let k1 = (self.marks.partition_point(|m| m.0 < at + del)..self.marks.len()).find(|&k| {
            let b = (self.marks[k].1 + nb).saturating_sub(ob);
            b >= 1
                && b <= nb
                && matches!(bytes[b - 1], b' ' | b'\t')
                && !(b >= 2 && bytes[b - 2] == b'\\')
        });
        let b1 = k1.map_or(nb, |k| (self.marks[k].1 + nb).saturating_sub(ob));
        if b0 > b1 || !text.is_char_boundary(b0) || !text.is_char_boundary(b1) {
            return None;
        }
        let mut st = st0;
        spans.clear();
        h.fragment_spans(&text[b0..b1], false, &mut st, spans);
        let end = match k1 {
            Some(_) => {
                let clean = st == 0
                    && !spans
                        .last()
                        .is_some_and(|s| matches!(s.1, TokenKind::Comment | TokenKind::Str));
                if !clean {
                    return None;
                }
                self.end
            }
            None => st,
        };
        let mut marks: Vec<(usize, usize)> = self.marks[..k0].to_vec();
        // 조각 안의 새 표식(조각이 길어졌을 때 다시 나눈다) — 뒤 표식과도 간격을 지킨다.
        let from = marks.len();
        Self::collect(&text[b0..b1], spans, (c0, b0), c0, &mut marks);
        if let Some(k) = k1 {
            let c1 = self.marks[k].0 + ins - del;
            while marks.len() > from && marks.last().is_some_and(|m| m.0 + HL_MARK_CHARS > c1) {
                marks.pop();
            }
            marks.extend(
                self.marks[k..]
                    .iter()
                    .map(|&(c, b)| (c + ins - del, (b + nb).saturating_sub(ob))),
            );
        }
        Some(Self {
            line: self.line,
            start: self.start,
            end,
            chars,
            bytes: nb,
            marks,
            frag: true,
        })
    }
}

impl LineHlCache {
    /// 변경 기록을 긴 줄 항목에 반영한다(줄 시작 상태 `states`를 자르기 **전에** 부른다): 그 줄 안의 편집 한 건(줄 수 불변)이면
    /// 조각만 다시 훑어 고치고, 그 밖이면 바뀐 줄부터의 항목을 버린다. `None` = 기록이 이어지지 않는다 = 전부 버린다.
    fn sync_long(
        &mut self,
        h: &dyn crate::highlight::Highlighter,
        buf: &TextBuf,
        changes: Option<&[crate::edit::LineChange]>,
    ) {
        let Some(list) = changes else {
            self.long.clear();
            return;
        };
        // ★ 줄 수가 그대로인 편집들뿐이면(타이핑) 항목마다 **그 줄의 편집들을 하나로 합쳐** 조각만 훑는다. 종전엔 기록이 정확히
        //   한 건일 때만 그랬다 — 한 프레임에 두 타가 묶이면 항목을 버리고 줄 전체(2 MB)를 다시 훑었고, 그 프레임이 느려져 다음
        //   프레임에도 타가 묶이는 식으로 느린 상태가 이어졌다(nexa-sql perf `type.line2m_tail` 이 실행에 따라 3~4배로 튐).
        if !list.is_empty() && list.iter().all(|ch| ch.removed == 1 && ch.inserted == 1) {
            let mut spans = Vec::new();
            let mut k = 0;
            while k < self.long.len() {
                let line = self.long[k].line;
                if !list.iter().any(|ch| ch.first == line) {
                    // 다른 줄의 편집 — 줄 번호가 그대로라 항목도 그대로다(시작 상태가 달라졌으면 찾을 때 걸러진다).
                    k += 1;
                    continue;
                }
                // 앞 줄의 편집이 섞여 있으면 이 줄 편집들의 글자 자리(절대 좌표)를 지금의 줄 시작으로 풀 수 없다 → 버린다.
                let ls = buf.line_start(line);
                let merged = if list.iter().any(|ch| ch.first < line) {
                    None
                } else {
                    Self::merge_edits(list.iter().filter(|ch| ch.first == line), ls)
                };
                let next = merged.and_then(|edit| {
                    let text = buf.line_text(line);
                    self.long[k].edited(h, &text, edit, &mut spans)
                });
                match next {
                    Some(e) => {
                        self.long[k] = e;
                        k += 1;
                    }
                    None => {
                        self.long.remove(k);
                    }
                }
            }
            return;
        }
        for ch in list {
            self.long.retain(|e| e.line < ch.first);
        }
    }

    /// 같은 줄에 차례로 일어난 편집들(각각 그때의 글자 자리 `at`에서 `del`글자를 지우고 `ins`글자를 넣음)을 **하나의 편집**
    /// (줄 안 자리, 지운 글자 수, 넣은 글자 수 — 옛 글 → 지금 글)으로 합친다. `ls` = 줄 시작 글자 인덱스. 편집들 사이에 낀
    /// 안 바뀐 글자는 "지우고 같은 글자를 넣은 것"으로 품는다(조각이 그만큼 길어질 뿐). 편집이 없거나 자리가 줄 밖이면 `None`.
    fn merge_edits<'a>(
        edits: impl Iterator<Item = &'a crate::edit::LineChange>,
        ls: usize,
    ) -> Option<(usize, usize, usize)> {
        // (시작 자리 = 옛 · 지금 좌표 공통, 옛 글의 끝, 지금 글의 끝)
        let mut acc: Option<(usize, usize, usize)> = None;
        for ch in edits {
            let a = ch.at.checked_sub(ls)?;
            acc = Some(match acc {
                None => (a, a + ch.del, a + ch.ins),
                Some((lo, old_hi, new_hi)) => {
                    // 지금 좌표에서 이 편집이 앞 편집들의 범위 오른쪽으로 넘친 만큼은 옛 글에서도 그만큼 더 지운 것이다.
                    let over = (a + ch.del).saturating_sub(new_hi);
                    (
                        lo.min(a),
                        old_hi + over,
                        new_hi.max(a + ch.del) - ch.del + ch.ins,
                    )
                }
            });
        }
        acc.map(|(lo, old_hi, new_hi)| (lo, old_hi - lo, new_hi - lo))
    }

    /// 줄 `li`(글 = `text` · 시작 상태 = `*state`)를 지나 `*state`를 그 줄의 끝 상태로 — 긴 줄은 항목에서(없으면 버퍼의 줄을 한 번
    /// 훑어 만든다). `composed` = 이 줄에 조합 글이 끼어 있다(줄 안 글자 자리 · 글자 수 · `text`는 끼운 글): 항목은 버퍼 글 그대로
    /// 두고 조합 글을 "넣은 편집"으로 보아 조각만 훑는다.
    #[allow(clippy::too_many_arguments)]
    fn line_end(
        &mut self,
        h: &dyn crate::highlight::Highlighter,
        buf: &TextBuf,
        li: usize,
        text: &str,
        composed: Option<(usize, usize)>,
        state: &mut u32,
        spans: &mut Vec<(usize, crate::highlight::TokenKind)>,
    ) {
        if text.len() < LONG_LINE {
            spans.clear();
            h.structure_spans(text, state, spans);
            return;
        }
        let k = match self
            .long
            .iter()
            .position(|e| e.line == li && e.start == *state)
        {
            Some(k) => k,
            None => {
                self.long.retain(|e| e.line != li);
                if self.long.len() >= HL_LONG_MAX {
                    self.long.remove(0);
                }
                let e = if composed.is_some() {
                    LongEnd::scan(h, li, &buf.line_text(li), *state, spans)
                } else {
                    LongEnd::scan(h, li, text, *state, spans)
                };
                self.long_full += 1;
                self.long.push(e);
                self.long.len() - 1
            }
        };
        *state = match composed {
            None => self.long[k].end,
            Some((at, n)) => match self.long[k].edited(h, text, (at, 0, n), spans) {
                Some(e) => e.end,
                None => {
                    let mut st = self.long[k].start;
                    spans.clear();
                    h.structure_spans(text, &mut st, spans);
                    self.long_full += 1;
                    st
                }
            },
        };
    }
}

/// 그릴 **행**의 원천 — 접지 않으면 버퍼의 줄이 곧 행이고(보이는 줄만 꺼낸다 · 조합 중 글자는 캐럿 줄 하나에만 끼운다),
/// 접으면(wrap) 본문 문자열에서 만든 행 목록이다.
struct Rows<'a> {
    buf: &'a TextBuf,
    /// 접기 모드의 행 목록(행 시작 글자 인덱스 · 글).
    wrapped: Option<Vec<(usize, &'a str)>>,
    /// 조합 중: (캐럿 줄, 조합 글자를 끼운 그 줄의 글, 조합 글자 수, 캐럿 글자 인덱스).
    over: Option<(usize, String, usize, usize)>,
}

impl Rows<'_> {
    fn len(&self) -> usize {
        match &self.wrapped {
            Some(w) => w.len(),
            None => self.buf.line_count(),
        }
    }

    /// 행의 (시작 글자 인덱스 — 표시 좌표, 글).
    fn get(&self, i: usize) -> (usize, std::borrow::Cow<'_, str>) {
        if let Some(w) = &self.wrapped {
            let (s, l) = w.get(i).copied().unwrap_or((0, ""));
            return (s, std::borrow::Cow::Borrowed(l));
        }
        match &self.over {
            Some((line, text, _, _)) if *line == i => (
                self.buf.line_start(i),
                std::borrow::Cow::Borrowed(text.as_str()),
            ),
            Some((line, _, n, _)) if i > *line => {
                (self.buf.line_start(i) + n, self.buf.line_text(i))
            }
            _ => (self.buf.line_start(i), self.buf.line_text(i)),
        }
    }

    /// 행의 시작 글자 인덱스(표시 좌표).
    fn start(&self, i: usize) -> usize {
        if let Some(w) = &self.wrapped {
            return w.get(i).map_or(0, |r| r.0);
        }
        match &self.over {
            Some((line, _, n, _)) if i > *line => self.buf.line_start(i) + n,
            _ => self.buf.line_start(i),
        }
    }

    /// 행의 시작 글자 인덱스(**버퍼 좌표** — 조합 글 수만큼 밀지 않은 값). 폭 캐시의 열쇠에만 쓴다: 조합 줄 뒤의 줄도 조합
    /// 전과 같은 열쇠가 된다(그리기 · 선택 · 캐럿은 표시 좌표 [`Rows::start`]).
    fn key_start(&self, i: usize) -> usize {
        match &self.wrapped {
            Some(w) => w.get(i).map_or(0, |r| r.0),
            None => self.buf.line_start(i),
        }
    }

    /// 행 `i`에 조합 글이 끼어 있으면 (줄 안 글자 자리, 조합 글자 수) — 접지 않는 모드의 캐럿 줄.
    fn live_at(&self, i: usize) -> Option<(usize, usize)> {
        if self.wrapped.is_some() {
            return None;
        }
        self.over
            .as_ref()
            .filter(|o| o.0 == i)
            .map(|o| (o.3.saturating_sub(self.buf.line_start(i)), o.2))
    }

    /// 조합 글을 끼운 행인가(접지 않는 모드의 캐럿 줄 — 표시 글이 버퍼와 다르다).
    fn is_live(&self, i: usize) -> bool {
        self.wrapped.is_none() && self.over.as_ref().is_some_and(|o| o.0 == i)
    }

    /// 표시 좌표의 글자가 속한 행.
    fn row_of(&self, ch: usize) -> usize {
        if let Some(w) = &self.wrapped {
            return w.iter().rposition(|(st, _)| *st <= ch).unwrap_or(0);
        }
        let c = match &self.over {
            Some((_, _, n, caret)) if ch > caret + n => ch - n,
            Some((_, _, _, caret)) if ch > *caret => *caret,
            _ => ch,
        };
        self.buf.line_of(c)
    }

    /// 행 → 논리 줄 번호(접기 모드에서는 논리 줄의 첫 행만 `Some`).
    fn logical_no(&self, i: usize, logical_starts: &[usize]) -> Option<usize> {
        if self.wrapped.is_none() {
            return Some(i);
        }
        logical_starts.binary_search(&self.start(i)).ok()
    }
}

fn row_hash(s: &str) -> u64 {
    const K: u64 = 0x517c_c1b7_2722_0a95;
    let b = s.as_bytes();
    let mut h: u64 = b.len() as u64;
    let mut chunks = b.chunks_exact(8);
    for c in &mut chunks {
        let mut w = [0u8; 8];
        w.copy_from_slice(c);
        h = (h.rotate_left(5) ^ u64::from_le_bytes(w)).wrapping_mul(K);
    }
    for &x in chunks.remainder() {
        h = (h.rotate_left(5) ^ u64::from(x)).wrapping_mul(K);
    }
    h
}

/// 미니맵 캐시 비트맵 — `key`가 같으면 재사용(블릿만).
#[derive(Debug)]
struct MinimapCache {
    key: MinimapKey,
    img: IconImage,
}

/// 미니맵 캐시 키 — 이 값이 하나라도 바뀌면 다시 래스터한다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MinimapKey {
    /// 띠에 보이는 첫 행(표시 행 인덱스).
    start: usize,
    /// 래스터한 행 수.
    rows: usize,
    /// 비트맵 크기(px).
    w: i32,
    h: i32,
    /// 행 높이 · 글자 폭(px · 배율 반영).
    row_h: i32,
    cw: i32,
    /// 창 안 행들의 앞 `cols`글자 해시(FNV-1a · 탭 폭 포함) — 창 밖 편집은 비트맵에 영향이 없으므로 키에 안 든다.
    hash: u64,
    /// 창 첫 행의 구문 강조 상태(블록 주석 안이면 색이 달라진다).
    hl_state: u32,
    /// 창 안에서 바뀐 줄 묶음의 **다음 줄 시작 상태**를 섞은 값(접지 않는 모드 + 구문 강조) — `hash`는 앞 `cols`글자만 보므로
    /// 그 **뒤**의 편집(블록 주석을 열고 닫는 글 등)이 아래 행들의 색을 바꿔도 몰랐다(T-588 ⓔ). 상태가 그대로면 값도 그대로.
    tail: u64,
    has_hl: bool,
    /// 테마 색(본문·배경·구문 4종).
    colors: [u32; 6],
}

/// 이 바이트 수 이상인 줄 = "긴 줄": 접두 폭을 캐시하고(페인트마다 다시 재지 않는다) 구문 강조를 하지 않는다(줄 전체 토큰화가
/// 페인트마다 돈다). 보통의 소스 줄은 여기에 닿지 않는다 — 줄바꿈 없는 JSON·XML·한 줄 덤프가 대상.
const LONG_LINE: usize = 4096;
/// 긴 줄 캐시의 열쇠: (편집 판, 줄 시작 글자 인덱스, 바이트 길이, 글꼴 열쇠, 앞뒤 64바이트 지문).
type LongKey = (u64, usize, usize, i32, u64);

/// ★ 긴 줄의 **띠 표**(nexa-sql T-555 2단계): 줄 전체의 접두 폭(글자당 4바이트 · 32 MB 한 줄 = 128 MB)을 들지 않고,
/// [`LONG_LINE`] 글자마다 한 띠로 나눠 **띠 시작의 x**(정수)와 바이트 자리만 든다(띠당 12~16바이트 · 32 MB = 수십 KB).
/// 띠 안의 좌표는 필요할 때 그 띠만 다시 잰다(≤ 4096글자). 띠 시작 x = 앞 띠들의 폭(각각 올림)의 합 — 정수라서 띠 첫 글자부터
/// 그리면 글자 자리와 좌표가 정확히 맞는다(줄 시작부터 f32로 쭉 더하던 종전 방식은 수천만 px 뒤에서 정밀도를 잃었다). 첫 띠는 종전과 같은 값.
#[derive(Debug)]
struct LongTab {
    /// 줄의 글자 수.
    n: usize,
    /// 띠 `k` 시작의 x(줄 시작 기준 px) · 마지막 원소 = 줄 전체 폭. 길이 = 띠 수 + 1.
    anchors: Vec<i32>,
    /// 띠 `k` 시작의 바이트 자리(마지막 = 줄 바이트 길이) — ASCII 줄은 글자 = 바이트라 두지 않는다.
    bytes: Option<Vec<usize>>,
}

impl LongTab {
    fn build(ctx: &mut dyn DrawCtx, line: &str) -> Self {
        let mut anchors = vec![0i32];
        let mut tmp = Vec::new();
        let mut x = 0i32;
        if line.is_ascii() {
            for band in line.as_bytes().chunks(LONG_LINE) {
                // ASCII라 어느 자리에서 잘라도 글자 경계다.
                // 탭 원점 = 줄 시작: 띠가 시작하는 x를 넘겨 잰다(띠 시작을 원점으로 재면 둘째 띠부터 탭 폭이 그리기와 어긋난다 · T-588 ⓐ).
                ctx.text_prefix_widths_from(std::str::from_utf8(band).unwrap_or(""), x, &mut tmp);
                x += tmp.last().copied().unwrap_or(0);
                anchors.push(x);
            }
            return Self {
                n: line.len(),
                anchors,
                bytes: None,
            };
        }
        Self::build_rest(ctx, line, anchors, vec![0usize], 0, 0, x)
    }

    /// 비ASCII 줄의 띠(바이트 자리 `b0`부터) — 띠마다 글자 LONG_LINE개를 세어 자른다.
    fn build_rest(
        ctx: &mut dyn DrawCtx,
        line: &str,
        mut anchors: Vec<i32>,
        mut bytes: Vec<usize>,
        mut n: usize,
        mut b0: usize,
        mut x: i32,
    ) -> Self {
        let mut tmp = Vec::new();
        while b0 < line.len() {
            let rest = &line[b0..];
            let (cnt, len) = match rest.char_indices().nth(LONG_LINE) {
                Some((bi, _)) => (LONG_LINE, bi),
                None => (rest.chars().count(), rest.len()),
            };
            ctx.text_prefix_widths_from(&rest[..len], x, &mut tmp);
            x += tmp.last().copied().unwrap_or(0);
            anchors.push(x);
            b0 += len;
            bytes.push(b0);
            n += cnt;
        }
        Self {
            n,
            anchors,
            bytes: Some(bytes),
        }
    }

    fn bands(&self) -> usize {
        self.anchors.len() - 1
    }

    fn total(&self) -> i32 {
        self.anchors.last().copied().unwrap_or(0)
    }

    /// 띠 `k`의 바이트 범위.
    fn band_bytes(&self, k: usize, line_len: usize) -> (usize, usize) {
        match &self.bytes {
            Some(b) => (b[k], b[k + 1]),
            None => (k * LONG_LINE, ((k + 1) * LONG_LINE).min(line_len)),
        }
    }

    /// 글자 `c0..=c1`의 경계 x(줄 시작 기준 · 길이 = c1 - c0 + 1)와 그 글의 바이트 범위. 걸친 띠만 잰다.
    fn span(
        &self,
        ctx: &mut dyn DrawCtx,
        line: &str,
        c0: usize,
        c1: usize,
    ) -> (Vec<i32>, (usize, usize)) {
        let (c0, c1) = (c0.min(self.n), c1.min(self.n).max(c0.min(self.n)));
        let mut xs = Vec::with_capacity(c1 - c0 + 1);
        let mut tmp = Vec::new();
        let (mut bs, mut be) = (line.len(), line.len());
        let last = self.bands().saturating_sub(1);
        let (k0, k1) = (
            (c0 / LONG_LINE).min(last),
            (c1.saturating_sub(1) / LONG_LINE).min(last),
        );
        for k in k0..=k1.max(k0) {
            let (b0, b1) = self.band_bytes(k, line.len());
            let band = &line[b0..b1];
            ctx.text_prefix_widths_from(band, self.anchors[k], &mut tmp);
            let base = k * LONG_LINE;
            // 이 띠에서 쓸 글자 범위(띠 기준) — 띠의 끝 경계는 다음 띠의 시작과 같은 x라 마지막 띠에서만 넣는다.
            let lo = c0.saturating_sub(base).min(tmp.len() - 1);
            let hi = (c1 - base).min(tmp.len() - 1);
            let take_hi = if k == k1.max(k0) { hi } else { tmp.len() - 2 };
            if lo <= take_hi {
                for &v in &tmp[lo..=take_hi] {
                    xs.push(self.anchors[k] + v);
                }
            }
            let at = |c: usize| {
                if self.bytes.is_none() {
                    b0 + c
                } else {
                    band.char_indices().nth(c).map_or(b1, |(i, _)| b0 + i)
                }
            };
            if k == k0 {
                bs = at(lo);
            }
            if k == k1.max(k0) {
                be = at(hi);
            }
        }
        if xs.is_empty() {
            xs.push(self.total());
        }
        (xs, (bs.min(be), be))
    }

    /// 글자 `c` 경계의 x.
    fn x_at(&self, ctx: &mut dyn DrawCtx, line: &str, c: usize) -> i32 {
        self.span(ctx, line, c, c).0[0]
    }

    /// x 구간 `[lo, hi]`에 걸치는 글자 범위 — 시작은 띠 눈금으로 내리고(가로로 스크롤해도 같은 띠 안에서는 그리기 시작이 같다),
    /// 끝은 `hi`를 넘는 첫 글자까지.
    fn window(&self, ctx: &mut dyn DrawCtx, line: &str, lo: i32, hi: i32) -> (usize, usize) {
        let last = self.bands().saturating_sub(1);
        let k0 = self
            .anchors
            .partition_point(|&x| x <= lo)
            .saturating_sub(1)
            .min(last);
        let k1 = self
            .anchors
            .partition_point(|&x| x <= hi)
            .saturating_sub(1)
            .min(last)
            .max(k0);
        let (b0, b1) = self.band_bytes(k1, line.len());
        let mut tmp = Vec::new();
        ctx.text_prefix_widths_from(&line[b0..b1], self.anchors[k1], &mut tmp);
        let rel = hi - self.anchors[k1];
        let c1 =
            (k1 * LONG_LINE + tmp.partition_point(|&x| x <= rel).min(tmp.len() - 1)).min(self.n);
        (k0 * LONG_LINE, c1.max(k0 * LONG_LINE))
    }
}

/// 멀티라인 한 줄의 화면 배치(클릭 매핑용 · 페인트가 채운다).
#[derive(Clone, Debug)]
struct MlLine {
    /// 줄 상단 y.
    top: i32,
    /// `xs[0]`이 가리키는 글자의 **버퍼 char 인덱스** — 보통 이 줄(행)의 첫 글자 · 긴 줄([`LONG_LINE`])은 보이는 구간의 첫 글자.
    start_idx: usize,
    /// 이 줄(행)의 첫 글자 인덱스(긴 줄에서도 줄의 진짜 시작 — 줄을 찾는 열쇠).
    row_start: usize,
    /// 글자 경계 절대 x(len = 글자수 + 1) — 긴 줄은 보이는 구간(± 화면 한 폭)만 둔다(화면 밖 글자의 좌표는 쓰이지 않는다 ·
    /// 32 MB 한 줄이면 줄 전체 좌표가 128 MB였다 · nexa-sql T-555).
    xs: Vec<i32>,
}

/// 우클릭 편집 메뉴에서 고른 행동 — 실행(클립보드 접근)은 호스트가 한다.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EditCtxAction {
    /// 복사(⌘/Ctrl+C와 같은 경로).
    Copy,
    /// 잘라내기.
    Cut,
    /// 붙여넣기.
    Paste,
    /// 호스트가 `set_menu_extras`로 넣은 항목(id 그대로 · 예: 괄호 이동).
    Custom(String),
}

impl TextBox {
    /// 플레이스홀더 글 바꾸기(언어 전환 뒤 재라벨 · nexa-sql 10-13).
    pub fn set_placeholder(&mut self, placeholder: impl Into<String>) {
        self.placeholder = placeholder.into();
    }

    /// placeholder로 만든다(빈 값 시작).
    pub fn new(placeholder: impl Into<String>) -> Self {
        Self {
            focus_ring: true,
            busy: crate::controls::busy::BusyRing::default(),
            busy_host_paint: false,
            base: ControlBase::default(),
            edit: EditState::new(),
            placeholder: placeholder.into(),
            image: None,
            committed: false,
            changed: false,
            clearable: false,
            idle_caret: false,
            text_x: std::cell::Cell::new(0),
            caret_xs: std::cell::RefCell::new(Vec::new()),
            dragging: false,
            drag_at: None,
            drag_unit: None,
            drag_step_ms: 0,
            column_mode: false,
            col_anchor: None,
            last_click: (0, 0),
            last_click_at: None,
            hscroll: std::cell::Cell::new(0),
            ctx_menu: super::EditMenu::new(),
            popup_deferred: false,
            edit_ctx: None,
            clip_has_text: true,
            char_filter: None,
            max_chars: 0,
            multiline: false,
            ml_pad_y: 8,
            line_spacing: LineSpacing::Auto,
            font_px: 0.0,
            ml_lh: std::cell::Cell::new(0),
            masked: false,
            wrap: false,
            vscroll: std::cell::Cell::new(0),
            row_tints: Vec::new(),
            mhscroll: std::cell::Cell::new(0),
            ml_user_scrolled: false,
            select_all_keep_view: false,
            modified: false,
            warning: false,
            ml_wheel_rem: std::cell::Cell::new(0),
            scroll_snap: false,
            line_comment: None,
            find_marks: Vec::new(),
            decos: std::cell::RefCell::new(Decorations::default()),
            link_marks: Vec::new(),
            link_hot: None,
            link_style: (
                LinkStyle::default(),
                LinkStyle {
                    color: None,
                    width: 1,
                    line: LinkLine::Wavy,
                },
            ),
            find_scope: None,
            line_numbers: false,
            gutter_marks: false,
            text_inset: 0,
            cell_pad: None,
            menu_host: None,
            line_marks: Vec::new(),
            gutter_labels: Vec::new(),
            minimap_marks: Vec::new(),
            minimap_sections: Vec::new(),
            inline_labels: Vec::new(),
            baseline: None,
            diff_cur: std::cell::RefCell::new(LineHashCache::default()),
            diff_marks: std::cell::RefCell::new(Vec::new()),
            diff_rev: std::cell::Cell::new(u64::MAX),
            diff_dirty: std::cell::Cell::new(false),
            git_baseline: None,
            git_marks: std::cell::RefCell::new(Vec::new()),
            git_rev: std::cell::Cell::new(u64::MAX),
            git_dirty: std::cell::Cell::new(false),
            pair_table: std::cell::RefCell::new(None),
            pairs_dirty: std::cell::Cell::new(true),
            pairs_journal: std::cell::Cell::new((u64::MAX, 0)),
            pairs_rev: std::cell::Cell::new(u64::MAX),
            bracket_opts: BracketOpts::default(),
            menu_extras: Vec::new(),
            tab_size: 4,
            indent_spaces: false,
            tab_stops: true,
            invisible_codes: false,
            gutter_px: std::cell::Cell::new(0),
            ml_bars: super::ScrollBars::new(),
            ml_content: std::cell::Cell::new((0, 0)),
            ml_bars_w: std::cell::Cell::new(0),
            sl_range: std::cell::Cell::new((0, 0)),
            line_lay: std::cell::RefCell::new(Vec::new()),
            lay_rev: std::cell::Cell::new(u64::MAX),
            long_w: std::cell::RefCell::new(Vec::new()),
            long_window: true,
            mm_long_cut: true,
            goal_x: None,
            hangul: crate::hangul::Composer::new(),
            ime_late: None,
            goal_col: None,
            hover: crate::tokens::Fade::at(crate::tokens::FadeSpeed::Slow),
            highlighter: None,
            rulers: Vec::new(),
            rulers_show: true,
            ruler_color: None,
            ruler_alpha: 0.25,
            occurrence_hl: true,
            occ_style: OccurrenceStyle::default(),
            occ_max: 200,
            occ_multiline: false,
            occ_cache: std::cell::RefCell::new(None),
            occ_scans: std::cell::Cell::new(0),
            auto_indent: AutoIndent::default(),
            indent_rules: IndentRules::sql(),
            auto_ws_line: None,
            outdented_line: None,
            whitespace: WhitespaceStyle::default(),
            minimap: false,
            minimap_w: MINIMAP_DEFAULT_WIDTH,
            minimap_min_cols: 0,
            minimap_cache: std::cell::RefCell::new(None),
            ml_text_cache: std::cell::RefCell::new(None),
            hl_state_cache: std::cell::RefCell::new(HlStateCache::default()),
            row_width_cache: std::cell::RefCell::new(RowWidthCache::default()),
            wrap_cache: std::cell::RefCell::new(WrapCache::default()),
            line_hl_cache: std::cell::RefCell::new(LineHlCache::default()),
            row_hash_cache: std::cell::RefCell::new((u64::MAX, (false, 0), Rc::new(Vec::new()))),
            minimap_builds: std::cell::Cell::new(0),
            minimap_tail: std::cell::Cell::new((u64::MAX, 0, 0)),
            minimap_rect: std::cell::Cell::new(Rect::default()),
            minimap_lay: std::cell::Cell::new((0, 1, 0, 1)),
            minimap_hover: crate::tokens::Fade::at(crate::tokens::FadeSpeed::Fast),
            minimap_scale: 2,
            minimap_left: false,
            minimap_autohide: false,
            minimap_activity: std::cell::Cell::new(None),
            sel_alpha: 1.0,
            minimap_drag: false,
            minimap_box: (None, None, false),
            minimap_errors: Vec::new(),
            minimap_diff: false,
            minimap_git: false,
            git_gutter: false,
            minimap_find: true,
            minimap_viewport_hover: false,
            minimap_click_text: false,
            ml_avail: std::cell::Cell::new(0),
        }
    }

    /// 멀티라인 스크롤바 시간 틱(08-18 · 자동 숨김) — 호스트(프로필)가 부른다.
    /// `true` = 다시 그려야 한다.
    pub fn tick(&mut self, now_ms: u64) -> bool {
        let a = self.ml_bars.tick(now_ms);
        let b = self.hover.tick(now_ms);
        let c = self.minimap_hover.tick(now_ms);
        let d = self.drag_autoscroll_tick(now_ms);
        let e = self.busy.tick(now_ms);
        // ★ 자동 숨김 창 안이면 계속 그린다(사라지는 순간까지 · 그 뒤 한 번 더).
        let f = self.minimap_autohide
            && self.minimap_activity.get().is_some_and(|t| {
                t.elapsed() < std::time::Duration::from_millis(MINIMAP_AUTOHIDE_MS + 100)
            });
        a || b || c || d || e || f
    }

    /// 마우스를 누른 채 끄는 중인가(선택 드래그 · 열 선택 · 미니맵 드래그) — 호스트의 포인터 캡처·시험용(09-30).
    #[must_use]
    pub fn is_dragging(&self) -> bool {
        self.dragging || self.minimap_drag
    }

    /// 드래그 자동 스크롤을 [`Self::tick`]이 몰아야 하는가 — 멀티라인 드래그 중이고 포인터가 영역의 **위/아래 밖**에 있다.
    /// 호스트는 이 동안 프레임(틱)을 예약한다(그 밖에는 비용 0).
    #[must_use]
    pub fn drag_autoscroll_active(&self) -> bool {
        self.dragging
            && self.multiline
            && self.col_anchor.is_none()
            && self.drag_at.is_some_and(|(_, y)| {
                let b = self.base.bounds;
                y < b.y || y > b.bottom()
            })
    }

    /// 포인터가 밖에 멈춰 있는 동안 [`AUTOSCROLL_STEP_MS`]마다 같은 자리로 드래그 걸음을 한 번 더(걸음 수는 거리에 비례 —
    /// 움직일 때와 같은 규칙). 움직이는 동안에는 이동 사건이 걸음을 만들므로 그 시각을 기준으로 쉰다(두 배로 빨라지지 않는다).
    fn drag_autoscroll_tick(&mut self, now_ms: u64) -> bool {
        if !self.drag_autoscroll_active() {
            return false;
        }
        if now_ms.saturating_sub(self.drag_step_ms) < AUTOSCROLL_STEP_MS {
            return false;
        }
        let Some((x, y)) = self.drag_at else {
            return false;
        };
        let before = (self.edit.caret(), self.vscroll.get());
        let mut inv = Invalidations::default();
        self.on_event(&InputEvent::MouseMove { x, y }, &mut inv);
        self.drag_step_ms = now_ms;
        before != (self.edit.caret(), self.vscroll.get())
    }

    /// hover 페이드가 움직이는 중인가(호스트가 프레임을 예약할지).
    #[must_use]
    pub fn is_animating(&self) -> bool {
        // 단일행 가로 스크롤 표시가 떠 있는 동안에도 틱이 와야 제때 사라진다(자동 숨김 · nexa-sql 09-18).
        self.hover.is_animating()
            || self.minimap_hover.is_animating()
            || (!self.multiline && self.ml_bars.is_visible())
            || self.busy.animating()
    }

    /// ★ 미니맵 켬/끔(멀티라인에서만 그려진다 · 기본 끔 · nexa-sql `editor.minimap`). 끄면 캐시를 비운다.
    pub fn set_minimap(&mut self, on: bool) {
        self.minimap = on;
        if !on {
            self.minimap_cache.replace(None);
            self.minimap_rect.set(Rect::default());
            self.minimap_hover.jump(false);
            self.minimap_drag = false;
        }
    }

    /// 미니맵이 켜져 있는가.
    #[must_use]
    pub fn minimap(&self) -> bool {
        self.minimap
    }

    /// 미니맵 폭(논리 px · 20~400 · 기본 [`MINIMAP_DEFAULT_WIDTH`] · nexa-sql `editor.minimap_width`).
    /// 뷰포트 상자 스타일(nexa-sql `editor.minimap_box_color` · `editor.minimap_border`).
    pub fn set_minimap_box(&mut self, color: Option<Color>, alpha: Option<f32>, border: bool) {
        self.minimap_box = (color, alpha, border);
    }

    /// 오류 줄(논리 줄 · 0 기준) — 미니맵에 `danger` 띠 + 오른쪽 가장자리 점. 글자를 치면 지워진다.
    pub fn set_minimap_errors(&mut self, lines: Vec<usize>) {
        self.minimap_errors = lines;
    }

    /// 찾기 결과(`set_find_marks`)를 미니맵에도 띠로.
    /// ★ 저장 뒤 수정 줄을 미니맵에(docs/46 2-4 · 10-30): 켜면 기준선 대비 `diff_marks`를 왼쪽 가장자리 점으로 그린다(기준선 없으면 아무것도).
    pub fn set_minimap_diff(&mut self, on: bool) {
        self.minimap_diff = on;
    }

    pub fn set_minimap_find(&mut self, on: bool) {
        self.minimap_find = on;
    }

    /// 뷰포트 상자를 hover 때만(Sublime 기본) / 클릭 = 클릭한 글을 위쪽 1/3에(ST4 `minimap_scroll_to_clicked_text`).
    pub fn set_minimap_behavior(&mut self, viewport_hover_only: bool, click_to_text: bool) {
        self.minimap_viewport_hover = viewport_hover_only;
        self.minimap_click_text = click_to_text;
    }

    pub fn set_minimap_width(&mut self, px: i32) {
        self.minimap_w = px.clamp(20, 400);
    }

    /// 미니맵 폭(논리 px).
    #[must_use]
    pub fn minimap_width(&self) -> i32 {
        self.minimap_w
    }

    /// ★ 좁은 창 자동 숨김 열 수(nexa-sql `editor.minimap_min_cols` · T-110 2-5 · 10-30): 본문이 이 열 수보다 좁으면 미니맵을
    /// 그리지 않는다(켬 설정은 유지 · 넓어지면 다시 나온다) · 0 = 늘 그린다.
    pub fn set_minimap_min_cols(&mut self, cols: usize) {
        self.minimap_min_cols = cols;
    }

    /// ★ T-110 3-2: 미니맵 배율(행당 px) — `0` = 자동(문서 전체가 띠 높이에 들어가는 가장 큰 배율 · 긴 파일 1 · 짧은 파일 3) · 1~3 고정.
    pub fn set_minimap_scale(&mut self, scale: u8) {
        self.minimap_scale = scale.min(3);
    }

    /// ★ T-110 3-3: 미니맵을 왼쪽(거터와 본문 사이)에 둘지 — 기본 오른쪽(스크롤바 안쪽).
    pub fn set_minimap_left(&mut self, left: bool) {
        self.minimap_left = left;
    }

    #[must_use]
    pub fn minimap_left(&self) -> bool {
        self.minimap_left
    }

    /// ★ T-110 3-1: 자동 숨김(VS Code autohide) — 켜면 마우스 이동·휠 뒤 [`MINIMAP_AUTOHIDE_MS`] 동안만 띠를 그린다(자리는 남긴다).
    /// ★ 260차(nexa-sql T-78 · D-54): 선택 블록 투명도 0.1~1.0(1.0 = 불투명 · Golden식 반투명 워시는 0.45 안팎).
    pub fn set_selection_alpha(&mut self, a: f32) {
        self.sel_alpha = if a.is_finite() {
            a.clamp(0.1, 1.0)
        } else {
            1.0
        };
    }

    /// 선택 블록 채우기(투명도 반영).
    fn fill_sel(&self, ctx: &mut dyn DrawCtx, r: Rect, c: Color) {
        if self.sel_alpha >= 0.999 {
            ctx.fill_rect(r, c);
        } else {
            ctx.fill_rect_alpha(r, c, self.sel_alpha);
        }
    }

    pub fn set_minimap_autohide(&mut self, on: bool) {
        self.minimap_autohide = on;
    }

    /// 지금 띠를 그리는가(자동 숨김 판정 · 시험·호스트용).
    #[must_use]
    pub fn minimap_shown(&self) -> bool {
        !self.minimap_autohide
            || self.minimap_activity.get().is_some_and(|t| {
                t.elapsed() < std::time::Duration::from_millis(MINIMAP_AUTOHIDE_MS)
            })
    }

    /// 미니맵 띠 영역(마지막 페인트 실측 · 꺼져 있거나 단일 행이면 빈 Rect) — 호스트 히트 테스트·테스트용.
    #[must_use]
    pub fn minimap_rect(&self) -> Rect {
        self.minimap_rect.get()
    }

    /// 미니맵 비트맵을 다시 만든 횟수(진단 — 텍스트·폭·테마가 안 바뀌면 늘지 않는다).
    #[must_use]
    pub fn minimap_builds(&self) -> u32 {
        self.minimap_builds.get()
    }

    /// 미니맵 띠 안의 y → 본문 첫 행. 클릭 지점이 뷰포트 **가운데**에 오도록 잡는다(Sublime).
    fn minimap_top_for_y(&self, y: i32) -> usize {
        let band = self.minimap_rect.get();
        let (off, row_h, lines, rows) = self.minimap_lay.get();
        let rel = (y - band.y + off).max(0) as usize / row_h.max(1) as usize;
        let max_top = lines.saturating_sub(rows);
        let lead = if self.minimap_click_text {
            rows / 3
        } else {
            rows / 2
        };
        rel.saturating_sub(lead).min(max_top)
    }

    /// 미니맵 클릭/드래그 = 스크롤(캐럿 불변 · 잔여 px 0 · 자유 스크롤 상태로).
    fn minimap_scroll_to(&mut self, y: i32, inv: &mut Invalidations) {
        let top = self.minimap_top_for_y(y);
        self.vscroll.set(top);
        self.ml_wheel_rem.set(0);
        self.ml_user_scrolled = true;
        inv.push(self.base.bounds);
    }

    /// 창 안 행들의 앞 `cols`글자 해시(FNV-1a 64) — 캐시 키. 탭은 그대로 섞는다(탭 폭은 별도 키).
    fn minimap_hash(lines: &[(usize, &str)], cols: usize, tab_size: u8) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        let mut mix = |v: u32| {
            h ^= u64::from(v);
            h = h.wrapping_mul(0x0100_0000_01b3);
        };
        mix(u32::from(tab_size));
        for (_, s) in lines {
            for c in s.chars().take(cols) {
                mix(u32::from(c));
            }
            mix(0x1_0000); // 행 구분(빈 행도 자리를 차지)
        }
        h
    }

    /// 긴 줄에서 미니맵이 토큰화할 **앞머리의 바이트 길이** — 앞 `cols`글자 뒤로 첫 공백류를 지나 다음 비공백 글자의 **앞**까지
    /// (공백 | 비공백 경계 = 낱말 · 기호 한가운데가 아니다). 그런 자리가 없으면 줄 전체.
    fn minimap_head(line: &str, cols: usize) -> usize {
        let mut seen_ws = false;
        for (bi, ch) in line.char_indices().skip(cols) {
            if ch.is_whitespace() {
                seen_ws = true;
            } else if seen_ws {
                return bi;
            }
        }
        line.len()
    }

    /// 미니맵 비트맵 래스터 — `lines[start..start+rows]`를 글자당 `cw`px × 행당 `row_h`px로. 공백은 투명.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn minimap_raster(
        &self,
        lines: &[(usize, &str)],
        key: &MinimapKey,
        theme: &Theme,
        hl_state: u32,
        // 접기 모드: (전체 행 목록, `lines[0]`의 행 번호) — 조각이 아니라 논리 줄 전체를 토큰화한다.
        wrap_rows: Option<(&[(usize, &str)], usize)>,
        // 접지 않는 모드: (행 번호, 그 행의 시작 상태) → 그 행의 끝 상태([`Self::hl_line_end`]) — 긴 줄을 앞머리만 토큰화할 때 쓴다.
        end_state: &dyn Fn(usize, u32) -> u32,
    ) -> IconImage {
        let (w, h) = (key.w.max(1) as u32, key.h.max(1) as u32);
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        let cw = key.cw.max(1);
        let row_h = key.row_h.max(1);
        // 글자 표시 높이 — 행 사이에 1px 틈(배율 2 이상은 s(1))을 둬 행이 구분된다.
        let mark_h = (row_h - self.s(1).max(1)).max(1);
        let cols = (key.w / cw).max(1) as usize;
        let ts = usize::from(self.tab_size.max(1));
        let a = (MINIMAP_ALPHA * 255.0).round() as u8;
        let a_plain = (MINIMAP_ALPHA * 0.75 * 255.0).round() as u8;
        let mut state = hl_state;
        let mut spans: Vec<(usize, crate::highlight::TokenKind)> = Vec::new();
        let mut put = |x: i32, y: i32, c: Color, alpha: u8| {
            if x < 0 || y < 0 || x >= key.w || y >= key.h {
                return;
            }
            let i = ((y as u32 * w + x as u32) * 4) as usize;
            let (r, g, b) = c.rgb();
            rgba[i] = r;
            rgba[i + 1] = g;
            rgba[i + 2] = b;
            rgba[i + 3] = alpha;
        };
        // 글자별 토큰 종류(접기 모드 = 논리 줄 전체 · 아니면 그 행) + 접기 모드의 지금 논리 줄(끝 행 · 첫 글자 인덱스).
        let mut kinds: Vec<crate::highlight::TokenKind> = Vec::new();
        let mut wline: Option<(usize, usize)> = None;
        for (ri, (rstart, line)) in lines.iter().enumerate().take(key.rows) {
            let y0 = ri as i32 * row_h;
            // 색 구간 — 강조기가 없으면 줄 전체가 Plain.
            let mut skip = 0usize;
            if let Some(hl) = &self.highlighter {
                match wrap_rows {
                    Some((all, base)) if base + ri < all.len() => {
                        let gi = base + ri;
                        if wline.is_none_or(|(e, _)| gi > e) {
                            let (f, e) = Self::wrap_line_rows(all, gi);
                            spans.clear();
                            hl.line_spans(&Self::wrap_line_text(all, f, e), &mut state, &mut spans);
                            kinds.clear();
                            for (n, k) in &spans {
                                kinds.extend(std::iter::repeat_n(*k, *n));
                            }
                            wline = Some((e, all[f].0));
                        }
                        skip = rstart.saturating_sub(wline.map_or(0, |w| w.1));
                    }
                    _ => {
                        spans.clear();
                        // ★ 긴 줄은 **앞머리만** 토큰화한다(nexa-sql T-555 · 종전 = 그리는 것은 `cols`글자인데 줄 전체(2 MB)를 낱말
                        //   분류까지 돌렸다 = 한 타 77~140 ms). 자르는 자리 = 공백 뒤 첫 글자 앞이라 낱말 · 기호가 잘리지 않고(기호가
                        //   공백을 품지 않는 강조기만 = `fragment_scan`), 걸치는 것은 문자열 · 주석뿐 = 앞머리 쪽 색은 같다. 다음
                        //   행으로 넘길 상태는 줄 상태 캐시에서(뒤 행이 있을 때만). 앞머리만으로 줄 구분자처럼 보이면 종전 길.
                        let head = (self.mm_long_cut
                            && wrap_rows.is_none()
                            && line.len() >= LONG_LINE
                            && hl.fragment_scan())
                        .then(|| Self::minimap_head(line, cols))
                        .filter(|&n| n < line.len() && !hl.is_delimiter_line(&line[..n]));
                        if let Some(n) = head {
                            let mut head_state = state;
                            hl.line_spans(&line[..n], &mut head_state, &mut spans);
                            if ri + 1 < lines.len().min(key.rows) {
                                state = end_state(key.start + ri, state);
                            }
                        } else {
                            hl.line_spans(line, &mut state, &mut spans);
                        }
                        kinds.clear();
                        for (n, k) in &spans {
                            kinds.extend(std::iter::repeat_n(*k, *n));
                        }
                    }
                }
            } else {
                kinds.clear();
            }
            let mut col = 0usize; // 표시 열(탭 확장)
            for (ci, ch) in line.chars().enumerate() {
                if col >= cols {
                    break;
                }
                let kind = kinds
                    .get(skip + ci)
                    .copied()
                    .unwrap_or(crate::highlight::TokenKind::Plain);
                if ch == '\t' {
                    col += Self::tab_cells(ts, col, self.tab_stops);
                    continue;
                }
                if ch.is_whitespace() {
                    col += 1;
                    continue;
                }
                let (color, alpha) = if kind == crate::highlight::TokenKind::Plain {
                    (theme.text, a_plain)
                } else {
                    (kind.color(theme), a)
                };
                let x0 = col as i32 * cw;
                for dy in 0..mark_h {
                    for dx in 0..cw {
                        put(x0 + dx, y0 + dy, color, alpha);
                    }
                }
                col += 1;
            }
        }
        IconImage::from_rgba(w, h, rgba)
    }

    /// 줄번호 거터 켜기/끄기(멀티라인에서만 그려진다 · 기본 끔).
    /// 구문 강조 규격 지정(None = 강조 없음). 멀티라인에서만 그린다.
    pub fn set_highlighter(&mut self, h: Option<Rc<dyn crate::highlight::Highlighter>>) {
        self.highlighter = h;
        // 강조기가 바뀌면 쌍 표는 전체 스캔(같은 이름의 다른 구문일 수 있어 체크포인트를 믿지 않는다 · T-145).
        self.pairs_dirty.set(true);
        self.pairs_journal.set((u64::MAX, 0));
    }

    #[must_use]
    pub fn highlighter(&self) -> Option<&Rc<dyn crate::highlight::Highlighter>> {
        self.highlighter.as_ref()
    }

    /// 공백 표시 방식(어떤 공백을 · 어떤 글자로 · 무슨 색/투명도로).
    pub fn set_whitespace(&mut self, ws: WhitespaceStyle) {
        self.whitespace = ws;
    }

    /// 안내선 표시 여부.
    pub fn set_rulers_visible(&mut self, on: bool) {
        self.rulers_show = on;
    }

    /// 안내선 색(None = 테마 경계선)과 투명도(0~1).
    pub fn set_ruler_style(&mut self, color: Option<Color>, alpha: f32) {
        self.ruler_color = color;
        self.ruler_alpha = alpha.clamp(0.0, 1.0);
    }

    /// 선택한 글과 같은 다른 출현 외곽선 켬/끔.
    pub fn set_occurrence_highlight(&mut self, on: bool) {
        self.occurrence_hl = on;
    }

    /// 동일 출현 바늘의 한도 — 주 선택이 `max_chars` 글자 이하일 때만 · `multiline` 이면 여러 줄 선택도(기본 = 200 · 한 줄만).
    pub fn set_occurrence_limits(&mut self, max_chars: usize, multiline: bool) {
        self.occ_max = max_chars.max(1);
        self.occ_multiline = multiline;
    }

    /// 동일 출현 외곽선 스타일(모양·선·배경).
    pub fn set_occurrence_style(&mut self, st: OccurrenceStyle) {
        self.occ_style = st;
    }

    /// Auto indent 설정 + 규칙 세트(nexa-sql `editor.auto_indent`/`smart_indent`/`indent_to_bracket`/`trim_auto_whitespace`/`indent_rules`).
    pub fn set_auto_indent(&mut self, cfg: AutoIndent, rules: IndentRules) {
        self.auto_indent = cfg;
        self.indent_rules = rules;
        self.auto_ws_line = None;
        self.outdented_line = None;
    }

    fn indent_unit(&self) -> String {
        if self.indent_spaces {
            " ".repeat(usize::from(self.tab_size.max(1)))
        } else {
            "\t".to_string()
        }
    }

    /// Enter(docs/49 §3): 유지 → 괄호 열 정렬 → 증가 → 괄호 사이 indentOutdent. 다중 캐럿·조합 중·설정 off = 개행만.
    fn newline_with_indent(&mut self) {
        if !self.auto_indent.enabled || self.edit.has_multi() || !self.edit.preedit().is_empty() {
            self.edit.insert('\n');
            return;
        }
        // 캐럿 줄만 본다(줄 표 · 종전 = 본문 전체를 글자 배열로 떠서 줄 시작을 거꾸로 훑었다).
        let buf = self.edit.buf();
        let caret = self.edit.caret().min(buf.len());
        let (ls, le) = (buf.line_start_of(caret), buf.line_end_of(caret));
        let before: String = buf.slice_string(ls, caret);
        let after: String = buf.slice_string(caret, le);
        let ws: String = before
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let unit = self.indent_unit();
        let ts = usize::from(self.tab_size.max(1));
        let mut indent = ws.clone();
        let mut opened: Option<char> = None;
        if self.auto_indent.smart {
            // 닫히지 않은 마지막 열림 괄호(열 정렬·짝 판정용).
            // ★ T-115(docs/49 §5): 문자열(`'…'` · `"…"`)과 줄 주석(`--` 뒤) 안의 괄호·낱말은 규칙 판정에서 뺀다 —
            //   `WHERE c = '('`에서 Enter가 들여쓰거나 괄호 열에 맞추지 않게 · 문자열 안의 `--`는 주석이 아니다.
            let (in_code, code_end) = indent_code_mask(&before);
            let mut stack: Vec<(char, usize)> = Vec::new();
            for (col, ch) in before.chars().enumerate() {
                if !in_code.get(col).copied().unwrap_or(false) {
                    continue;
                }
                if self.indent_rules.open.contains(&ch) {
                    stack.push((ch, col));
                } else if self.indent_rules.close.contains(&ch) {
                    stack.pop();
                }
            }
            // 줄 주석 뒤는 규칙 판정에서 뺀다("-- BEGIN"에 들여쓰지 않게 · `unIndentedLinePattern` 1차).
            let code_part: &str = &before[..code_end];
            let trimmed = code_part.trim_end();
            // 줄 끝 글자가 (닫히지 않은) 문자열 안이면 괄호·낱말로 보지 않는다.
            let last_in_code = in_code
                .get(trimmed.chars().count().saturating_sub(1))
                .copied()
                .unwrap_or(false);
            let last_char = trimmed.chars().last().filter(|_| last_in_code);
            let last_word: String = if last_in_code {
                trimmed
                    .chars()
                    .rev()
                    .take_while(|c| c.is_alphanumeric() || *c == '_')
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                    .collect::<String>()
                    .to_ascii_uppercase()
            } else {
                String::new()
            };
            if self.auto_indent.to_bracket {
                if let Some(&(_, col)) = stack.last() {
                    // 괄호 다음 열까지 공백(탭은 tab_size로 환산한 시각 열).
                    let vis: usize = before.chars().take(col + 1).fold(0, |acc, c| {
                        if c == '\t' {
                            (acc / ts + 1) * ts
                        } else {
                            acc + 1
                        }
                    });
                    indent = " ".repeat(vis);
                }
            }
            let ends_open = last_char.is_some_and(|c| self.indent_rules.open.contains(&c));
            let ends_word = !last_word.is_empty()
                && self
                    .indent_rules
                    .increase_words
                    .iter()
                    .any(|w| *w == last_word);
            if ends_open || ends_word {
                if !(self.auto_indent.to_bracket && !stack.is_empty()) {
                    indent.push_str(&unit);
                }
                if ends_open {
                    opened = last_char;
                }
            }
        }
        let closing_next = opened
            .and_then(|o| self.indent_rules.pair_of(o))
            .is_some_and(|c| after.trim_start().starts_with(c));
        if closing_next {
            // 괄호 사이: 가운데 줄 +1 · 닫힘 줄은 원래 들여쓰기 · 캐럿은 가운데 줄 끝.
            let ins = format!("\n{indent}\n{ws}");
            self.edit.insert_str(&ins);
            let mid = caret + 1 + indent.chars().count();
            self.edit.set_caret(mid, false);
            self.auto_ws_line = (!indent.is_empty()).then_some(caret + 1);
        } else {
            self.edit.insert_str(&format!("\n{indent}"));
            self.auto_ws_line = (!indent.is_empty()).then_some(caret + 1);
        }
        self.outdented_line = None;
    }

    /// 닫는 토큰 입력 뒤(docs/49 §3): 현재 줄이 `공백 + 닫는 토큰`뿐이면 한 단위 내어쓰기(줄당 1회).
    fn outdent_on_close(&mut self) {
        if !(self.auto_indent.enabled && self.auto_indent.smart) || self.edit.has_multi() {
            return;
        }
        // 키 하나마다 도는 경로 — 본문 복사 없이 이 줄만 떠 온다.
        let buf = self.edit.buf();
        let caret = self.edit.caret().min(buf.len());
        let ls = buf.line_start_of(caret);
        if self.outdented_line == Some(ls) {
            return;
        }
        let line: String = buf.slice_string(ls, caret);
        let body = line.trim_start();
        let ws_len = line.len() - body.len();
        if ws_len == 0 || body.is_empty() {
            return;
        }
        let is_close = (body.chars().count() == 1
            && body
                .chars()
                .next()
                .is_some_and(|c| self.indent_rules.close.contains(&c)))
            || self
                .indent_rules
                .decrease_words
                .iter()
                .any(|w| w.eq_ignore_ascii_case(body));
        if !is_close {
            return;
        }
        // 앞 공백에서 한 단위 제거(공백이면 tab_size개 · 탭이면 1개 · 모자라면 전부).
        let ws: Vec<char> = line
            .chars()
            .take_while(|c| *c == ' ' || *c == '\t')
            .collect();
        let remove = if ws.last() == Some(&'\t') {
            1
        } else {
            let n = ws.iter().rev().take_while(|c| **c == ' ').count();
            n.min(usize::from(self.tab_size.max(1)))
        };
        if remove == 0 {
            return;
        }
        let a = ls + ws.len() - remove;
        let b = ls + ws.len();
        let keep = self.edit.caret() - remove;
        self.edit.set_selection(a, b);
        self.edit.insert_str("");
        self.edit.set_caret(keep, false);
        self.outdented_line = Some(ls);
        self.auto_ws_line = None;
    }

    /// 이탈(docs/49 §3): 자동 공백만 남은 줄에서 캐럿이 떠났으면 그 공백을 지운다.
    fn trim_auto_ws(&mut self) {
        let Some(ls) = self.auto_ws_line else { return };
        if !self.auto_indent.trim {
            self.auto_ws_line = None;
            return;
        }
        let buf = self.edit.buf();
        let caret = self.edit.caret().min(buf.len());
        if ls > buf.len() {
            self.auto_ws_line = None;
            return;
        }
        let le = buf.line_end_of(ls);
        if caret >= ls && caret <= le {
            return; // 아직 그 줄
        }
        let only_ws = buf
            .iter_from(ls)
            .take(le - ls)
            .all(|c| c == ' ' || c == '\t');
        if only_ws && le > ls && !self.edit.has_multi() {
            let keep = if caret > le { caret - (le - ls) } else { caret };
            self.edit.set_selection(ls, le);
            self.edit.insert_str("");
            self.edit.set_caret(keep, false);
            self.changed = true;
        }
        self.auto_ws_line = None;
    }

    /// 출현 상자 하나 — 배경(선 안쪽) → 선(사각형 = 정수 픽셀 4변 · 둥근 = SDF). 선 색은 `field_bg`에 알파를 미리 섞는다.
    fn paint_occurrence_box(&self, ctx: &mut dyn DrawCtx, theme: &Theme, r: Rect) {
        let st = self.occ_style;
        let w = st.width.clamp(0, 4);
        let radius = if st.round { self.s(3) } else { 0 };
        if let Some(fc) = st.fill {
            if st.fill_alpha > 0.0 {
                let inner = Rect::new(r.x + w, r.y + w, (r.w - 2 * w).max(0), (r.h - 2 * w).max(0));
                if !inner.is_empty() {
                    ctx.fill_round_rect_alpha(inner, radius, fc, st.fill_alpha.min(1.0));
                }
            }
        }
        if w == 0 || st.line_alpha <= 0.0 {
            return;
        }
        let lc = theme
            .field_bg
            .lerp(st.line.unwrap_or(theme.accent), st.line_alpha.min(1.0));
        if st.round {
            ctx.stroke_round_rect(r, radius, lc, w as f32);
        } else {
            ctx.fill_rect(Rect::new(r.x, r.y, r.w, w), lc);
            ctx.fill_rect(Rect::new(r.x, r.bottom() - w, r.w, w), lc);
            ctx.fill_rect(Rect::new(r.x, r.y, w, r.h), lc);
            ctx.fill_rect(Rect::new(r.right() - w, r.y, w, r.h), lc);
        }
    }

    /// 세로 안내선 열 목록(0 = 없음) — 설정 `editor.rulers`(기본 80).
    pub fn set_rulers(&mut self, cols: Vec<usize>) {
        self.rulers = cols;
    }

    /// 들여쓰기 설정 — 탭 폭(칸 · 1~8) · Tab 키가 공백을 넣는지(Sublime `translate_tabs_to_spaces`).
    pub fn set_indent(&mut self, tab_size: u8, spaces: bool) {
        self.tab_size = tab_size.clamp(1, 8);
        self.indent_spaces = spaces;
    }

    /// 탭 폭(칸).
    #[must_use]
    pub fn tab_size(&self) -> u8 {
        self.tab_size
    }

    /// Tab 키·붙여넣기가 공백을 넣는가.
    #[must_use]
    pub fn indent_spaces(&self) -> bool {
        self.indent_spaces
    }

    /// 탭/공백 적용 방식 — `true` = 정지점(앞 글자 수를 고려해 1~탭 폭 칸 · Golden/Sublime 관례) · `false` = 절대(늘 탭 폭).
    pub fn set_tab_stops(&mut self, on: bool) {
        self.tab_stops = on;
    }

    /// 보이지 않는 글자를 코드(`<0xa0>`)로 그리는가(멀티라인만 · 기본 끔). 폭 캐시의 열쇠에 들어가므로 바꾸면 다시 잰다.
    pub fn set_invisible_codes(&mut self, on: bool) {
        self.invisible_codes = on;
    }

    /// 휠 스크롤을 **줄 경계에 맞춰** 그리는가(`true` = 행 단위 · `false` = 픽셀 단위 기본). 잔여 px는 두 모드 모두
    /// 누적되므로 느린 트랙패드 이동도 잃지 않는다(nexa-sql `editor.scroll` · 09-16).
    /// ★ 줄 배경 색조(논리 줄 index 순 · `None` = 없음) — diff 뷰어(추가 초록 · 삭제 빨강 · 변경 노랑)처럼 호스트가 색을 정한다.
    pub fn set_row_tints(&mut self, tints: Vec<Option<(Color, f32)>>) {
        self.row_tints = tints;
    }

    /// 멀티라인 첫 보이는 논리 줄(스크롤 동기용 · 2-pane 뷰어).
    #[must_use]
    pub fn vscroll_top(&self) -> usize {
        self.vscroll.get()
    }

    /// 멀티라인 첫 보이는 논리 줄을 맞춘다(캐럿 불변 · 자유 스크롤 상태로 · 다음 그리기에서 범위 안으로 클램프).
    pub fn set_vscroll_top(&mut self, top: usize) {
        if self.vscroll.get() != top {
            self.vscroll.set(top);
            self.ml_wheel_rem.set(0);
            self.ml_user_scrolled = true;
        }
    }

    pub fn set_scroll_snap(&mut self, on: bool) {
        self.scroll_snap = on;
    }

    /// 줄 주석 접두(문법별 · `None` = 주석 토글 없음).
    pub fn set_line_comment(&mut self, prefix: Option<String>) {
        self.line_comment = prefix;
    }

    /// ★ 장식 층 `key`를 통째로 바꾼다(글자 범위 `[from, to)` · 빈 목록 = 층 삭제 · nexa-sql docs/131). 좌표는 본문의 지금 판 기준이고,
    ///   그 뒤의 편집은 범위를 옮기거나(앞 · 뒤) 버린다(범위 안). 바뀌었으면 `true`(호스트가 다시 그린다).
    pub fn set_decorations(
        &mut self,
        key: &str,
        style: DecoStyle,
        spans: Vec<(usize, usize)>,
    ) -> bool {
        self.decos.get_mut().set(self.edit.buf(), key, style, spans)
    }

    /// 열쇠가 `prefix`로 시작하는 장식 층을 전부 지운다(빈 접두 = 전부). 지운 것이 있으면 `true`.
    pub fn clear_decorations(&mut self, prefix: &str) -> bool {
        self.decos.get_mut().clear(prefix)
    }

    /// 장식 층들(본문의 지금 판에 맞춘 뒤의 사본 · 덤프 · 시험 · 호스트의 상한 계산).
    #[must_use]
    pub fn decorations(&self) -> Vec<DecoLayer> {
        let mut d = self.decos.borrow_mut();
        d.sync(self.edit.buf());
        d.layers().to_vec()
    }

    /// 열쇠가 `prefix`로 시작하는 층들의 범위 수(확장 하나의 몫).
    #[must_use]
    pub fn decoration_count(&self, prefix: &str) -> usize {
        let mut d = self.decos.borrow_mut();
        d.sync(self.edit.buf());
        d.span_count_of(prefix)
    }

    /// 장식 색 → 테마 색 · 채움 진하기.
    fn deco_color(c: DecoColor, theme: &Theme) -> (Color, f32) {
        match c {
            DecoColor::Accent => (theme.accent, 0.28),
            DecoColor::Warn => (theme.warn, 0.28),
            DecoColor::Danger => (theme.danger, 0.28),
            DecoColor::Ok => (theme.ok, 0.28),
            DecoColor::Muted => (theme.text_dim, 0.22),
            DecoColor::Comment => (theme.syn_comment, 0.28),
            DecoColor::String => (theme.syn_string, 0.28),
            DecoColor::Keyword => (theme.syn_keyword, 0.28),
            DecoColor::Number => (theme.syn_number, 0.28),
            DecoColor::Function => (theme.syn_function, 0.28),
            DecoColor::Type => (theme.syn_datatype, 0.28),
            DecoColor::Rgba(col, a) => (col, f32::from(a) / 255.0),
        }
    }

    /// 찾기 일치 구간 전부(문자 인덱스 · 빈 목록 = 표시 없음).
    pub fn set_find_marks(&mut self, marks: Vec<(usize, usize)>) {
        self.find_marks = marks;
    }

    /// ★ 객체 링크 구간(문자 인덱스 · 카탈로그 확인 여부 · 밑줄 · nexa-sql T-256): 바뀌었으면 `true`(호스트가 다시 그린다).
    pub fn set_link_marks(&mut self, marks: Vec<(usize, usize, bool)>) -> bool {
        if self.link_marks == marks {
            return false;
        }
        self.link_marks = marks;
        true
    }

    /// 커서 아래 링크(강조색 · `None` = 없음): 바뀌었으면 `true`.
    pub fn set_link_hot(&mut self, hot: Option<(usize, usize)>) -> bool {
        if self.link_hot == hot {
            return false;
        }
        self.link_hot = hot;
        true
    }

    /// 링크 밑줄 스타일(정상, 미확인): 바뀌었으면 `true`.
    pub fn set_link_styles(&mut self, ok: LinkStyle, bad: LinkStyle) -> bool {
        if self.link_style == (ok, bad) {
            return false;
        }
        self.link_style = (ok, bad);
        true
    }

    /// 마지막 그리기에서 **보인 글자 구간**(멀티라인 · 첫 줄 시작 ~ 마지막 줄 끝 · 아직 안 그렸으면 `None`) — 호스트가 보이는
    /// 부분만 분석할 때(nexa-sql 객체 링크의 큰 파일 모드).
    #[must_use]
    pub fn visible_range(&self) -> Option<(usize, usize)> {
        let lay = self.line_lay.borrow();
        let first = lay.first()?;
        let last = lay.last()?;
        Some((
            first.row_start,
            last.start_idx + last.xs.len().saturating_sub(1),
        ))
    }

    /// 링크 밑줄 한 구간(글자 상자 아래 · 모양 = 실선/대시/점/물결/대시 물결 · 두께 `st.width`).
    #[allow(clippy::too_many_arguments)]
    fn draw_link_line(
        &self,
        ctx: &mut dyn DrawCtx,
        x0: i32,
        x1: i32,
        bottom: i32,
        st: LinkStyle,
        col: Color,
        clipv: &dyn Fn(Rect) -> Option<Rect>,
    ) {
        let wpx = self.s(st.width.clamp(1, 4));
        let mut fill = |r: Rect| {
            if let Some(rr) = clipv(r) {
                ctx.fill_rect(rr, col);
            }
        };
        let len = (x1 - x0).max(1);
        match st.line {
            LinkLine::Solid => fill(Rect::new(x0, bottom - wpx, len, wpx)),
            LinkLine::Dashed => {
                let (on, off) = (self.s(4).max(2), self.s(2).max(1));
                let mut x = x0;
                while x < x1 {
                    fill(Rect::new(x, bottom - wpx, (x1 - x).min(on), wpx));
                    x += on + off;
                }
            }
            LinkLine::Dotted => {
                let mut x = x0;
                while x < x1 {
                    fill(Rect::new(x, bottom - wpx, (x1 - x).min(wpx), wpx));
                    x += wpx * 2;
                }
            }
            LinkLine::Wavy | LinkLine::WavyDashed => {
                // 삼각파: 한 칸 = 1 px(배율) · 주기 4칸 · 진폭 2칸 · 대시 물결 = 두 주기 그리고 한 주기 비움.
                let unit = self.s(1).max(1);
                let period = unit * 4;
                let half = (period / 2).max(1);
                let amp = unit * 2;
                let dashed = st.line == LinkLine::WavyDashed;
                let mut x = x0;
                while x < x1 {
                    let ph = (x - x0) % period;
                    let dy = if ph < half { ph } else { period - ph };
                    let gap = dashed && ((x - x0) / period) % 3 == 2;
                    if !gap {
                        let y = bottom - wpx - amp + dy * amp / half;
                        fill(Rect::new(x, y, unit.min(x1 - x).max(1), wpx));
                    }
                    x += unit;
                }
            }
        }
    }

    /// 점 → 가장 가까운 글자 경계 인덱스(멀티라인 · 페인트가 남긴 줄 배치 · 본문 영역 밖이면 `None`).
    #[must_use]
    pub fn index_at_point(&self, p: Point) -> Option<usize> {
        if !self.multiline || !self.base.bounds.contains(p) {
            return None;
        }
        Some(self.ml_caret_at(p.x, p.y))
    }

    /// 찾기 범위(문자 인덱스 · `None` = 전체).
    pub fn set_find_scope(&mut self, scope: Option<(usize, usize)>) {
        self.find_scope = scope;
    }

    /// 되돌리기 깊이 상한(설정 `editor.undo_max` · T-90d).
    pub fn set_history_max(&mut self, n: usize) {
        self.edit.set_history_max(n);
    }

    /// 모든 구간 `[start, end)`(주 선택 포함 · 시작 오름차순 · 빈 캐럿 = `start == end`) — 239차(nexa-sql Insert Sequence · 10-27):
    /// 다중 캐럿 자리에 값을 넣는 호스트가 시작 구간을 읽고 [`Self::set_regions_pub`]으로 되돌린다.
    #[must_use]
    pub fn regions(&self) -> Vec<(usize, usize)> {
        self.edit.regions()
    }

    /// 구간 목록으로 선택을 통째로 바꾼다(찾기 "일치 전부 선택" Alt+Enter · 마지막이 주 선택).
    pub fn set_regions_pub(&mut self, regions: &[(usize, usize)]) {
        self.edit.set_regions(regions);
        self.last_click.1 = 0;
        self.ml_user_scrolled = false;
    }

    /// ★ Sublime식 편집 명령(줄 복제/삭제/합치기/이동 · 주석 토글 · 들여쓰기 ± · 줄 선택/나누기 · 캐럿 추가 · 대소문자).
    /// 들여쓰기 단위·주석 접두는 이 상자의 설정을 쓴다. 바뀌었으면 `true`(호스트가 다시 그린다).
    pub fn edit_command(&mut self, cmd: EditCommand) -> bool {
        let unit = if self.indent_spaces {
            " ".repeat(usize::from(self.tab_size.max(1)))
        } else {
            "\t".to_string()
        };
        let changed = self.edit.command(
            cmd,
            &unit,
            usize::from(self.tab_size.max(1)),
            self.line_comment.as_deref(),
        );
        if changed {
            self.changed = true;
            self.last_click.1 = 0;
            self.ml_user_scrolled = false;
        }
        changed
    }

    /// `n`번째 줄(1 기준)로 캐럿 이동(Goto line · 넘치면 마지막 줄) — 캐럿을 따라 스크롤한다.
    pub fn goto_line(&mut self, n: usize) {
        let i = self.edit.line_start_index(n);
        self.edit.set_caret(i, false);
        self.last_click.1 = 0;
        self.ml_user_scrolled = false;
    }

    /// 탭 정지점 방식인가.
    #[must_use]
    pub fn tab_stops(&self) -> bool {
        self.tab_stops
    }

    /// 열 `col`에서 탭 하나가 옮기는 칸 수(정지점 또는 절대).
    fn tab_cells(ts: usize, col: usize, stops: bool) -> usize {
        if stops {
            ts - col % ts
        } else {
            ts
        }
    }

    /// 연속 클릭 판정 — 직전 MouseDown이 [`DOUBLE_CLICK_MS`] 안이면 체인을 잇고, 지금 시각을 기록한다.
    fn click_chain_alive(&mut self) -> bool {
        let now = std::time::Instant::now();
        let alive = self
            .last_click_at
            .is_some_and(|t| now.duration_since(t).as_millis() <= u128::from(DOUBLE_CLICK_MS));
        self.last_click_at = Some(now);
        alive
    }

    /// 탭 문자를 **공백**으로 편다 — 정지점이면 다음 정지까지 · 절대면 탭 폭만큼(줄마다 열을 다시 센다 · 첫 줄은 `start_col`부터).
    fn expand_tabs(text: &str, tab_size: usize, start_col: usize, stops: bool) -> String {
        let ts = tab_size.max(1);
        let mut out = String::with_capacity(text.len());
        let mut col = start_col;
        for c in text.chars() {
            match c {
                '\t' => {
                    let n = Self::tab_cells(ts, col, stops);
                    out.push_str(&" ".repeat(n));
                    col += n;
                }
                '\n' => {
                    out.push(c);
                    col = 0;
                }
                _ => {
                    out.push(c);
                    col += 1;
                }
            }
        }
        out
    }

    /// 캐럿이 있는 줄의 열(0 기준 · 탭은 다음 정지까지).
    fn caret_column(&self) -> usize {
        // 본문을 다시 만들지 않는다(09-19 성능: 키 하나에 2 MB String + Vec<char> 두 번 만들던 것).
        let buf = self.edit.buf();
        let caret = self.edit.caret().min(buf.len());
        Self::col_of(
            &buf.slice_vec(buf.line_start_of(caret), caret),
            usize::from(self.tab_size.max(1)),
            self.tab_stops,
        )
    }

    /// 줄 앞부분 문자열의 열(탭은 정지점 또는 절대 폭).
    fn col_of(chars: &[char], ts: usize, stops: bool) -> usize {
        let mut col = 0usize;
        for &c in chars {
            col += if c == '\t' {
                Self::tab_cells(ts, col, stops)
            } else {
                1
            };
        }
        col
    }

    /// 줄머리 들여쓰기 변환(공백 ↔ 탭 · 본문 전체 · 되돌리기 히스토리는 새로 시작).
    pub fn convert_indent(&mut self, to_spaces: bool) {
        let ts = usize::from(self.tab_size.max(1));
        let mut out = String::new();
        for (i, line) in self.edit.text().split('\n').enumerate() {
            if i > 0 {
                out.push('\n');
            }
            let body_at = line
                .char_indices()
                .find(|(_, c)| *c != ' ' && *c != '\t')
                .map_or(line.len(), |(b, _)| b);
            let (lead, body) = line.split_at(body_at);
            let mut col = 0usize;
            for c in lead.chars() {
                col += if c == '\t' {
                    Self::tab_cells(ts, col, self.tab_stops)
                } else {
                    1
                };
            }
            if to_spaces {
                out.push_str(&" ".repeat(col));
            } else {
                out.push_str(&"\t".repeat(col / ts));
                out.push_str(&" ".repeat(col % ts));
            }
            out.push_str(body);
        }
        self.edit.set_text(&out);
        self.changed = true;
    }

    pub fn set_line_numbers(&mut self, on: bool) {
        self.line_numbers = on;
    }

    /// 포커스 링 표시 여부 — 끄면 포커스여도 헤일로를 그리지 않는다(캐럿·선택은 그대로).
    /// ★ 진행 표시(혜성) 상태 — `Running` = 둘레를 도는 선 · `Done` = 두 번 깜빡임 뒤 완료 테두리 · `Idle` = 없음.
    ///   스타일(사용·두께·색·시간)은 전역 [`crate::set_busy_style`]. 꺼져 있으면 상태만 기억한다.
    pub fn set_busy(&mut self, st: crate::controls::busy::BusyState) {
        self.busy.set_state(st);
    }

    #[must_use]
    pub fn busy_state(&self) -> crate::controls::busy::BusyState {
        self.busy.state()
    }

    /// 완료 테두리 원복(상자를 만졌다 — 글 변경·재포커스 · 호스트 규칙).
    pub fn busy_dismiss(&mut self) {
        self.busy.dismiss_done();
    }

    /// 진행 표시 링 자체(호스트가 자기 틀 둘레에 그릴 때 · `set_busy_host_painted(true)`와 함께).
    #[must_use]
    pub fn busy_ring(&self) -> &crate::controls::busy::BusyRing {
        &self.busy
    }

    /// 링을 호스트가 그린다(상자는 생략) — 상자를 틀 안에 품는 필터 틀 같은 경우.
    /// 지금 상자 배경에 얹는 hover 덧칠 알파(전경색 · `tokens::hover_alpha`) — 상자를 틀 안에 품는 호스트가 **틀 전체**에 같은
    /// 덧칠을 해 토글 자리와 상자 배경이 갈라져 보이지 않게(nexa-sql 10-13 "포커스로 회색이 되면 옵션 쪽은 흰색").
    #[must_use]
    pub fn hover_overlay_alpha(&self) -> f32 {
        if self.cell_pad.is_some() {
            0.0
        } else {
            crate::tokens::hover_alpha(false, self.hover.value())
        }
    }

    pub fn set_busy_host_painted(&mut self, on: bool) {
        self.busy_host_paint = on;
    }

    pub fn set_focus_ring(&mut self, on: bool) {
        self.focus_ring = on;
    }

    /// 첫 글자 앞 추가 여백(논리 px) — 텍스트 원점만 옮긴다(거터·히트 테스트는 같은 원점을 쓴다).
    /// 셀 편집 모드 켜기/끄기(물리 px 여백 · `None` = 보통 상자).
    /// 글자 시작 x의 상자 왼쪽 기준 여백(물리 px · 셀 편집 모드면 그 값 · 보통 상자 = 10 논리 px) — 호스트가 인라인 편집 상자를
    /// 목록 글자 자리에 맞출 때 그만큼 왼쪽으로 당긴다(nexa-dlg 이름 바꾸기 · 사용자 10-22).
    #[must_use]
    pub fn text_pad(&self) -> i32 {
        self.cell_pad.unwrap_or_else(|| self.s(10))
    }

    pub fn set_cell_pad(&mut self, px: Option<i32>) {
        self.cell_pad = px;
    }

    pub fn set_text_inset(&mut self, px: i32) {
        self.text_inset = px.clamp(0, 64);
    }

    /// 줄번호 오른쪽 표시 띠(4px) + 첫 글자 앞 여백(2px) 켬/끔 — 줄번호 거터가 있을 때만 그려진다.
    pub fn set_gutter_marks(&mut self, on: bool) {
        self.gutter_marks = on;
    }

    /// 표시 띠의 색 막대(논리 줄 0부터 · 색) — 전체 교체.
    /// 저장 기준선(줄 변경 표시의 원천) — `None` = 표시 안 함(제목 없는 탭 · 설정 off).
    pub fn set_baseline(&mut self, text: Option<&str>) {
        self.baseline = text.map(|t| t.lines().map(line_hash).collect());
        self.diff_marks.borrow_mut().clear();
        self.diff_dirty.set(self.baseline.is_some());
    }

    /// 기준선 대비 줄 변경 목록(테스트·호스트 조회용 · 페인트 전에는 비어 있을 수 있어 강제 계산).
    #[must_use]
    pub fn diff_marks(&self) -> Vec<(usize, DiffKind)> {
        if self.diff_dirty.get()
            || (self.baseline.is_some() && self.diff_rev.get() != self.edit.rev())
        {
            self.recompute_diff();
        }
        self.diff_marks.borrow().clone()
    }

    /// ★ 둘째 기준선 = 버전 관리 HEAD 본문(docs/46 2-3 · 10-30) — 저장본 기준선과 별개 · `None` = 표시 없음.
    pub fn set_git_baseline(&mut self, text: Option<&str>) {
        self.git_baseline = text.map(|t| t.lines().map(line_hash).collect());
        self.git_marks.borrow_mut().clear();
        self.git_dirty.set(self.git_baseline.is_some());
    }

    /// HEAD 기준선 대비 줄 변경(정렬 안 됨 · 호출자가 정렬) — 필요하면 계산(저장 diff와 같은 줄 해시 캐시를 쓴다).
    #[must_use]
    pub fn git_marks(&self) -> Vec<(usize, DiffKind)> {
        if self.git_dirty.get()
            || (self.git_baseline.is_some() && self.git_rev.get() != self.edit.rev())
        {
            self.git_dirty.set(false);
            self.git_rev.set(self.edit.rev());
            match self.git_baseline.as_ref() {
                None => self.git_marks.borrow_mut().clear(),
                Some(base) => {
                    let buf = self.edit.buf();
                    let mut c = self.diff_cur.borrow_mut();
                    c.sync(buf);
                    let n = c.logical_len(buf);
                    let hint = buf.line_of(self.edit.caret());
                    *self.git_marks.borrow_mut() = diff_seq_hint(base, &c.hashes[..n], Some(hint));
                }
            }
        }
        self.git_marks.borrow().clone()
    }

    /// ★ git 변경 줄을 미니맵에(docs/46 2-3): 켜면 둘째 기준선 대비 변경을 왼쪽 안쪽 열에 그린다(기준선 없으면 아무것도).
    pub fn set_minimap_git(&mut self, on: bool) {
        self.minimap_git = on;
    }

    /// ★ git 변경 줄을 거터 띠에(C-1): 켜면 둘째 기준선 대비 변경을 저장 diff 띠 오른쪽 둘째 띠에 그린다(기준선 없으면 빈 띠).
    pub fn set_git_gutter(&mut self, on: bool) {
        self.git_gutter = on;
    }

    /// git 변경 덩어리(둘째 기준선 대비 · 논리 줄 0부터 · `(첫 줄, 끝 줄 + 1)` 반열림 · 줄 순) — 연속한 추가/수정 줄은 한 덩어리 ·
    /// 위에서 삭제 표식은 그 줄 하나짜리 덩어리. 기준선이 없으면 빈 목록(호스트의 다음/이전 변경 이동용).
    #[must_use]
    pub fn git_hunks(&self) -> Vec<(usize, usize)> {
        let mut marks = self.git_marks();
        marks.sort_by_key(|(l, _)| *l);
        let mut out: Vec<(usize, usize)> = Vec::new();
        for (l, k) in marks {
            match out.last_mut() {
                Some((_, end)) if *end == l && k != DiffKind::DeletedAbove => *end = l + 1,
                _ => out.push((l, l + 1)),
            }
        }
        out
    }

    /// 기준선 vs 현재 줄 — 공통 앞/뒤를 잘라내고 가운데만 LCS(상한 안) · 넘치면 가운데 전부 `Modified`.
    /// ★ T-145: 현재 줄 해시는 변경 기록으로 **바뀐 줄만** 다시 만들고(본문 문자열 재생성 0) 해시 배열끼리 비교한다.
    fn recompute_diff(&self) {
        self.diff_dirty.set(false);
        self.diff_rev.set(self.edit.rev());
        let Some(base) = self.baseline.as_ref() else {
            self.diff_marks.borrow_mut().clear();
            return;
        };
        let buf = self.edit.buf();
        let mut c = self.diff_cur.borrow_mut();
        c.sync(buf);
        let n = c.logical_len(buf);
        // 힌트 = 캐럿 줄(마지막 편집 자리의 근사) — 빈 줄 묶음 안 삽입/삭제 표시가 편집한 줄에 붙게(사용자 09-23).
        let hint = buf.line_of(self.edit.caret());
        *self.diff_marks.borrow_mut() = diff_seq_hint(base, &c.hashes[..n], Some(hint));
    }

    /// 레인보우 괄호·자동 닫기 옵션(nexa-sql `rainbow.*`).
    pub fn set_bracket_opts(&mut self, opts: BracketOpts) {
        if self.bracket_opts.pairs != opts.pairs || self.bracket_opts.max_chars != opts.max_chars {
            self.pairs_dirty.set(true);
            self.pairs_journal.set((u64::MAX, 0));
        }
        self.bracket_opts = opts;
    }

    /// 우클릭 편집 메뉴가 펼쳐질 영역 — 창 바닥·오른쪽 가장자리 근처의 상자는 **창 전체 Rect**를 주어야
    /// 메뉴가 반대쪽(위)으로 뒤집힌다(61 §2-2 팝업 배치 규칙 · nexa-sql 10-13). `None` = 상자 아래 140px.
    pub fn set_menu_host(&mut self, host: Option<Rect>) {
        self.menu_host = host;
    }

    /// 우클릭 편집 메뉴에 덧붙일 항목(호스트 · 예: "괄호 이동 ▸" 서브메뉴 · 픽은 [`EditCtxAction::Custom`]).
    pub fn set_menu_extras(&mut self, items: Vec<super::ctxmenu::CtxItem>) {
        self.menu_extras = items;
    }

    /// 쌍 표(필요하면 재계산 · 상한 초과면 None).
    fn ensure_pairs(&self) {
        // 사건 경로 밖의 편집(명령·호스트 호출)도 본문 세대로 잡는다(줄 변경 표시와 같은 규칙 · 09-23).
        if !self.pairs_dirty.get() && self.pairs_rev.get() == self.edit.rev() {
            return;
        }
        // 옵션·강조기가 바뀌면 `pairs_journal`이 비워져 전체 스캔(표의 조건 서명으로도 걸러진다) · 편집만이면 변경 기록으로 증분.
        self.pairs_dirty.set(false);
        self.pairs_rev.set(self.edit.rev());
        let buf = self.edit.buf();
        let (epoch0, seq0) = self.pairs_journal.get();
        let mut one: Option<crate::edit::LineChange> = None;
        // ★ T-91(11-03): 변경 기록으로 **바뀐 줄 구간 `[lo, hi)`**(새 줄 번호 · 보수적)를 만든다 — 기록 하나 = `first`부터 `removed`줄이
        //   `inserted`줄로(그 뒤 줄은 번호만 밀림). 구간 앞은 옛 표 그대로, 구간 뒤는 옛 표와 **상태가 같아지는 첫 체크포인트에서
        //   멈춘다**(`PairTable::rebuild_lines` · 종전 = 끝까지 재스캔 → 2 MB 앞쪽 타이핑 50 ms/글자 · journal 11-03 §9).
        let region = (epoch0 == buf.epoch())
            .then(|| buf.changes_since(seq0))
            .flatten()
            .map(|list| {
                let (mut lo, mut hi, mut any) = (usize::MAX, 0usize, false);
                for c in list {
                    // 한 줄 안의 편집 한 건이면 글자 단위 수렴을 먼저 해 본다(둘째 건이 오면 버린다 · T-555 사).
                    one = (!any && c.removed == 1 && c.inserted == 1).then_some(c);
                    any = true;
                    lo = lo.min(c.first);
                    if hi > c.first + c.removed {
                        hi = (hi as isize + c.inserted as isize - c.removed as isize).max(0)
                            as usize;
                    } else if hi > c.first {
                        hi = c.first + c.inserted;
                    }
                    hi = hi.max(c.first + c.inserted);
                }
                (any, lo, hi)
            });
        self.pairs_journal.set((buf.epoch(), buf.change_seq()));
        if let Some((false, _, _)) = region {
            // 기록은 이어지는데 본문 변경이 없다(세대만 바뀜) — 표 그대로.
            if self.pair_table.borrow().is_some() {
                return;
            }
        }
        let table = if self.edit.len() > self.bracket_opts.max_chars {
            None
        } else {
            // 본문 전체 문자열을 만들지 않는다 — 줄은 버퍼 슬라이스로 수렴 지점까지만 읽는다(T-91).
            let hl = self.highlighter.as_deref();
            let n = buf.line_count();
            let len = buf.len();
            let line_at = |l: usize| buf.slice(buf.line_start(l), buf.line_end(l));
            let prev = self.pair_table.borrow();
            match (&*prev, region) {
                (Some(old), Some((true, lo, hi))) => {
                    let hi = hi.min(n);
                    // ★ 긴 한 줄(T-555 사): 줄 전체가 아니라 편집 자리 앞 줄 안 체크포인트부터 수렴 지점까지만 다시 읽는다.
                    let by_chars = one.and_then(|c| {
                        old.rebuild_chars(
                            line_at,
                            n,
                            len,
                            hl,
                            self.bracket_opts.pairs,
                            c.first,
                            buf.line_start(c.first.min(n.saturating_sub(1))),
                            (c.at, c.del, c.ins),
                        )
                    });
                    by_chars.or_else(|| {
                        Some(old.rebuild_lines(
                            line_at,
                            n,
                            len,
                            hl,
                            self.bracket_opts.pairs,
                            super::pairs::Region {
                                lo,
                                hi,
                                end_char: buf.line_start(hi),
                            },
                        ))
                    })
                }
                _ => Some(super::pairs::PairTable::build_lines(
                    (0..n).map(line_at),
                    hl,
                    self.bracket_opts.pairs,
                )),
            }
        };
        *self.pair_table.borrow_mut() = table;
    }

    /// 쌍 표 복제(테스트·호스트 조회).
    #[must_use]
    pub fn pair_table(&self) -> Option<super::pairs::PairTable> {
        self.ensure_pairs();
        self.pair_table.borrow().clone()
    }

    /// 캐럿의 "문맥 쌍": 캐럿 옆 괄호의 쌍 → 없으면 감싸는 쌍. `(index, 캐럿이 괄호 옆인가)`.
    fn bracket_context(&self) -> Option<(usize, bool)> {
        self.ensure_pairs();
        let t = self.pair_table.borrow();
        let t = t.as_ref()?;
        let caret = self.edit.caret();
        if let Some(i) = t.pair_at(caret) {
            return Some((i, true));
        }
        t.enclosing(caret).map(|i| (i, false))
    }

    fn goto_pair_open(&mut self, i: usize, shift: bool) -> bool {
        let open = {
            let t = self.pair_table.borrow();
            match t.as_ref().and_then(|t| t.get(i)) {
                Some(p) => p.open,
                None => return false,
            }
        };
        self.edit.set_caret(open, shift);
        self.ml_user_scrolled = false;
        true
    }

    /// 형제로 이동(`next` · Sublime 확장 명령 · docs/51 §4).
    pub fn goto_bracket_sibling(&mut self, next: bool, shift: bool) -> bool {
        let Some((i, _)) = self.bracket_context() else {
            return false;
        };
        let target = self
            .pair_table
            .borrow()
            .as_ref()
            .and_then(|t| t.sibling(i, next));
        match target {
            Some(j) => self.goto_pair_open(j, shift),
            None => false,
        }
    }

    /// 상위로: 캐럿이 쌍 안이면 그 쌍의 열림 · 괄호 옆이면 부모의 열림.
    pub fn goto_bracket_parent(&mut self, shift: bool) -> bool {
        let Some((i, at_bracket)) = self.bracket_context() else {
            return false;
        };
        let target = if at_bracket {
            self.pair_table.borrow().as_ref().and_then(|t| t.parent(i))
        } else {
            Some(i)
        };
        match target {
            Some(j) => self.goto_pair_open(j, shift),
            None => false,
        }
    }

    /// 하위로: 문맥 쌍의 첫 자식 열림.
    pub fn goto_bracket_child(&mut self, shift: bool) -> bool {
        let Some((i, _)) = self.bracket_context() else {
            return false;
        };
        let target = self
            .pair_table
            .borrow()
            .as_ref()
            .and_then(|t| t.first_child(i));
        match target {
            Some(j) => self.goto_pair_open(j, shift),
            None => false,
        }
    }

    /// 자동 닫기·감싸기·건너뛰기(docs/51 §8-3 · Sublime `auto_match_enabled`). 처리했으면 true(호출측은 일반 삽입 생략).
    fn auto_close(&mut self, c: char) -> bool {
        if !self.multiline || !self.bracket_opts.auto_close || self.edit.has_multi() {
            return false;
        }
        use super::pairs::PairKind;
        let opts = self.bracket_opts.pairs;
        let is_quote = matches!(c, '"' | '\'' | '`');
        if is_quote && !PairKind::from_open(c).is_some_and(|k| opts.has(k)) {
            return false;
        }
        // ★ 키 하나마다 도는 경로 — 본문을 복사하지 않는다(종전 = 전체를 String으로 모았다가 다시 Vec<char>로 · 4만 줄에서 키당 15 ms).
        let buf = self.edit.buf();
        let caret = self.edit.caret().min(buf.len());
        let next = buf.get(caret);
        let prev = caret.checked_sub(1).and_then(|i| buf.get(i));
        // 닫힘 건너뛰기: 다음 글자가 지금 친 닫힘/인용부호와 같으면 캐럿만 넘긴다.
        let is_closer = PairKind::from_close(c).is_some_and(|k| opts.has(k));
        if (is_closer || is_quote) && next == Some(c) && self.edit.selection().is_none() {
            self.edit.set_caret(caret + 1, false);
            return true;
        }
        let Some(k) = PairKind::from_open(c) else {
            return false;
        };
        if !opts.has(k) {
            return false;
        }
        let close = k.close_char();
        // 선택 감싸기.
        if let Some((a, b)) = self.edit.selection() {
            let inner: String = self.edit.buf().slice_string(a, b);
            self.edit.set_selection(a, b);
            self.edit.insert_str(&format!("{c}{inner}{close}"));
            self.edit.set_selection(a + 1, b + 1);
            return true;
        }
        // 인용부호: 앞이 영숫자면(예 `don't`) 자동 닫기 안 함.
        if is_quote && prev.is_some_and(|p| p.is_alphanumeric() || p == '_') {
            return false;
        }
        // 괄호/인용부호: 다음 글자가 없거나 공백·닫힘일 때만 쌍으로.
        let ok_next = match next {
            None => true,
            Some(n) => {
                n.is_whitespace() || PairKind::from_close(n).is_some() || (is_quote && n == c)
            }
        };
        if !ok_next {
            return false;
        }
        self.edit.insert(c);
        self.edit.insert(close);
        self.edit.set_caret(caret + 1, false);
        true
    }

    /// Backspace: 빈 쌍 `()`/`""` 사이면 둘 다 지운다.
    fn backspace_pair(&mut self) -> bool {
        if !self.multiline
            || !self.bracket_opts.auto_close
            || self.edit.has_multi()
            || self.edit.selection().is_some()
        {
            return false;
        }
        use super::pairs::PairKind;
        let buf = self.edit.buf();
        let caret = self.edit.caret().min(buf.len());
        let (Some(p), Some(n)) = (
            caret.checked_sub(1).and_then(|i| buf.get(i)),
            buf.get(caret),
        ) else {
            return false;
        };
        let Some(k) = PairKind::from_open(p) else {
            return false;
        };
        if k.close_char() != n {
            return false;
        }
        self.edit.set_selection(caret - 1, caret + 1);
        self.edit.insert_str("");
        true
    }

    pub fn set_line_marks(&mut self, marks: Vec<(usize, Color)>) {
        self.line_marks = marks;
    }

    /// 거터 라벨(줄 → 한두 글자) — 줄번호 왼쪽 accent 상자(북마크 니모닉).
    /// 진단: 거터에 걸린 (색 띠 수, 라벨 수, 북마크 영역 켬).
    #[must_use]
    pub fn gutter_stat(&self) -> (usize, usize, bool) {
        (
            self.line_marks.len(),
            self.gutter_labels.len(),
            self.gutter_marks,
        )
    }

    pub fn set_gutter_labels(&mut self, labels: Vec<(usize, String)>) {
        self.gutter_labels = labels;
    }

    /// 미니맵 표식(논리 줄 0 기준 → 색) — 행 전체 옅게 + 오른쪽 가장자리 점(오류 줄과 같은 자리 · 오류가 우선).
    pub fn set_minimap_marks(&mut self, marks: Vec<(usize, Color)>) {
        self.minimap_marks = marks;
    }

    /// ★ T-110 3-4: 섹션 헤더(논리 줄 0 기준 → 짧은 라벨) — 띠의 그 줄 자리에 작은 글자 + 옅은 배경(호스트가 주석 구분선을 훑어 준다).
    pub fn set_minimap_sections(&mut self, sections: Vec<(usize, String)>) {
        self.minimap_sections = sections;
    }

    /// 줄 끝 인라인 라벨(논리 줄 0 기준 → 글) — 그 논리 줄의 마지막 행 뒤에 흐리게 그린다(캐럿·선택에 영향 없음).
    pub fn set_inline_labels(&mut self, labels: Vec<(usize, String)>) {
        self.inline_labels = labels;
    }

    /// 줄번호 거터 폭(마지막 페인트 실측 · 0 = 없음).
    #[must_use]
    pub fn gutter_width(&self) -> i32 {
        self.gutter_px.get()
    }

    /// 점이 **거터**(북마크 영역 + 줄번호 · 본문 왼쪽) 안인가 — 마지막 그리기의 거터 폭 기준(멀티라인만).
    #[must_use]
    pub fn in_gutter(&self, p: Point) -> bool {
        let b = self.base.bounds;
        self.multiline && b.contains(p) && p.x < b.x + self.s(10) + self.gutter_px.get()
    }

    /// ★ 점이 **git 변경 띠**(C-1 hunk 팝업 · nexa-sql 11-10) 위인가 → 그 논리 줄. 띠 = 줄번호 오른쪽 둘째 띠(`mark_extra` 10px
    ///   중 뒤 4px · 그리기 `gx2`와 같은 계산) · git 거터가 꺼져 있거나 기준선이 없거나 마지막 줄 아래면 None(그 클릭은 편집기 몫).
    #[must_use]
    pub fn git_band_line_at(&self, p: Point) -> Option<usize> {
        let b = self.base.bounds;
        if !(self.multiline && self.git_gutter && self.gutter_marks && self.git_baseline.is_some())
            || !b.contains(p)
            || self.below_text(p)
        {
            return None;
        }
        let mark_extra = self.s(10);
        let mx = b.x + self.s(10) + self.gutter_px.get() - self.s(4) - mark_extra + self.s(1);
        let gx2 = mx + self.s(4);
        if p.x < gx2 - self.s(1) || p.x >= gx2 + self.s(5) {
            return None;
        }
        self.line_at_point(p)
    }

    /// 본문 변경 세대(`EditState::rev` · 같은 값 = 같은 본문 · 호스트 캐시 열쇠).
    #[must_use]
    pub fn rev(&self) -> u64 {
        self.edit.rev()
    }

    /// 캐럿의 화면 위치(**캐럿 아래 줄 기준선** = 팝업을 붙일 자리 · 마지막 그리기의 줄 배치 기준 · 보이지 않으면 None) —
    /// 자동 완성 팝업(nexa-sql `intel` · docs/76)이 캐럿 아래에 뜨게.
    #[must_use]
    pub fn caret_point(&self) -> Option<Point> {
        self.point_at(self.edit.caret())
    }

    /// 글자 인덱스 `idx`의 화면 위치(규칙은 [`Self::caret_point`]와 같다) — 완성 팝업을 **접두가 시작한 글자**에 붙여
    /// 타이핑 중에도 자리가 고정되게(nexa-sql 09-23 "처음 자리 유지 · 필요할 때만 최소 이동").
    #[must_use]
    pub fn point_at(&self, idx: usize) -> Option<Point> {
        if !self.multiline {
            return None;
        }
        // ★ 배치가 본문 세대와 다르면(글자를 친 뒤 아직 안 그림) None — 옛 배치의 다음 행 시작이 캐럿과 같아 **다음 줄**에 붙던
        //   결함(nexa-sql 09-24 "자동으로 뜬 위치 ≠ 수동 위치"). 호스트는 None이면 그린 뒤로 미룬다.
        if self.lay_rev.get() != self.edit.rev() {
            return None;
        }
        let caret = idx;
        let lay = self.line_lay.borrow();
        // `xs`는 글자 경계(len = 글자수 + 1)라 행 끝(idx == start + 글자수)도 안에 든다.
        let l = lay
            .iter()
            .find(|l| caret >= l.start_idx && caret < l.start_idx + l.xs.len())?;
        Some(Point {
            x: l.xs[caret - l.start_idx],
            y: l.top + self.line_h(),
        })
    }

    /// 점이 **마지막 그린 줄 아래의 빈 영역**인가(멀티라인 · bounds 안이지만 어느 줄에도 닿지 않음).
    /// 거터 우클릭 메뉴가 그 영역에서는 줄 단위 항목(토글·니모닉)을 내지 않게(nexa-sql · 사용자 09-23).
    #[must_use]
    pub fn below_text(&self, p: Point) -> bool {
        if !self.multiline || !self.base.bounds.contains(p) {
            return false;
        }
        let lay = self.line_lay.borrow();
        lay.last().is_none_or(|l| p.y >= l.top + self.line_h())
    }

    /// 점 아래의 **논리 줄**(0 기준 · 캐럿 히트와 같은 규칙 · 본문 밖이면 None) — 거터 우클릭 메뉴(nexa-sql 북마크)용.
    #[must_use]
    pub fn line_at_point(&self, p: Point) -> Option<usize> {
        if !self.multiline || !self.base.bounds.contains(p) {
            return None;
        }
        let idx = self.ml_caret_at(p.x, p.y);
        Some(self.edit.buf().line_of(idx))
    }

    /// 멀티라인 오버레이 스크롤바가 지금 보이는가 — 호스트가 페이드 타이머(≈30ms)를 돌릴지 정하는 근거(09-14).
    #[must_use]
    pub fn scrollbars_visible(&self) -> bool {
        self.multiline && self.ml_bars.is_visible()
    }

    /// 허용 문자 필터 지정(08-22) — 타이핑·붙여넣기 공통. None = 전부 허용(기본).
    pub fn set_char_filter(&mut self, f: Option<fn(char) -> bool>) {
        self.char_filter = f;
    }

    /// 최대 문자 수 지정(08-22) — 0 = 무제한(기본). 타이핑·붙여넣기 공통 상한.
    pub fn set_max_chars(&mut self, n: usize) {
        self.max_chars = n;
    }

    /// 이 문자를 받는가(필터 판정 — 한 곳).
    fn accepts(&self, c: char) -> bool {
        self.char_filter.is_none_or(|f| f(c))
    }

    /// 남은 자리 수(상한 없음 = usize::MAX).
    fn room(&self) -> usize {
        if self.max_chars == 0 {
            usize::MAX
        } else {
            self.max_chars.saturating_sub(self.edit.len())
        }
    }

    /// 멀티라인(소개글) 모드로 만든다(체이닝 · 08-17) — Enter = 개행. 보이는 줄
    /// 수는 상자 높이가 정한다(호스트가 relayout에서 높이를 준다).
    #[must_use]
    pub fn with_multiline(mut self) -> Self {
        self.multiline = true;
        self
    }

    /// ★ 마스킹 토글(단일행) — 비밀 값을 ●로 가린다(09-03).
    pub fn set_masked(&mut self, on: bool) {
        self.masked = on;
    }

    /// 현재 마스킹 상태.
    #[must_use]
    pub fn masked(&self) -> bool {
        self.masked
    }

    /// ★ 줄 간격 방식(220차 · nexa-sql `editor.line_height_mode`/`editor.line_height`) + 글꼴 크기(논리 px · 배수 계산용 · 호스트가 글꼴을
    /// 바꿀 때마다 다시 준다). 상자별 속성 — 편집기 탭은 설정 · 조건 바 등은 `Auto` 그대로.
    pub fn set_line_spacing(&mut self, spacing: LineSpacing, font_px: f32) {
        self.line_spacing = spacing;
        self.font_px = font_px.max(0.0);
        *self.minimap_cache.borrow_mut() = None;
    }

    /// 멀티라인 위 여백(논리 px · 기본 8). 보이는 줄 수 = `(높이 − 위 여백 − 4) / 줄 높이`.
    pub fn set_ml_pad_y(&mut self, px: i32) {
        self.ml_pad_y = px.clamp(0, 32);
    }

    /// ★ 줄 바꿈 토글(멀티라인 전용) — 켜면 가로 스크롤 대신 폭에 맞춰 접는다.
    pub fn set_wrap(&mut self, on: bool) {
        self.wrap = on;
        self.mhscroll.set(0);
    }

    /// 전체 선택 뒤 화면 유지(참) / 끝으로 스크롤(거짓 · 기본).
    pub fn set_select_all_keep_view(&mut self, on: bool) {
        self.select_all_keep_view = on;
    }

    /// 전체 선택 한 길(⌘/Ctrl+A · 우클릭 메뉴): 선택은 전부 · 캐럿은 끝 · 화면은 옵션대로.
    fn select_all_cmd(&mut self) {
        self.edit.key(EditKey::SelectAll, false);
        if self.select_all_keep_view {
            self.ml_user_scrolled = true;
        }
    }

    /// 현재 줄 바꿈 상태.
    #[must_use]
    pub fn wrap(&self) -> bool {
        self.wrap
    }

    /// 논리 줄 분해 — `(첫 글자 char 인덱스, 줄 문자열)`. `'\n'`은 줄에 안 담고
    /// 다음 줄의 start를 그 뒤로 민다. 빈 텍스트도 한 줄(빈 줄)로 본다.
    /// 논리 줄 = (첫 글자 char 인덱스, 슬라이스) — **줄마다 String을 만들지 않는다**(09-19 성능: 2 MB 본문에서 페인트마다
    /// 2만 줄 할당이 두 번 있었다 · 지금은 슬라이스 하나씩).
    /// 본문 문자열 + 논리 줄 표(세대별 캐시) — 조합 중·접기(wrap) 없는 단일행은 `None`(종전 경로).
    fn ml_text_snapshot(&self) -> Option<Rc<String>> {
        if !self.edit.preedit().is_empty() {
            return None;
        }
        let rev = self.edit.rev();
        let mut slot = self.ml_text_cache.borrow_mut();
        if let Some(c) = slot.as_ref().filter(|c| c.rev == rev) {
            return Some(c.text.clone());
        }
        let text = Rc::new(self.edit.text());
        *slot = Some(MlTextCache {
            rev,
            text: text.clone(),
        });
        Some(text)
    }

    /// 표시 행 해시(세대·접기 열쇠별 1회) — 조합 중에는 캐시하지 않는다(행 내용이 세대와 무관하게 바뀐다).
    fn row_hashes(&self, lines: &[(usize, &str)], wrap_key: (bool, i32)) -> Rc<Vec<u64>> {
        let rev = self.edit.rev();
        let composing = !self.edit.preedit().is_empty();
        let mut slot = self.row_hash_cache.borrow_mut();
        if !composing && slot.0 == rev && slot.1 == wrap_key && slot.2.len() == lines.len() {
            return slot.2.clone();
        }
        // 이어지는 조각(같은 논리 줄)인지도 섞는다 — 글은 같아도 줄 경계가 달라지면 구문 상태가 달라진다.
        let v = Rc::new(
            lines
                .iter()
                .enumerate()
                .map(|(i, (_, l))| {
                    let cont = i > 0 && Self::wrap_cont(lines[i - 1].1, l);
                    row_hash(l) ^ if cont { 0x9E37_79B9_7F4A_7C15 } else { 0 }
                })
                .collect::<Vec<u64>>(),
        );
        if !composing {
            *slot = (rev, wrap_key, v.clone());
        }
        v
    }

    /// 접기 모드: 행 `cur`가 바로 앞 행 `prev`에서 **이어지는 조각**(같은 논리 줄)인가 — 조각은 같은 본문 문자열의 이웃한
    /// 슬라이스라 주소로 가린다(논리 줄이 바뀌면 사이에 줄바꿈 글자가 끼어 이어지지 않는다 · 빈 줄은 따로 만든 빈 글).
    fn wrap_cont(prev: &str, cur: &str) -> bool {
        !cur.is_empty() && !prev.is_empty() && prev.as_bytes().as_ptr_range().end == cur.as_ptr()
    }

    /// 접기 모드: 행 `i`가 속한 논리 줄의 (첫 행, 끝 행).
    fn wrap_line_rows(rows: &[(usize, &str)], i: usize) -> (usize, usize) {
        let mut f = i;
        while f > 0 && Self::wrap_cont(rows[f - 1].1, rows[f].1) {
            f -= 1;
        }
        let mut e = i;
        while e + 1 < rows.len() && Self::wrap_cont(rows[e].1, rows[e + 1].1) {
            e += 1;
        }
        (f, e)
    }

    /// 접기 모드: 행 `f..=e`(한 논리 줄의 조각들)를 이은 글 — 조각이 하나면 빌린다.
    fn wrap_line_text<'a>(
        rows: &[(usize, &'a str)],
        f: usize,
        e: usize,
    ) -> std::borrow::Cow<'a, str> {
        if f == e {
            std::borrow::Cow::Borrowed(rows[f].1)
        } else {
            std::borrow::Cow::Owned(rows[f..=e].iter().map(|r| r.1).collect())
        }
    }

    /// 표시 행 `top`과 `mm_start`가 속한 **논리 줄을 시작할 때**의 구문 상태(캐시 · 필요한 행까지만 계산 · 편집 뒤에는
    /// 바뀐 행부터). ★ 조각 단위가 아니라 논리 줄 단위(nexa-sql 사용자 11-14 "줄바꿈으로 넘어간 주석이 일반 글자색"): 종전에는
    /// 조각마다 따로 토큰화해 줄 주석·문자열·낱말이 조각 경계에서 끊겼다(이어지는 것은 블록 주석 상태뿐) → 한 논리 줄의 조각은
    /// 모두 같은 시작 상태를 갖고, 그리는 쪽이 논리 줄 전체를 토큰화해 자기 조각 몫만 쓴다.
    fn hl_states_at(
        &self,
        h: &Rc<dyn crate::highlight::Highlighter>,
        lines: &[(usize, &str)],
        row_hashes: &Rc<Vec<u64>>,
        top: usize,
        mm_start: usize,
        avail: i32,
    ) -> (u32, u32) {
        let mut c = self.hl_state_cache.borrow_mut();
        let rev = self.edit.rev();
        let hl_id = Rc::as_ptr(h).cast::<()>() as usize;
        let wrap_key = (self.wrap, if self.wrap { avail } else { 0 });
        // 조합 중에는 행 내용이 세대와 무관하게 바뀐다 → 세대 열쇠로는 못 믿으니 해시를 다시 잰다.
        let composing = !self.edit.preedit().is_empty();
        if c.rev != rev
            || c.hl_id != hl_id
            || c.wrap_key != wrap_key
            || composing
            || c.states.is_empty()
        {
            let same_kind = c.hl_id == hl_id && c.wrap_key == wrap_key && !c.states.is_empty();
            let hashes: &[u64] = row_hashes;
            let keep = if same_kind {
                let same = c
                    .hashes
                    .iter()
                    .zip(hashes)
                    .take_while(|(a, b)| a == b)
                    .count();
                // 앞의 `same`개 행이 (글·줄 경계 모두) 같다 = 그 행들의 "논리 줄 시작 상태"(`states[..same]`)가 유효.
                // `states[same]`은 버린다 — 바뀐 행이 앞 줄에 이어 붙었거나 떨어졌으면 그 값의 뜻이 달라진다.
                same.min(c.states.len())
            } else {
                0
            };
            c.states.truncate(keep);
            if c.states.is_empty() {
                c.states.push(0);
            }
            c.hashes = hashes.to_vec();
            c.rev = rev;
            c.hl_id = hl_id;
            c.wrap_key = wrap_key;
        }
        let need = top.max(mm_start.min(top)).min(lines.len());
        if c.states.len() <= need {
            let mut spans: Vec<(usize, crate::highlight::TokenKind)> = Vec::new();
            while c.states.len() <= need {
                // 마지막으로 아는 행 `k`의 논리 줄을 통째로 토큰화한다: 남은 조각은 같은 시작 상태 · 다음 줄 첫 행은 끝 상태.
                let k = c.states.len() - 1;
                let state0 = c.states[k];
                let (f, e) = Self::wrap_line_rows(lines, k);
                for _ in k..e {
                    c.states.push(state0);
                }
                let mut state = state0;
                spans.clear();
                h.line_spans(&Self::wrap_line_text(lines, f, e), &mut state, &mut spans);
                c.states.push(state);
                c.scanned += 1;
            }
        }
        let at = |row: usize| {
            c.states
                .get(row.min(c.states.len() - 1))
                .copied()
                .unwrap_or(0)
        };
        let at_top = at(top);
        // 종전 규칙 그대로: 미니맵 시작 행이 화면 첫 행 이후면 화면 첫 행의 상태를 준다.
        let at_mm = if mm_start < top { at(mm_start) } else { at_top };
        (at_top, at_mm)
    }

    /// **줄별 폭의 최댓값**(가로 스크롤 범위 · 접지 않는 모드) — 변경 기록으로 바뀐 줄만 다시 잰다.
    /// 접기 캐시를 버퍼의 지금 상태에 맞춘다 — 변경 기록이 말한 줄만 비우고(`None`), 기록이 끊겼거나 열쇠(폭·글꼴)·줄 수가
    /// 달라졌으면 전부 비운다.
    fn wrap_cache_sync(&self, key: (i32, i32), lines: usize) {
        let buf = self.edit.buf();
        let mut c = self.wrap_cache.borrow_mut();
        let changes = (c.epoch == buf.epoch() && c.key == key)
            .then(|| buf.changes_since(c.seq))
            .flatten();
        match changes {
            Some(list) => {
                for ch in list {
                    let end = (ch.first + ch.removed).min(c.breaks.len());
                    let first = ch.first.min(end);
                    c.breaks
                        .splice(first..end, std::iter::repeat_n(None, ch.inserted));
                }
            }
            None => c.breaks.clear(),
        }
        if c.breaks.len() != lines {
            c.breaks.clear();
            c.breaks.resize(lines, None);
        }
        c.epoch = buf.epoch();
        c.seq = buf.change_seq();
        c.key = key;
    }

    /// 논리 줄 하나를 폭 `avail`에 맞춰 접는다 → 행이 끝나는 글자 자리들(마지막 = 줄 길이 · 공백 경계 선호 — 종전 규칙 그대로).
    fn wrap_breaks(ctx: &mut dyn DrawCtx, line: &str, avail: i32) -> Vec<u32> {
        let chars: Vec<char> = line.chars().collect();
        let n = chars.len();
        // 긴 줄은 띠 표(정수 좌표 · 캐럿 · 그리기와 같은 값)로 잰다 — 줄 전체를 한 번에 재면(f32 누계) x 가 2^24 px 을 넘는
        // 자리부터 글자 경계가 어긋나 접는 자리가 그려진 글자와 맞지 않는다(T-588).
        let wpx = if line.len() >= LONG_LINE {
            let tab = LongTab::build(ctx, line);
            tab.span(ctx, line, 0, tab.n).0
        } else {
            let mut w = Vec::new();
            ctx.text_prefix_widths(line, &mut w);
            w
        };
        let mut out = Vec::new();
        let mut row_start = 0usize;
        while row_start < n {
            let base = wpx[row_start];
            let mut end = row_start + 1;
            while end < n && wpx[end + 1] - base <= avail {
                end += 1;
            }
            let mut brk = end;
            if end < n {
                if let Some(sp) = chars[row_start..end].iter().rposition(|c| *c == ' ') {
                    if sp > 0 {
                        brk = row_start + sp + 1;
                    }
                }
            }
            out.push(brk as u32);
            row_start = brk;
        }
        out
    }

    /// 줄의 접두 폭(글자 경계 x · 길이 = 글자 수 + 1). 긴 줄은 캐시에서 — 열쇠가 같으면 다시 재지 않는다. `cache` = false면
    /// (조합 중인 줄 등) 늘 새로 잰다.
    fn prefix_widths(
        &self,
        ctx: &mut dyn DrawCtx,
        line: &str,
        start: usize,
        font_key: i32,
        cache: bool,
    ) -> Rc<Vec<i32>> {
        if line.len() < LONG_LINE {
            let mut w = Vec::new();
            ctx.text_prefix_widths(line, &mut w);
            return Rc::new(w);
        }
        // 긴 줄의 줄 전체 좌표(조합 중 · 구간 그리기를 끈 시험) = 띠 표와 같은 값으로(구간 그리기와 좌표가 갈리지 않게).
        let tab = self.long_tab(ctx, line, start, font_key, cache);
        Rc::new(tab.span(ctx, line, 0, tab.n).0)
    }

    /// 긴 줄([`LONG_LINE`] 이상)의 띠 표 — 캐시에서(열쇠가 같으면 다시 재지 않는다). `cache` = false면(조합 중인 줄 등) 늘 새로.
    fn long_tab(
        &self,
        ctx: &mut dyn DrawCtx,
        line: &str,
        start: usize,
        font_key: i32,
        cache: bool,
    ) -> Rc<LongTab> {
        if !cache {
            return Rc::new(LongTab::build(ctx, line));
        }
        let b = line.as_bytes();
        let mut fp = 0xcbf2_9ce4_8422_2325u64;
        for &x in b[..64].iter().chain(&b[b.len() - 64..]) {
            fp = (fp ^ u64::from(x)).wrapping_mul(0x0100_0000_01b3);
        }
        let key: LongKey = (self.edit.rev(), start, line.len(), font_key, fp);
        if let Some((_, w)) = self.long_w.borrow().iter().find(|(k, _)| *k == key) {
            return w.clone();
        }
        let w = Rc::new(LongTab::build(ctx, line));
        let mut c = self.long_w.borrow_mut();
        // 지난 편집 판의 것은 다시 쓰이지 않는다(열쇠에 편집 판이 든다) → 버린다.
        let rev = key.0;
        c.retain(|(k, _)| k.0 == rev);
        if c.len() >= 8 {
            c.remove(0);
        }
        c.push((key, w.clone()));
        w
    }

    fn line_widths_max(&self, ctx: &mut dyn DrawCtx, font_key: i32) -> i32 {
        const PROBE_N: i32 = 400;
        const MONO_FAST_MIN: usize = 2000;
        let buf = self.edit.buf();
        let n = buf.line_count();
        let mut c = self.row_width_cache.borrow_mut();
        // 다시 잴 범위(줄) — 통째로면 전부, 아니면 변경 기록이 말한 줄들의 울타리.
        let mut dirty: Option<(usize, usize)> = None;
        let mut max_stale = false;
        let changes = (c.epoch == buf.epoch() && c.key == font_key)
            .then(|| buf.changes_since(c.seq))
            .flatten();
        match changes {
            Some(list) => {
                for ch in list {
                    let end = (ch.first + ch.removed).min(c.widths.len());
                    let first = ch.first.min(end);
                    max_stale |= c.widths[first..end].iter().any(|w| *w >= c.max);
                    c.widths
                        .splice(first..end, std::iter::repeat_n(-1, ch.inserted));
                    let delta = ch.inserted as isize - (end - first) as isize;
                    dirty = Some(match dirty {
                        None => (first, first + ch.inserted),
                        Some((lo, hi)) => {
                            let hi = if hi >= end {
                                (hi as isize + delta) as usize
                            } else {
                                hi
                            };
                            (lo.min(first), hi.max(first + ch.inserted))
                        }
                    });
                }
            }
            None => {
                c.widths = vec![-1; n];
                c.max = 0;
                dirty = Some((0, n));
            }
        }
        if c.widths.len() != n {
            // 기록과 어긋났다(있어서는 안 되지만) — 전부 다시.
            c.widths = vec![-1; n];
            c.max = 0;
            dirty = Some((0, n));
            max_stale = false;
        }
        c.epoch = buf.epoch();
        c.seq = buf.change_seq();
        c.key = font_key;
        if let Some((lo, hi)) = dirty {
            let (lo, hi) = (lo.min(n), hi.min(n));
            // ★ 고정폭 지름길(nexa-sql 09-20 · 큰 파일 열기): 70만 줄 첫 페인트 3.8초의 거의 전부가 이 폭 측정이었다.
            //   글꼴이 **고정폭**이면(서로 다른 글자로 만든 400자 탐침 둘의 폭이 같다) 인쇄 가능한 ASCII만 있는 줄의 폭은
            //   `글자 수 × 전진폭`이다 — 전진폭은 소수(예: 6.5px)라 탐침 폭 ÷ 400으로 구한다. 이 폭은 가로 스크롤 범위(최대 줄 폭)
            //   에만 쓰이므로 올림 자리의 ±1px 차이는 보이지 않는다. 한글 음절(가–힣)도 같은 식으로(폴백 글꼴의 음절 폭은 하나 ·
            //   탐침으로 확인). 탭·제어 문자·그 밖의 글자가 섞인 줄과 몇 줄 안 되는 편집분은 폰트 엔진으로 잰다.
            let adv = if hi - lo >= MONO_FAST_MIN {
                let a = ctx.text_width(&"0".repeat(PROBE_N as usize));
                let b = ctx.text_width(&"iW.mM_ ;1(".repeat(PROBE_N as usize / 10));
                (a > 0 && a == b).then_some(a as f32 / PROBE_N as f32)
            } else {
                None
            };
            let han = adv.and_then(|_| {
                let a = ctx.text_width(&"가".repeat(PROBE_N as usize));
                let b = ctx.text_width(&"한뷁힣낢글".repeat(PROBE_N as usize / 5));
                (a > 0 && a == b).then_some(a as f32 / PROBE_N as f32)
            });
            let mut checked = (false, false);
            let mut new_max = 0;
            for li in lo..hi {
                if c.widths[li] >= 0 {
                    continue;
                }
                let row = buf.line_text(li);
                // (ASCII 글자 수, 한글 음절 수) — 그 밖의 글자가 하나라도 있으면 None(실측).
                let counts = adv.and_then(|_| {
                    if row.is_ascii() {
                        return row
                            .bytes()
                            .all(|b| (0x20..0x7f).contains(&b))
                            .then_some((row.len(), 0usize));
                    }
                    han?;
                    let (mut na, mut nh) = (0usize, 0usize);
                    for ch in row.chars() {
                        match ch {
                            ' '..='~' => na += 1,
                            '가'..='힣' => nh += 1,
                            _ => return None,
                        }
                    }
                    Some((na, nh))
                });
                let w = if let (Some(a), Some((na, nh))) = (adv, counts) {
                    let w = (na as f32 * a + nh as f32 * han.unwrap_or(0.0)).ceil() as i32;
                    let seen = if nh > 0 {
                        &mut checked.1
                    } else {
                        &mut checked.0
                    };
                    if !*seen {
                        // 디버그 빌드: 지름길로 잰 첫 줄을 실제 측정과 맞춰 본다(글꼴 가정이 깨지면 테스트가 잡는다).
                        debug_assert!(
                            (w - ctx.text_width(&row)).abs() <= 2,
                            "mono fast path drifted"
                        );
                        *seen = true;
                    }
                    w
                } else if row.len() >= LONG_LINE && !nexa_gfx::text::text_shaping() {
                    // 긴 줄의 폭 = 접두 폭 표의 마지막 값 — 그리기가 곧 같은 표를 쓰므로(열쇠가 같다) 줄 전체를 두 번 재지 않는다
                    //   (종전엔 여기서 `text_width`로 한 번 · 그리기에서 접두 폭으로 또 한 번 = 32 MB 한 줄이면 측정이 두 배 ·
                    //   nexa-sql T-555). 값은 `text_width`와 같다(접두 폭의 불변식 · 셰이핑을 켠 경우만 다를 수 있어 종전 길).
                    self.long_tab(ctx, &row, buf.line_start(li), font_key, true)
                        .total()
                } else {
                    ctx.text_width(&row)
                };
                c.widths[li] = w;
                c.measured += 1;
                new_max = new_max.max(w);
            }
            c.max = if max_stale {
                c.widths.iter().copied().max().unwrap_or(0)
            } else {
                c.max.max(new_max)
            };
        }
        c.max
    }

    /// 줄 `top`과 `mm_start`를 시작할 때의 구문 상태(접지 않는 모드) — 변경 기록의 첫 줄 뒤만 버리고 필요한 줄까지만 잇는다.
    fn hl_states_lines(
        &self,
        h: &Rc<dyn crate::highlight::Highlighter>,
        rows: &Rows<'_>,
        top: usize,
        mm_start: usize,
    ) -> (u32, u32) {
        let buf = self.edit.buf();
        let mut c = self.line_hl_cache.borrow_mut();
        let hl_id = Rc::as_ptr(h).cast::<()>() as usize;
        let changes = (c.epoch == buf.epoch() && c.hl_id == hl_id && !c.states.is_empty())
            .then(|| buf.changes_since(c.seq))
            .flatten()
            .map(|it| it.collect::<Vec<_>>());
        c.sync_long(h.as_ref(), buf, changes.as_deref());
        match changes {
            // 바뀐 첫 줄을 **시작할 때의** 상태까지는 그대로다.
            Some(list) => {
                for ch in list {
                    c.states.truncate(ch.first + 1);
                }
            }
            None => c.states.clear(),
        }
        // 조합 중 글자가 낀 줄(지금 또는 직전 프레임) 뒤는 믿지 않는다.
        let composing = rows.over.as_ref().map(|o| o.0);
        for l in [c.composed, composing].into_iter().flatten() {
            c.states.truncate(l + 1);
        }
        c.composed = composing;
        if c.states.is_empty() {
            c.states.push(0);
        }
        c.epoch = buf.epoch();
        c.seq = buf.change_seq();
        c.hl_id = hl_id;
        let need = top.max(mm_start.min(top)).min(rows.len());
        if c.states.len() <= need {
            let mut spans: Vec<(usize, crate::highlight::TokenKind)> = Vec::new();
            let mut state = c.states.last().copied().unwrap_or(0);
            for li in c.states.len() - 1..need {
                // 상태만 필요하다 = 낱말 분류 없는 구조 스캔(결과 상태는 `line_spans`와 같다 · 긴 줄에서 3~4배 싸다 · T-555).
                //   긴 줄은 끝 상태 항목에서(그 줄 안의 편집 한 건은 조각만 다시 훑는다 · T-555 아).
                let live = rows.live_at(li);
                c.line_end(
                    h.as_ref(),
                    buf,
                    li,
                    &rows.get(li).1,
                    live,
                    &mut state,
                    &mut spans,
                );
                c.states.push(state);
                c.scanned += 1;
            }
        }
        let at = |row: usize| {
            c.states
                .get(row.min(c.states.len() - 1))
                .copied()
                .unwrap_or(0)
        };
        let at_top = at(top);
        // 종전 규칙 그대로: 미니맵 시작 행이 화면 첫 행 이후면 화면 첫 행의 상태를 준다.
        let at_mm = if mm_start < top { at(mm_start) } else { at_top };
        (at_top, at_mm)
    }

    /// 줄 `li`를 **끝냈을 때의** 구문 상태(접지 않는 모드 · `start` = 그 줄을 시작할 때의 상태) — 긴 줄([`LONG_LINE`])을 토큰화하지
    /// 않고 지나갈 때 다음 줄로 넘길 상태(T-555 미니맵 · T-588 ⓒ). 줄 상태 캐시([`Self::hl_states_lines`]가 이 프레임에 맞춰 둔 것)를
    /// 그 줄까지 이어 `states[li + 1]`을 쓴다 — 캐시의 시작 상태가 `start`와 다르면(미니맵의 종전 시작 규칙 등) 그 줄만 직접 훑는다.
    /// 어느 쪽이든 값 = `start`에서 그 줄을 구조 스캔한 결과. 그 줄(이상)을 편집하면 다음 호출이 줄 전체를 한 번 다시 훑는다.
    fn hl_line_end(
        &self,
        h: &Rc<dyn crate::highlight::Highlighter>,
        rows: &Rows<'_>,
        li: usize,
        start: u32,
    ) -> u32 {
        let buf = self.edit.buf();
        let mut c = self.line_hl_cache.borrow_mut();
        let mut spans: Vec<(usize, crate::highlight::TokenKind)> = Vec::new();
        let fresh = c.hl_id == Rc::as_ptr(h).cast::<()>() as usize
            && c.epoch == buf.epoch()
            && c.seq == buf.change_seq()
            && c.composed == rows.over.as_ref().map(|o| o.0)
            && !c.states.is_empty();
        if fresh && rows.wrapped.is_none() && li < rows.len() {
            let mut state = c.states.last().copied().unwrap_or(0);
            for l in c.states.len() - 1..=li {
                let live = rows.live_at(l);
                c.line_end(
                    h.as_ref(),
                    buf,
                    l,
                    &rows.get(l).1,
                    live,
                    &mut state,
                    &mut spans,
                );
                c.states.push(state);
                c.scanned += 1;
            }
            if c.states.get(li) == Some(&start) {
                if let Some(&end) = c.states.get(li + 1) {
                    return end;
                }
            }
            // 캐시의 시작 상태와 다르다(미니맵의 종전 시작 규칙 등) — 그 줄만 `start`에서(긴 줄 항목은 시작 상태별로 든다).
            let mut state = start;
            let live = rows.live_at(li);
            c.line_end(
                h.as_ref(),
                buf,
                li,
                &rows.get(li).1,
                live,
                &mut state,
                &mut spans,
            );
            return state;
        }
        let mut state = start;
        h.structure_spans(&rows.get(li).1, &mut state, &mut spans);
        state
    }

    /// 줄 `li`를 **시작할 때의** 구문 상태(접지 않는 모드) — 줄 상태 캐시를 그 줄까지 이어서. 캐시가 이 프레임 것이 아니면
    /// (강조기 · 버퍼 판 · 조합 줄이 다름) `None`. 미니맵 열쇠가 "편집이 아래 행의 색을 바꿨는가"를 보는 데 쓴다(T-588 ⓔ).
    fn hl_line_start_cached(
        &self,
        h: &Rc<dyn crate::highlight::Highlighter>,
        rows: &Rows<'_>,
        li: usize,
    ) -> Option<u32> {
        let buf = self.edit.buf();
        let mut c = self.line_hl_cache.borrow_mut();
        let fresh = c.hl_id == Rc::as_ptr(h).cast::<()>() as usize
            && c.epoch == buf.epoch()
            && c.seq == buf.change_seq()
            && c.composed == rows.over.as_ref().map(|o| o.0)
            && !c.states.is_empty();
        if !(fresh && rows.wrapped.is_none() && li <= rows.len()) {
            return None;
        }
        let mut spans: Vec<(usize, crate::highlight::TokenKind)> = Vec::new();
        let mut state = c.states.last().copied().unwrap_or(0);
        for l in c.states.len() - 1..li {
            let live = rows.live_at(l);
            c.line_end(
                h.as_ref(),
                buf,
                l,
                &rows.get(l).1,
                live,
                &mut state,
                &mut spans,
            );
            c.states.push(state);
            c.scanned += 1;
        }
        c.states.get(li).copied()
    }

    fn logical_lines(text: &str) -> Vec<(usize, &str)> {
        let mut out = Vec::with_capacity(text.len() / 32 + 1);
        let mut line_start = 0usize; // 이 줄 첫 글자의 char 인덱스
        let mut byte_start = 0usize;
        let mut pos = 0usize; // 지금까지 훑은 char 수
        for (bi, ch) in text.char_indices() {
            pos += 1;
            if ch == '\n' {
                out.push((line_start, &text[byte_start..bi]));
                line_start = pos; // 다음 줄 시작 = '\n' 바로 뒤
                byte_start = bi + 1;
            }
        }
        out.push((line_start, &text[byte_start..])); // 마지막 줄(개행으로 안 끝난 부분)
        out
    }

    /// 캐럿(char 인덱스)의 그린 x — 페인트가 남긴 줄 배치에서(없으면 None).
    fn caret_x_of(&self, idx: usize) -> Option<i32> {
        let lay = self.line_lay.borrow();
        let line = lay.iter().rev().find(|l| l.start_idx <= idx)?;
        line.xs.get(idx - line.start_idx).copied()
    }

    /// 줄(첫 글자 인덱스 `start`)에서 목표 x에 가장 가까운 글자 경계 인덱스 — 배치가 없으면 None.
    fn idx_at_x_in_line(&self, start: usize, x: i32) -> Option<usize> {
        let lay = self.line_lay.borrow();
        let line = lay.iter().find(|l| l.row_start == start)?;
        // 긴 줄은 보이는 구간만 좌표가 있다 → 구간 안에서 가장 가까운 경계(구간의 첫 글자가 줄에서 몇 번째인지 더한다).
        let start = line.start_idx;
        let mut best = 0usize;
        let mut best_d = i32::MAX;
        for (i, cx) in line.xs.iter().enumerate() {
            let d = (x - cx).abs();
            if d < best_d {
                best_d = d;
                best = i;
            }
        }
        Some(start + best)
    }

    /// 멀티라인 세로 이동(위/아래) — **목표 x**(시각 열)를 향해: 처음 ↑/↓에서 지금 캐럿의 x를 목표로 잡고, 이후 연속 이동에서는
    /// 그 목표를 유지한다(Sublime · VS Code). 짧은 줄은 줄 끝(빈 줄은 1열), 다시 긴 줄이면 목표 열로. 탭·한글(2칸)도 그린 x라
    /// 정확하다. 배치가 없으면(아직 안 그렸음) 글자 열로 대신한다.
    fn ml_move_vert(&mut self, down: bool, shift: bool) {
        // 본문을 다시 만들지 않는다(09-19 성능: 키 하나에 2 MB String + Vec<char> 두 번 만들던 것).
        let (n_chars, line, n_lines) = {
            let buf = self.edit.buf();
            let caret = self.edit.caret().min(buf.len());
            (buf.len(), buf.line_of(caret), buf.line_count())
        };
        let caret = self.edit.caret().min(n_chars);
        let line_start = self.edit.buf().line_start(line);
        let col = caret - line_start;
        // 목표 = 연속 이동이면 유지 · 아니면 지금 캐럿(x 우선 · 배치가 없으면 글자 열).
        let goal = self.goal_x.or_else(|| self.caret_x_of(caret));
        let goal_col = self.goal_col.unwrap_or(col);
        let place = |this: &mut Self, start: usize, end: usize| {
            let idx = goal
                .and_then(|gx| this.idx_at_x_in_line(start, gx))
                .map_or((start + goal_col).min(end), |i| i.min(end));
            this.edit.set_caret(idx, shift);
        };
        if down {
            // 마지막 줄 — 아래가 없으면 **줄 끝**으로(Sublime·VS Code·mac 관례 · nexa-sql 사용자 09-19).
            if line + 1 >= n_lines {
                self.edit.set_caret(n_chars, shift);
                return;
            }
            let (next_start, next_end) = {
                let buf = self.edit.buf();
                (buf.line_start(line + 1), buf.line_end(line + 1))
            };
            place(self, next_start, next_end);
        } else {
            if line_start == 0 {
                // 첫 줄 — 위가 없으면 **줄 맨 앞**으로(관례 · 09-19).
                self.edit.set_caret(0, shift);
                self.goal_x = None;
                self.goal_col = None;
                return;
            }
            let prev_end = line_start - 1; // '\n' 위치
            let prev_start = self.edit.buf().line_start(line - 1);
            place(self, prev_start, prev_end);
        }
        // 이번 이동의 목표를 남긴다(다음 ↑/↓가 이어 쓴다).
        self.goal_x = goal;
        self.goal_col = Some(goal_col);
    }

    /// 멀티라인 줄 처음/끝 인덱스(Home/End).
    fn ml_line_edge(&self, end: bool) -> usize {
        // 본문을 다시 만들지 않는다(09-19 성능: 키 하나에 2 MB String + Vec<char> 두 번 만들던 것).
        let buf = self.edit.buf();
        let caret = self.edit.caret().min(buf.len());
        if end {
            buf.line_end_of(caret)
        } else {
            buf.line_start_of(caret)
        }
    }

    /// 스마트 Home(Sublime `bol`)의 목적지 — 캐럿이 있는 줄의 첫 글자(들여쓰기 뒤) · 이미 거기면(또는 줄이 공백뿐이고 열 0이면) 열 0.
    /// 캐럿마다 부른다(218차 `move_carets`).
    fn smart_home(buf: &TextBuf, caret: usize) -> usize {
        let n_chars = buf.len();
        let hard = buf.line_start_of(caret.min(n_chars));
        let soft = hard
            + buf
                .iter_from(hard)
                .take_while(|c| *c == ' ' || *c == '\t')
                .count();
        if caret == soft || soft >= n_chars && caret == hard {
            hard
        } else {
            soft
        }
    }

    /// 멀티라인 클릭 → 캐럿 인덱스(페인트가 남긴 줄 배치에서 가장 가까운 경계).
    fn ml_caret_at(&self, x: i32, y: i32) -> usize {
        let lay = self.line_lay.borrow();
        if lay.is_empty() {
            return 0;
        }
        // y로 줄 선택(위/아래 밖은 처음/끝 줄로 클램프).
        let li = lay
            .iter()
            .position(|l| y < l.top + self.line_h())
            .unwrap_or(lay.len() - 1);
        let line = &lay[li];
        let mut best = 0usize;
        let mut best_d = i32::MAX;
        for (i, cx) in line.xs.iter().enumerate() {
            let d = (x - cx).abs();
            if d < best_d {
                best_d = d;
                best = i;
            }
        }
        line.start_idx + best
    }

    /// 멀티라인 한 줄 높이(물리 px · 배율 반영) — 컨테이너가 "N줄 높이" 최소 크기를 셈할 때(nexa-sql 객체 상세 스플리터 09-26).
    /// 마지막 그리기의 실측([`line_h_for`] · 방식 = [`LineSpacing`]) · 아직 안 그렸으면 `MIN_LINE_H`×배율(220차 · 종전 20).
    #[must_use]
    pub fn line_h(&self) -> i32 {
        self.ml_lh.get().max(self.s(MIN_LINE_H))
    }

    /// 메뉴에서 고른 클립보드 행동(1회성) — 호스트가 ⌘C/X/V와 같은 경로로 잇는다.
    pub fn take_edit_ctx(&mut self) -> Option<EditCtxAction> {
        self.edit_ctx.take()
    }

    /// 클립보드에 텍스트가 있는가(호스트가 우클릭 시점에 1회 주입 — 붙여넣기 활성 근거).
    pub fn set_clipboard_has_text(&mut self, yes: bool) {
        self.clip_has_text = yes;
    }

    /// IME 조합 중 문자열 갱신(빈 문자열 = 소거). 포커스 없는 박스는 무시한다 —
    /// 호스트가 창 단위로 보내므로 초점 필드만 받아야 이중 표시가 없다.
    pub fn set_preedit(&mut self, text: &str, inv: &mut Invalidations) {
        if !self.base.focused && !text.is_empty() {
            return; // 포커스 가드는 위젯 몫(H-25 선택 삭제·저장은 EditState 공용)
        }
        if self.edit.is_read_only() && !text.is_empty() {
            return; // 읽기 전용 = OS IME 조합 문자열도 표시하지 않는다(09-26).
        }
        // 뒤늦은 확정 버리기: 빈 조합 글 = 확정 직전(무장) · 새 조합 글 = IME가 조합을 잇는다(버릴 것 없음).
        if text.is_empty() {
            if let Some(late) = &mut self.ime_late {
                late.2 = true;
            }
        } else {
            self.ime_late = None;
        }
        let changed = self.edit.preedit() != text;
        // H-25(조합 시작 = 선택 삭제)는 EditState::set_preedit이 공용으로 처리하고,
        // 버퍼를 바꿨으면 true를 준다 — dirty 플래그 갱신 근거(M3-1e ①).
        if self.edit.set_preedit(text) {
            self.changed = true;
        }
        if changed {
            inv.push(self.base.bounds);
        }
    }

    /// ×(지우기) 버튼 사용(체이닝) — 값이 있을 때만 표시, 클릭 = 즉시 초기화.
    /// 포커스가 없을 때도 고정 빔을 그릴지(깜빡임은 포커스 + 호스트 위상 `caret_on`일 때만).
    pub fn set_idle_caret(&mut self, on: bool) {
        self.idle_caret = on;
    }

    #[must_use]
    pub fn with_clearable(mut self) -> Self {
        self.clearable = true;
        self
    }

    /// 클릭 x → 캐럿 인덱스(페인트가 남긴 실측 폭을 쓴다 — 가장 가까운 경계).
    fn caret_at_x(&self, x: i32) -> usize {
        let xs = self.caret_xs.borrow();
        if xs.is_empty() {
            return 0;
        }
        let mut best = 0usize;
        let mut best_d = i32::MAX;
        for (i, cx) in xs.iter().enumerate() {
            let d = (x - cx).abs();
            if d < best_d {
                best_d = d;
                best = i;
            }
        }
        best
    }

    /// 단어 경계로 선택(더블클릭) — ★ **Sublime 규칙**(사용자 11-10 "공백·특수 문자도 선택"): 글자 부류 = 단어(영숫자 · 정책에
    /// 따라 `_`) · 공백 · 특수 문자 셋이고, 클릭 지점 글자와 **같은 부류의 연속 묶음**을 고른다(공백 묶음 · `...` 같은 기호 묶음도
    /// 선택 · 줄 바꿈은 넘지 않는다). 줄 끝 뒤(다음 글자가 `\n`/EOF)를 더블클릭하면 바로 앞 글자 기준 → 꼬리 공백 묶음 · 꼬리 공백이
    /// 없으면 마지막 단어 · 빈 줄이면 아무것도 안 고른다. 종전 = 단어 글자 위에서만 선택(공백·기호·줄 끝 뒤 = 빈 선택).
    fn select_word_at(&mut self, idx: usize) {
        if let Some((a, b)) = self.word_run_at(idx) {
            self.edit.set_selection(a, b);
        }
    }

    /// `select_word_at`·단어 단위 드래그가 같이 쓰는 묶음 범위 — `None` = 고를 것이 없다(빈 본문 · 빈 줄).
    fn word_run_at(&self, idx: usize) -> Option<(usize, usize)> {
        let buf = self.edit.buf();
        let us = word_underscore();
        let class = move |c: char| word_class(c, us);
        let mut i = idx.min(buf.len());
        if !matches!(buf.get(i), Some(c) if c != '\n') {
            // 줄 끝(또는 EOF) → 앞 글자 기준 · 앞도 줄 바꿈(빈 줄)이면 없음.
            match i.checked_sub(1).and_then(|j| buf.get(j)) {
                Some(c) if c != '\n' => i -= 1,
                _ => return None,
            }
        }
        let k = class(buf.get(i)?);
        let a = i - buf.iter_rev_from(i).take_while(|c| class(*c) == k).count();
        let b = i + buf.iter_from(i).take_while(|c| class(*c) == k).count();
        Some((a, b))
    }

    /// ★ 더블/트리플 클릭 뒤 드래그(Sublime/VS Code · nexa-sql 사용자 11-10 "더블 클릭 후 드래그"): 캐럿이 간 자리의 단어/줄 묶음과
    ///   처음 고른 묶음을 **합쳐** 선택한다 — 앞으로 끌면 앵커 = 처음 묶음의 시작 · 뒤로 끌면 앵커 = 처음 묶음의 끝(캐럿은 늘 끄는 쪽).
    ///   종전 = 더블클릭 뒤 드래그는 아무 일도 없었다(`dragging`이 서지 않음).
    fn apply_drag_unit(&mut self) {
        let Some((unit, a0, b0)) = self.drag_unit else {
            return;
        };
        let c = self.edit.caret();
        let (ra, rb) = match unit {
            DragUnit::Word => self.word_run_at(c).unwrap_or((c, c)),
            DragUnit::Line => {
                let buf = self.edit.buf();
                let l = buf.line_of(c.min(buf.len()));
                (buf.line_start(l), buf.line_end(l))
            }
        };
        if c < a0 {
            self.edit.set_selection(b0, ra.min(a0));
        } else {
            self.edit.set_selection(a0, rb.max(b0));
        }
    }

    /// 연속 클릭 동작 실행(정책 · 단일행 상자는 줄 = 전체).
    fn apply_click_action(&mut self, act: ClickAction, idx: usize, shift: bool) {
        self.drag_unit = None;
        match act {
            ClickAction::Word => {
                if let Some((a, b)) = self.word_run_at(idx) {
                    self.edit.set_selection(a, b);
                    // 누른 채 끌면 단어 단위로 넓힌다(Sublime/VS Code · 11-10).
                    self.dragging = true;
                    self.drag_unit = Some((DragUnit::Word, a, b));
                }
            }
            ClickAction::Line if self.multiline => {
                // 줄 선택 — 버퍼의 줄 표로(종전 = 본문 전체를 문자열 + 글자 배열로 떴다 · 큰 파일에서 수백 MB).
                let (start, end) = {
                    let buf = self.edit.buf();
                    let line = buf.line_of(idx.min(buf.len()));
                    (buf.line_start(line), buf.line_end(line))
                };
                self.edit.set_caret(start, false);
                self.edit.set_caret(end, true);
                // 누른 채 끌면 줄 단위로 넓힌다(Sublime/VS Code · 11-10).
                self.dragging = true;
                self.drag_unit = Some((DragUnit::Line, start, end));
            }
            ClickAction::Line | ClickAction::All => self.edit.key(EditKey::SelectAll, false),
            ClickAction::None => {
                self.edit.set_caret(idx, shift);
                self.dragging = true;
            }
        }
    }

    /// 열(블록) 선택 모드 — Sublime의 Alt+Shift 드래그. 호스트가 수식키 상태를 밀어 준다.
    pub fn set_column_mode(&mut self, on: bool) {
        self.column_mode = on;
    }

    /// 다중 선택/캐럿을 하나로 접는다(Esc) — 접었으면 `true`.
    pub fn clear_multi(&mut self) -> bool {
        self.edit.clear_multi()
    }

    /// 다중 선택 중인가(상태줄 표시).
    #[must_use]
    pub fn has_multi(&self) -> bool {
        self.edit.has_multi()
    }

    /// 선택 구간 수(주 선택 포함).
    #[must_use]
    pub fn selection_count(&self) -> usize {
        self.edit.regions().len()
    }

    /// ★ Sublime `find_under_expand`(Ctrl+D) — 선택이 없으면 캐럿 밑 **단어**를 선택하고,
    /// 이미 선택이 있으면 같은 문자열의 **다음 출현**을 추가 선택한다(끝까지 가면 처음으로 되돌아온다).
    /// 더 찾을 것이 없으면 `false`.
    /// 캐럿 옆 괄호의 짝 위치(문자 인덱스 · `()[]{}` · 문자열/주석 무시 안 함 — 1차). 캐럿 바로 앞/뒤 순서로 본다.
    fn bracket_pair_at(chars: &TextBuf, caret: usize) -> Option<(usize, usize)> {
        let pair = |c: char| -> Option<(char, bool)> {
            Some(match c {
                '(' => (')', true),
                '[' => (']', true),
                '{' => ('}', true),
                ')' => ('(', false),
                ']' => ('[', false),
                '}' => ('{', false),
                _ => return None,
            })
        };
        let cands = [caret.checked_sub(1), (caret < chars.len()).then_some(caret)];
        for i in cands.into_iter().flatten() {
            let c = chars.at(i);
            let Some((other, forward)) = pair(c) else {
                continue;
            };
            let mut depth = 0i32;
            if forward {
                for (j, ch) in (i..).zip(chars.iter_from(i)) {
                    if ch == c {
                        depth += 1;
                    } else if ch == other {
                        depth -= 1;
                        if depth == 0 {
                            return Some((i, j));
                        }
                    }
                }
            } else {
                for (j, ch) in (0..=i).rev().zip(chars.iter_rev_from(i + 1)) {
                    if ch == c {
                        depth += 1;
                    } else if ch == other {
                        depth -= 1;
                        if depth == 0 {
                            return Some((j, i));
                        }
                    }
                }
            }
        }
        None
    }

    /// 캐럿을 감싸는 가장 안쪽 괄호 쌍 `(open, close)` — 없으면 None.
    fn enclosing_brackets(chars: &TextBuf, a: usize, b: usize) -> Option<(usize, usize)> {
        let closer = |c: char| match c {
            '(' => Some(')'),
            '[' => Some(']'),
            '{' => Some('}'),
            _ => None,
        };
        // 왼쪽으로 열림을 찾되 닫힘을 만나면 건너뛴다(중첩).
        let mut stack: Vec<char> = Vec::new();
        for (i, c) in (0..a.min(chars.len())).rev().zip(chars.iter_rev_from(a)) {
            if matches!(c, ')' | ']' | '}') {
                stack.push(c);
            } else if let Some(cl) = closer(c) {
                if stack.last() == Some(&cl) {
                    stack.pop();
                } else if stack.is_empty() {
                    // 짝 닫힘을 오른쪽에서 찾는다.
                    let mut depth = 0i32;
                    for (j, ch) in (i..).zip(chars.iter_from(i)) {
                        if ch == c {
                            depth += 1;
                        } else if ch == cl {
                            depth -= 1;
                            if depth == 0 {
                                return (j >= b).then_some((i, j));
                            }
                        }
                    }
                    return None;
                }
            }
        }
        None
    }

    /// Ctrl+M(Sublime `move_to: brackets`): 캐럿 옆 괄호의 짝으로 이동 · 괄호 옆이 아니면 감싸는 쌍의 닫힘으로. 움직였으면 true.
    pub fn goto_bracket(&mut self, shift: bool) -> bool {
        let chars = self.edit.buf();
        let caret = self.edit.caret().min(chars.len());
        let target = if let Some((o, c)) = Self::bracket_pair_at(chars, caret) {
            if caret == o || caret == o + 1 {
                c + 1
            } else {
                o
            }
        } else if let Some((_, c)) = Self::enclosing_brackets(chars, caret, caret) {
            c
        } else {
            return false;
        };
        self.edit.set_caret(target, shift);
        self.ml_user_scrolled = false;
        true
    }

    /// Ctrl+Shift+M(Sublime `expand_selection: brackets`): 감싸는 괄호 **안**을 선택 · 이미 그 안이 전부 선택돼 있으면 괄호까지 포함.
    pub fn expand_to_brackets(&mut self) -> bool {
        let chars = self.edit.buf();
        let (a, b) = self
            .edit
            .selection()
            .unwrap_or((self.edit.caret(), self.edit.caret()));
        let (a, b) = (a.min(chars.len()), b.min(chars.len()));
        let Some((o, c)) = Self::enclosing_brackets(chars, a, b) else {
            return false;
        };
        let (from, to) = if a == o + 1 && b == c {
            (o, c + 1) // 안쪽이 이미 선택됨 → 괄호 포함
        } else {
            (o + 1, c)
        };
        self.edit.set_selection(from, to);
        self.ml_user_scrolled = false;
        true
    }

    pub fn select_next_occurrence(&mut self) -> bool {
        if self.edit.is_empty() {
            return false;
        }
        let Some((a, b)) = self.edit.selection() else {
            let i = self.edit.caret().min(self.edit.len());
            self.select_word_at(i);
            return self.edit.selection().is_some();
        };
        let needle: String = self.edit.buf().slice_string(a, b);
        if needle.is_empty() {
            return false;
        }
        let m = b - a;
        let taken = self.edit.regions();
        let reversed = self.edit.selection_reversed();
        // 주 선택 끝 다음부터 앞으로 훑고, 끝까지 가면 처음으로 되돌아온다(Sublime). 본문을 글자 배열로 뜨지 않는다.
        let found = {
            let buf = self.edit.buf();
            let next_free = |from: usize, until: usize| -> Option<usize> {
                let mut at = from;
                while let Some(i) = buf.find(at, &needle) {
                    if i >= until {
                        return None;
                    }
                    if !taken.contains(&(i, i + m)) {
                        return Some(i);
                    }
                    at = i + 1;
                }
                None
            };
            next_free(b, usize::MAX).or_else(|| next_free(0, b))
        };
        let Some(i) = found else {
            return false;
        };
        // 추가 구간의 캐럿 방향 = 주 선택과 같게(뒤→앞 드래그였으면 새 구간도 캐럿이 앞 · nexa-sql 사용자 09-17).
        if reversed {
            self.edit.add_selection(i + m, i)
        } else {
            self.edit.add_selection(i, i + m)
        }
    }

    /// ★ Sublime `find_under_expand_skip`(Ctrl+K,Ctrl+D · nexa-sql 사용자 09-22) — 주 선택(마지막에 더한 구간)을 **버리고**
    /// 같은 문자열의 다음 출현을 대신 선택한다(건너뛰기). 선택이 없으면 Ctrl+D와 같다(캐럿 밑 단어). 더 찾을 것이 없으면
    /// `false`(지금 선택은 그대로).
    pub fn skip_next_occurrence(&mut self) -> bool {
        let Some((a, b)) = self.edit.selection() else {
            return self.select_next_occurrence();
        };
        if !self.select_next_occurrence() {
            return false;
        }
        // 종전 주 선택은 `add_selection`이 추가 목록 끝에 내려 놓았다 → 그것을 뺀다.
        self.edit.remove_region(a, b);
        true
    }

    /// ★ 선택 되돌리기(Sublime `soft_undo` · Ctrl+U/⌘U · nexa-sql 사용자 09-22) — 편집이면 내용도 되돌린다.
    pub fn soft_undo(&mut self) -> bool {
        let rev0 = self.edit.rev();
        if !self.edit.soft_undo() {
            return false;
        }
        if self.edit.rev() != rev0 {
            self.changed = true;
        }
        self.ml_user_scrolled = false;
        true
    }

    /// 선택 다시 실행(Sublime `soft_redo` · Ctrl+Shift+U/⌘⇧U).
    pub fn soft_redo(&mut self) -> bool {
        let rev0 = self.edit.rev();
        if !self.edit.soft_redo() {
            return false;
        }
        if self.edit.rev() != rev0 {
            self.changed = true;
        }
        self.ml_user_scrolled = false;
        true
    }

    /// 다중 선택 구간 수 상한(0 = 없음 · docs/72).
    pub fn set_max_regions(&mut self, n: usize) {
        self.edit.set_max_regions(n);
    }

    /// 상한에 걸렸는가(1회성).
    pub fn take_regions_capped(&mut self) -> bool {
        self.edit.take_regions_capped()
    }

    /// 선택 구간의 바이트 수(복사/잘라내기 확인의 재료 — 문자열을 만들지 않는다).
    #[must_use]
    pub fn selected_bytes(&self) -> usize {
        self.edit.selected_bytes()
    }

    /// 열 선택 드래그 중인가(테스트·호스트 판정).
    #[must_use]
    pub fn column_dragging(&self) -> bool {
        self.col_anchor.is_some()
    }

    /// 두 점(위젯 좌표) 사이의 **열 블록** 선택 — 줄마다 같은 x 구간을 구간 하나로 만든다.
    /// 가로 폭이 0이면 줄마다 캐럿만 남는다(Sublime의 다중 커서).
    fn column_regions(&self, ax: i32, ay: i32, bx: i32, by: i32) -> Vec<(usize, usize)> {
        let lay = self.line_lay.borrow();
        if lay.is_empty() {
            return Vec::new();
        }
        let lh = self.line_h();
        let row_at = |y: i32| -> usize {
            lay.iter()
                .position(|l| y < l.top + lh)
                .unwrap_or(lay.len() - 1)
        };
        let (r0, r1) = (row_at(ay), row_at(by));
        let (lo, hi) = (r0.min(r1), r0.max(r1));
        // ★ Sublime 규칙(nexa-sql 사용자 09-17 캡처): 시작 Col(클릭 x)보다 **짧은 줄은 제외**(컬럼 모드에서 내용 없음) ·
        //   끝 Col은 포인터 x 기준 — 줄이 그보다 짧으면 줄 끝까지, 길면 그 Col까지(줄마다 다르게 클램프).
        //   x → 열은 줄마다 실측 경계(`xs`)로 잡되 "줄이 시작 x에 닿는가"는 글자 폭 절반의 여유로 판정.
        let cw = lay
            .iter()
            .filter(|l| l.xs.len() > 1)
            .map(|l| (l.xs[l.xs.len() - 1] - l.xs[0]) / (l.xs.len() as i32 - 1))
            .max()
            .unwrap_or(self.s(8))
            .max(1);
        let x_start = ax.min(bx);
        let mut out = Vec::with_capacity(hi - lo + 1);
        for li in lo..=hi {
            let line = &lay[li];
            let end_x = *line.xs.last().unwrap_or(&line.xs[0]);
            if end_x + cw / 2 < x_start {
                continue; // 시작 Col에 못 미치는 줄
            }
            let y = line.top;
            let i0 = self.ml_caret_at(ax, y);
            let i1 = self.ml_caret_at(bx, y);
            out.push((i0, i1));
        }
        if out.is_empty() {
            let y = lay[r1].top;
            let i = self.ml_caret_at(bx, y);
            out.push((i, i));
        }
        // 드래그 방향에 따라 마지막(= 주 선택)을 커서 쪽 줄로.
        if r1 < r0 {
            out.reverse();
        }
        out
    }

    /// ×(지우기) 버튼 영역(값이 있을 때만 유효) — 호스트 테스트용 공개.
    #[must_use]
    pub fn clear_rect(&self) -> Rect {
        let b = self.base.bounds;
        let d = self.s(16);
        Rect::new(b.right() - d - self.s(6), b.y + (b.h - d) / 2, d, d)
    }

    /// 선행 이미지 아이콘 지정(체이닝) — placeholder·캐럿이 아이콘 뒤로 배치된다.
    #[must_use]
    pub fn with_image(mut self, image: Rc<IconImage>) -> Self {
        self.image = Some(image);
        self
    }

    /// 초기 텍스트 지정.
    #[must_use]
    pub fn with_text(mut self, text: &str) -> Self {
        self.edit = EditState::with_text(text, false);
        self
    }

    /// 현재 텍스트.
    #[must_use]
    pub fn text(&self) -> String {
        self.edit.text()
    }

    /// 텍스트 지정(보고 없음). 조합 중이던 음절은 버린다(nexa-sql 11-15 — 종전에는 앱 조합기가 그대로 남아, 상자를 비운 뒤
    /// 다음 자모에서 옛 음절이 되살아났다 · 값을 읽는 쪽은 [`Self::display_text`]로 조합 중 음절까지 이미 가져갔다).
    pub fn set_text(&mut self, text: &str) {
        if self.hangul.is_composing() {
            self.hangul.reset();
            self.edit.set_preedit("");
        } else if !self.edit.preedit().is_empty() {
            // 시스템 IME 조합 중에 글을 갈아 끼웠다 — 조합 글을 버리고, 뒤늦게 오는 그 글의 확정도 버린다(11-16).
            let pre = self.edit.preedit().to_string();
            self.edit.set_preedit("");
            self.ime_late_note(&pre);
        }
        self.edit.set_text(text);
        self.long_w.borrow_mut().clear();
    }

    /// 본문 교체 + **보기 유지**: 캐럿은 같은 줄·열(넘치면 마지막 줄/줄 끝)로 · 세로 스크롤은 그 자리(마지막 줄 안으로) —
    /// 옵션을 바꿀 때마다 다시 만드는 미리보기(nexa-sql 포맷 미리보기 · 사용자 09-29 "바뀔 때마다 맨 뒤로 가서 불편")가 쓴다.
    /// `set_text`처럼 히스토리는 비운다.
    pub fn set_text_keep_view(&mut self, text: &str) {
        let (line, col) = {
            let buf = self.edit.buf();
            let caret = self.edit.caret().min(buf.len());
            let line = buf.line_of(caret);
            (line, caret.saturating_sub(buf.line_start(line)))
        };
        let top = self.vscroll.get();
        self.edit.set_text(text);
        let last = self.edit.buf().line_count().saturating_sub(1);
        let line = line.min(last);
        let idx = {
            let buf = self.edit.buf();
            (buf.line_start(line) + col).min(buf.line_end(line))
        };
        self.edit.set_caret(idx, false);
        self.vscroll.set(top.min(last));
        // 자유 스크롤 상태로 두어 그리기가 캐럿을 따라가지 않게(창 위치가 그대로).
        self.ml_user_scrolled = true;
        self.last_click.1 = 0;
    }

    /// 미리 준비한 본문을 옮겨 넣는다([`PreparedText`]) — 버퍼(본문 + 줄 표)가 편집 상태로 **복사 없이** 들어간다.
    /// 히스토리는 비고 캐럿은 문서 처음. 줄별 캐시(폭·구문 상태)는 첫 페인트에서 새로 만들어진다.
    pub fn set_prepared(&mut self, p: PreparedText) {
        self.edit.set_buf(p.buf);
        self.vscroll.set(0);
        self.mhscroll.set(0);
        self.long_w.borrow_mut().clear();
    }

    /// 바뀜 표시(저장본과 다름) 켜기/끄기 — 호스트가 비교해서 넣는다.
    pub fn set_modified(&mut self, on: bool) {
        self.modified = on;
    }

    /// 경고 띠(빠진 필수 칸) — 바뀜 띠와 같은 자리 · 경고가 우선.
    pub fn set_warning(&mut self, on: bool) {
        self.warning = on;
    }

    /// 내용이 바뀌었으면 새 텍스트를 꺼낸다(1회성).
    pub fn take_changed(&mut self) -> Option<String> {
        std::mem::take(&mut self.changed).then(|| self.edit.text())
    }

    /// 본문 변경 세대(캐시 키 · `EditState::rev`) — 호스트가 "저장본과 다른가"·줄/열 같은 O(n) 계산을 세대가 바뀔 때만 한다.
    #[must_use]
    pub fn text_rev(&self) -> u64 {
        self.edit.rev()
    }

    /// 본문 버퍼(읽기 · 복사 0) — 글자·구간·줄 조회([`TextBuf`]). 종전의 `chars() -> &[char]`를 대신한다.
    #[must_use]
    pub fn buf(&self) -> &TextBuf {
        self.edit.buf()
    }

    /// 캐럿의 **문자 인덱스**(호스트가 "캐럿 위치의 문장" 같은 것을 계산 — nexa-sql Ctrl+Enter 한 문장 실행 · 09-14).
    /// 선택이 있으면 head(움직이는 쪽)다. 바이트 오프셋이 필요하면 호스트가 `text().char_indices()`로 바꾼다.
    #[must_use]
    pub fn caret(&self) -> usize {
        self.edit.caret()
    }

    /// 캐럿이 있는 논리 줄(0부터 · `goto_line`은 1부터).
    #[must_use]
    pub fn caret_line(&self) -> usize {
        self.edit.buf().line_of(self.edit.caret())
    }

    /// 선택 범위(문자 인덱스 · 정렬됨). 없으면 `None`.
    #[must_use]
    pub fn selection(&self) -> Option<(usize, usize)> {
        self.edit.selection()
    }

    /// ★ 글자 인덱스 `pos`의 **구문 토큰 종류**(nexa-sql T-14 키맵 `selector` context · 10-30) — 줄 시작 상태 캐시([`Self::line_hl_cache`])를
    /// 그 줄까지만 잇고(변경 기록으로 바뀐 줄부터 · 두 번째 호출부터는 바뀐 줄만) **그 줄 하나만** 토큰화한다. 강조기 없음 = `Plain` ·
    /// 줄 끝(개행 자리) = 그 줄 마지막 스팬의 종류(빈 줄 = `Plain`). 본문 전체를 뜨지 않는다(편집기 불변식).
    #[must_use]
    pub fn token_kind_at(&self, pos: usize) -> crate::highlight::TokenKind {
        use crate::highlight::TokenKind;
        let Some(h) = &self.highlighter else {
            return TokenKind::Plain;
        };
        let buf = self.edit.buf();
        let pos = pos.min(buf.len());
        let li = buf.line_of(pos);
        let mut state = self.line_hl_state(h, li);
        let start = buf.line_start(li);
        let line = buf.slice_string(start, buf.line_end(li));
        let mut spans: Vec<(usize, TokenKind)> = Vec::new();
        h.line_spans(&line, &mut state, &mut spans);
        let off = pos.saturating_sub(start);
        let mut acc = 0usize;
        let mut last = TokenKind::Plain;
        for (n, k) in spans {
            if off < acc + n {
                return k;
            }
            acc += n;
            last = k;
        }
        last
    }

    /// 줄 `li`를 시작할 때의 구문 상태 — [`Self::hl_states_lines`]와 같은 캐시를 **버퍼의 줄**로 잇는다(접기 모드와 무관 ·
    /// 조합 중 글자는 끼우지 않는다 = 다음 그리기가 `composed` 줄부터 다시 잰다).
    fn line_hl_state(&self, h: &Rc<dyn crate::highlight::Highlighter>, li: usize) -> u32 {
        let buf = self.edit.buf();
        let mut c = self.line_hl_cache.borrow_mut();
        let hl_id = Rc::as_ptr(h).cast::<()>() as usize;
        let changes = (c.epoch == buf.epoch() && c.hl_id == hl_id && !c.states.is_empty())
            .then(|| buf.changes_since(c.seq))
            .flatten()
            .map(|it| it.collect::<Vec<_>>());
        c.sync_long(h.as_ref(), buf, changes.as_deref());
        match changes {
            Some(list) => {
                for ch in list {
                    c.states.truncate(ch.first + 1);
                }
            }
            None => c.states.clear(),
        }
        if let Some(l) = c.composed {
            c.states.truncate(l + 1);
        }
        if c.states.is_empty() {
            c.states.push(0);
        }
        c.epoch = buf.epoch();
        c.seq = buf.change_seq();
        c.hl_id = hl_id;
        let need = li.min(buf.line_count().saturating_sub(1));
        if c.states.len() <= need {
            let mut spans: Vec<(usize, crate::highlight::TokenKind)> = Vec::new();
            let mut state = c.states.last().copied().unwrap_or(0);
            for l in c.states.len() - 1..need {
                let line = buf.line_text(l);
                c.line_end(h.as_ref(), buf, l, &line, None, &mut state, &mut spans);
                c.states.push(state);
                c.scanned += 1;
            }
        }
        c.states.get(need).copied().unwrap_or(0)
    }

    /// 프로그램 선택(찾기 결과 강조 · nexa-sql 09-15) — 문자 인덱스 `from..to` · 캐럿은 `to` · 캐럿 추종 스크롤 재개.
    pub fn select_range(&mut self, from: usize, to: usize, inv: &mut Invalidations) {
        self.edit.set_selection(from, to);
        self.ml_user_scrolled = false;
        inv.push(self.base.bounds);
    }

    /// **본문 전체를 새 글로** — 다만 통째로 갈지 않고 **달라진 줄들만** 바꾼다(nexa-sql docs/58 · docs/60 D-132 ·
    /// VS Code `_computeEdits`와 같은 생각): 되돌리기 **한 단계**로 남고(Ctrl+Z = 교체 전) · 기록이 드는 것은 바뀐 줄들뿐이며
    /// (위아래 한 줄씩만 달라도 종전에는 그 사이 전부를 들었다) · 캐럿은 같은 글자에 남고(바뀐 덩이 안이면 그 덩이 앞) ·
    /// 구문 상태·줄 캐시는 평소의 편집 경로를 탄다. 달라진 것이 없으면 false(아무것도 안 함).
    /// 차이가 너무 커서 줄 정합을 포기하면 공통 앞·뒤를 뺀 **한 덩이** 교체로 물러난다.
    pub fn replace_all_undoable(&mut self, new_text: &str, inv: &mut Invalidations) -> bool {
        let old_text = self.edit.text();
        if old_text == new_text {
            return false;
        }
        let edits: Vec<(usize, usize, String)> = crate::merge3::line_edits(&old_text, new_text)
            .unwrap_or_else(|| {
                // 공통 앞·뒤(글자 단위)를 뺀 가운데 한 덩이.
                let (old_n, new_n) = (self.edit.len(), new_text.chars().count());
                let pre = old_text
                    .chars()
                    .zip(new_text.chars())
                    .take_while(|(a, b)| a == b)
                    .count();
                let suf = old_text
                    .chars()
                    .rev()
                    .zip(new_text.chars().rev())
                    .take(old_n.min(new_n) - pre)
                    .take_while(|(a, b)| a == b)
                    .count();
                let mid: String = new_text.chars().skip(pre).take(new_n - suf - pre).collect();
                vec![(pre, old_n - suf, mid)]
            });
        drop(old_text);
        if edits.is_empty() {
            return false;
        }
        // 캐럿을 편집들 너머로 옮긴다: 앞의 덩이는 길이 차이만큼 밀고 · 덩이 안이면 그 덩이의 앞.
        let caret = self.edit.caret();
        let mut delta = 0isize;
        let mut mapped = None;
        for (a, b, s) in &edits {
            if caret < *a {
                break;
            }
            if caret < *b {
                mapped = Some((*a as isize + delta).max(0) as usize);
                break;
            }
            delta += s.chars().count() as isize - (*b - *a) as isize;
        }
        let caret = mapped.unwrap_or_else(|| (caret as isize + delta).max(0) as usize);
        let user_scrolled = self.ml_user_scrolled;
        let list: Vec<(usize, usize, &str)> =
            edits.iter().map(|(a, b, s)| (*a, *b, s.as_str())).collect();
        self.replace_many(&list, inv);
        self.edit.set_selection(caret, caret);
        // 사용자가 보던 자리를 지킨다(캐럿이 화면 밖이어도 끌려가지 않게).
        self.ml_user_scrolled = user_scrolled;
        true
    }

    /// **메모리 회수**(nexa-sql 09-19): 그리기용 캐시(본문 문자열·줄 표·행 해시·행 폭·구문 상태·미니맵 픽셀·줄 배치)를 놓는다.
    /// 다음에 그릴 때 다시 만들어지므로 **보이지 않는 탭**에만 부른다(보이는 탭에 부르면 다음 프레임이 한 번 느려질 뿐 결과는 같다).
    pub fn release_caches(&self) {
        *self.ml_text_cache.borrow_mut() = None;
        *self.row_hash_cache.borrow_mut() = (u64::MAX, (false, 0), Rc::new(Vec::new()));
        *self.hl_state_cache.borrow_mut() = HlStateCache::default();
        *self.row_width_cache.borrow_mut() = RowWidthCache::default();
        *self.wrap_cache.borrow_mut() = WrapCache::default();
        *self.line_hl_cache.borrow_mut() = LineHlCache::default();
        *self.minimap_cache.borrow_mut() = None;
        *self.line_lay.borrow_mut() = Vec::new();
        *self.caret_xs.borrow_mut() = Vec::new();
        self.long_w.borrow_mut().clear();
    }

    /// **여러 곳 바꾸기**(모두 바꾸기 · 서식 정리의 최소 편집) — 되돌리기 **한 단계** · 본문을 한 번만 훑는다.
    /// `edits` = 지금 좌표(글자 인덱스)의 오름차순·비겹침 `(from, to, 새 글)`.
    pub fn replace_many(&mut self, edits: &[(usize, usize, &str)], inv: &mut Invalidations) {
        if edits.is_empty() {
            return;
        }
        self.edit.replace_many(edits);
        self.changed = true;
        self.ml_user_scrolled = false;
        inv.push(self.base.bounds);
    }

    /// 되돌리기 기록을 바이트열로(저장 직후 — 호스트가 파일에 쓴다 · nexa-sql docs/60 D-129). 기록이 없으면 `None`.
    #[must_use]
    pub fn export_history(&self, max_bytes: usize) -> Option<Vec<u8>> {
        self.edit.export_history(max_bytes)
    }

    /// 기록을 들인다(방금 읽은 본문에만 · 본문의 길이·해시가 기록과 같을 때만) — 들였으면 true.
    pub fn import_history(&mut self, bytes: &[u8]) -> bool {
        self.edit.import_history(bytes)
    }

    /// **거대 편집 확인**의 기준(바이트 · 0 = 끔 — nexa-sql docs/60 D-130 · 설정 `editor.undo_giant_mb`): 한 번에 이만큼 이상을
    /// 지우는 편집은 지우는 동작을 3초 안에 되풀이해야 진행되고, 진행되면 이 문서의 되돌리기 기록을 비운다.
    pub fn set_giant_edit_limit(&mut self, bytes: usize) {
        self.edit.set_giant_limit(bytes);
    }

    /// 막힌 거대 편집을 꺼낸다(1회성) — `(지우려던 바이트, 같은 동작을 되풀이하면 진행되는가)`. 호스트가 안내한다.
    pub fn take_giant_blocked(&mut self) -> Option<(usize, bool)> {
        self.edit.take_giant_blocked()
    }

    /// 긴 정지 뒤의 타이핑·삭제는 새 되돌리기 묶음(밀리초 · 0 = 끔 — nexa-sql docs/60 D-131 · 설정 `editor.undo_group_ms`).
    pub fn set_undo_group_pause_ms(&mut self, ms: u64) {
        self.edit.set_group_pause_ms(ms);
    }

    /// **읽기 전용**(큰 파일 보기 · 일부만 열기 — nexa-sql docs/59): 입력·붙여넣기·삭제·편집 명령이 본문을 바꾸지 못한다.
    /// 캐럿 이동·선택·복사·찾기·스크롤은 그대로.
    pub fn set_read_only(&mut self, on: bool) {
        self.edit.set_read_only(on);
    }

    #[must_use]
    pub fn is_read_only(&self) -> bool {
        self.edit.is_read_only()
    }

    /// 묶음 시작 — [`Self::end_undo_group`]까지의 편집이 되돌리기 한 단계가 된다(중첩 가능).
    pub fn begin_undo_group(&mut self) {
        self.edit.begin_group();
    }

    pub fn end_undo_group(&mut self) {
        self.edit.end_group();
    }

    /// 저장 지점을 찍는다(읽은 직후 · 저장 직후 · 디스크 내용을 받아들인 직후).
    pub fn mark_saved(&mut self) {
        self.edit.mark_saved();
    }

    /// 저장 지점과 같은 상태인가 — O(1)(본문 비교 없음 · 되돌리기로 돌아오면 다시 참).
    #[must_use]
    pub fn is_saved(&self) -> bool {
        self.edit.is_saved()
    }

    /// 히스토리 바이트 예산(되돌리기 + 다시 실행).
    pub fn set_history_budget(&mut self, bytes: usize) {
        self.edit.set_history_budget(bytes);
    }

    /// 히스토리 진단(벤치·메모리 점검): (되돌리기 단계 수, 히스토리가 쥔 글자 수).
    #[must_use]
    pub fn history_stats(&self) -> (usize, usize) {
        (self.edit.undo_len(), self.edit.history_chars())
    }

    /// **비밀 값 지우기**(가린 입력란 — 비밀번호를 쓴 직후): 본문·되돌리기 기록·조합 글을 0으로 덮어쓰고 비운다.
    /// 내용을 꺼낼 때는 [`Self::take_secret_text`]를 쓴다(꺼낸 글은 받은 쪽이 지운다).
    pub fn wipe(&mut self) {
        self.edit.wipe();
    }

    /// 본문을 꺼내고 **상자 쪽은 바로 지운다** — 비밀번호를 상자에 남겨 두지 않는다.
    #[must_use]
    pub fn take_secret_text(&mut self) -> String {
        // 조합 중 글까지 꺼낸다(11-16 · 가린 상자는 앱 조합을 하지 않으므로 시스템 IME 조합 글만 있을 수 있다).
        let mut inv = Invalidations::default();
        if !self.commit_composition(&mut inv) {
            let _ = self.commit_preedit(&mut inv);
        }
        let s = self.text();
        self.wipe();
        s
    }

    /// 되돌리기 히스토리를 비운다(호스트의 메모리 회수 · 닫기 직전).
    pub fn clear_history(&mut self) {
        self.edit.clear_history();
    }

    /// 이 컨트롤이 쥔 메모리의 어림(바이트): 본문(4 B/글자) + 히스토리 + 그리기 캐시 — 진단·메모리 점검용.
    #[must_use]
    pub fn approx_bytes(&self) -> usize {
        let (a, b, c) = self.mem_parts();
        a + b + c
    }

    /// (본문, 히스토리, 그리기 캐시) 바이트 — 호스트의 메모리 맵이 카테고리별로 보고한다(nexa-sql docs/80).
    #[must_use]
    pub fn mem_parts(&self) -> (usize, usize, usize) {
        let text = self.edit.buf().approx_bytes();
        let hist = self.edit.history_bytes();
        let cache = self
            .ml_text_cache
            .borrow()
            .as_ref()
            .map_or(0, |c| c.text.len())
            + self.row_hash_cache.borrow().2.len() * 8
            + self.row_width_cache.borrow().widths.len() * 4
            + self.line_hl_cache.borrow().states.len() * 4
            + self.hl_state_cache.borrow().states.len() * 12;
        (text, hist, cache)
    }

    /// 진단·테스트: (구문 상태를 계산한 행 수, 폰트 엔진으로 폭을 잰 행 수) 누계 — 캐시가 듣는지 본다.
    #[must_use]
    pub fn paint_work(&self) -> (u64, u64) {
        (
            self.hl_state_cache.borrow().scanned + self.line_hl_cache.borrow().scanned,
            self.row_width_cache.borrow().measured + self.wrap_cache.borrow().measured,
        )
    }

    /// 범위 교체(바꾸기) — 되돌리기 히스토리에 남는다(`set_text`와 달리).
    pub fn replace_range(&mut self, from: usize, to: usize, text: &str, inv: &mut Invalidations) {
        self.edit.set_selection(from, to);
        self.edit.insert_str(text);
        self.changed = true;
        self.ml_user_scrolled = false;
        inv.push(self.base.bounds);
    }

    /// 선택 텍스트(복사 — ① 08-13). 위젯은 OS 클립보드를 모른다 — 호스트가 잇는다.
    #[must_use]
    pub fn copy_selection(&self) -> Option<String> {
        // ★ 가린 입력란(비밀번호)은 **복사·잘라내기를 하지 않는다**(OS 비밀번호 칸 관례 · nexa-sql 09-21 — 클립보드로 새는 길).
        if self.masked {
            return None;
        }
        self.base.focused.then(|| self.edit.selected_text_multi())?
    }

    /// 선택 텍스트를 잘라낸다(① — 반환 텍스트를 호스트가 클립보드에 쓴다).
    pub fn cut_selection(&mut self, inv: &mut Invalidations) -> Option<String> {
        if !self.base.focused || self.masked {
            return None;
        }
        let t = self.edit.cut()?;
        self.changed = true;
        inv.push(self.base.bounds);
        Some(t)
    }

    /// 붙여넣기(① — 호스트가 읽은 클립보드 텍스트). 단일 행 컨트롤이라
    /// 개행·제어문자는 공백 하나로 접는다(주소·이름·검색 어디서든 안전).
    pub fn paste(&mut self, text: &str, inv: &mut Invalidations) {
        if !self.base.focused || text.is_empty() {
            return;
        }
        // 멀티라인은 개행을 **보존**(08-18 사용자 실기 — 여러 줄 붙여넣기가 한 줄이
        // 됐다): `\r\n`/`\r`을 `\n`으로 정규화하고 그 외 제어문자만 공백으로 접는다.
        // 단일 행은 종전대로 개행·제어를 공백 하나로 접는다.
        let cleaned = if self.multiline {
            let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
            let mut out = String::with_capacity(normalized.len());
            for c in normalized.chars() {
                // 탭은 코드(SQL·스크립트)에서 의미 있는 공백 — 제어문자지만 보존(09-14 nexa-sql 편집기).
                if c == '\n' || c == '\t' || !c.is_control() {
                    out.push(c);
                }
            }
            // ★ 공백 들여쓰기 탭(파일)이면 붙여넣는 탭 문자를 **탭 폭만큼 공백**으로 편다(탭 들여쓰기 탭은
            //   그대로 · 열은 캐럿 열부터 · nexa-sql 09-15 사용자 요청).
            if self.indent_spaces && out.contains('\t') {
                let col = if self.edit.selection().is_some() {
                    // 선택 대체 = 선택 시작 열(캐럿이 선택 끝일 수 있다).
                    let (a, _) = self.edit.selection().unwrap_or((0, 0));
                    let text = self.edit.text();
                    let chars: Vec<char> = text.chars().collect();
                    let a = a.min(chars.len());
                    let ls = chars[..a]
                        .iter()
                        .rposition(|&c| c == '\n')
                        .map_or(0, |p| p + 1);
                    Self::col_of(
                        &chars[ls..a],
                        usize::from(self.tab_size.max(1)),
                        self.tab_stops,
                    )
                } else {
                    self.caret_column()
                };
                Self::expand_tabs(&out, usize::from(self.tab_size.max(1)), col, self.tab_stops)
            } else {
                out
            }
        } else {
            let mut out = String::with_capacity(text.len());
            let mut ws = false;
            for c in text.chars() {
                if c.is_control() {
                    ws = true;
                    continue;
                }
                if ws {
                    out.push(' ');
                    ws = false;
                }
                out.push(c);
            }
            out
        };
        // 필터·상한은 붙여넣기에도 동일 적용(08-22 — 경로가 달라도 규칙은 하나).
        let mut cleaned = cleaned;
        if let Some(f) = self.char_filter {
            cleaned.retain(f);
        }
        let room = self.room();
        if cleaned.chars().count() > room {
            cleaned = cleaned.chars().take(room).collect();
        }
        if cleaned.is_empty() {
            return;
        }
        self.edit.insert_str(&cleaned);
        self.changed = true;
        inv.push(self.base.bounds);
    }

    /// Enter 확정되었으면 텍스트를 꺼낸다(1회성).
    pub fn take_committed(&mut self) -> Option<String> {
        std::mem::take(&mut self.committed).then(|| self.edit.text())
    }

    /// 우클릭 편집 메뉴가 열려 있는가 — 컨테이너의 Esc 가드용(08-13 실기:
    /// 메뉴가 열려 있는데 Esc가 창 닫기로 새면 메뉴를 키보드로 못 닫는다).
    #[must_use]
    pub fn popup_open(&self) -> bool {
        self.ctx_menu.is_open()
    }

    /// 열린 우클릭 편집 메뉴의 영역(닫혀 있으면 빈 Rect) — 컨테이너의 `menu_bounds`(바깥 클릭 판정)에 합친다.
    #[must_use]
    pub fn popup_bounds(&self) -> Rect {
        if self.ctx_menu.is_open() {
            self.ctx_menu.bounds()
        } else {
            Rect::default()
        }
    }

    /// 조합 중(preedit) 문자열까지 캐럿 자리에 끼운 **표시용** 텍스트(편집 상태 불변).
    /// 아바타 이니셜 미리보기 등 "지금 화면에 보이는 그대로"가 필요한 곳이 쓴다
    /// (08-13 실기: 필드엔 "나다"가 보이는데 아바타는 "나"라 미입력처럼 보였다).
    #[must_use]
    pub fn display_text(&self) -> String {
        self.edit.display_text()
    }

    /// 우클릭 메뉴를 **최상위 레이어로** 다시 그린다(08-13 실기: 프로필에서 아래
    /// 필드가 메뉴를 덮었다 — z순서는 그리는 순서가 전부다). `paint`도 그리지만
    /// (단독 사용 안전망), 컨테이너는 **모든 자식을 그린 뒤** 이걸 한 번 더 불러
    /// 팝업을 맨 위로 올린다.
    /// 우클릭 편집 메뉴 닫기(다른 팝업과 배타).
    pub fn close_menu(&mut self) {
        self.ctx_menu.close();
    }

    /// 우클릭 편집 메뉴를 본문 `paint`에서 빼고 팝업 층에서만 그린다(컨테이너가 `paint_popup`을 부른다).
    pub fn set_popup_deferred(&mut self, on: bool) {
        self.popup_deferred = on;
    }

    pub fn paint_popup(&self, ctx: &mut dyn DrawCtx, theme: &Theme) {
        if self.ctx_menu.is_open() {
            self.ctx_menu.paint(ctx, theme);
        }
    }

    /// 멀티라인(소개글) 페인트(08-17) — 논리 줄을 위에서부터 여러 줄로 그린다.
    /// 캐럿 줄이 보이도록 세로 스크롤을 따라가고, 클릭→캐럿 변환용 줄 배치를 남긴다.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    fn paint_multiline(&self, ctx: &mut dyn DrawCtx, theme: &Theme) {
        let b = self.base.bounds;
        ctx.fill_round_rect(b, self.s(6), theme.field_bg);
        ctx.stroke_round_rect(b, self.s(6), theme.border, 1.0);
        if self.focus_ring {
            self.draw_focus_ring(ctx, theme, b);
        }
        if !self.busy_host_paint {
            self.busy.paint(ctx, theme, b, self.s(6), self.base.scale);
        }
        ctx.select_font(FontSlot::Base, false);
        let th = ctx.text_height();
        // 줄 높이 = 줄 간격 방식(`LineSpacing` · 기본 Auto = 상자 + 4 · 바닥 `MIN_LINE_H`×배율 · 220차) · 히트 테스트·호스트 `line_h()`와
        // 같은 값.
        let lh = line_h_for(self.line_spacing, th, self.font_px, self.base.scale);
        self.ml_lh.set(lh);
        // ★ 본문은 버퍼에서 **보이는 줄만** 꺼낸다(T-142) — 종전에는 프레임마다 모든 줄의 (시작, 글) 목록을 만들었고(70만 줄 ≈ 13 ms),
        //   편집할 때마다 본문 전체를 문자열로 다시 모았다(65 MB ≈ 150 ms).
        let tbuf = self.edit.buf();
        let n_chars = tbuf.len();
        // 줄번호 거터 폭 — 논리 줄 수의 자릿수 × 숫자 폭 + 여백(줄 수가 변해도 자릿수가 같으면 폭 불변).
        let logical_count = tbuf.line_count().max(1);
        // 표시 띠(4px) + 첫 글자 앞 여백(2px) = 거터에 6px 더(줄번호는 그만큼 왼쪽에 머문다).
        // ★ 거터 배치(사용자 09-23) = **[북마크 영역][줄번호 영역][편집 영역][미니맵]** — 북마크 띠(3px)·니모닉 상자(12px)는 맨 왼쪽
        //   영역에, 줄 변경 표시(Golden식 3px)는 종전대로 줄번호 오른쪽 띠(`mark_extra`)에. 줄번호를 꺼도 북마크 영역은 남는다
        //   (VS Code glyph margin처럼 줄번호와 독립 · 폭 고정 → 표식이 생겨도 본문이 안 밀린다).
        // ★ git 거터 띠(C-1)를 켜면 둘째 띠 자리(4px)를 늘 둔다 — 기준선이 생기고 사라져도 본문이 안 밀린다.
        let mark_extra = if self.gutter_marks && self.multiline {
            if self.git_gutter {
                self.s(10)
            } else {
                self.s(6)
            }
        } else {
            0
        };
        // 북마크 영역 = 왼쪽 여백(10 · `tx` 계산의 고정분) 안에 띠(2~5)와 상자(7~19)가 들어가므로 12만 더 벌린다.
        let bm_extra = if self.gutter_marks && self.multiline {
            self.s(12)
        } else {
            0
        };
        let gw = if self.line_numbers && self.multiline {
            let digits = logical_count.to_string().len().max(2) as i32;
            bm_extra + digits * ctx.text_width("0") + self.s(14) + mark_extra
        } else if mark_extra > 0 {
            bm_extra + self.s(6) + mark_extra
        } else {
            0
        };
        self.gutter_px.set(gw);
        let tx = b.x + self.s(10) + gw + self.s(self.text_inset);
        let top0 = b.y + self.s(self.ml_pad_y);
        // ★ 미니맵 띠(멀티라인 + 켬) — 스크롤바(THICK 11 + MARGIN 2 = 13) 안쪽 · 본문은 띠 왼쪽 4px 앞에서 끝난다.
        // ★ 좁은 창 자동 숨김(T-110 2-5): 띠를 뺀 본문 폭이 `minimap_min_cols`열에 못 미치면 이번 프레임은 띠 없음(설정은 그대로).
        let fits = self.minimap_min_cols == 0 || {
            let cw = ctx.text_width("M").max(1);
            let body = b.right() - self.s(13) - self.s(self.minimap_w) - self.s(4) - tx;
            (body / cw) as usize >= self.minimap_min_cols
        };
        // ★ T-110 3-3: 왼쪽 배치 = 거터 바로 오른쪽(본문은 띠 뒤 4px부터) · 오른쪽 = 종전(스크롤바 안쪽).
        let (band, tx) = if self.minimap && self.multiline && fits {
            let mw = self.s(self.minimap_w);
            if self.minimap_left {
                let band = Rect::new(tx, b.y + 1, mw, b.h - 2);
                (band, tx + mw + self.s(4))
            } else {
                (
                    Rect::new(b.right() - self.s(13) - mw, b.y + 1, mw, b.h - 2),
                    tx,
                )
            }
        } else {
            (Rect::default(), tx)
        };
        self.minimap_rect.set(band);
        let right_edge = if band.w > 0 && !self.minimap_left {
            band.x - self.s(4)
        } else {
            b.right() - self.s(10)
        };
        let avail = (right_edge - tx).max(self.s(20));
        self.ml_avail.set(avail);

        // 표시 텍스트 — 조합 중이면 캐럿 자리에 preedit를 끼워 그린다(편집 불변).
        let caret_i = self.edit.caret().min(n_chars);
        let preedit_n = self.edit.preedit().chars().count();
        let disp_caret = caret_i + preedit_n;
        // ★ wrap = 논리 줄을 폭(avail)에 맞춰 소프트 행으로 접는다(공백 경계 선호). 행이 (시작 char 인덱스, 문자열) 계약을
        //   지키므로 선택 반전·히트테스트(line_lay)가 그대로 따라온다. 접기는 본문 전체를 문자열로 본다(세대별 캐시).
        let display: Rc<String> = if !self.wrap {
            Rc::new(String::new())
        } else if let Some(text) = self.ml_text_snapshot() {
            text
        } else {
            Rc::new(self.edit.display_text())
        };
        let wrapped: Option<Vec<(usize, &str)>> = self.wrap.then(|| {
            // ★ 접기 자리는 줄별 캐시에서(바뀐 줄만 다시 잰다 · [`WrapCache`]). 조합 중에는 캐럿 줄의 글이 버퍼와 다르므로
            //   그 줄 하나만 캐시를 건너뛰어 그때그때 접는다(나머지 줄은 캐시 그대로).
            let lines = Self::logical_lines(&display);
            let key = (
                avail,
                ctx.text_width("0") * 2 + i32::from(self.invisible_codes),
            );
            self.wrap_cache_sync(key, lines.len());
            let live_line = (preedit_n > 0).then(|| tbuf.line_of(caret_i));
            let mut rows: Vec<(usize, &str)> = Vec::with_capacity(lines.len());
            for (li, (lstart, lstr)) in lines.iter().copied().enumerate() {
                if lstr.is_empty() {
                    rows.push((lstart, ""));
                    continue;
                }
                let cached = if Some(li) == live_line {
                    None
                } else {
                    self.wrap_cache.borrow().breaks[li].clone()
                };
                let br: Rc<[u32]> = match cached {
                    Some(b) => b,
                    None => {
                        let b: Rc<[u32]> = Self::wrap_breaks(ctx, lstr, avail).into();
                        let mut c = self.wrap_cache.borrow_mut();
                        c.measured += 1;
                        if Some(li) != live_line {
                            c.breaks[li] = Some(b.clone());
                        }
                        b
                    }
                };
                // 글자 자리 → 바이트 자리(한 번 훑기)로 행 슬라이스를 낸다.
                let mut it = lstr.char_indices();
                let (mut ch, mut byte) = (0usize, 0usize);
                let (mut row_c, mut row_b) = (0usize, 0usize);
                for &e in br.iter() {
                    let e = e as usize;
                    while ch < e {
                        match it.next() {
                            Some((b, c0)) => {
                                byte = b + c0.len_utf8();
                                ch += 1;
                            }
                            None => break,
                        }
                    }
                    rows.push((lstart + row_c, &lstr[row_b..byte]));
                    row_c = e;
                    row_b = byte;
                }
            }
            rows
        });
        // 조합 중(접지 않는 모드): 캐럿 줄 **하나에만** 조합 글자를 끼운다(종전 = 프레임마다 본문 전체를 새 문자열로).
        let over = (!self.wrap && preedit_n > 0).then(|| {
            let line = tbuf.line_of(caret_i);
            let (ls, le) = (tbuf.line_start(line), tbuf.line_end(line));
            let text = format!(
                "{}{}{}",
                tbuf.slice(ls, caret_i),
                self.edit.preedit(),
                tbuf.slice(caret_i, le)
            );
            (line, text, preedit_n, caret_i)
        });
        let rows_src = Rows {
            buf: tbuf,
            wrapped,
            over,
        };
        let n_rows = rows_src.len().max(1);
        let caret_line = rows_src.row_of(disp_caret);

        // 보이는 줄 수 + 세로 스크롤. 08-18: 사용자가 휠로 스크롤 중이면 vscroll을
        // 그대로 존중(자유 스크롤 · 캐럿 안 따라감). 아니면 캐럿을 따라간다.
        let rows = (((b.h - self.s(self.ml_pad_y + 4)) / lh).max(1)) as usize;
        let max_top = n_rows.saturating_sub(rows);
        // ★ 늘 클램프(nexa-sql 10-07 조건 바): 1줄 보기에서 캐럿 추종으로 밀린 `vscroll`이 상자가 커진 뒤(3줄)에도 남아
        //   마지막 줄만 맨 위에 보였다 — 캐럿이 이미 보이면 추종이 첫 줄을 안 옮기므로 여기서 상한을 맞춘다.
        let mut top = self.vscroll.get().min(max_top);
        // 캐럿 추종이 **실제로** 첫 줄을 옮겼는가 — 옮기지 않았으면(캐럿이 이미 보임 · 클릭으로 캐럿만 옮긴 경우) 화면은 그대로다.
        let mut followed = false;
        // ★ 잔여 px(휠로 부분 줄이 위에 걸린 상태)를 그대로 둘 때 **바닥까지 온전히 보이는 행 수** — 위로 밀린 만큼 아래에
        //   한 행이 더 들어온다. 캐럿이 그 행에 있으면 이미 보이는 것이라 화면을 옮기지 않는다(nexa-sql 사용자 09-23: 스크롤 끝에서
        //   다 보이는 마지막 줄을 클릭하면 줄 경계로 튀며 다시 그렸다 — 종전 = `rows`(줄 단위)로만 판정).
        let rem_kept = if top < max_top && !self.scroll_snap {
            self.ml_wheel_rem.get().clamp(0, lh - 1)
        } else {
            0
        };
        let vis = (((b.h - self.s(self.ml_pad_y + 4) + rem_kept) / lh).max(1) as usize).max(rows);
        if self.ml_user_scrolled {
            top = top.min(max_top);
        } else {
            let t0 = top;
            // ★ 다중 캐럿(nexa-sql 사용자 09-22): 캐럿 중 **하나라도 보이면 화면을 옮기지 않는다** · 하나도 안 보이면 화면에서
            //   가장 가까운 캐럿을 따라간다 — 주 캐럿(마지막에 더한 것)만 따르면 Alt+F3 뒤 글자마다 맨 아래 출현으로 튀었다.
            let target = if self.edit.has_multi() && preedit_n == 0 {
                let mut rs: Vec<usize> = self
                    .edit
                    .regions()
                    .iter()
                    .map(|&(_, e)| rows_src.row_of(e.min(tbuf.len())))
                    .collect();
                rs.push(caret_line);
                if rs.iter().any(|&r| r >= top && r < top + vis) {
                    None
                } else {
                    rs.into_iter().min_by_key(|&r| {
                        if r < top {
                            top - r
                        } else {
                            r + 1 - (top + vis)
                        }
                    })
                }
            } else {
                Some(caret_line)
            };
            if let Some(cl) = target {
                if cl < top {
                    top = cl;
                } else if cl >= top + vis {
                    top = cl + 1 - rows;
                }
            }
            top = top.min(n_rows.saturating_sub(1));
            followed = top != t0;
        }
        self.vscroll.set(top);

        // 가로 스크롤(08-17) — 캐럿 열이 보이도록 따라간다(긴 줄·드래그 자동 스크롤).
        let (caret_start, caret_str) = rows_src.get(caret_line.min(n_rows - 1));
        let caret_col = disp_caret.saturating_sub(caret_start);
        // 폭 캐시 열쇠 = 글꼴(0의 폭) + 코드 표시 여부 + **탭**(폭 = 원점의 탭 · 방식 = 한 글자 뒤의 탭: 정지점이면 탭 폭 그대로,
        //   절대면 글자 폭만큼 더 길다) — 바꾸면 같은 글의 폭이 달라진다. 종전엔 탭 폭 · 방식이 열쇠에 없어 설정을 바꾼 뒤에도
        //   묵은 줄 폭(가로 스크롤 끝)과 묵은 띠 표를 썼다(T-588 ⓑ).
        let font_key = (ctx.text_width("0") * 2 + i32::from(self.invisible_codes))
            .wrapping_mul(8191)
            .wrapping_add(ctx.text_width("\t"))
            .wrapping_mul(8191)
            .wrapping_add(ctx.text_width("0\t"));
        // 긴 줄의 캐럿 x = 띠 표에서 그 띠만 잰다(줄 전체 좌표 배열을 만들지 않는다 · T-555 2단계).
        // ★ 조합 중(T-555 다): 조합 글이 낀 캐럿 줄은 띠 표를 **캐시 없이 한 번** 새로 재서(조합 글이 바뀌어도 묵은 표가 없다)
        //   캐럿 x와 아래 구간 그리기가 함께 쓴다 — 종전엔 줄 전체 좌표 배열(글자당 4바이트)을 페인트마다 두 번 만들었다.
        let live_tab: Option<Rc<LongTab>> = (rows_src.is_live(caret_line)
            && caret_str.len() >= LONG_LINE)
            .then(|| Rc::new(LongTab::build(ctx, &caret_str)));
        let caret_px = if let Some(tab) = &live_tab {
            tab.x_at(ctx, &caret_str, caret_col)
        } else if caret_str.len() >= LONG_LINE && preedit_n == 0 {
            self.long_tab(ctx, &caret_str, caret_start, font_key, true)
                .x_at(ctx, &caret_str, caret_col)
        } else {
            self.prefix_widths(ctx, &caret_str, caret_start, font_key, preedit_n == 0)
                .get(caret_col)
                .copied()
                .unwrap_or(0)
        };
        // 콘텐츠 크기(스크롤바·클램프용) — 모든 줄의 최대 폭 + 총 높이. on_event가 폰트를 못 재므로 여기서 실측한다.
        // ★ 줄별 폭은 캐시하고 **버퍼의 변경 기록으로 바뀐 줄만** 다시 잰다(T-142 · 종전 = 편집마다 전 행 해시 비교).
        //   접기 모드는 가로 스크롤이 없어 폭이 필요 없다. preedit는 폭에 넣지 않는다(조합 중 몇 글자).
        let wrap_key = (self.wrap, if self.wrap { avail } else { 0 });
        let content_w = if self.wrap {
            avail
        } else {
            self.line_widths_max(ctx, font_key)
        };
        let content_h = n_rows as i32 * lh + self.s(16);
        self.ml_content.set((content_w, content_h));
        let max_hs = if self.wrap {
            0
        } else {
            (content_w - avail).max(0)
        };
        // 스크롤바 범위 = 정확히 `max_hs`(뷰포트 폭을 더한 내용 폭) — on_event·paint가 이 값 하나를 쓴다.
        self.ml_bars_w.set(max_hs + b.w);
        let mut hs = self.mhscroll.get();
        if self.ml_user_scrolled {
            // 사용자 스크롤(바/휠) — 캐럿 안 따라감. 콘텐츠 범위로만 클램프.
            hs = hs.clamp(0, max_hs);
        } else {
            // 캐럿 열이 보이도록 따라간다(편집 중).
            if caret_px - hs > avail {
                hs = caret_px - avail;
            }
            if caret_px - hs < 0 {
                hs = caret_px;
            }
            // ★ 조합 중에는 상한을 캐럿까지 넓힌다(nexa-sql 12-28 실기): 내용 폭은 조합 글을 빼고 재므로 보기보다 긴 줄의 **끝**에서
            //   조합하면 조합 글과 캐럿이 `max_hs` 너머 = 보기 오른쪽 끝 밖에 그려져 확정할 때까지 안 보였다(줄 길이와 무관 · 300자도).
            //   스크롤바 범위(`ml_bars_w`)는 그대로 — 확정하면 내용 폭이 늘고, 취소하면 다음 그리기가 `max_hs`로 되돌린다.
            let follow_max = if preedit_n > 0 {
                max_hs.max(caret_px - avail)
            } else {
                max_hs
            };
            hs = hs.clamp(0, follow_max);
        }
        self.mhscroll.set(hs);

        // 빈 값 = placeholder(첫 줄).
        let empty = n_chars == 0 && preedit_n == 0;
        // 다중 선택(Ctrl+D · 열 선택) — 그릴 구간 전부(빈 구간은 캐럿으로만 그린다) · 공백 표시(선택 모드)도 이 목록을 본다.
        let sels: Vec<(usize, usize)> = if preedit_n == 0 {
            self.edit
                .regions()
                .into_iter()
                .filter(|(a, e)| e > a)
                .collect()
        } else {
            Vec::new()
        };
        // ★ 동일 출현 외곽선의 바늘: 주 선택(마지막 구간)의 글 — 한 줄 · 공백만이 아님 · 200자 이하.
        // ★ 장식 층을 본문의 지금 판에 맞춘다(그 사이 편집만큼 범위를 옮긴다 · 장식이 없으면 비교 한 번).
        self.decos.borrow_mut().sync(self.edit.buf());
        let decos = self.decos.borrow();
        let needle: Option<Vec<char>> = if self.occurrence_hl && preedit_n == 0 {
            self.edit.selection().and_then(|(a, e)| {
                if e - a > self.occ_max {
                    return None;
                }
                let n: Vec<char> = tbuf.slice_vec(a, e);
                (n.len() <= self.occ_max
                    && !n.is_empty()
                    && (self.occ_multiline || !n.contains(&'\n'))
                    && n.iter().any(|c| !c.is_whitespace()))
                .then_some(n)
            })
        } else {
            None
        };
        // 바늘 안 줄바꿈 자리(앞 행에서 넘어온 출현의 후보 · [`occ_scan_row`]).
        let needle_nl: Vec<usize> = needle.as_ref().map_or_else(Vec::new, |n| {
            n.iter()
                .enumerate()
                .filter(|(_, c)| **c == '\n')
                .map(|(i, _)| i)
                .collect()
        });
        let carets: Vec<usize> = if preedit_n == 0 {
            self.edit.carets()
        } else {
            vec![disp_caret]
        };

        // 거터 배경·구분선(텍스트보다 먼저 · 가로 스크롤 무관).
        if gw > 0 {
            let gr = Rect::new(b.x + 1, b.y + 1, self.s(10) + gw - self.s(4), b.h - 2);
            ctx.fill_rect(gr, theme.panel_bg_alt);
            ctx.fill_rect(Rect::new(gr.right(), b.y + 1, 1, b.h - 2), theme.border);
        }
        // 소프트 행 → 논리 줄 번호(행 시작이 논리 줄 시작이면 번호 · 접힌 나머지 행은 빈칸).
        if self.diff_dirty.get()
            || (self.baseline.is_some() && self.diff_rev.get() != self.edit.rev())
        {
            self.recompute_diff();
        }
        let diff_marks = self.diff_marks.borrow();
        // ★ git 거터 띠(C-1): 둘째 기준선이 있고 켜져 있을 때만 · 정렬 뒤 이진 탐색(미니맵 열과 같은 원천 `git_marks`).
        let git_gutter_marks: Vec<(usize, DiffKind)> =
            if self.git_gutter && mark_extra > 0 && self.git_baseline.is_some() {
                let mut g = self.git_marks();
                g.sort_by_key(|(l, _)| *l);
                g
            } else {
                Vec::new()
            };
        // 레인보우 괄호(docs/51): 표 준비 · 현재 쌍(캐럿 옆 → 옵션이면 감싸는 쌍).
        if self.bracket_opts.rainbow || self.bracket_opts.match_mode > 0 {
            self.ensure_pairs();
        }
        let pair_table = self.pair_table.borrow();
        let cur_pair: Option<(usize, usize)> = if self.bracket_opts.match_mode == 0 {
            None
        } else {
            pair_table.as_ref().and_then(|t| {
                let c = self.edit.caret();
                t.pair_at(c)
                    .or_else(|| {
                        (self.bracket_opts.match_mode >= 2)
                            .then(|| t.enclosing(c))
                            .flatten()
                    })
                    .and_then(|i| t.get(i))
                    .map(|p| (p.open, p.close))
            })
        };
        let rainbow: &[Color] = if self.bracket_opts.colors.is_empty() {
            &theme.rainbow
        } else {
            &self.bracket_opts.colors
        };
        // 논리 줄 시작(거터 줄번호·오류 줄용) — 접기 모드에서만 필요하다(접지 않으면 행 번호가 곧 줄 번호).
        let logical_starts: Vec<usize> = if self.wrap {
            Self::logical_lines(&display)
                .into_iter()
                .map(|(st, _)| st)
                .collect()
        } else {
            Vec::new()
        };
        let mut lay = self.line_lay.borrow_mut();
        lay.clear();
        let dx = tx - hs; // 가로 스크롤 반영 시작 x
                          // ★ 탭 원점 = 줄 시작 x — 한 줄을 색 구간마다 따로 그려도 탭 정지점이 줄 기준으로 맞는다(사용자 09-16 Golden 방식).
        ctx.set_tab_origin(Some(dx));
        let (vx0, vx1) = (tx, tx + avail); // 뷰포트(선택 반전 클립 범위)
                                           // 줄끝 표시용 전체 글자(eol 표시가 켜진 때만 수집 — 꺼진 기본은 비용 0).
                                           //   ★ 조합 중이 아니면 편집 버퍼를 그대로 빌린다(종전 = 매 프레임 본문 전체를 `Vec<char>`로 복사 — 3.6 MB 본문에서 프레임당 ≈ 12 ms).
                                           // 세로 안내선(열 × 'M' 폭 · 뷰포트 안에서만).
        if self.rulers_show && !self.rulers.is_empty() {
            let cw = ctx.text_width("M").max(1);
            let rc = self.ruler_color.unwrap_or(theme.border);
            for &col in &self.rulers {
                let rx = dx + cw * col as i32;
                if rx >= vx0 && rx < vx1 {
                    ctx.fill_rect_alpha(Rect::new(rx, b.y + 1, 1, b.h - 2), rc, self.ruler_alpha);
                }
            }
        }
        // ★ 픽셀 스크롤(nexa-sql 사용자 09-16): 휠 잔여 px(`ml_wheel_rem`)만큼 행을 위로 밀어 그린다 — 줄 단위 반올림은
        //   위/아래 반응이 비대칭이었다(내림이면 위로는 1px에 한 줄, 아래로는 한 줄 높이를 채워야). 캐럿 추종 중이거나
        //   맨 아래면 잔여를 버린다. 밀린 만큼 아래에 한 행을 더 그리고, 채움·캐럿·텍스트는 본문 영역으로 세로 클립.
        // ★ 잔여 px는 캐럿 추종이 첫 줄을 **옮겼을 때만** 버린다(09-22 nexa-sql 사용자: 휠로 부분 줄이 위에 걸린 채 빈 줄을 클릭하면 캐럿만
        //   옮겨야 하는데 화면이 줄 경계로 튀고, 클릭마다 왔다갔다 흔들렸다 — 클릭이 `ml_user_scrolled`를 끄면 잔여를 버리던 것).
        let rem = if top < max_top && (self.ml_user_scrolled || !followed) {
            self.ml_wheel_rem.get().clamp(0, lh - 1)
        } else {
            self.ml_wheel_rem.set(0);
            0
        };
        // 행 단위 모드: 잔여는 누적만 하고 그리기는 줄 경계에.
        let rem = if self.scroll_snap { 0 } else { rem };
        // ★ 미니맵 배치 — 행당 s(2)px · 문서가 띠보다 길면 띠 자체가 비례 스크롤(본문 스크롤 px : 최대 = 띠 오프셋 : 여유).
        //   창 첫 행(`mm_start`)의 강조 상태는 아래 hl 루프가 지나가며 잡는다(mm_start ≤ top이라 추가 비용 0).
        // ★ T-110 3-2: 행당 px = 배율(1~3) · 자동(0) = 문서 전체가 띠 높이에 들어가는 가장 큰 값(없으면 1).
        let mm_unit = match self.minimap_scale {
            0 => (1..=3u8)
                .rev()
                .find(|&k| n_rows as i64 * i64::from(self.s(i32::from(k))) <= i64::from(band.h))
                .unwrap_or(1),
            k => k,
        };
        let mm_row_h = self.s(i32::from(mm_unit)).max(1);
        let (mm_off, mm_start, mm_rows) = if band.w > 0 {
            let total = n_rows as i64 * i64::from(mm_row_h);
            let travel = (total - i64::from(band.h)).max(0);
            let doc_px = i64::from(top as i32 * lh + rem);
            let doc_max = (max_top as i64 * i64::from(lh)).max(1);
            let off = if travel > 0 {
                (doc_px * travel / doc_max).clamp(0, travel) as i32
            } else {
                0
            };
            let start = (off / mm_row_h) as usize;
            // 띠에 보이는 행 + 부분 행 1 — 상한으로 시간이 튀지 않게.
            let visible = (band.h / mm_row_h) as usize + 2;
            let rows = visible
                .min(MINIMAP_MAX_LINES)
                .min(n_rows.saturating_sub(start));
            (off, start, rows)
        } else {
            (0, 0, 0)
        };
        self.minimap_lay.set((mm_off, mm_row_h, n_rows, rows));
        // 구문 강조 상태(블록 주석)를 첫 표시 행까지 이어 온다.
        let mut hl_state = 0u32;
        let mut mm_hl_state = 0u32;
        let mut hl_spans: Vec<(usize, crate::highlight::TokenKind)> = Vec::new();
        // 접기 모드: 지금 논리 줄의 글자별 토큰 종류 + (끝 행 · 논리 줄 첫 글자 인덱스) — 조각은 자기 몫만 잘라 쓴다.
        let mut wrap_kinds: Vec<crate::highlight::TokenKind> = Vec::new();
        let mut wrap_line: Option<(usize, usize)> = None;
        if let Some(h) = &self.highlighter {
            let (at_top, at_mm) = match &rows_src.wrapped {
                Some(w) => {
                    let row_hashes = self.row_hashes(w, wrap_key);
                    self.hl_states_at(h, w, &row_hashes, top, mm_start, avail)
                }
                None => self.hl_states_lines(h, &rows_src, top, mm_start),
            };
            hl_state = at_top;
            mm_hl_state = at_mm;
        }
        // 캐럿이 속한 표시 행(다중 캐럿 포함) — 시작이 캐럿 이하인 마지막 행.
        let caret_rows: Vec<(usize, usize)> =
            carets.iter().map(|&c| (rows_src.row_of(c), c)).collect();
        let (vy0, vy1) = (top0, b.y + b.h - self.s(4));
        let clipv = |r: Rect| -> Option<Rect> {
            let y0 = r.y.max(vy0);
            let y1 = (r.y + r.h).min(vy1);
            (y1 > y0).then(|| Rect::new(r.x, y0, r.w, y1 - y0))
        };
        let extra_row = usize::from(rem > 0);
        // ★ 동일 출현 캐시: 열쇠가 같으면(본문 · 선택 · 보이는 행 · 가로 자리가 그대로) 지난 그리기의 목록을 쓴다.
        let occ_key: Option<OccKey> = needle.as_ref().and_then(|_| {
            let (a, e) = self.edit.selection()?;
            Some((
                self.edit.rev(),
                a,
                e,
                top,
                n_rows.min(top + rows + extra_row),
                hs,
                avail,
                self.wrap,
            ))
        });
        let occ_hit: Option<Rc<Vec<(usize, usize)>>> = occ_key.and_then(|k| {
            self.occ_cache
                .borrow()
                .as_ref()
                .filter(|(kk, _)| *kk == k)
                .map(|(_, v)| v.clone())
        });
        let mut occ_found: Vec<(usize, usize)> = Vec::new();
        if occ_key.is_some() && occ_hit.is_none() {
            self.occ_scans.set(self.occ_scans.get() + 1);
        }
        for (vi, li) in (top..n_rows.min(top + rows + extra_row)).enumerate() {
            let (start_idx, line_cow) = rows_src.get(li);
            let (start_idx, line_str): (&usize, &str) = (&start_idx, &line_cow);
            let y = top0 + (vi as i32) * lh - rem;
            // 글자는 행(선택 반전·캐럿 띠) 안에서 **세로 중앙**(nexa-sql 사용자 09-17: 선택 배경 위쪽에 붙어 보였다) —
            //   상자 가운데(정수 내림)가 아니라 **몸통(잉크) 기준 · 반올림**(`text_center_y` · 글꼴·크기가 달라도 같은 자리 ·
            //   nexa-sql 10-07 "위/아래 여백이 미묘하게 다르다").
            let ty = ctx.text_center_y(y, lh).max(y);
            // ★ 줄 배경 색조(diff 뷰어) — 본문 영역 전체 폭 · 선택 반전·글자 앞.
            if !self.row_tints.is_empty() {
                if let Some(Some((col, alpha))) = rows_src
                    .logical_no(li, &logical_starts)
                    .and_then(|n| self.row_tints.get(n))
                {
                    if let Some(tr) = clipv(Rect::new(tx - self.s(4), y, avail + self.s(8), lh)) {
                        ctx.fill_rect_alpha(tr, *col, *alpha);
                    }
                }
            }
            let line_len = line_str.chars().count();
            // 이 행이 선택에 걸리는가 — 줄번호를 선택 색으로 표시한다(여러 행 선택이 한눈에 · 사용자 09-15).
            let row_selected = sels.iter().any(|&(a, e)| {
                let (ls, le) = (*start_idx, *start_idx + line_len);
                a <= le && e >= ls
            });
            if gw > 0 {
                if row_selected {
                    // 선택 행 표시 — 거터 배경을 선택색으로(텍스트 선택 블록과 같은 색 계열).
                    if let Some(gr) = clipv(Rect::new(b.x + 1, y, self.s(10) + gw - self.s(4), lh))
                    {
                        ctx.fill_rect(
                            gr,
                            if self.base.focused {
                                theme.sel_bg
                            } else {
                                theme.sel_bg_inactive
                            },
                        );
                    }
                }
                if let Some(n) = rows_src.logical_no(li, &logical_starts) {
                    let num = (n + 1).to_string();
                    let nw = ctx.text_width(&num);
                    let gx = b.x + self.s(10) + gw - self.s(8) - mark_extra - nw;
                    // 표시 띠의 색 막대(줄번호와 경계선 사이 · 3px).
                    if mark_extra > 0 {
                        let mx = b.x + self.s(10) + gw - self.s(4) - mark_extra + self.s(1);
                        // 줄 변경 유형(기준선 대비): 추가 = ok · 수정 = warn · 아래 삭제 = danger 쐐기(줄 위쪽 경계).
                        if let Ok(k) = diff_marks.binary_search_by_key(&n, |(l, _)| *l) {
                            let (_, kind) = diff_marks[k];
                            match kind {
                                DiffKind::Added | DiffKind::Modified => {
                                    let c = if kind == DiffKind::Added {
                                        theme.ok
                                    } else {
                                        theme.warn
                                    };
                                    if let Some(r) = clipv(Rect::new(mx, y, self.s(3), lh)) {
                                        ctx.fill_rect(r, c);
                                    }
                                }
                                DiffKind::DeletedAbove => {
                                    if let Some(r) =
                                        clipv(Rect::new(mx - self.s(1), y, self.s(5), self.s(2)))
                                    {
                                        ctx.fill_rect(r, theme.danger);
                                    }
                                }
                            }
                        }
                        // ★ git 변경 띠(C-1): 저장 띠 오른쪽 둘째 띠 · 추가 = ok · 수정 = accent(미니맵 git 열과 같은 색) · 삭제 쐐기.
                        if let Ok(k) = git_gutter_marks.binary_search_by_key(&n, |(l, _)| *l) {
                            let gx2 = mx + self.s(4);
                            match git_gutter_marks[k].1 {
                                DiffKind::Added | DiffKind::Modified => {
                                    let c = if git_gutter_marks[k].1 == DiffKind::Added {
                                        theme.ok
                                    } else {
                                        theme.accent
                                    };
                                    if let Some(r) = clipv(Rect::new(gx2, y, self.s(3), lh)) {
                                        ctx.fill_rect(r, c);
                                    }
                                }
                                DiffKind::DeletedAbove => {
                                    if let Some(r) =
                                        clipv(Rect::new(gx2 - self.s(1), y, self.s(5), self.s(2)))
                                    {
                                        ctx.fill_rect(r, theme.danger);
                                    }
                                }
                            }
                        }
                        // 북마크 색 띠 — **북마크 영역**(맨 왼쪽 · 줄번호 왼쪽 · 사용자 09-23 배치).
                        if let Some((_, c)) = self.line_marks.iter().find(|(l, _)| *l == n) {
                            if let Some(r) =
                                clipv(Rect::new(b.x + self.s(2), y + 1, self.s(3), lh - 2))
                            {
                                ctx.fill_rect(r, *c);
                            }
                        }
                    }
                    // 거터 라벨(니모닉 숫자 상자) — 북마크 영역 · 띠 오른쪽. ★ 세로 범위 = 북마크 띠와 **같게**(y+1 · lh−2 · 종전 y+2 ·
                    //   lh−4는 위아래 1px씩 달랐다) · 숫자는 상자 안 **세로 가운데**(`text_center_y` · nexa-sql 사용자 10-13).
                    if let Some((_, lab)) = self.gutter_labels.iter().find(|(l, _)| *l == n) {
                        let bw = self.s(12);
                        let bx = b.x + self.s(7);
                        let box_r = Rect::new(bx, y + 1, bw, (lh - 2).max(2));
                        if let Some(r) = clipv(box_r) {
                            ctx.fill_round_rect(r, self.s(2), theme.accent);
                            let tw = ctx.text_width(lab);
                            let ly = ctx.text_center_y(box_r.y, box_r.h).max(box_r.y);
                            ctx.text(bx + (bw - tw) / 2, ly, r, lab, theme.window_bg);
                        }
                    }
                    // 줄번호 글자 자체는 줄번호가 켜져 있을 때만(꺼도 위의 띠·니모닉 상자는 슬림 거터에 남는다).
                    if self.line_numbers {
                        let is_caret_line = li == caret_line || row_selected;
                        // ★ 줄 번호도 본문 글자와 같은 세로 가운데(`ty` · 종전 행 맨 위 `y` = 본문과 어긋남 · nexa-sql 사용자 10-13).
                        ctx.text(
                            gx,
                            ty,
                            Rect::new(b.x, vy0, self.s(10) + gw, vy1 - vy0),
                            &num,
                            if is_caret_line {
                                theme.text
                            } else {
                                theme.text_dim
                            },
                        );
                    }
                }
            }
            let view = clipv(Rect::new(tx, y, avail, lh)).unwrap_or(Rect::new(tx, y, avail, 0));
            // ★ 긴 줄은 **보이는 구간만** 그린다(nexa-sql T-555): 화면에 걸치는 글자 구간(± 화면 한 폭)만 "한 줄"로 보고 아래의 모든
            //   계산(선택 · 찾기 · 장식 · 글자/색 배열 · 그리기 글 · 클릭용 좌표)을 한다 — 종전엔 줄 전체에 비례하는 배열을 페인트마다
            //   만들었다. 2단계 = 좌표는 **띠 표**([`LongTab`])에서 걸친 띠만 재서 얻는다(줄 전체 접두 폭 배열을 들지 않는다).
            //   구간 시작은 띠 눈금(4096글자)이라 가로로 스크롤해도 같은 띠 안에서는 글자 자리가 그대로다. 줄의 진짜 시작은 `row_start`.
            let row_start = *start_idx;
            // 긴 줄인지는 **줄 전체 길이**로 정한다 — 아래에서 구간으로 바꾼 뒤의 길이로 보면 구간이 짧아 구문 강조가 되살아난다
            //   (구간 첫머리의 문자열 · 주석 상태를 모른 채 칠해 색이 틀린다 · 12-10 화소 대조에서 발견).
            let long_row = line_str.len() >= LONG_LINE;
            // ★ 조합 중에도 구간만 그린다(T-555 다 · 접지 않는 모드): 조합 글이 낀 줄 = 위에서 새로 잰 띠 표(캐시 없음) · 그 밖의
            //   긴 줄 = 평소 캐시(열쇠의 줄 시작은 **버퍼 좌표** `key_start` — 조합 줄 뒤의 줄은 표시 좌표 `row_start`가 조합 글 수만큼
            //   밀려 있다). 종전엔 조합 중이면 보이는 긴 줄 전부를 줄 전체로 재고 그렸다. 접기 모드의 조합은 종전 그대로.
            let live_row = rows_src.is_live(li);
            let win_start;
            let (start_idx, line_str, line_len, w): (&usize, &str, usize, Rc<Vec<i32>>) =
                if self.long_window && long_row && (preedit_n == 0 || rows_src.over.is_some()) {
                    let tab = match &live_tab {
                        Some(t) if live_row => t.clone(),
                        _ if live_row => Rc::new(LongTab::build(ctx, line_str)),
                        _ => {
                            let key_start = rows_src.key_start(li);
                            self.long_tab(ctx, line_str, key_start, font_key, true)
                        }
                    };
                    let (c0, c1) = tab.window(ctx, line_str, vx0 - dx - avail, vx1 - dx + avail);
                    let (xs, (b0, b1)) = tab.span(ctx, line_str, c0, c1);
                    win_start = row_start + c0;
                    (&win_start, &line_str[b0..b1], c1 - c0, Rc::new(xs))
                } else {
                    let w = self.prefix_widths(ctx, line_str, row_start, font_key, preedit_n == 0);
                    (start_idx, line_str, line_len, w)
                };
            // 선택 반전(줄 범위와 겹치는 부분만 · 뷰포트로 클립 · 텍스트 아래 먼저 · 구간마다).
            for (a, e) in sels.iter().copied() {
                let (ls, le) = (*start_idx, *start_idx + line_len);
                let s0 = a.max(ls);
                let s1 = e.min(le);
                // 줄 넘김까지 선택에 들면(다음 행으로 이어짐) **글자 끝 + 한 칸**(줄바꿈 자리)까지만 채운다 —
                // 전폭이 아니라 텍스트 범위만 반전(Golden식 · 사용자 09-15 "끝의 공백이 더 선명히 보인다").
                // 높이는 행 피치(lh) 전체 — 행끼리 붙은 한 블록.
                let spans_next = e > le && li + 1 < n_rows && a <= le;
                if s1 > s0 || spans_next {
                    let x0 = (dx + w.get(s0 - ls).copied().unwrap_or(0)).max(vx0);
                    let x1 = if spans_next {
                        let end = dx + w.get(line_len).copied().unwrap_or(0);
                        (end + ctx.text_width(" ")).min(vx1)
                    } else {
                        (dx + w.get(s1 - ls).copied().unwrap_or(0)).min(vx1)
                    };
                    if let (true, Some(r)) = (x1 > x0, clipv(Rect::new(x0, y, x1 - x0, lh))) {
                        self.fill_sel(
                            ctx,
                            r,
                            if self.base.focused {
                                theme.sel_bg
                            } else {
                                theme.sel_bg_inactive
                            },
                        );
                    }
                }
            }
            // 찾기 범위(선택 범위에서 찾기) — 이 행과 겹치는 구간을 은은하게(일치·선택 아래).
            if let Some((a, e)) = self.find_scope {
                let (ls, le) = (*start_idx, *start_idx + line_len);
                if e > ls && a < le {
                    let (s0, s1) = (a.max(ls) - ls, e.min(le) - ls);
                    let x0 = (dx + w.get(s0).copied().unwrap_or(0)).max(vx0);
                    let x1 = (dx + w.get(s1).copied().unwrap_or(0)).min(vx1);
                    if let (true, Some(r)) = (x1 > x0, clipv(Rect::new(x0, y, x1 - x0, lh))) {
                        ctx.fill_rect_alpha(r, theme.accent, 0.08);
                    }
                }
            }
            // ★ 장식 층의 채움 · 외곽선(선택 · 찾기 일치 아래 · 이 행과 겹치는 범위만 = 이분 탐색 · docs/131). 밑줄류는 글자 뒤에 그린다.
            if !decos.is_empty() {
                let (ls, le) = (*start_idx, *start_idx + line_len);
                for l in decos.layers() {
                    if !matches!(l.style.kind, DecoKind::Fill | DecoKind::Outline) {
                        continue;
                    }
                    let (col, alpha) = Self::deco_color(l.style.color, theme);
                    for (a, e) in Decorations::overlapping(l, ls, le) {
                        let (s0, s1) = (a.max(ls) - ls, e.min(le) - ls);
                        if s1 <= s0 {
                            continue;
                        }
                        let x0 = (dx + w.get(s0).copied().unwrap_or(0)).max(vx0);
                        let x1 = (dx + w.get(s1).copied().unwrap_or(0)).min(vx1);
                        if let (true, Some(r)) =
                            (x1 > x0, clipv(Rect::new(x0, y + 1, x1 - x0, lh - 2)))
                        {
                            if l.style.kind == DecoKind::Fill {
                                ctx.fill_round_rect_alpha(r, self.s(2), col, alpha);
                            } else {
                                ctx.stroke_round_rect(r, self.s(2), col, 1.0);
                            }
                        }
                    }
                }
            }
            // 찾기 일치 전부(반투명 채움 · 선택 아래 · 이 행과 겹치는 구간만 · T-73).
            if !self.find_marks.is_empty() {
                let (ls, le) = (*start_idx, *start_idx + line_len);
                for &(a, e) in &self.find_marks {
                    if e <= ls || a >= le {
                        continue;
                    }
                    let (s0, s1) = (a.max(ls) - ls, e.min(le) - ls);
                    if s1 <= s0 {
                        continue;
                    }
                    let x0 = (dx + w.get(s0).copied().unwrap_or(0)).max(vx0);
                    let x1 = (dx + w.get(s1).copied().unwrap_or(0)).min(vx1);
                    if let (true, Some(r)) = (x1 > x0, clipv(Rect::new(x0, y + 1, x1 - x0, lh - 2)))
                    {
                        ctx.fill_round_rect_alpha(r, self.s(2), theme.warn, 0.28);
                    }
                }
            }
            // 동일 출현 외곽선(선택에 든 출현은 채움이 이미 그려졌으니 건너뜀) — 이 행에 **걸친** 출현을 행 범위로 잘라 그린다
            //   (여러 줄 바늘 · 접힌 자리에 걸친 출현 포함 · 줄바꿈 자리는 상자에 넣지 않는다 · 블록 안의 빈 줄 = 한 칸 폭).
            if let Some(nd) = &needle {
                let (ls, le) = (*start_idx, *start_idx + line_len);
                let row_occ: Vec<(usize, usize)> = match &occ_hit {
                    Some(v) => v
                        .iter()
                        .copied()
                        .filter(|&(a0, a1)| a0 <= le && a1 > ls)
                        .collect(),
                    None => {
                        let from = occ_found.len();
                        // 긴 줄의 가로 창은 창 안에서 시작하는 출현만(종전과 같다).
                        let mid = self.wrap && ls == row_start;
                        occ_scan_row(
                            tbuf,
                            nd,
                            &needle_nl,
                            line_str.chars(),
                            ls,
                            mid,
                            &mut occ_found,
                        );
                        occ_found[from..].to_vec()
                    }
                };
                for (a0, a1) in row_occ {
                    if sels.iter().any(|(a, e)| *a < a1 && a0 < *e) {
                        continue;
                    }
                    let (s0, s1) = (a0.max(ls) - ls, a1.min(le).saturating_sub(ls));
                    let (x0, x1) = if s1 > s0 {
                        (
                            dx + w.get(s0).copied().unwrap_or(0),
                            dx + w.get(s1).copied().unwrap_or(0),
                        )
                    } else if line_len == 0 && a0 < ls && a1 > ls {
                        // 블록 안의 빈 줄: 한 칸 폭으로 잇는다(선택 그리기의 줄바꿈 한 칸과 같은 폭).
                        (dx, dx + ctx.text_width(" "))
                    } else {
                        continue;
                    };
                    if x1 > x0 && x1 > vx0 && x0 < vx1 && y >= vy0 && y + lh <= vy1 {
                        // 상자 = 그 글자들의 **전진 폭 칸 그대로**(`text_prefix_widths` = 같은 글꼴·크기의 실측) · 좌우로 넓히지
                        //   않는다(종전 ±2px가 이웃 글자 칸을 침범 · nexa-sql 사용자 09-28) · 세로 = 행 전체 + 1 = 인접 행
                        //   상자와 선 공유.
                        let bx0 = x0.max(vx0);
                        let bx1 = x1.min(vx1);
                        let r = Rect::new(bx0, y, (bx1 - bx0).max(1), lh + 1);
                        self.paint_occurrence_box(ctx, theme, r);
                    }
                }
            }
            if empty && li == 0 {
                ctx.text(dx, ty, view, &self.placeholder, theme.text_dim);
            } else {
                // 글자별 색 = 구문 토큰 색 → 레인보우 괄호 덮어쓰기(같은 색 런으로 묶어 그린다).
                let lchars: Vec<char> = line_str.chars().collect();
                let mut colors: Vec<Color> = vec![theme.text; lchars.len()];
                // 긴 줄은 강조하지 않는다(줄 전체 토큰화가 페인트마다 돈다 · [`LONG_LINE`]).
                let hl = self.highlighter.as_ref().filter(|_| !long_row);
                // 강조는 생략해도 **줄 상태는 전진**시킨다(nexa-sql T-588 ⓒ) — 긴 줄 안에서 열리거나 닫힌 블록 주석을 뒤 줄이 알게.
                //   뒤에 그릴 행이 있을 때만(한 줄 문서 = 0) · 값은 줄 상태 캐시에서(그 줄 이상을 편집한 뒤에만 줄 전체를 다시 훑는다).
                if long_row
                    && rows_src.wrapped.is_none()
                    && li + 1 < n_rows.min(top + rows + extra_row)
                {
                    if let Some(h) = &self.highlighter {
                        hl_state = self.hl_line_end(h, &rows_src, li, hl_state);
                    }
                }
                if let Some(h) = hl {
                    if let Some(w) = rows_src.wrapped.as_deref().filter(|w| li < w.len()) {
                        // ★ 접기 모드(nexa-sql 사용자 11-14): 논리 줄 전체를 한 번 토큰화하고 조각은 자기 글자 몫만 쓴다 —
                        //   넘어간 조각도 줄 주석·문자열 색이 이어진다(`hl_state` = 이 논리 줄의 시작 상태).
                        if wrap_line.is_none_or(|(e, _)| li > e) {
                            let (f, e) = Self::wrap_line_rows(w, li);
                            hl_spans.clear();
                            h.line_spans(
                                &Self::wrap_line_text(w, f, e),
                                &mut hl_state,
                                &mut hl_spans,
                            );
                            wrap_kinds.clear();
                            for (n, k) in &hl_spans {
                                wrap_kinds.extend(std::iter::repeat_n(*k, *n));
                            }
                            wrap_line = Some((e, w[f].0));
                        }
                        let off = start_idx.saturating_sub(wrap_line.map_or(0, |l| l.1));
                        for (c, k) in colors.iter_mut().zip(wrap_kinds.iter().skip(off)) {
                            *c = k.color(theme);
                        }
                    } else {
                        hl_spans.clear();
                        h.line_spans(line_str, &mut hl_state, &mut hl_spans);
                        let mut ci = 0usize;
                        for (n, k) in &hl_spans {
                            let end = (ci + n).min(lchars.len());
                            for c in &mut colors[ci..end] {
                                *c = k.color(theme);
                            }
                            ci = end;
                        }
                    }
                }
                let (ls, le) = (*start_idx, *start_idx + lchars.len());
                let mut underline: Vec<(usize, Color)> = Vec::new();
                // ★ 객체 링크(T-256 · 94차): 구간마다 스타일 밑줄(정상/미확인 = 색·두께·모양) · 커서 아래 링크 = 글자도 그 색.
                let mut link_ul: Vec<(usize, usize, LinkStyle, Color)> = Vec::new();
                for &(a, e, ok) in &self.link_marks {
                    if a >= le || e <= ls {
                        continue;
                    }
                    let st = if ok {
                        self.link_style.0
                    } else {
                        self.link_style.1
                    };
                    let col = st
                        .color
                        .unwrap_or(if ok { theme.accent } else { theme.danger });
                    let (i0, i1) = (a.max(ls) - ls, e.min(le) - ls);
                    if self.link_hot == Some((a, e)) {
                        for c in &mut colors[i0..i1] {
                            *c = col;
                        }
                    }
                    if st.width > 0 && i1 > i0 {
                        link_ul.push((i0, i1, st, col));
                    }
                }
                if let Some(t) = pair_table.as_ref() {
                    if self.bracket_opts.rainbow {
                        for &(pos, depth, unmatched) in t.marks_in(ls, le) {
                            let i = pos - ls;
                            if unmatched {
                                if self.bracket_opts.unmatched {
                                    colors[i] = theme.danger;
                                    underline.push((i, theme.danger));
                                }
                            } else if !rainbow.is_empty() {
                                colors[i] = rainbow[(depth as usize) % rainbow.len()];
                            }
                        }
                    }
                    if let Some((o, c)) = cur_pair {
                        for pos in [o, c] {
                            if pos >= ls && pos < le {
                                underline.push((pos - ls, colors[pos - ls]));
                            }
                        }
                    }
                }
                let mut ci = 0usize;
                while ci < lchars.len() {
                    let col = colors[ci];
                    let mut end = ci + 1;
                    // 긴 줄은 띠 경계에서 런을 끊는다 — 띠 시작의 x가 정수라 띠마다 새로 그려야 글자 자리와 좌표가 맞는다(구간 시작은 띠 눈금).
                    while end < lchars.len()
                        && colors[end] == col
                        && (!long_row || end % LONG_LINE != 0)
                    {
                        end += 1;
                    }
                    let sx = dx + w.get(ci).copied().unwrap_or(0);
                    if sx < vx1 {
                        let seg: String = lchars[ci..end].iter().collect();
                        ctx.text(sx, ty, view, &seg, col);
                    }
                    ci = end;
                }
                for (i, col) in underline {
                    let x0 = dx + w.get(i).copied().unwrap_or(0);
                    let x1 = dx + w.get(i + 1).copied().unwrap_or(x0 + self.s(8));
                    let r = Rect::new(x0, ty + th - self.s(2), (x1 - x0).max(1), self.s(2));
                    if let Some(rr) = clipv(r) {
                        ctx.fill_rect(rr, col);
                    }
                }
                for (i0, i1, st, col) in link_ul {
                    let x0 = dx + w.get(i0).copied().unwrap_or(0);
                    let x1 = dx + w.get(i1).copied().unwrap_or(x0 + self.s(8));
                    self.draw_link_line(ctx, x0, x1, ty + th, st, col, &clipv);
                }
                // ★ 장식 층의 밑줄 · 물결(글자 위에 · 링크 밑줄과 같은 그리기 · docs/131).
                if !decos.is_empty() {
                    for l in decos.layers() {
                        let line = match l.style.kind {
                            DecoKind::Underline => LinkLine::Solid,
                            DecoKind::Squiggly => LinkLine::Wavy,
                            DecoKind::Fill | DecoKind::Outline => continue,
                        };
                        let (col, _) = Self::deco_color(l.style.color, theme);
                        let st = LinkStyle {
                            color: None,
                            width: 1,
                            line,
                        };
                        for (a, e) in Decorations::overlapping(l, ls, le) {
                            let (i0, i1) = (a.max(ls) - ls, e.min(le) - ls);
                            if i1 <= i0 {
                                continue;
                            }
                            let x0 = dx + w.get(i0).copied().unwrap_or(0);
                            let x1 = dx + w.get(i1).copied().unwrap_or(x0 + self.s(8));
                            self.draw_link_line(ctx, x0, x1, ty + th, st, col, &clipv);
                        }
                    }
                }
            }
            // 공백 표시(·/→/¶ · 선택 안 또는 전체 · 반투명 = 배경과 섞은 색).
            if self.whitespace.mode != WhitespaceMode::None && !empty {
                let ws = &self.whitespace;
                // 기준색 = 흐린 글자색(사용자 09-17: 잠시 글자색으로 바꿨다가 원래대로 — 진짜 원인은 설정 창 저장 결함이었다).
                let base = ws.color.unwrap_or(theme.text_dim);
                let col = base.lerp(theme.field_bg, 1.0 - ws.alpha.clamp(0.0, 1.0));
                let (ls, le) = (*start_idx, *start_idx + line_len);
                // ★ 선택 모드 = **모든 선택 구간**(열 선택 · Ctrl+D 다중 구간)을 본다 — 종전에는 주 구간(`sel`) 하나만 보아 열 선택에서
                //   마지막 캐럿 줄에만 표시됐다(nexa-sql 09-28). 줄끝 `¶`는 구간이 개행을 포함할 때만(열 선택은 개행을 안 담는다 = 의도).
                let all = ws.mode == WhitespaceMode::All;
                let in_ws = |idx: usize| all || sels.iter().any(|(a, e)| idx >= *a && idx < *e);
                let mut buf = [0u8; 4];
                for (ci, ch) in line_str.chars().enumerate() {
                    let idx = ls + ci;
                    if !in_ws(idx) {
                        continue;
                    }
                    let mark = match ch {
                        ' ' => ws.space,
                        '\t' => ws.tab,
                        _ => continue,
                    };
                    if mark == '\0' {
                        continue;
                    }
                    let mx = dx + w.get(ci).copied().unwrap_or(0);
                    if mx >= vx0 && mx < vx1 {
                        // ★ 표식은 **그 글자 칸 안에만**(nexa-sql 09-29: 정지점 직전의 좁은 탭에서 `→`가 다음 글자를 덮었다).
                        //   칸이 글리프보다 좁으면 글리프 대신 칸 폭의 가는 선(글자가 늘 우선).
                        let x1 = dx + w.get(ci + 1).copied().unwrap_or(mx + self.s(8));
                        let cell = (x1 - mx).max(1);
                        let s = mark.encode_utf8(&mut buf);
                        let gw = ctx.text_width(s);
                        if ch == '\t' && cell < gw {
                            let cy = ty + th / 2;
                            let pad = self.s(1).min(cell / 4);
                            if let Some(r) =
                                clipv(Rect::new(mx + pad, cy, (cell - pad * 2).max(1), 1))
                            {
                                ctx.fill_rect(r, col);
                            }
                        } else if let Some(clip) = clipv(Rect::new(mx, ty, cell, th)) {
                            ctx.text(mx, ty, clip, s, col);
                        }
                    }
                }
                // 줄끝 표시 — 이 행이 논리 줄의 끝(다음 글자가 '\n')일 때.
                // 이 행이 논리 줄의 끝인가 = 다음 행이 개행 하나를 건너 시작한다(접힌 나머지 행은 바로 이어진다).
                let ends_line = li + 1 < n_rows && rows_src.start(li + 1) == le + 1;
                if ws.eol != '\0' && in_ws(le) && ends_line {
                    let mx = dx + w.get(line_len).copied().unwrap_or(0);
                    if mx >= vx0 && mx < vx1 {
                        ctx.text(mx, ty, view, ws.eol.encode_utf8(&mut buf), col);
                    }
                }
            }
            // 줄 끝 인라인 라벨(북마크 라벨 등) — 논리 줄의 마지막 행 뒤 · 흐린 글 · 뷰 밖이면 생략.
            if !self.inline_labels.is_empty() {
                let le = *start_idx + line_len;
                let ends_line = li + 1 >= n_rows || rows_src.start(li + 1) == le + 1;
                if ends_line {
                    if let Some(n) = rows_src.logical_no(li, &logical_starts) {
                        if let Some((_, lab)) = self.inline_labels.iter().find(|(l, _)| *l == n) {
                            let lx = dx + w.get(line_len).copied().unwrap_or(0) + self.s(16);
                            if lx < vx1 {
                                let col = theme.text_dim.lerp(theme.field_bg, 0.25);
                                ctx.text(lx.max(vx0), ty, view, lab, col);
                            }
                        }
                    }
                }
            }
            // 조합 구간 밑줄(nexa-sql T-589) — 한 줄 상자와 같은 문법(흐린 글 색 · 1 px · 글자 바로 아래). 조합 글 = 표시 글의
            //   [caret_i, disp_caret) · 이 행에 걸친 몫만, 글자를 그릴 때 쓴 좌표 `w`를 그대로 쓴다(접혀 두 행에 걸치면 행마다 ·
            //   긴 줄의 보이는 구간 밖 = 좌표 없음 = 그리지 않는다).
            if preedit_n > 0 {
                let a = caret_i.max(*start_idx);
                let e = disp_caret.min(*start_idx + line_len);
                if a < e {
                    if let (Some(&xa), Some(&xe)) = (w.get(a - *start_idx), w.get(e - *start_idx)) {
                        let (ux0, ux1) = ((dx + xa).max(vx0), (dx + xe).min(vx1));
                        if ux1 > ux0 {
                            if let Some(r) =
                                clipv(Rect::new(ux0, ty + th, ux1 - ux0, self.s(1).max(1)))
                            {
                                ctx.fill_rect(r, theme.text_dim);
                            }
                        }
                    }
                }
            }
            // 캐럿 — 이 줄에 있는 캐럿 전부(다중 커서 · 포커스·깜빡임 위상).
            if (self.base.focused && ctx.caret_on()) || (!self.base.focused && self.idle_caret) {
                for &(cl, c) in &caret_rows {
                    if cl != li {
                        continue;
                    }
                    // 긴 줄은 보이는 구간의 좌표만 있다 — 캐럿이 구간 밖(앞 · 뒤)이면 화면 밖이므로 그리지 않는다(종전: 없는 좌표를
                    //   0으로 읽어 줄 첫머리에 가짜 캐럿 · nexa-sql T-555).
                    let Some(&px) = c.checked_sub(*start_idx).and_then(|col| w.get(col)) else {
                        continue;
                    };
                    let cx = dx + px;
                    if cx >= vx0 && cx <= vx1 {
                        // 캐럿은 글자와 같은 `ty`(행 가운데)에서 — 행 위(`y`)에 두면 글자가 캐럿보다 (lh−th)/2 아래로 보인다
                        //   (nexa-sql 조건 바 10-07 "플레이스홀더가 캐럿보다 약간 아래").
                        if let Some(r) = clipv(Rect::new(cx, ty, self.s(2).max(2), th)) {
                            ctx.fill_rect(
                                r,
                                if self.base.focused {
                                    theme.text
                                } else {
                                    theme.text_dim
                                },
                            );
                        }
                    }
                }
            }
            lay.push(MlLine {
                top: y,
                start_idx: *start_idx,
                row_start,
                xs: w.iter().map(|px| dx + px).collect(),
            });
        }
        // 이번에 찾았으면 다음 그리기를 위해 둔다(겹쳐 찾은 것은 하나로).
        if let (Some(k), None) = (occ_key, &occ_hit) {
            occ_found.sort_unstable();
            occ_found.dedup();
            *self.occ_cache.borrow_mut() = Some((k, Rc::new(occ_found)));
        }
        drop(lay);
        self.lay_rev.set(self.edit.rev());
        // ★ 미니맵(스크롤바 아래 · 팝업 아래) — 캐시 비트맵 블릿 + 선택/동일 출현 점 + 뷰포트 상자 · 자동 숨김이면 활동 뒤 잠깐만(자리는 남김).
        if band.w > 0 && self.minimap_shown() {
            let mm_cw = self.s(1).max(1);
            let colors = [
                theme.text.0,
                theme.field_bg.0,
                theme.syn_keyword.0,
                theme.syn_string.0,
                theme.syn_comment.0,
                theme.syn_number.0,
            ];
            let cols = (band.w / mm_cw).max(1) as usize;
            // 띠에 보이는 행만 꺼낸다(갭에 걸친 줄 하나만 새 문자열 · 나머지는 빌린다).
            let window_own: Vec<(usize, std::borrow::Cow<'_, str>)> = (mm_start.min(n_rows)
                ..(mm_start + mm_rows).min(n_rows))
                .map(|i| rows_src.get(i))
                .collect();
            let window_refs: Vec<(usize, &str)> =
                window_own.iter().map(|(s, l)| (*s, l.as_ref())).collect();
            let window: &[(usize, &str)] = &window_refs;
            let mm_wrap = rows_src
                .wrapped
                .as_deref()
                .map(|w| (w, mm_start.min(n_rows)));
            let mm_head = mm_wrap.map_or(0u32, |(w, s)| {
                if s >= w.len() {
                    return 0;
                }
                let (f, _) = Self::wrap_line_rows(w, s);
                let h = w[f..s]
                    .iter()
                    .fold(0u64, |a, r| a.rotate_left(7) ^ row_hash(r.1));
                u32::try_from(h & 0xFFFF_FFFF).unwrap_or(0)
            });
            // 창 안의 줄이 바뀌었는가(변경 기록) — 앞 `cols`글자 밖의 편집도 아래 행의 색(블록 주석 이어짐)을 바꾼다. 바뀐 줄 묶음의
            //   **다음 줄을 시작할 때의 구문 상태**를 열쇠에 섞는다: 그 상태가 그대로면 아래 행의 색도 그대로라 다시 그리지 않는다
            //   (긴 줄 끝에서 글자를 칠 때마다 미니맵을 다시 만들지 않는다 · 다음 줄이 창 밖이면 볼 것도 없다). 묶음 안 행의 글은
            //   `hash`가, 창 위의 편집은 `hl_state`와 `hash`(줄이 밀림)가 잡는다. 접기 모드는 행 ≠ 줄이라 종전 그대로.
            let mm_tail = {
                let (ep, seq, mut tail) = self.minimap_tail.get();
                if let (Some(h), None) = (&self.highlighter, &rows_src.wrapped) {
                    let (w0, w1) = (mm_start, (mm_start + mm_rows).min(n_rows));
                    let changes = (ep == tbuf.epoch())
                        .then(|| tbuf.changes_since(seq))
                        .flatten()
                        .map(|it| it.map(|ch| ch.first + ch.inserted).collect::<Vec<_>>());
                    match changes {
                        Some(list) => {
                            let mut mixed: Option<u64> = None;
                            for next in list.into_iter().filter(|l| (w0..w1).contains(l)) {
                                let st = self.hl_line_start_cached(h, &rows_src, next);
                                let m = mixed.get_or_insert(0xcbf2_9ce4_8422_2325);
                                for v in [next as u64, st.map_or(u64::MAX, u64::from)] {
                                    *m = (*m ^ v).wrapping_mul(0x0100_0000_01b3);
                                }
                                // 상태를 알 수 없으면(캐시가 이 프레임 것이 아님) 늘 다시 그리게 번호를 섞는다.
                                if st.is_none() {
                                    *m ^= tail.wrapping_add(1);
                                }
                            }
                            if let Some(m) = mixed {
                                tail = m;
                            }
                        }
                        // 기록이 끊겼다(세대가 바뀜 · 기록이 버려짐) — 한 번 다시 그린다.
                        None => tail = tail.wrapping_mul(31).wrapping_add(1),
                    }
                }
                self.minimap_tail
                    .set((tbuf.epoch(), tbuf.change_seq(), tail));
                tail
            };
            let key = MinimapKey {
                start: mm_start,
                rows: mm_rows,
                w: band.w,
                h: (mm_rows as i32 * mm_row_h).max(1),
                row_h: mm_row_h,
                cw: mm_cw,
                hash: Self::minimap_hash(window, cols, self.tab_size),
                // 접기 모드: 띠 첫 행이 이어지는 조각이면 띠 밖에 있는 앞 조각들의 글도 색을 정한다 → 열쇠에 섞는다.
                hl_state: mm_hl_state ^ mm_head,
                tail: mm_tail,
                has_hl: self.highlighter.is_some(),
                colors,
            };
            ctx.fill_rect(band, theme.field_bg);
            ctx.fill_rect(Rect::new(band.x, band.y, 1, band.h), theme.border);
            {
                let mut cache = self.minimap_cache.borrow_mut();
                if cache.as_ref().is_none_or(|c| c.key != key) {
                    let end_state = |row: usize, st: u32| {
                        self.highlighter
                            .as_ref()
                            .map_or(st, |h| self.hl_line_end(h, &rows_src, row, st))
                    };
                    let img =
                        self.minimap_raster(window, &key, theme, mm_hl_state, mm_wrap, &end_state);
                    *cache = Some(MinimapCache { key, img });
                    self.minimap_builds
                        .set(self.minimap_builds.get().wrapping_add(1));
                }
                if let Some(c) = cache.as_ref() {
                    // 부분 행 오프셋(띠 스크롤 px의 행 나머지)만큼 위로 밀어 찍는다.
                    ctx.image(band.x, band.y - mm_off % mm_row_h, &c.img, band);
                }
            }
            // 선택 구간·동일 출현 = 강조색 점(창 안 행만 · 매 프레임 · 캐시 밖).
            let mm_x = |col: usize| band.x + (col.min(cols) as i32) * mm_cw;
            let mm_y = |row: usize| band.y + (row as i32) * mm_row_h - mm_off;
            let ts = usize::from(self.tab_size.max(1));
            // ★ 저장 뒤 수정 줄(docs/46 2-4): 기준선이 있고 켜져 있을 때만 한 번 계산(줄 번호 오름차순 정렬 → 행마다 이진 탐색).
            let diffs: Vec<(usize, DiffKind)> = if self.minimap_diff && self.baseline.is_some() {
                let mut d = self.diff_marks();
                d.sort_by_key(|(l, _)| *l);
                d
            } else {
                Vec::new()
            };
            // ★ git 변경 줄(docs/46 2-3): 둘째 기준선이 있고 켜져 있을 때만 · 정렬 뒤 이진 탐색.
            let gits: Vec<(usize, DiffKind)> = if self.minimap_git && self.git_baseline.is_some() {
                let mut g = self.git_marks();
                g.sort_by_key(|(l, _)| *l);
                g
            } else {
                Vec::new()
            };
            for (wi, (start_idx, line_str)) in window.iter().enumerate() {
                let row = mm_start + wi;
                let y = mm_y(row);
                if y + mm_row_h <= band.y || y >= band.bottom() {
                    continue;
                }
                let line_len = line_str.chars().count();
                let (ls, le) = (*start_idx, *start_idx + line_len);
                // 문자 인덱스 → 표시 열(탭 확장) — 선택/출현이 있는 행만 센다.
                let has_sel = sels.iter().any(|&(a, e)| a < le + 1 && e > ls);
                let has_find =
                    self.minimap_find && self.find_marks.iter().any(|&(a, e)| a < le + 1 && e > ls);
                // 오류 줄 = 이 행이 속한 논리 줄(행 시작 인덱스 기준).
                let is_err = !self.minimap_errors.is_empty() && {
                    let li = if self.wrap {
                        logical_starts
                            .partition_point(|&st| st <= *start_idx)
                            .saturating_sub(1)
                    } else {
                        row
                    };
                    self.minimap_errors.contains(&li)
                };
                let mark = if self.minimap_marks.is_empty() {
                    None
                } else {
                    let li = if self.wrap {
                        logical_starts
                            .partition_point(|&st| st <= *start_idx)
                            .saturating_sub(1)
                    } else {
                        row
                    };
                    self.minimap_marks
                        .iter()
                        .find(|(l, _)| *l == li)
                        .map(|(_, c)| *c)
                };
                // 저장 뒤 수정 줄(2-4): 이 행의 논리 줄에 diff 표식이 있는가(이진 탐색).
                let diff = if diffs.is_empty() {
                    None
                } else {
                    let li = if self.wrap {
                        logical_starts
                            .partition_point(|&st| st <= *start_idx)
                            .saturating_sub(1)
                    } else {
                        row
                    };
                    diffs
                        .binary_search_by_key(&li, |(l, _)| *l)
                        .ok()
                        .map(|i| diffs[i].1)
                };
                // git 변경 줄(2-3): 같은 논리 줄 계산 · 이진 탐색.
                let git = if gits.is_empty() {
                    None
                } else {
                    let li = if self.wrap {
                        logical_starts
                            .partition_point(|&st| st <= *start_idx)
                            .saturating_sub(1)
                    } else {
                        row
                    };
                    gits.binary_search_by_key(&li, |(l, _)| *l)
                        .ok()
                        .map(|i| gits[i].1)
                };
                if !has_sel
                    && needle.is_none()
                    && !has_find
                    && !is_err
                    && mark.is_none()
                    && diff.is_none()
                    && git.is_none()
                {
                    continue;
                }
                let lchars: Vec<char> = line_str.chars().collect();
                let mut colv = Vec::with_capacity(lchars.len() + 1);
                let mut col = 0usize;
                colv.push(0);
                for &c in &lchars {
                    col += if c == '\t' {
                        Self::tab_cells(ts, col, self.tab_stops)
                    } else {
                        1
                    };
                    colv.push(col);
                }
                // 선택 = 강조색 · 같은 값의 다른 출현 = 외곽선 색(기본 warn 계열로 구분 · 사용자 09-17 "다중 선택과 선택 대상은 다르게").
                let occ_color = self.occ_style.line.unwrap_or(theme.warn);
                let dot =
                    |ctx: &mut dyn DrawCtx, c0: usize, c1: usize, color: Color, alpha: f32| {
                        let (x0, x1) = (mm_x(c0), mm_x(c1).max(mm_x(c0) + mm_cw));
                        let r = Rect::new(x0, y, x1 - x0, mm_row_h).intersection(&band);
                        if !r.is_empty() {
                            ctx.fill_rect_alpha(r, color, alpha);
                        }
                    };
                if is_err {
                    // 오류 줄: 행 전체 옅은 danger + 오른쪽 가장자리 2px 점(화면 밖이어도 보이게).
                    dot(ctx, 0, cols, theme.danger, 0.35);
                    let edge =
                        Rect::new(band.right() - mm_cw.max(2) - 1, y, mm_cw.max(2), mm_row_h)
                            .intersection(&band);
                    if !edge.is_empty() {
                        ctx.fill_rect(edge, theme.danger);
                    }
                } else if let Some(c) = mark {
                    // 표식 줄(북마크): 행 전체 아주 옅게 + 오른쪽 가장자리 점(오류와 같은 자리 · 오류가 우선).
                    dot(ctx, 0, cols, c, 0.18);
                    let edge =
                        Rect::new(band.right() - mm_cw.max(2) - 1, y, mm_cw.max(2), mm_row_h)
                            .intersection(&band);
                    if !edge.is_empty() {
                        ctx.fill_rect(edge, c);
                    }
                }
                // ★ 저장 뒤 수정 줄(docs/46 2-4): 왼쪽 가장자리 — 추가 = ok · 수정 = warn(2px 점) · 위에서 삭제 = danger 가는 선(행 위 경계).
                //   오른쪽 가장자리(오류·북마크)와 겹치지 않는다.
                if let Some(k) = diff {
                    let w = mm_cw.max(2);
                    match k {
                        DiffKind::Added | DiffKind::Modified => {
                            let c = if matches!(k, DiffKind::Added) {
                                theme.ok
                            } else {
                                theme.warn
                            };
                            let edge = Rect::new(band.x + 1, y, w, mm_row_h).intersection(&band);
                            if !edge.is_empty() {
                                ctx.fill_rect(edge, c);
                            }
                        }
                        DiffKind::DeletedAbove => {
                            let line = Rect::new(band.x + 1, y, w * 2, 1).intersection(&band);
                            if !line.is_empty() {
                                ctx.fill_rect(line, theme.danger);
                            }
                        }
                    }
                }
                // ★ git 변경 줄(docs/46 2-3): 저장 diff 열의 **오른쪽 안쪽 열** — 추가 = ok · 수정 = accent · 위에서 삭제 = danger 가는 선.
                if let Some(k) = git {
                    let w = mm_cw.max(2);
                    let x = band.x + 1 + w + 1;
                    match k {
                        DiffKind::Added | DiffKind::Modified => {
                            let c = if matches!(k, DiffKind::Added) {
                                theme.ok
                            } else {
                                theme.accent
                            };
                            let edge = Rect::new(x, y, w, mm_row_h).intersection(&band);
                            if !edge.is_empty() {
                                ctx.fill_rect(edge, c);
                            }
                        }
                        DiffKind::DeletedAbove => {
                            let line = Rect::new(x, y, w * 2, 1).intersection(&band);
                            if !line.is_empty() {
                                ctx.fill_rect(line, theme.danger);
                            }
                        }
                    }
                }
                if has_find {
                    for &(a, e) in &self.find_marks {
                        let (s0, s1) = (a.max(ls), e.min(le));
                        if s1 > s0 {
                            dot(ctx, colv[s0 - ls], colv[s1 - ls], theme.ok, 0.55);
                        }
                    }
                }
                if has_sel {
                    for &(a, e) in &sels {
                        let (s0, s1) = (a.max(ls), e.min(le));
                        if s1 >= s0 && (s1 > s0 || (e > le && a <= le)) {
                            let c1 = if e > le {
                                colv[line_len] + 1
                            } else {
                                colv[s1 - ls]
                            };
                            dot(ctx, colv[s0 - ls], c1, theme.accent, 0.6);
                        }
                    }
                }
                if let Some(nd) = &needle {
                    // 본문과 같은 판정(걸친 출현을 이 행 범위로 자른다 · 접힌 조각의 앞 후보는 보지 않는다 = 행 수가 많다).
                    let mut hits: Vec<(usize, usize)> = Vec::new();
                    occ_scan_row(
                        tbuf,
                        nd,
                        &needle_nl,
                        lchars.iter().copied(),
                        ls,
                        false,
                        &mut hits,
                    );
                    for (a0, a1) in hits {
                        if sels.iter().any(|(a, e)| *a < a1 && a0 < *e) {
                            continue;
                        }
                        let (s0, s1) = (a0.max(ls), a1.min(le));
                        if s1 > s0 {
                            dot(ctx, colv[s0 - ls], colv[s1 - ls], occ_color, 0.45);
                        } else if line_len == 0 && a0 < ls && a1 > ls {
                            dot(ctx, colv[0], colv[0] + 1, occ_color, 0.45);
                        }
                    }
                }
            }
            // ★ T-110 3-4(nexa-sql 10-31): 섹션 헤더 라벨 — 그 논리 줄의 첫 행 자리에 작은 글자(Status 글꼴 -1px · 옅은 배경 띠 ·
            //   줄 위 가는 선 · 띠 안 clip · 뷰포트 상자 아래).
            if !self.minimap_sections.is_empty() {
                ctx.select_font_sized(FontSlot::Status, false, -1.0);
                let th = ctx.text_height();
                for (li, label) in &self.minimap_sections {
                    let row = if self.wrap {
                        let Some(&st) = logical_starts.get(*li) else {
                            continue;
                        };
                        match window.iter().position(|(s, _)| *s == st) {
                            Some(wi) => mm_start + wi,
                            None => continue,
                        }
                    } else {
                        *li
                    };
                    if row < mm_start || row >= mm_start + window.len() {
                        continue;
                    }
                    let y = mm_y(row);
                    let h = th.max(mm_row_h);
                    let r = Rect::new(band.x + 1, y - (h - mm_row_h) / 2, band.w - 1, h)
                        .intersection(&band);
                    if r.is_empty() {
                        continue;
                    }
                    // 코드 줄무늬 위에 겹치므로 배경은 거의 불투명 · 글자는 본문색(협업 31차 관찰 · 가독성).
                    ctx.fill_rect_alpha(r, theme.field_bg, 0.92);
                    ctx.fill_rect(Rect::new(r.x, y.max(r.y), r.w, 1), theme.text_dim);
                    ctx.text(r.x + self.s(3), r.y, r, label, theme.text);
                }
                ctx.select_font(FontSlot::Base, false);
            }
            // 뷰포트 상자 — 지금 보이는 행 범위(픽셀 잔여 반영) · 반투명 채움 + 테두리 · hover 시 진하게.
            let hov = self.minimap_hover.value().clamp(0.0, 1.0);
            let vy = band.y
                + ((top as i64 * i64::from(lh) + i64::from(rem)) * i64::from(mm_row_h)
                    / i64::from(lh.max(1))) as i32
                - mm_off;
            let vh = (rows as i32 * mm_row_h).min(band.h);
            let vbox = Rect::new(band.x + 1, vy, band.w - 1, vh).intersection(&band);
            if !vbox.is_empty() && (!self.minimap_viewport_hover || hov > 0.0 || self.minimap_drag)
            {
                // Sublime식: 테두리 없는 회색 반투명 상자(hover 시 조금 진하게) · 색/알파/테두리는 설정.
                let (color, alpha, border) = self.minimap_box;
                let c = color.unwrap_or(Color(0x0080_8080));
                let a = alpha.unwrap_or(0.18);
                ctx.fill_rect_alpha(vbox, c, (a + 0.10 * hov).min(1.0));
                if border {
                    ctx.stroke_round_rect_alpha(vbox, 0, c, 1.0, (a * 2.5 + 0.2 * hov).min(1.0));
                }
            }
        } else {
            self.minimap_cache.replace(None);
        }
        // 스크롤바 오버레이(08-18 · 대화 입력창과 동일) — 상하+좌우 · 자동 숨김. 가로 범위 = `ml_bars_w`(= max_hs + b.w · on_event와 같은 값).
        self.ml_bars.paint(
            ctx,
            theme,
            b,
            self.ml_bars_w.get().max(b.w),
            content_h.max(b.h),
            hs,
            (top as i32) * lh + rem,
            self.base.scale,
        );
        if !self.popup_deferred {
            self.paint_popup(ctx, theme);
        }
        ctx.set_tab_origin(None);
    }
}

impl TextBox {
    /// 조합 중 음절을 확정(본문에 넣고 preedit을 비운다).
    fn hangul_flush(&mut self, inv: &mut Invalidations) {
        if let Some(c) = self.hangul.flush() {
            // 본문에 **먼저** 넣고 preedit을 비운다 — 조합 시작이 선택을 지우며 연 되돌리기 묶음(`EditState::set_preedit` · 10-10)에
            //   확정 글자가 함께 들어가 ⌘Z 한 번에 선택분이 돌아온다. 한 호출 안이라 화면 순서는 같다.
            self.on_event_core(&InputEvent::Char { c, now_ms: 0 }, inv);
            self.set_preedit("", inv);
        }
    }

    /// ★ 조합 중 음절을 **명령 앞에서** 확정한다(nexa-sql 09-27 IME 전수 조사): 키맵 명령(저장·실행·복사…)은 호스트가 바로
    /// 실행하고 이 상자에는 사건이 오지 않아, 앱 조합 모드에서 ⌘S/⌘R을 누르면 조합 중인 음절이 본문에 없는 채로 저장·실행됐다.
    /// 시스템 IME가 ⌘ 조합 앞에서 조합을 확정하는 것과 같게. 확정한 것이 있으면 `true`(호스트가 다시 그린다).
    pub fn commit_composition(&mut self, inv: &mut Invalidations) -> bool {
        if !self.hangul.is_composing() {
            return false;
        }
        self.hangul_flush(inv);
        true
    }

    /// ★ **시스템 IME**의 조합 글(preedit)을 그 자리에서 본문에 확정한다(nexa-sql 11-15 "AI 작성 상자에서 Enter = 마지막 음절이
    /// 빠진 채 전송"): 호스트가 Enter를 가로채 바로 보내는 상자는 OS의 확정(`Ime::Commit`)이 **키 뒤에** 오면 조합 중 음절을
    /// 놓친다. 확정한 글을 돌려주므로 호스트는 뒤따라 오는 같은 `Ime::Commit`을 한 번 버려 두 번 들어가지 않게 한다.
    /// 앱 조합 중([`Self::commit_composition`] 몫)이거나 조합 글이 없으면 `None`.
    pub fn commit_preedit(&mut self, inv: &mut Invalidations) -> Option<String> {
        if self.hangul.is_composing() || self.edit.preedit().is_empty() {
            return None;
        }
        let pre = self.edit.preedit().to_string();
        // 본문에 먼저 넣고 preedit을 비운다(`hangul_flush`와 같은 순서 = 조합 시작이 연 되돌리기 묶음에 함께).
        for c in pre.chars().filter(|c| !c.is_control()) {
            self.on_event_core(&InputEvent::Char { c, now_ms: 0 }, inv);
        }
        self.set_preedit("", inv);
        self.ime_late_note(&pre);
        Some(pre)
    }

    /// 뒤늦게 올 확정 글을 적어 둔다([`Self::ime_late`] · 1초 안 · 한 번).
    fn ime_late_note(&mut self, pre: &str) {
        let rest: std::collections::VecDeque<char> =
            pre.chars().filter(|c| !c.is_control()).collect();
        self.ime_late = (!rest.is_empty()).then(|| (rest, std::time::Instant::now(), false));
    }

    /// 이 글자가 이미 처리한 조합 글의 뒤늦은 확정이면 참(버린다). 무장 전(`set_preedit("")`가 아직 안 옴)에는 건드리지 않고,
    /// 무장 뒤 다른 글자가 오거나 1초가 지났으면 기록을 지운다.
    fn ime_late_swallow(&mut self, c: char) -> bool {
        let Some((rest, at, armed)) = &mut self.ime_late else {
            return false;
        };
        if !*armed {
            return false;
        }
        if at.elapsed() < std::time::Duration::from_secs(1) && rest.front() == Some(&c) {
            rest.pop_front();
            if rest.is_empty() {
                self.ime_late = None;
            }
            return true;
        }
        self.ime_late = None;
        false
    }

    /// 조합기의 미리보기를 preedit 표시에 맞춘다.
    fn hangul_sync_preedit(&mut self, inv: &mut Invalidations) {
        let pre = self.hangul.preview().map(String::from).unwrap_or_default();
        self.set_preedit(&pre, inv);
        inv.push(self.base.bounds);
    }

    /// 앱 조합 경로 — `true` = 이 사건을 조합기가 먹었다(평소 경로로 보내지 않는다).
    /// 규칙(nexa-beep docs/27 · 탐색기 타입어헤드와 같은 조합기): 자모 = 조합 · 조합 중 Backspace = 자모 단위 ·
    /// 자모가 아닌 글자·이동·Enter·클릭·붙여넣기·되돌리기 등 = **먼저 확정**한 뒤 평소대로 · 마우스 이동·휠·빈 preedit은 조합 유지.
    fn hangul_event(&mut self, ev: &InputEvent, inv: &mut Invalidations) -> bool {
        match *ev {
            InputEvent::Char { c, now_ms } if crate::hangul::is_jamo(c) && self.base.focused => {
                let out = self.hangul.feed(c);
                if !out.is_empty() {
                    // 확정 글자가 나왔다 — 본문에 먼저 넣고 preedit을 비운다(되돌리기 묶음 규칙 = `hangul_flush`와 같다 · 10-10).
                    for ch in out.chars() {
                        self.on_event_core(&InputEvent::Char { c: ch, now_ms }, inv);
                    }
                    self.set_preedit("", inv);
                }
                self.hangul_sync_preedit(inv);
                true
            }
            // Backspace는 `Char('\u{8}')`로 온다 — 조합 중이면 자모 단위로 뗀다.
            InputEvent::Char { c: '\u{8}', .. } if self.hangul.is_composing() => {
                self.hangul.backspace();
                self.hangul_sync_preedit(inv);
                true
            }
            InputEvent::MouseMove { .. } | InputEvent::Wheel { .. } | InputEvent::HWheel { .. } => {
                false
            }
            _ => {
                if self.hangul.is_composing() {
                    self.hangul_flush(inv);
                }
                false
            }
        }
    }

    fn on_event_core(&mut self, ev: &InputEvent, inv: &mut Invalidations) {
        let before = self.edit.undo_len();
        // ↑/↓(수식키 없이 · Shift 확장 포함)만 목표 x를 이어 쓴다 — 그 밖의 입력(←/→·Home/End·클릭·타이핑·휠은 제외)은 목표를 비운다.
        let vertical = matches!(
            ev,
            InputEvent::Key {
                key: Key::Up | Key::Down,
                primary: false,
                ..
            }
        );
        let scrolling = matches!(
            ev,
            InputEvent::Wheel { .. } | InputEvent::HWheel { .. } | InputEvent::MouseMove { .. }
        );
        if !vertical && !scrolling {
            self.goal_x = None;
            self.goal_col = None;
        }
        self.on_event_inner(ev, inv);
        // 편집이 있었으면(되돌리기 스택 변화 · 붙여넣기/삭제/타이핑 전부) 줄 변경 표시를 다시 계산(페인트에서).
        if self.changed || self.edit.undo_len() != before {
            if self.baseline.is_some() {
                self.diff_dirty.set(true);
            }
            self.pairs_dirty.set(true);
        }
        // 캐럿이 자동 들여쓰기 줄을 떠났으면 비운다(docs/49 §3 · Char/Enter는 자기 자리에서 처리).
        if self.multiline
            && self.auto_ws_line.is_some()
            && matches!(ev, InputEvent::Key { .. } | InputEvent::MouseDown { .. })
        {
            self.trim_auto_ws();
        }
    }
}

/// ★ 한글 앱 조합 스위치(프로세스 전역 · 기본 끔): 호스트가 IME를 끄고 raw 자모를 보내는 환경에서 켠다 —
/// macOS 한글 입력 소스에서 winit이 ① 첫 키를 IME 활성화 전에 자모로 흘리고 ② 조합 확정 직후 첫 1바이트 글자를 삼키는
/// 문제(nexa-beep H-14·H-26 · nexa-sql T-139)를 IME를 거치지 않는 것으로 피한다. Windows/Linux는 켜지 않는다.
static HANGUL_APP_COMPOSE: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

#[cfg(test)]
thread_local! {
    /// 테스트에서는 스레드별 스위치(병렬 테스트가 서로의 전역 값을 보지 않게).
    static HANGUL_APP_COMPOSE_T: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// [`HANGUL_APP_COMPOSE`] 설정(호스트가 입력 소스에 따라 바꾼다 · 상자마다 배선하지 않는다 — nexa-dlg의 상자도 같이).
pub fn set_hangul_app_compose(on: bool) {
    #[cfg(test)]
    HANGUL_APP_COMPOSE_T.with(|c| c.set(on));
    HANGUL_APP_COMPOSE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// ★ 연속 클릭 정책(nexa-sql 09-26 · 사용자 "더블/트리플 클릭 동작과 `_` 포함 여부를 설정으로"): 프로세스 전역 — 편집기·셀 편집기·패널 상자가
/// 한 규칙을 따른다(상자마다 배선하지 않는다 · 앱 조합 스위치와 같은 꼴). 기본 = 더블 단어 · 트리플 줄 · `_`는 단어의 일부.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClickAction {
    /// 아무것도 안 함(캐럿만).
    None,
    /// 단어 선택(`_` 포함 여부 = [`word_underscore`]).
    Word,
    /// 줄 선택(단일행 상자 = 전체).
    Line,
    /// 전체 선택.
    All,
}

impl ClickAction {
    #[must_use]
    pub fn parse(s: &str) -> Option<ClickAction> {
        Some(match s {
            "none" => ClickAction::None,
            "word" => ClickAction::Word,
            "line" => ClickAction::Line,
            "all" => ClickAction::All,
            _ => return None,
        })
    }
    const fn code(self) -> u8 {
        match self {
            ClickAction::None => 0,
            ClickAction::Word => 1,
            ClickAction::Line => 2,
            ClickAction::All => 3,
        }
    }
    const fn from_code(c: u8) -> ClickAction {
        match c {
            0 => ClickAction::None,
            1 => ClickAction::Word,
            3 => ClickAction::All,
            _ => ClickAction::Line,
        }
    }
}

#[cfg(not(test))]
static CLICK_POLICY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x0001_0201);
#[cfg(test)]
thread_local! {
    static CLICK_POLICY_T: std::cell::Cell<u32> = const { std::cell::Cell::new(0x0001_0201) };
}

/// 더블/트리플 클릭 뒤 드래그 단위([`TextBox::apply_drag_unit`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DragUnit {
    Word,
    Line,
}

/// 더블클릭 선택의 글자 부류(Sublime 규칙 · [`TextBox::select_word_at`]) — 줄 바꿈은 어느 묶음에도 안 든다.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WordClass {
    Word,
    Space,
    Punct,
    Newline,
}

fn word_class(c: char, underscore: bool) -> WordClass {
    if c == '\n' || c == '\r' {
        WordClass::Newline
    } else if c.is_whitespace() {
        WordClass::Space
    } else if c.is_alphanumeric() || (c == '_' && underscore) {
        WordClass::Word
    } else {
        WordClass::Punct
    }
}

/// 연속 클릭 정책 설정 — `dbl` = 더블클릭 · `triple` = 트리플클릭 · `underscore` = `_`를 단어 구성 문자로 볼지.
pub fn set_click_policy(dbl: ClickAction, triple: ClickAction, underscore: bool) {
    let v = (u32::from(underscore) << 16) | (u32::from(triple.code()) << 8) | u32::from(dbl.code());
    #[cfg(test)]
    CLICK_POLICY_T.with(|c| c.set(v));
    #[cfg(not(test))]
    CLICK_POLICY.store(v, std::sync::atomic::Ordering::Relaxed);
}

fn click_policy_raw() -> u32 {
    #[cfg(test)]
    {
        CLICK_POLICY_T.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        CLICK_POLICY.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// 지금 정책 `(더블, 트리플)`.
#[must_use]
pub fn click_policy() -> (ClickAction, ClickAction) {
    let v = click_policy_raw();
    (
        ClickAction::from_code((v & 0xFF) as u8),
        ClickAction::from_code(((v >> 8) & 0xFF) as u8),
    )
}

/// `_`가 단어의 일부인가(더블클릭 단어 선택).
#[must_use]
pub fn word_underscore() -> bool {
    (click_policy_raw() >> 16) & 1 == 1
}

/// 지금 앱 조합이 켜져 있는가.
#[must_use]
pub fn hangul_app_compose() -> bool {
    #[cfg(test)]
    return HANGUL_APP_COMPOSE_T.with(std::cell::Cell::get);
    #[cfg(not(test))]
    HANGUL_APP_COMPOSE.load(std::sync::atomic::Ordering::Relaxed)
}

impl Control for TextBox {
    fn base(&self) -> &ControlBase {
        &self.base
    }
    fn base_mut(&mut self) -> &mut ControlBase {
        &mut self.base
    }
    /// 포커스를 잃으면 조합 중 음절을 확정한다(앱 조합 · 조합이 다른 상자로 새지 않게).
    fn set_focused(&mut self, on: bool) {
        if !on && self.hangul.is_composing() {
            let mut inv = Invalidations::default();
            self.hangul_flush(&mut inv);
        }
        self.base.focused = on;
    }
}

impl TextBox {
    fn on_event_inner(&mut self, ev: &InputEvent, inv: &mut Invalidations) {
        // hover 목표(단일 행만) — 밝기는 `tick`이 옮긴다. 미니맵 뷰포트 상자도 같은 부품(띠 위 = 진하게).
        if let InputEvent::MouseMove { x, y } = *ev {
            self.hover
                .set(!self.multiline && self.base.bounds.contains(Point { x, y }));
            let band = self.minimap_rect.get();
            self.minimap_hover
                .set(self.minimap_drag || (!band.is_empty() && band.contains(Point { x, y })));
        }
        // 미니맵 위 우클릭 = 편집 메뉴 없음(캐럿·선택 대상이 아니다).
        if let InputEvent::RightDown { x, y } = *ev {
            let band = self.minimap_rect.get();
            if !self.ctx_menu.is_open() && !band.is_empty() && band.contains(Point { x, y }) {
                return;
            }
        }
        // 우클릭 편집 메뉴가 열려 있으면 가장 먼저 먹는다(팝업 최상위).
        if self.ctx_menu.is_open() {
            let menu_rect = self.ctx_menu.bounds();
            if self.ctx_menu.on_event(ev) {
                inv.push(menu_rect);
                inv.push(self.base.bounds);
                if let Some(a) = self.ctx_menu.take_action() {
                    use super::EditMenuAction as A;
                    match a {
                        // 전체 선택은 위젯 내부 상태 — 즉시 실행.
                        A::SelectAll => self.select_all_cmd(),
                        // 클립보드는 호스트 몫 — 요청만 남긴다(⌘C/X/V와 같은 경로).
                        A::Copy => self.edit_ctx = Some(EditCtxAction::Copy),
                        A::Cut => self.edit_ctx = Some(EditCtxAction::Cut),
                        A::Paste => self.edit_ctx = Some(EditCtxAction::Paste),
                        A::Extra(id) => self.edit_ctx = Some(EditCtxAction::Custom(id)),
                    }
                }
                return;
            }
        }
        if let InputEvent::RightDown { x, y } = *ev {
            if self.base.bounds.contains(Point { x, y }) {
                // 항목 구성·게이트·순서는 EditMenu 한 벌(M3-1e ① 1슬라이스).
                self.base.focused = true; // 우클릭도 포커스(메뉴 행동의 대상이 된다)
                let caps = super::EditMenuCaps {
                    has_sel: self.edit.selected_text().is_some(),
                    has_text: !self.edit.is_empty(),
                    clip_has_text: self.clip_has_text,
                    read_only: self.edit.is_read_only(),
                };
                // 팝업이 박스 밖(아래)으로 펼쳐질 공간 — 박스 사각형만 주면 안에 구겨진다.
                // 호스트가 창 전체를 지정했으면 그 안에서 배치(아래 공간이 없으면 위로 · 10-13).
                let host = self.menu_host.unwrap_or_else(|| {
                    Rect::new(
                        self.base.bounds.x,
                        self.base.bounds.y,
                        self.base.bounds.w.max(self.s(200)),
                        self.base.bounds.h + self.s(140),
                    )
                });
                let extras = self.menu_extras.clone();
                // ★ 셀 편집 모드: 메뉴가 **편집 중인 글(선택)을 가리지 않게** 셀 아래에 연다(UX 규칙 · nexa-sql 09-26).
                let my = if self.cell_pad.is_some() {
                    self.base.bounds.bottom()
                } else {
                    y
                };
                self.ctx_menu
                    .open_at(x, my, self.base.scale, host, caps, extras);
                inv.push(self.base.bounds);
                inv.push(self.ctx_menu.bounds());
            }
            return;
        }
        // ★ 단일행 가로 스크롤(nexa-sql 사용자 09-17): 긴 값은 휠/트랙패드 좌우(세로 휠도 가로로)로 이동 · 자유 스크롤
        //   플래그를 켜 paint가 캐럿을 따라가지 않게 · 키 입력이 오면 플래그가 풀려 다시 캐럿을 따라간다.
        if !self.multiline {
            if let InputEvent::Wheel { delta } | InputEvent::HWheel { delta } = ev {
                let (total, avail) = self.sl_range.get();
                if total > avail {
                    let hs = (self.hscroll.get() - *delta / 3).clamp(0, total - avail);
                    if hs != self.hscroll.get() {
                        self.hscroll.set(hs);
                        self.ml_user_scrolled = true;
                        // 표시는 **스크롤하는 동안만** — 오버레이 스크롤바와 같은 자동 숨김 시계(`scroll::hide_delay_ms`).
                        self.ml_bars.show();
                        inv.push(self.base.bounds);
                    }
                }
                return;
            }
        }
        // 멀티라인 스크롤바(08-18 · 대화 입력창과 동일) — 휠·HWheel·썸 드래그를
        // 먼저 먹는다. vp/콘텐츠 크기는 paint가 캐시한 값. 소비되면 텍스트 처리로
        // 흘리지 않는다(썸 드래그가 캐럿 이동으로 새지 않게).
        if self.multiline {
            let vp = self.base.bounds;
            let (cw, ch) = self.ml_content.get();
            let line_h = self.line_h();
            // ★ 가로 범위는 paint가 정한 `ml_bars_w`(= max_hs + vp.w) 그대로 — 여기서 따로 계산하면(09-22까지 `cw + 20 + 미니맵`) 거터 폭만큼
            //   어긋나 휠이 줄 끝에 못 닿았다(nexa-sql 사용자 "오른쪽에 내용이 더 있는데 스크롤로 안 간다").
            let _ = cw;
            let cw_bars = self.ml_bars_w.get();
            // ★ 세로 오프셋은 줄 단위(`vscroll`)지만 휠은 px로 온다 — 줄로 반올림하고 남은 px를 버리면 트랙패드의
            //   느린 이동(사건당 1~3px)이 영원히 한 줄을 못 넘는다(nexa-sql 사용자 09-16). 잔여 px를 `ml_wheel_rem`에
            //   보관해 다음 휠 사건에 더한다 · 휠이 아닌 사건(썸 드래그·클릭)은 잔여를 버리고 가장 가까운 줄로.
            let is_wheel = matches!(ev, InputEvent::Wheel { .. } | InputEvent::HWheel { .. });
            let rem = self.ml_wheel_rem.get();
            let off_y = (self.vscroll.get() as i32) * line_h + rem;
            let (nx, ny, consumed) = self.ml_bars.on_event(
                ev,
                vp,
                cw_bars.max(vp.w),
                ch.max(vp.h),
                self.mhscroll.get(),
                off_y,
                self.base.scale,
            );
            let mut moved = false;
            if nx != self.mhscroll.get() {
                self.mhscroll.set(nx.max(0));
                moved = true;
            }
            let lh = line_h.max(1);
            // ★ 오프셋이 실제로 바뀐 사건만 세로 상태를 건드린다(nexa-sql 사용자 09-16): macOS winit은 휠 사건마다
            //   `CursorMoved`를 먼저 보내는데, 휠이 아닌 사건이 잔여 px를 0으로 되돌리면 느린 스크롤이 1~3px 갔다가
            //   원위치로 튀고(흔들림) 반대 방향은 사건마다 한 줄씩 점프했다. 휠 = 내림 + 잔여 보관(픽셀 스크롤) ·
            //   썸/트랙 드래그 = 가장 가까운 줄 + 잔여 0.
            if ny != off_y {
                let nl = if is_wheel {
                    let nl = ny.div_euclid(lh).max(0);
                    self.ml_wheel_rem.set(ny - nl * lh);
                    nl as usize
                } else {
                    self.ml_wheel_rem.set(0);
                    ((ny + lh / 2) / lh).max(0) as usize
                };
                self.vscroll.set(nl);
                moved = true;
            }
            if moved {
                self.ml_user_scrolled = true;
                inv.push(vp);
            }
            if consumed {
                return;
            }
        }
        match *ev {
            InputEvent::MouseDown { x, y, .. }
                if self.multiline
                    && !self.minimap_rect.get().is_empty()
                    && self.minimap_rect.get().contains(Point { x, y }) =>
            {
                // ★ 미니맵 클릭 = 그 자리가 뷰포트 가운데 오도록 스크롤 · 드래그 = 따라감(마우스 라우팅 규칙: x·y 둘 다로
                //   히트 테스트 · 캐럿 이동/선택은 시작되지 않는다).
                self.base.focused = true;
                self.minimap_drag = true;
                self.dragging = false;
                self.drag_at = None;
                self.col_anchor = None;
                self.last_click.1 = 0;
                self.minimap_scroll_to(y, inv);
            }
            InputEvent::MouseDown {
                x,
                y,
                shift,
                primary,
            } => {
                let badge = self.help_badge_rect(self.base.bounds);
                if self.handle_help_click(x, y, badge) {
                    inv.push(self.base.bounds);
                    return;
                }
                // ×(지우기) — 값이 있을 때만. 클릭 = 초기화 + 변경 보고.
                if self.clearable
                    && !self.edit.is_empty()
                    && self.clear_rect().contains(Point { x, y })
                {
                    self.edit.set_text("");
                    self.changed = true;
                    inv.push(self.base.bounds);
                    return;
                }
                // 멀티라인(08-17) — (x,y)로 줄·열을 함께 잡는다(세로 매핑).
                // 조합 중(preedit)엔 배치 인덱스가 표시 텍스트 기준이라 클릭 재배치는
                // 건너뛰고 포커스만(조합은 곧 확정된다).
                if self.multiline && self.base.bounds.contains(Point { x, y }) {
                    self.base.focused = true;
                    self.ml_user_scrolled = false; // 클릭 = 캐럿 이동 → 캐럿 추종 재개
                                                   // ★ Alt+Shift 드래그 = 열(블록) 선택 · 다중 커서(Sublime · 사용자 09-15).
                    if self.column_mode {
                        self.col_anchor = Some((x, y));
                        self.dragging = true;
                        self.edit.set_caret(self.ml_caret_at(x, y), false);
                        self.last_click = (0, 0);
                        inv.push(self.base.bounds);
                        return;
                    }
                    if self.edit.preedit().is_empty() {
                        let idx = self.ml_caret_at(x, y);
                        // ★ Ctrl/⌘+클릭 = 그 자리에 캐럿 추가(같은 자리면 제거 · Sublime · 사용자 09-17).
                        if primary && !shift {
                            self.edit.toggle_caret(idx);
                            self.last_click = (0, 0);
                            inv.push(self.base.bounds);
                            return;
                        }
                        // ★ 더블 = 단어 · 트리플 = **논리 줄**(09-02 사용자 요청 — 단일 줄과
                        //   같은 체인 규약: 같은 위치 연속 클릭만 잇고 ⇧는 제외).
                        let chain = self.click_chain_alive();
                        self.last_click.1 = if shift {
                            0
                        } else if chain && self.last_click.0 == idx && self.last_click.1 > 0 {
                            if self.last_click.1 >= 3 {
                                1
                            } else {
                                self.last_click.1 + 1
                            }
                        } else {
                            1
                        };
                        self.last_click.0 = idx;
                        let (dbl, triple) = click_policy();
                        match self.last_click.1 {
                            2 => self.apply_click_action(dbl, idx, shift),
                            3 => self.apply_click_action(triple, idx, shift),
                            _ => self.apply_click_action(ClickAction::None, idx, shift),
                        }
                    }
                    inv.push(self.base.bounds);
                    return;
                }
                if self.base.bounds.contains(Point { x, y }) {
                    self.base.focused = true;
                    // 클릭 지점으로 캐럿 이동 + 드래그 선택 시작(기본 텍스트 동작).
                    let idx = self.caret_at_x(x);
                    // 연속 클릭은 **같은 캐럿 위치일 때만** 잇는다(08-13 실기 — 위치 무관
                    // 누적이라 두 번째 단일 클릭이 단어 선택이 돼 캐럿 재배치가 불가능했다).
                    // Shift+클릭은 언제나 선택 확장 — 더블클릭 체인에 넣지 않는다.
                    let chain = self.click_chain_alive();
                    self.last_click.1 = if shift {
                        0
                    } else if chain && self.last_click.0 == idx && self.last_click.1 > 0 {
                        if self.last_click.1 >= 3 {
                            1
                        } else {
                            self.last_click.1 + 1
                        }
                    } else {
                        1
                    };
                    self.last_click.0 = idx;
                    let (dbl, triple) = click_policy();
                    match self.last_click.1 {
                        2 => self.apply_click_action(dbl, idx, shift),
                        3 => self.apply_click_action(triple, idx, shift),
                        _ => self.apply_click_action(ClickAction::None, idx, shift),
                    }
                    inv.push(self.base.bounds);
                }
            }
            // 미니맵 드래그 — 세로만 따라간다(띠 밖으로 나가도 y로 계속).
            InputEvent::MouseMove { y, .. } if self.minimap_drag => {
                self.minimap_scroll_to(y, inv);
            }
            // 열 선택 드래그 — 줄마다 같은 x 구간(폭 0이면 캐럿만).
            InputEvent::MouseMove { x, y } if self.dragging && self.col_anchor.is_some() => {
                if let Some((ax, ay)) = self.col_anchor {
                    let regions = self.column_regions(ax, ay, x, y);
                    if !regions.is_empty() {
                        self.edit.set_regions(&regions);
                    }
                }
                inv.push(self.base.bounds);
            }
            InputEvent::MouseMove { x, y } if self.dragging && self.multiline => {
                // 밖에 멈춰 있어도 `tick`이 이어 가도록 마지막 자리를 기억한다(T-158).
                self.drag_at = Some((x, y));
                // 멀티라인 드래그 자동 스크롤(08-17) — 상/하 밖 = 줄 단위 세로 이동
                // (vscroll이 따라온다), 좌/우 밖 = 한 글자 가로 이동(mhscroll이 따라온다).
                let b = self.base.bounds;
                // 첫/마지막 줄에서 위/아래로 끌면 **본문 처음/끝까지**(Sublime·VS Code 관례 · nexa-sql 09-15:
                // 첫 줄 앞 글자 몇 개가 빠진 채 선택되던 문제 — 줄 이동만으로는 열이 유지됐다).
                // ★ 줄 판정은 버퍼의 줄 표로(O(log 줄 수)) — 종전에는 마우스 이동 사건마다 **본문 전체를 문자열로 만들어** 개행을
                //   셌다(큰 문서에서 드래그가 느려진 원인 · nexa-sql 09-21 · 편집기 불변식 "본문 전체를 뜨지 않는다").
                let caret = self.edit.caret();
                let (caret_line, last_line, n_chars) = {
                    let buf = self.edit.buf();
                    (
                        buf.line_of(caret),
                        buf.line_count().saturating_sub(1),
                        buf.len(),
                    )
                };
                // 위·아래 밖: **멀리 나갈수록 여러 줄**(거리 ÷ 줄 높이 · 1~12줄) — 종전에는 사건마다 한 줄이라 긴 구간을 고르기 느렸다.
                let steps = |dist: i32, lh: i32| (1 + dist / lh.max(1)).clamp(1, 12) as usize;
                if y < b.y {
                    if caret_line == 0 {
                        self.edit.set_caret(0, true);
                    } else {
                        for _ in 0..steps(b.y - y, self.line_h()).min(caret_line) {
                            self.ml_move_vert(false, true);
                        }
                    }
                } else if y > b.bottom() {
                    if caret_line >= last_line {
                        self.edit.set_caret(n_chars, true);
                    } else {
                        for _ in 0..steps(y - b.bottom(), self.line_h()).min(last_line - caret_line)
                        {
                            self.ml_move_vert(true, true);
                        }
                    }
                } else {
                    // ★ 옆(왼쪽·오른쪽)으로 나가도 **y의 줄을 따라간다**(nexa-sql 사용자 09-21: 왼쪽 탐색기 위에서 위/아래로 끌면
                    //   한 글자씩만 움직였다 — 종전에는 x가 밖이면 y를 보지 않고 사건마다 한 글자 옆으로 갔다). 왼쪽 밖 = 그 줄의
                    //   처음 · 오른쪽 밖 = 그 줄의 끝(다른 편집기와 같다). 한 글자씩 가는 가로 자동 스크롤은 **같은 줄에서 그쪽에
                    //   가려진 글이 있을 때만**.
                    let target = self.ml_caret_at(x, y);
                    let (t_line, t_start, t_end) = {
                        let buf = self.edit.buf();
                        let l = buf.line_of(target);
                        (l, buf.line_start(l), buf.line_end(l))
                    };
                    let same_row = t_line == caret_line;
                    if x > b.right() - self.s(8) {
                        if same_row && caret < t_end && caret >= target {
                            self.edit.key(EditKey::Right, true);
                        } else if same_row {
                            self.edit.set_caret(target.max(caret.min(t_end)), true);
                        } else {
                            self.edit.set_caret(t_end, true);
                        }
                    } else if x < b.x + self.s(8) {
                        if same_row && self.mhscroll.get() > 0 && caret > t_start && caret <= target
                        {
                            self.edit.key(EditKey::Left, true);
                        } else {
                            self.edit.set_caret(t_start, true);
                        }
                    } else {
                        self.edit.set_caret(target, true);
                    }
                }
                self.apply_drag_unit();
                inv.push(b);
            }
            InputEvent::MouseMove { x, .. } if self.dragging => {
                // 영역 밖으로 끌면 **한 글자씩 자동 진행**(① 08-13) — 페인트가 캐럿을
                // 따라 스크롤하므로, 마우스를 밖에 둔 채 움직이면 계속 밀린다.
                let idx = if x > self.base.bounds.right() {
                    self.edit.caret().saturating_add(1)
                } else if x < self.base.bounds.x {
                    self.edit.caret().saturating_sub(1)
                } else {
                    self.caret_at_x(x)
                };
                self.edit.set_caret(idx, true); // 앵커 유지 = 범위 확장
                self.apply_drag_unit();
                inv.push(self.base.bounds);
            }
            InputEvent::MouseUp { x, y } => {
                self.dragging = false;
                self.drag_at = None;
                self.drag_unit = None;
                self.col_anchor = None;
                if self.minimap_drag {
                    self.minimap_drag = false;
                    let band = self.minimap_rect.get();
                    self.minimap_hover
                        .set(!band.is_empty() && band.contains(Point { x, y }));
                }
            }
            InputEvent::Char { c, .. } if self.base.focused => {
                self.last_click.1 = 0; // 타이핑 = 클릭 체인 끊김(클릭-타이핑-클릭 ≠ 더블클릭)
                self.ml_user_scrolled = false; // 타이핑 = 캐럿 이동 → 캐럿 추종 재개
                if c == '\u{8}' {
                    if !self.backspace_pair() {
                        self.edit.backspace();
                    }
                } else if self.auto_close(c) {
                    // 자동 닫기·감싸기·건너뛰기(docs/51) — 이미 넣었다.
                    self.auto_ws_line = None;
                    self.minimap_errors.clear();
                } else if c == '\t' && self.multiline && self.edit.selection_spans_lines() {
                    // 여러 줄 선택 + Tab = 블록 들여쓰기(Sublime · 09-16). Shift+Tab(내어쓰기)은 호스트 키맵이 명령으로 보낸다.
                    self.edit_command(EditCommand::Indent);
                } else if c == '\t' && self.multiline && self.room() > 0 {
                    // 멀티라인(편집기)은 Tab = 탭 문자 또는 다음 탭 정지까지 공백(`set_indent` · 09-15) — 단일 행은 호스트가 포커스 이동에 쓴다.
                    if self.indent_spaces {
                        let ts = usize::from(self.tab_size.max(1));
                        let n = Self::tab_cells(ts, self.caret_column(), self.tab_stops);
                        self.edit.insert_str(&" ".repeat(n));
                    } else {
                        self.edit.insert('\t');
                    }
                } else if !c.is_control() && self.accepts(c) && self.room() > 0 {
                    self.edit.insert(c);
                    if self.multiline {
                        self.auto_ws_line = None; // 글자를 쳤으면 자동 공백이 아니다
                        self.minimap_errors.clear(); // 편집 = 오류 표시 해제
                        self.outdent_on_close();
                    }
                }
                self.changed = true;
                inv.push(self.base.bounds);
            }
            InputEvent::Key {
                key,
                shift,
                primary,
            } if self.base.focused => {
                self.last_click.1 = 0; // 키 개입 = 클릭 체인 끊김
                self.dragging = false;
                self.drag_at = None; // 키 입력 = 드래그 끝(MouseUp을 못 받은 경우 방어 · nexa-sql 09-15)
                self.ml_user_scrolled = false; // 키 이동/편집 = 캐럿 이동 → 캐럿 추종 재개
                match key {
                    Key::Enter => {
                        // 멀티라인은 Enter = 개행(확정은 상위의 적용 버튼 몫) + auto indent(docs/49).
                        if self.multiline {
                            self.trim_auto_ws();
                            self.newline_with_indent();
                            self.changed = true;
                        } else {
                            self.committed = true;
                        }
                        inv.push(self.base.bounds);
                    }
                    // Ctrl/⌘+↑/↓ = 캐럿은 그대로 두고 한 줄 스크롤(Sublime `scroll_lines` · 사용자 09-17).
                    Key::Up if primary && self.multiline => {
                        let top = self.vscroll.get();
                        self.vscroll.set(top.saturating_sub(1));
                        self.ml_wheel_rem.set(0);
                        self.ml_user_scrolled = true;
                        inv.push(self.base.bounds);
                    }
                    Key::Down if primary && self.multiline => {
                        let top = self.vscroll.get();
                        self.vscroll.set(top + 1);
                        self.ml_wheel_rem.set(0);
                        self.ml_user_scrolled = true;
                        inv.push(self.base.bounds);
                    }
                    // 멀티라인 세로 이동(08-17) — 같은 열을 목표로 위/아래 줄.
                    Key::Up if self.multiline => {
                        self.ml_move_vert(false, shift);
                        inv.push(self.base.bounds);
                    }
                    Key::Down if self.multiline => {
                        self.ml_move_vert(true, shift);
                        inv.push(self.base.bounds);
                    }
                    // ⌘/Ctrl+←/→ = 줄 처음/끝(mac 관례 · DR-16 — 08-13 전수 검사).
                    // 멀티라인은 **현재 줄**의 처음/끝(단일 라인은 버퍼 전체).
                    // 이동·선택 키는 **다시 그리기를 요청해야** 캐럿·선택 반전이 보인다
                    // (08-13 실기 — 프로필 필드에서 ←/→·Shift+←·⌘A가 무반응으로 보였다).
                    Key::Left if primary => {
                        if self.multiline {
                            self.edit.set_caret(self.ml_line_edge(false), shift);
                        } else {
                            self.edit.key(EditKey::Home, shift);
                        }
                        inv.push(self.base.bounds);
                    }
                    Key::Right if primary => {
                        if self.multiline {
                            self.edit.set_caret(self.ml_line_edge(true), shift);
                        } else {
                            self.edit.key(EditKey::End, shift);
                        }
                        inv.push(self.base.bounds);
                    }
                    Key::Left => {
                        self.edit.key(EditKey::Left, shift);
                        inv.push(self.base.bounds);
                    }
                    Key::Right => {
                        self.edit.key(EditKey::Right, shift);
                        inv.push(self.base.bounds);
                    }
                    // 단어/서브워드 이동(Sublime `words`/`word_ends`/`subwords` · 호스트가 수식키를 번역 · 사용자 09-17).
                    Key::WordLeft | Key::WordRight | Key::SubwordLeft | Key::SubwordRight => {
                        let right = matches!(key, Key::WordRight | Key::SubwordRight);
                        let sub = matches!(key, Key::SubwordLeft | Key::SubwordRight);
                        let from = self.edit.caret();
                        let to = if sub {
                            self.edit.subword_boundary(from, right)
                        } else {
                            self.edit.word_boundary(from, right)
                        };
                        self.edit.set_caret(to, shift);
                        self.ml_user_scrolled = false;
                        inv.push(self.base.bounds);
                    }
                    // Ctrl/⌘+Home/End = 문서 처음/끝(Sublime `bof`/`eof`).
                    Key::Home if primary && self.multiline => {
                        self.edit.set_caret(0, shift);
                        self.ml_user_scrolled = false;
                        inv.push(self.base.bounds);
                    }
                    Key::End if primary && self.multiline => {
                        let n = self.edit.len();
                        self.edit.set_caret(n, shift);
                        self.ml_user_scrolled = false;
                        inv.push(self.base.bounds);
                    }
                    Key::Home => {
                        if self.multiline {
                            // ★ 스마트 Home(Sublime `bol`): 첫 글자(들여쓰기 뒤)로 · 이미 거기면 열 0.
                            //   218차: 열 모드(다중 캐럿)면 캐럿마다 자기 줄에서(`move_carets` · 접지 않음 · nexa-sql 사용자 10-19).
                            self.edit.move_carets(shift, Self::smart_home);
                        } else {
                            self.edit.key(EditKey::Home, shift);
                        }
                        inv.push(self.base.bounds);
                    }
                    Key::End => {
                        if self.multiline {
                            self.edit.move_carets(shift, |b, c| b.line_end_of(c));
                        } else {
                            self.edit.key(EditKey::End, shift);
                        }
                        inv.push(self.base.bounds);
                    }
                    Key::Delete => {
                        self.edit.key(EditKey::DeleteForward, false);
                        self.changed = true;
                        inv.push(self.base.bounds);
                    }
                    // Esc = 다중 선택 접기(Sublime).
                    Key::Escape if self.edit.has_multi() => {
                        self.edit.clear_multi();
                        inv.push(self.base.bounds);
                    }
                    _ => {}
                }
            }
            InputEvent::SelectAll if self.base.focused => {
                self.select_all_cmd();
                inv.push(self.base.bounds); // 선택 반전이 즉시 보여야 한다
            }
            InputEvent::Undo if self.base.focused && self.edit.undo() => {
                self.changed = true;
                self.ml_user_scrolled = false;
                inv.push(self.base.bounds);
            }
            InputEvent::Redo if self.base.focused && self.edit.redo() => {
                self.changed = true;
                self.ml_user_scrolled = false;
                inv.push(self.base.bounds);
            }
            _ => {}
        }
    }
}

impl Widget for TextBox {
    fn bounds(&self) -> Rect {
        self.base.bounds
    }

    fn set_bounds(&mut self, bounds: Rect, inv: &mut Invalidations) {
        self.base.bounds = bounds;
        inv.push(bounds);
    }

    fn on_event(&mut self, ev: &InputEvent, inv: &mut Invalidations) {
        // ★ T-110 3-1 자동 숨김: 마우스 이동·휠 = 활동(띠를 다시 보인다).
        if self.minimap_autohide
            && matches!(
                ev,
                InputEvent::MouseMove { .. } | InputEvent::Wheel { .. } | InputEvent::HWheel { .. }
            )
        {
            self.minimap_activity.set(Some(std::time::Instant::now()));
        }
        // 이미 본문에 넣은(또는 버린) 시스템 IME 조합 글의 뒤늦은 확정 글자 = 버린다(11-16).
        if let InputEvent::Char { c, .. } = *ev {
            if self.ime_late.is_some() && self.ime_late_swallow(c) {
                return;
            }
        }
        // 한글 앱 조합(켜져 있을 때만 · 자모/Backspace는 조합기가 먹고, 그 밖의 입력은 조합을 확정한 뒤 평소대로).
        // ★ 읽기 전용 상자는 조합도 안 한다(nexa-sql 09-26 실기: 객체 상세 창에 초성 "ㅇ"이 preedit로 보였다).
        if hangul_app_compose()
            && !self.masked
            && !self.edit.is_read_only()
            && self.hangul_event(ev, inv)
        {
            return;
        }
        self.on_event_core(ev, inv);
    }

    fn paint(&self, ctx: &mut dyn DrawCtx, theme: &Theme) {
        // ★ 탭 폭은 **이 상자의 설정**으로 그린다(탭마다 다를 수 있다 · nexa-sql 09-15) —
        //   측정·그리기·캐럿이 같은 값을 보도록 페인트 진입에서 주입한다.
        nexa_gfx::text::set_tab_cols(u32::from(self.tab_size.max(1)));
        nexa_gfx::text::set_tab_stops(self.tab_stops);
        if self.multiline {
            // ★ 코드 표시는 이 상자의 페인트 동안만 켠다(측정·그리기·캐럿이 같은 값 · 끝나면 되돌려 다른 컨트롤은 종전대로).
            let prev = nexa_gfx::text::set_invisible_codes(self.invisible_codes);
            self.paint_multiline(ctx, theme);
            nexa_gfx::text::set_invisible_codes(prev);
            return;
        }
        let b = self.base.bounds;
        if self.cell_pad.is_some() {
            ctx.fill_rect(b, theme.field_bg);
        } else {
            ctx.fill_round_rect(b, self.s(6), theme.field_bg);
            // hover — 전경색(회색 계열)을 진행도만큼 얹는다(서서히 진해짐 · 색을 새로 만들지 않는다).
            let hov = crate::tokens::hover_alpha(false, self.hover.value());
            if hov > 0.0 {
                ctx.fill_round_rect_alpha(b, self.s(6), theme.text, hov);
            }
            ctx.stroke_round_rect(b, self.s(6), theme.border, 1.0);
        }
        if (self.warning || self.modified) && self.cell_pad.is_none() {
            // 왼쪽 안쪽 띠(테두리 안 · 둥근 모서리 피해 위아래 4px 들여서) — 경고(빠진 필수 칸) > 바뀜.
            let m = self.s(4);
            let c = if self.warning {
                theme.warn
            } else {
                theme.accent
            };
            ctx.fill_rect(
                Rect::new(b.x + 1, b.y + m, self.s(2).max(1), (b.h - m * 2).max(1)),
                c,
            );
        }
        if self.focus_ring && self.cell_pad.is_none() {
            self.draw_focus_ring(ctx, theme, b);
        }
        if self.cell_pad.is_none() && !self.busy_host_paint {
            // 진행 표시 링(혜성) = 테두리 위에(셀 편집 상자는 제외 · 호스트가 그리면 생략).
            self.busy.paint(ctx, theme, b, self.s(6), self.base.scale);
        }

        let cy = b.y + b.h / 2;
        let s16 = self.s(16);
        ctx.select_font(FontSlot::Base, false);
        let ty = match self.cell_pad {
            Some(_) => ctx.text_center_y(b.y, b.h),
            None => cy - ctx.text_height() / 2,
        };
        // 선행 이미지(있으면) — placeholder·텍스트·캐럿의 시작 x를 그 뒤로 민다.
        let mut tx = b.x + self.text_pad();
        if let Some(img) = self.image.as_deref() {
            let boxr = Rect::new(tx, cy - s16 / 2, s16, s16);
            let fit = image_fit_contain(boxr, img.w as i32, img.h as i32);
            ctx.image_scaled(fit, img, b);
            tx += s16 + self.s(6);
        }

        // 텍스트/placeholder는 고정 시작점(tx)에서 그리되, 폭을 넘으면 **가로 스크롤**로
        // 캐럿을 따라간다(① 08-13 — 그전엔 긴 텍스트에서 캐럿이 화면 밖으로 사라졌다).
        ctx.select_font(FontSlot::Base, false);
        // ★ 마스킹(09-03) — 값·preedit을 ●로 치환한 **표시 문자열**로 재고 그린다:
        //   폭 측정·캐럿·히트테스트가 전부 같은 문자열을 쓰므로 좌표가 어긋나지 않는다.
        let mask = |n: usize| "•".repeat(n);
        let raw_text = self.edit.text();
        let text = if self.masked {
            mask(raw_text.chars().count())
        } else {
            raw_text
        };
        let chars: Vec<char> = text.chars().collect();
        let caret_i = self.edit.caret().min(chars.len());
        let before: String = chars[..caret_i].iter().collect();
        let preedit_disp = if self.masked {
            mask(self.edit.preedit().chars().count())
        } else {
            self.edit.preedit().to_string()
        };
        // 조합 중 문자열(preedit)은 캐럿 자리에 끼워 **표시만** 한다(편집 상태 불변).
        let shown = if preedit_disp.is_empty() {
            text.clone()
        } else {
            let after: String = chars[caret_i..].iter().collect();
            format!("{before}{preedit_disp}{after}")
        };
        // 문자 경계 누적 폭 — 단일 패스(08-14 성능 · 값은 접두사 재측정과 동일 계약.
        // 캐럿 깜빡임이 포커스 창을 상시 리페인트해 매 프레임 O(n²) 측정이 비쌌다).
        let mut w = Vec::new();
        ctx.text_prefix_widths(&text, &mut w);
        let pre_start_px = w.get(caret_i).copied().unwrap_or(0);
        let caret_px = pre_start_px + ctx.text_width(&preedit_disp); // 조합 뒤가 캐럿
        let total_px = if preedit_disp.is_empty() {
            w.last().copied().unwrap_or(0) // shown == text — 같은 값(계약)
        } else {
            ctx.text_width(&shown) // 조합 중 한정 — 종전 그대로
        };
        // 가용 폭 — 우측 여백(×·도움말 배지 자리)을 뺀다.
        // 셀 편집 모드 = 오른쪽 여백 없이 셀 끝까지(그리드 셀과 같은 폭 · 잘림 없음 · 캐럿 1px만).
        let right_pad = if self.cell_pad.is_some() {
            self.s(2)
        } else {
            self.s(24)
        };
        let avail = (b.right() - right_pad - tx).max(self.s(20));
        let mut hs = self.hscroll.get();
        self.sl_range.set((total_px, avail));
        if total_px <= avail {
            hs = 0; // 다 들어가면 스크롤 없음
        } else {
            hs = hs.clamp(0, total_px - avail); // 텍스트가 줄면 빈 공간이 남지 않게
                                                // 사용자가 휠로 옮겼으면(자유 스크롤) 캐럿을 따라가지 않는다.
            if !self.ml_user_scrolled && !self.base.focused {
                // ★ 포커스가 없는 상자는 **앞부분부터** 보여 준다(nexa-sql 09-18): 값을 넣으면 캐럿이 끝에 가서 긴 경로·URL의
                //   꼬리만 보이던 것 — 읽는 사람에게는 첫머리가 기준이다. 포커스를 받으면 종전대로 캐럿을 따라간다.
                hs = 0;
            } else if !self.ml_user_scrolled {
                if caret_px - hs > avail {
                    hs = caret_px - avail; // 캐럿이 오른쪽 밖 → 따라간다
                }
                if caret_px - hs < 0 {
                    hs = caret_px; // 캐럿이 왼쪽 밖
                }
            }
        }
        self.hscroll.set(hs);
        // 텍스트 뷰포트(스크롤 전 시작 ~ 가용 폭 끝) — fill_rect는 클립을 모르므로
        // 선택 반전·밑줄은 이 범위로 **직접 잘라** 그린다(08-13 실기: 하이라이트가
        // 좌우로 삐져나왔다). ★ 글자도 **같은 뷰포트로** 잘라야 한다(08-14 실기:
        // 글자는 상자 전체(b)로 잘라 우측 여백(×·배지 자리) 아래까지 보이는데
        // 하이라이트만 뷰포트에서 멈춰 "오른쪽 2글자 반전 누락"으로 보였다 —
        // 둘의 클립이 다르면 어느 쪽이 맞아도 어긋나 보인다).
        let (view_x0, view_x1) = (tx, tx + avail);
        let view = Rect::new(view_x0, b.y, avail, b.h);
        let tx = tx - hs;
        // 문자 경계 x(화면 좌표 — 스크롤 반영)를 남긴다 — 클릭→캐럿 변환 근거.
        {
            self.text_x.set(tx);
            let mut xs = self.caret_xs.borrow_mut();
            xs.clear();
            xs.extend(w.iter().map(|px| tx + px));
        }
        // 선택 반전(08-13 전수 검사: 선택은 되는데 하이라이트가 안 보였다) —
        // 텍스트보다 먼저 채워야 글자가 위에 얹힌다. preedit 중엔 선택이 없다.
        if let Some((a, b_end)) = self.edit.selection() {
            let mid: String = chars[a.min(chars.len())..b_end.min(chars.len())]
                .iter()
                .collect();
            let wp = w.get(a.min(chars.len())).copied().unwrap_or(0); // 접두사 폭(누적 재사용)
            let we = w.get(b_end.min(chars.len())).copied().unwrap_or(wp);
            let _ = &mid;
            let x0 = (tx + wp).max(view_x0);
            let x1 = (tx + we).min(view_x1);
            let th = ctx.text_height();
            if x1 > x0 {
                ctx.fill_rect(
                    Rect::new(x0, ty, x1 - x0, th),
                    if self.base.focused {
                        theme.sel_bg
                    } else {
                        theme.sel_bg_inactive
                    },
                );
            }
        }
        if shown.is_empty() {
            ctx.text(tx, ty, view, &self.placeholder, theme.text_dim);
        } else {
            ctx.text(tx, ty, view, &shown, theme.text);
            // 단일행 가로 스크롤 표시(넘칠 때 · 하단 2px 트랙+썸 · nexa-sql 09-17) — **스크롤하는 동안만** 보이고 잠시 뒤 사라진다(09-18).
            if total_px > avail && self.ml_bars.is_visible() {
                let bar_h = self.s(2).max(1);
                let track = Rect::new(view_x0, b.bottom() - bar_h - 1, avail, bar_h);
                ctx.fill_rect_alpha(track, theme.text_dim, 0.15);
                let thumb_w = ((avail as i64 * avail as i64) / total_px.max(1) as i64) as i32;
                let thumb_w = thumb_w.max(self.s(12)).min(avail);
                let range = (avail - thumb_w).max(0);
                let thumb_x = view_x0
                    + ((hs as i64 * range as i64) / (total_px - avail).max(1) as i64) as i32;
                ctx.fill_rect_alpha(
                    Rect::new(thumb_x, track.y, thumb_w, bar_h),
                    theme.text_dim,
                    0.6,
                );
            }
        }
        // 조합 구간 밑줄 — "여기가 아직 확정 전"임을 대화 입력과 같은 문법으로 표시.
        if !self.edit.preedit().is_empty() {
            let th = ctx.text_height();
            let ux0 = (tx + pre_start_px).max(view_x0);
            let ux1 = (tx + caret_px).min(view_x1).max(ux0 + self.s(4));
            ctx.fill_rect(
                Rect::new(ux0, ty + th, ux1 - ux0, self.s(1).max(1)),
                theme.text_dim,
            );
        }

        // 캐럿은 **별도 세로 막대**로 그린다(문자열에 '|'를 끼워 넣지 않음 → 위치 고정).
        // 깜빡임 위상(caret_on)은 호스트가 주입한다(08-13 — 포커스 창에서만 점멸).
        if (self.base.focused && ctx.caret_on()) || (!self.base.focused && self.idle_caret) {
            let cx = tx + caret_px;
            // 캐럿 높이 = 실측 텍스트 높이(고정 16 근사는 고배율에서 반토막으로 보였다).
            let th = ctx.text_height();
            ctx.fill_rect(
                Rect::new(cx, ty, self.s(2).max(2), th),
                if self.base.focused {
                    theme.text
                } else {
                    theme.text_dim
                },
            );
        }

        // ×(지우기) — 값이 있을 때만(원 배경 없이 × 두 획 · text_dim).
        if self.clearable && !text.is_empty() {
            let r = self.clear_rect();
            let m = self.s(4);
            let (x0, y0, x1, y1) = (r.x + m, r.y + m, r.right() - m, r.bottom() - m);
            ctx.polyline(
                &[(x0, y0), (x1, y1)],
                theme.text_dim,
                self.s(1).max(1) as f32 + 0.5,
            );
            ctx.polyline(
                &[(x0, y1), (x1, y0)],
                theme.text_dim,
                self.s(1).max(1) as f32 + 0.5,
            );
        }

        let badge = self.help_badge_rect(b);
        self.draw_help_badge(ctx, theme, badge);
        self.draw_help_tip(ctx, theme, badge);

        // 우클릭 편집 메뉴 — 이 위젯 안에서는 최상위. 형제 위젯이 뒤에 그려지는
        // 컨테이너에선 부족하다 — 컨테이너가 `paint_popup`을 끝에 한 번 더 부른다(`set_popup_deferred`면 여기서는 안 그린다).
        if !self.popup_deferred {
            self.paint_popup(ctx, theme);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tb() -> (TextBox, Invalidations) {
        let mut t = TextBox::new("Run command");
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 260, 30), &mut inv);
        (t, inv)
    }

    /// 객체 링크 표시(nexa-sql T-256 · 93차): 같은 값이면 false(호스트가 헛되이 다시 그리지 않게) · 단일행/본문 밖 점은 None.
    /// `set_text_keep_view`: 캐럿 줄·열과 세로 스크롤이 남고 넘치면 마지막 줄로.
    /// ★ 전체 선택의 화면 위치(nexa-sql 09-30): 유지 = 자유 스크롤 표식(paint가 캐럿을 따라가지 않음) · 끝 = 종전(캐럿 추종).
    #[test]
    fn select_all_keep_view_marks_free_scroll() {
        let mut t = TextBox::new("").with_multiline().with_text("a\nb\nc\n");
        t.set_bounds(Rect::new(0, 0, 200, 40), &mut Invalidations::default());
        t.set_focused(true);
        let mut inv = Invalidations::default();
        t.on_event(&InputEvent::SelectAll, &mut inv);
        assert!(!t.ml_user_scrolled, "기본 = 캐럿(끝)을 따라간다");
        assert_eq!(t.caret(), t.text().chars().count());
        t.set_select_all_keep_view(true);
        t.edit.set_caret(0, false);
        t.on_event(&InputEvent::SelectAll, &mut inv);
        assert!(t.ml_user_scrolled, "유지 = 화면을 그대로(자유 스크롤)");
        assert_eq!(
            t.caret(),
            t.text().chars().count(),
            "선택은 전부 · 캐럿은 끝"
        );
        assert!(t.copy_selection().is_some_and(|s| s == "a\nb\nc\n"));
    }

    /// ★ 장식 층(nexa-sql docs/131): 같은 값이면 false · 편집을 따라 움직이고 범위 안을 고치면 사라진다 · 접두로 지운다 · 그려도 터지지 않는다.
    #[test]
    fn decorations_follow_edits_and_paint() {
        let mut t = TextBox::new("")
            .with_multiline()
            .with_text("ab TODO cd\nef TODO gh");
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 300, 80), &mut inv);
        let fill = DecoStyle {
            kind: DecoKind::Fill,
            color: DecoColor::Warn,
        };
        let wavy = DecoStyle {
            kind: DecoKind::Squiggly,
            color: DecoColor::Danger,
        };
        assert!(t.set_decorations("x:todo", fill, vec![(3, 7), (14, 18)]));
        assert!(!t.set_decorations("x:todo", fill, vec![(3, 7), (14, 18)]));
        assert!(t.set_decorations("x:lint", wavy, vec![(0, 2)]));
        assert_eq!(t.decoration_count("x:"), 3);
        // 앞에 두 글자 = 전부 두 칸 밀린다(첫 줄 앞 삽입 = `x:lint`의 시작 경계 = 범위 밖).
        t.replace_range(0, 0, "--", &mut inv);
        let l = t.decorations();
        assert_eq!(l[0].spans, vec![(5, 9), (16, 20)]);
        assert_eq!(l[1].spans, vec![(2, 4)]);
        // 첫 TODO 안을 고치면 그 범위만 사라진다.
        t.replace_range(6, 7, "0", &mut inv);
        assert_eq!(t.decorations()[0].spans, vec![(16, 20)]);
        let mut rec = TextRec(Vec::new());
        t.paint(&mut rec, &crate::theme::Theme::dark());
        t.paint(&mut rec, &crate::theme::Theme::light());
        assert!(t.clear_decorations("x:lint"));
        assert_eq!(t.decorations().len(), 1);
        // 본문을 통째로 바꾸면 전부 사라진다.
        t.set_text("new");
        assert!(t.decorations().is_empty());
    }

    #[test]
    fn set_text_keep_view_keeps_caret_line_and_scroll() {
        let mut tb = TextBox::new("").with_multiline();
        tb.set_text("l0\nl1\nl2\nl3\nl4\nl5");
        tb.goto_line(4);
        tb.vscroll.set(2);
        tb.set_text_keep_view("a0\na1\na2\na3\na4\na5\na6");
        assert_eq!(tb.buf().line_of(tb.caret()), 3);
        assert_eq!(tb.vscroll.get(), 2);
        tb.set_text_keep_view("x\ny");
        assert_eq!(tb.buf().line_of(tb.caret()), 1, "넘치면 마지막 줄");
        assert_eq!(tb.vscroll.get(), 1);
    }

    #[test]
    fn link_marks_change_detection() {
        let (mut t, _) = tb();
        assert!(t.set_link_marks(vec![(0, 3, true)]));
        assert!(!t.set_link_marks(vec![(0, 3, true)]));
        // 확인 여부만 달라도 바뀐 것.
        assert!(t.set_link_marks(vec![(0, 3, false)]));
        assert!(t.set_link_hot(Some((0, 3))));
        assert!(!t.set_link_hot(Some((0, 3))));
        assert!(t.set_link_hot(None));
        assert!(t.set_link_marks(Vec::new()));
        let bad = LinkStyle {
            color: Some(Color(0xB7472A)),
            width: 2,
            line: LinkLine::WavyDashed,
        };
        assert!(t.set_link_styles(LinkStyle::default(), bad));
        assert!(!t.set_link_styles(LinkStyle::default(), bad));
        // 아직 그리지 않은 상자 = 보이는 구간 없음.
        assert_eq!(t.visible_range(), None);
        // 단일행 상자는 링크 히트 없음 · 멀티라인은 본문 밖이면 None.
        assert_eq!(t.index_at_point(Point { x: 5, y: 5 }), None);
        let mut m = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        m.set_bounds(Rect::new(0, 0, 200, 100), &mut inv);
        assert_eq!(m.index_at_point(Point { x: 500, y: 500 }), None);
    }
    fn ch(c: char) -> InputEvent {
        InputEvent::Char { c, now_ms: 0 }
    }
    fn click(x: i32, y: i32) -> InputEvent {
        InputEvent::MouseDown {
            x,
            y,
            shift: false,
            primary: false,
        }
    }

    /// 미리 준비한 본문 = `set_text` 경로와 **같은 버퍼**(본문 · 줄 수 · 줄 글 — 빈 글 · 끝 개행 · 빈 줄 · 한글) · 캐럿은 처음 ·
    /// 히스토리 0 · 문자열의 바이트가 **복사 없이** 본문이 된다 · `Send` · 옮겨 넣은 뒤의 편집도 평소처럼 된다.
    #[test]
    fn prepared_text_matches_set_text() {
        fn assert_send<T: Send>() {}
        assert_send::<PreparedText>();
        for body in [
            "",
            "a",
            "a\n",
            "\n",
            "\n\n",
            "select 1;\n\nselect '한글';\n-- 끝",
            "한\n글\n",
        ] {
            let mut a = TextBox::new("").with_multiline();
            a.set_text(body);
            let owned = body.to_string();
            let ptr = owned.as_ptr();
            let p = PreparedText::new(owned);
            assert_eq!(p.lines(), a.buf().line_count(), "{body:?}");
            assert_eq!(p.len_chars(), body.chars().count());
            assert_eq!(p.len_bytes(), body.len());
            if !body.is_empty() {
                assert_eq!(p.text().as_ptr(), ptr, "문자열의 바이트 그대로(복사 0)");
            }
            let mut b = TextBox::new("").with_multiline();
            b.set_prepared(p);
            assert_eq!(b.buf(), a.buf());
            assert_eq!(b.text(), body);
            for l in 0..a.buf().line_count() {
                assert_eq!(b.buf().line_text(l), a.buf().line_text(l));
                assert_eq!(b.buf().line_start(l), a.buf().line_start(l));
            }
            assert_eq!(b.caret(), 0);
            assert_eq!(b.history_stats().0, 0);
            // 편집하면 평소처럼 바뀌고 되돌려진다.
            let mut inv = Invalidations::default();
            b.set_focused(true);
            b.on_event(&InputEvent::Char { c: 'x', now_ms: 0 }, &mut inv);
            assert_eq!(b.text(), format!("x{body}"));
            assert!(b.edit.undo());
            assert_eq!(b.text(), body);
        }
    }

    /// 재로드 = 최소 줄 편집(D-132): 위아래가 함께 바뀌어도 되돌리기 **한 단계** · 기록이 드는 글자는 바뀐 줄만(가운데 1,000줄은 아님)
    /// · 캐럿은 같은 글자에 남는다 · 되돌리면 원문 그대로.
    #[test]
    fn reload_records_only_changed_lines() {
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        let mid: String = (0..1000)
            .map(|i| format!("select {i} from dual;\n"))
            .collect();
        let before = format!("-- top\n{mid}-- bottom");
        let after = format!("-- TOP changed\n{mid}-- BOTTOM changed\n-- added");
        t.set_text(&before);
        t.mark_saved();
        // 캐럿을 가운데 500번째 줄의 처음에 둔다.
        let caret =
            "-- top\n".chars().count() + mid.lines().take(500).map(|l| l.len() + 1).sum::<usize>();
        t.select_range(caret, caret, &mut inv);
        let (steps0, _) = t.history_stats();
        assert!(t.replace_all_undoable(&after, &mut inv));
        assert_eq!(t.text(), after);
        let (steps1, held) = t.history_stats();
        assert_eq!(steps1, steps0 + 1, "되돌리기 한 단계");
        assert!(
            held < 100,
            "기록 = 바뀐 줄의 옛 글만(가운데 {} 글자는 아님) · held {held}",
            mid.len()
        );
        let shift = "-- TOP changed\n".len() - "-- top\n".len();
        assert_eq!(t.caret(), caret + shift, "같은 글자에 남는다");
        assert!(t.edit.undo());
        assert_eq!(t.text(), before);
        assert!(t.is_saved());
    }

    /// 전체 교체(외부 변경 반영 · nexa-sql docs/58): 달라진 가운데만 · 되돌리기 한 단계 · 캐럿은 같은 글자에.
    #[test]
    fn replace_all_undoable_keeps_caret_and_one_undo_step() {
        let mut t = TextBox::new("sql").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 300, 120), &mut inv);
        t.set_focused(true);
        let before = "select a\nfrom t\nwhere x = 1\n";
        let after = "select a, b\nfrom t\nwhere x = 1\n";
        t.set_text(before);
        // 캐럿을 "where" 앞(교체 구간 뒤쪽)에 둔다.
        let at = "select a\nfrom t\n".chars().count();
        t.select_range(at, at, &mut inv);
        assert!(t.replace_all_undoable(after, &mut inv));
        assert_eq!(t.text(), after);
        assert_eq!(
            t.caret(),
            at + 3,
            "구간 뒤의 캐럿 = 길이 차이만큼 이동(같은 글자)"
        );
        assert!(
            !t.replace_all_undoable(after, &mut inv),
            "같으면 아무것도 안 함"
        );
        t.on_event(&InputEvent::Undo, &mut inv);
        assert_eq!(t.text(), before, "Ctrl+Z 한 번 = 교체 전");
    }

    /// 멀티라인(08-17) — Enter가 개행, 세로 이동이 같은 열을 목표로 한다.
    #[test]
    fn multiline_enter_inserts_newline_and_vertical_move() {
        let mut t = TextBox::new("bio").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 200, 80), &mut inv);
        t.set_focused(true);
        let key = |k| InputEvent::Key {
            key: k,
            shift: false,
            primary: false,
        };
        for c in "ab".chars() {
            t.on_event(&ch(c), &mut inv);
        }
        t.on_event(&key(Key::Enter), &mut inv); // 개행(확정 아님)
        for c in "cd".chars() {
            t.on_event(&ch(c), &mut inv);
        }
        assert_eq!(t.text(), "ab\ncd", "Enter = 개행");
        assert!(
            t.take_committed().is_none(),
            "멀티라인은 Enter로 확정하지 않는다"
        );
        // 캐럿은 2번째 줄 끝(열 2) — Up이면 1번째 줄 같은 열(끝, 열 2).
        t.on_event(&key(Key::Up), &mut inv);
        for c in "X".chars() {
            t.on_event(&ch(c), &mut inv);
        }
        assert_eq!(t.text(), "abX\ncd", "Up = 윗줄 같은 열");
        // 첫 줄에서 Up = 줄 맨 앞 · 마지막 줄에서 Down = 줄 끝(09-19).
        t.on_event(&key(Key::Up), &mut inv);
        t.on_event(&ch('^'), &mut inv);
        assert_eq!(t.text(), "^abX\ncd", "첫 줄 Up = 맨 앞");
        t.on_event(&key(Key::Down), &mut inv);
        t.on_event(&key(Key::Down), &mut inv);
        t.on_event(&ch('$'), &mut inv);
        assert_eq!(t.text(), "^abX\ncd$", "마지막 줄 Down = 줄 끝");
    }

    /// 목표 열 유지(Sublime · 09-19): 4열에서 출발 → 빈 줄(1열) → 3열짜리 줄(끝) → 긴 줄이면 다시 4열 · ←/→면 목표 초기화.
    #[test]
    fn vertical_move_keeps_goal_column() {
        let mut t = TextBox::new("p").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 200, 80), &mut inv);
        t.set_focused(true);
        let key = |k| InputEvent::Key {
            key: k,
            shift: false,
            primary: false,
        };
        t.set_text("abcdefg\n\nabc\nabcdefg");
        // 1행 4열(인덱스 4).
        t.select_range(4, 4, &mut inv);
        t.on_event(&key(Key::Down), &mut inv);
        assert_eq!(t.caret(), 8, "빈 줄 = 1열");
        t.on_event(&key(Key::Down), &mut inv);
        assert_eq!(t.caret(), 12, "3열짜리 줄 = 끝(3열)");
        t.on_event(&key(Key::Down), &mut inv);
        assert_eq!(t.caret(), 13 + 4, "긴 줄 = 다시 4열");
        t.on_event(&key(Key::Up), &mut inv);
        t.on_event(&key(Key::Up), &mut inv);
        t.on_event(&key(Key::Up), &mut inv);
        assert_eq!(t.caret(), 4, "위로 돌아와도 4열");
        // ← 뒤엔 새 열이 목표.
        t.on_event(&key(Key::Left), &mut inv);
        t.on_event(&key(Key::Down), &mut inv);
        t.on_event(&key(Key::Down), &mut inv);
        t.on_event(&key(Key::Down), &mut inv);
        assert_eq!(t.caret(), 13 + 3);
    }

    /// 논리 줄 분해 — 첫 글자 char 인덱스가 정확해야 클릭 매핑이 맞는다.
    #[test]
    fn logical_lines_indices() {
        let v = TextBox::logical_lines("ab\ncde\n");
        assert_eq!(v.len(), 3);
        assert_eq!(v[0], (0, "ab"));
        assert_eq!(v[1], (3, "cde"));
        assert_eq!(v[2], (7, ""));
    }

    #[test]
    fn primary_arrows_jump_line_edges() {
        let (mut t, mut inv) = tb();
        t.on_event(&click(5, 15), &mut inv);
        for c in "abc".chars() {
            t.on_event(&ch(c), &mut inv);
        }
        let key = |key, shift, primary| InputEvent::Key {
            key,
            shift,
            primary,
        };
        t.on_event(&key(Key::Left, false, true), &mut inv); // ⌘← = 줄 처음
        t.on_event(&ch('x'), &mut inv);
        assert_eq!(t.text(), "xabc", "⌘/Ctrl+← = 줄 처음(삽입 위치로 검증)");
        t.on_event(&key(Key::Right, false, true), &mut inv); // ⌘→ = 줄 끝
        t.on_event(&ch('z'), &mut inv);
        assert_eq!(t.text(), "xabcz", "⌘/Ctrl+→ = 줄 끝");
        t.on_event(&key(Key::Left, false, true), &mut inv);
        t.on_event(&key(Key::Right, true, true), &mut inv); // ⌘⇧→ = 끝까지 선택
        assert_eq!(
            t.copy_selection().as_deref(),
            Some("xabcz"),
            "⇧ 조합 = 범위 선택"
        );
    }

    /// H-25 — 조합 시작(첫 프리에딧)이 선택을 대체한다(선택 삭제 → 확정 합류).
    #[test]
    fn preedit_start_replaces_selection() {
        let (mut t, mut inv) = tb();
        t.on_event(&click(5, 15), &mut inv);
        for c in "abc".chars() {
            t.on_event(&ch(c), &mut inv);
        }
        t.on_event(&InputEvent::SelectAll, &mut inv);
        t.set_preedit("나", &mut inv); // 조합 시작 = 선택 즉시 삭제
        assert_eq!(t.text(), "", "선택분 제거(표시엔 조합 밑줄만)");
        t.set_preedit("", &mut inv);
        t.on_event(&ch('나'), &mut inv); // 확정 문자 합류(호스트 라우팅 모사)
        assert_eq!(t.text(), "나", "선택이 조합으로 대체됐다");
    }

    /// ★ nexa-sql 10-10 118차 mac: 막 연 문서(되돌리기 스택 비어 있음)에서 낱말을 선택하고 한글 첫 자음(조합 시작)을 치면 선택분이
    /// 지워지는데, ⌘Z로 돌아오지 않았다 — 조합 시작의 선택 삭제가 기록되지 않아서. 지금 = 선택 삭제 + 확정 글자 = **한 단계**.
    #[test]
    fn undo_restores_selection_replaced_by_composition() {
        // ① 시스템 IME 모양(set_preedit → 비움 → 확정 글자): 스택이 빈 채로 시작.
        let (mut t, mut inv) = tb();
        t.on_event(&click(5, 15), &mut inv);
        t.set_text("PRC_RUN_ALL");
        t.on_event(&InputEvent::SelectAll, &mut inv);
        t.set_preedit("ㅋ", &mut inv);
        assert_eq!(t.text(), "", "조합 시작 = 선택 삭제");
        t.on_event(&ch('ㅋ'), &mut inv);
        t.set_preedit("", &mut inv);
        assert_eq!(t.text(), "ㅋ");
        t.on_event(&InputEvent::Undo, &mut inv);
        assert_eq!(
            t.text(),
            "PRC_RUN_ALL",
            "⌘Z 한 번 = 선택분 복원(확정 글자와 한 단계)"
        );
        t.on_event(&InputEvent::Redo, &mut inv);
        assert_eq!(t.text(), "ㅋ", "다시 실행도 한 단계");

        // ② 앱 조합기(자모 → preedit) + 조합 중 ⌘Z(= 먼저 확정 뒤 되돌리기).
        let (mut t, mut inv) = tb();
        set_hangul_app_compose(true);
        t.on_event(&click(5, 15), &mut inv);
        t.set_text("PRC_RUN_ALL");
        t.on_event(&InputEvent::SelectAll, &mut inv);
        t.on_event(&ch('ㅋ'), &mut inv);
        assert_eq!(t.text(), "", "자음 하나 = 조합 중(선택은 지워짐)");
        assert_eq!(t.edit.preedit(), "ㅋ");
        t.on_event(&InputEvent::Undo, &mut inv);
        assert_eq!(
            t.text(),
            "PRC_RUN_ALL",
            "조합 중 ⌘Z = 확정 뒤 한 단계 되돌리기 → 선택분 복원"
        );
        assert!(t.edit.preedit().is_empty());
        // ③ 조합을 Backspace로 비워 취소해도 선택분은 되돌릴 수 있다(묶음 = 삭제만).
        t.on_event(&InputEvent::SelectAll, &mut inv);
        t.on_event(&ch('ㅋ'), &mut inv);
        t.on_event(&ch('\u{8}'), &mut inv);
        assert_eq!((t.text().as_str(), t.edit.preedit()), ("", ""));
        t.on_event(&InputEvent::Undo, &mut inv);
        assert_eq!(t.text(), "PRC_RUN_ALL");
        set_hangul_app_compose(false);
    }

    #[test]
    fn typing_requires_focus_and_reports_change() {
        let (mut t, mut inv) = tb();
        t.on_event(&ch('a'), &mut inv);
        assert_eq!(t.text(), "", "비포커스 = 무입력");
        t.on_event(&click(5, 15), &mut inv);
        assert!(t.is_focused());
        for c in "git".chars() {
            t.on_event(&ch(c), &mut inv);
        }
        assert_eq!(t.text(), "git");
        assert_eq!(t.take_changed().as_deref(), Some("git"));
    }

    #[test]
    fn enter_commits_once() {
        let (mut t, mut inv) = tb();
        t.on_event(&click(5, 15), &mut inv);
        for c in "hi".chars() {
            t.on_event(&ch(c), &mut inv);
        }
        t.on_event(
            &InputEvent::Key {
                key: Key::Enter,
                shift: false,
                primary: false,
            },
            &mut inv,
        );
        assert_eq!(t.take_committed().as_deref(), Some("hi"));
        assert!(t.take_committed().is_none(), "1회성");
    }

    #[test]
    fn placeholder_present_until_typed() {
        let (t, _) = tb();
        assert_eq!(t.text(), "");
        // placeholder는 렌더 전용 — 텍스트 값에는 포함되지 않는다.
    }

    /// 페인트를 한 번 태워 문자 경계 실측을 채운다(클릭→캐럿 변환의 전제).
    fn measure(t: &TextBox) {
        use crate::controls::ProbeCtx;
        let mut probe = ProbeCtx;
        let theme = crate::theme::Theme::dark();
        t.paint(&mut probe, &theme);
    }

    #[test]
    fn select_all_selects_everything() {
        let (mut t, mut inv) = tb();
        t.set_text("hello world");
        t.base.focused = true;
        t.on_event(&InputEvent::SelectAll, &mut inv);
        assert_eq!(t.edit.selected_text().as_deref(), Some("hello world"));
    }

    #[test]
    fn double_click_selects_word_triple_selects_all() {
        let (mut t, mut inv) = tb();
        t.set_text("alpha beta");
        measure(&t);
        // 같은 자리 두 번 = 단어.
        t.on_event(&click(5, 15), &mut inv);
        t.on_event(&click(5, 15), &mut inv);
        assert_eq!(t.edit.selected_text().as_deref(), Some("alpha"));
        // 세 번째 = 전체.
        t.on_event(&click(5, 15), &mut inv);
        assert_eq!(t.edit.selected_text().as_deref(), Some("alpha beta"));
    }

    #[test]
    fn second_click_elsewhere_moves_caret_without_selecting() {
        // 08-13 실기 — 위치 무관 클릭 누적이라 두 번째 단일 클릭이 단어 선택이 됐다.
        let (mut t, mut inv) = tb();
        t.set_text("alpha beta");
        measure(&t);
        t.on_event(&click(5, 15), &mut inv); // 앞쪽
        let far = *t.caret_xs.borrow().last().unwrap(); // 맨 끝 경계
        t.on_event(&click(far, 15), &mut inv); // 다른 위치 = 새 체인
        assert!(
            t.edit.selected_text().is_none(),
            "다른 위치의 두 번째 클릭은 캐럿 이동이지 단어 선택이 아니다"
        );
        assert_eq!(t.edit.caret(), 10, "캐럿은 클릭 지점으로");
    }

    #[test]
    fn shift_click_extends_selection_not_word_select() {
        let (mut t, mut inv) = tb();
        t.set_text("alpha beta");
        measure(&t);
        t.on_event(&click(5, 15), &mut inv); // 캐럿 0
        let far = *t.caret_xs.borrow().last().unwrap();
        t.on_event(
            &InputEvent::MouseDown {
                x: far,
                y: 15,
                shift: true,
                primary: false,
            },
            &mut inv,
        );
        assert_eq!(
            t.edit.selected_text().as_deref(),
            Some("alpha beta"),
            "Shift+클릭 = 앵커에서 클릭 지점까지 확장"
        );
    }

    #[test]
    fn typing_breaks_click_chain() {
        let (mut t, mut inv) = tb();
        t.set_text("alpha");
        measure(&t);
        t.on_event(&click(5, 15), &mut inv);
        t.on_event(&ch('x'), &mut inv); // 키 개입 = 체인 끊김
        measure(&t);
        t.on_event(&click(5, 15), &mut inv);
        assert!(
            t.edit.selected_text().is_none(),
            "클릭-타이핑-클릭은 더블클릭이 아니다"
        );
    }

    #[test]
    fn movement_and_select_keys_request_repaint() {
        // 08-13 실기 — 이동·선택 키가 무효화를 안 밀어 프로필 필드에서
        // ←/→·Shift+←·⌘A가 무반응(화면 불변)으로 보였다.
        let (mut t, _) = tb();
        t.set_text("abc");
        t.base.focused = true;
        let key = |key, shift, primary| InputEvent::Key {
            key,
            shift,
            primary,
        };
        let mut inv = Invalidations::default();
        t.on_event(&key(Key::Left, true, false), &mut inv);
        assert!(!inv.is_empty(), "Shift+← = 다시 그리기 요청");
        let mut inv = Invalidations::default();
        t.on_event(&InputEvent::SelectAll, &mut inv);
        assert!(!inv.is_empty(), "⌘/Ctrl+A = 다시 그리기 요청");
        assert_eq!(t.edit.selected_text().as_deref(), Some("abc"));
    }

    #[test]
    fn display_text_includes_preedit_at_caret() {
        // 아바타 미리보기 등은 "화면에 보이는 그대로"를 써야 한다(08-13 실기).
        let (mut t, mut inv) = tb();
        t.set_text("나");
        t.base.focused = true;
        t.set_preedit("다", &mut inv);
        assert_eq!(t.display_text(), "나다", "조합 중 글자 포함");
        assert_eq!(t.text(), "나", "편집 상태(버퍼)는 불변");
        t.set_preedit("", &mut inv);
        assert_eq!(t.display_text(), "나", "소거 후엔 버퍼 그대로");
    }

    #[test]
    fn delete_key_removes_forward() {
        let (mut t, mut inv) = tb();
        t.set_text("abc");
        t.base.focused = true;
        t.edit.set_caret(0, false);
        t.on_event(
            &InputEvent::Key {
                key: Key::Delete,
                shift: false,
                primary: false,
            },
            &mut inv,
        );
        assert_eq!(t.text(), "bc");
    }

    #[test]
    fn clear_button_resets_and_reports() {
        let mut t = TextBox::new("Search").with_clearable();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 260, 30), &mut inv);
        t.set_text("abc");
        let r = t.clear_rect();
        t.on_event(&click(r.x + 3, r.y + 3), &mut inv);
        assert_eq!(t.text(), "", "× = 초기화");
        assert_eq!(t.take_changed().as_deref(), Some(""), "변경 보고");
        // 값이 없으면 × 영역 클릭은 일반 포커스 클릭.
        t.on_event(&click(r.x + 3, r.y + 3), &mut inv);
        assert_eq!(t.text(), "");
        assert!(t.is_focused());
    }

    #[test]
    fn backspace_edits() {
        let (mut t, mut inv) = tb();
        t.set_text("abc");
        t.base.focused = true;
        t.on_event(&ch('\u{8}'), &mut inv);
        assert_eq!(t.text(), "ab");
    }

    #[test]
    fn clipboard_copy_cut_paste_roundtrip() {
        // ① 08-13 — 모든 텍스트 컨트롤의 기본 에디터 기능(클립보드는 호스트가 잇는다).
        let (mut t, mut inv) = tb();
        t.set_text("hello world");
        t.base.focused = true;
        t.edit.set_selection(0, 5);
        assert_eq!(t.copy_selection().as_deref(), Some("hello"), "복사");
        assert_eq!(t.text(), "hello world", "복사는 내용 불변");
        assert_eq!(
            t.cut_selection(&mut inv).as_deref(),
            Some("hello"),
            "잘라내기"
        );
        assert_eq!(t.text(), " world");
        // 붙여넣기 — 개행·제어문자는 공백 하나로 접는다(단일 행 컨트롤).
        t.edit.set_caret(0, false);
        t.paste("multi\nline\ttext", &mut inv);
        assert_eq!(t.text(), "multi line text world");
        // 비포커스면 전부 무시(다른 컨트롤의 단축키를 삼키지 않는다).
        t.base.focused = false;
        assert!(t.copy_selection().is_none());
        assert!(t.cut_selection(&mut inv).is_none());
        let before = t.text();
        t.paste("x", &mut inv);
        assert_eq!(t.text(), before);
    }

    /// 멀티라인 붙여넣기(08-18) — 개행을 **보존**한다(단일 행은 공백으로 접음).
    /// `\r\n`/`\r`은 `\n`으로 정규화하고 그 외 제어문자(탭)만 접는다.
    #[test]
    fn multiline_paste_preserves_newlines() {
        let mut t = TextBox::new("bio").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 200, 80), &mut inv);
        t.set_focused(true);
        t.paste("가나다\r\n라마바\nAB\tCD\u{7}EF", &mut inv);
        // 개행 정규화 · 탭 보존(09-14 — SQL·코드 들여쓰기) · 그 외 제어문자(BEL)는 버린다.
        assert_eq!(t.text(), "가나다\n라마바\nAB\tCDEF");
    }

    #[test]
    fn drag_beyond_edges_advances_selection() {
        // ① — 영역 밖 드래그 = 한 글자씩 자동 진행(페인트가 캐럿을 따라 스크롤).
        let (mut t, mut inv) = tb();
        t.set_text("abcdef");
        measure(&t);
        t.on_event(&click(5, 15), &mut inv); // 앞쪽 클릭 → 드래그 시작
        let start = t.edit.caret();
        let b = t.bounds();
        for _ in 0..3 {
            t.on_event(
                &InputEvent::MouseMove {
                    x: b.right() + 20,
                    y: 15,
                },
                &mut inv,
            );
        }
        assert_eq!(t.edit.caret(), (start + 3).min(6), "오른쪽 밖 = +1씩");
        assert!(t.edit.selected_text().is_some(), "앵커 유지 = 선택 확장");
        for _ in 0..10 {
            t.on_event(&InputEvent::MouseMove { x: b.x - 20, y: 15 }, &mut inv);
        }
        assert_eq!(t.edit.caret(), 0, "왼쪽 밖 = -1씩(0에서 멈춤)");
    }

    /// fill_rect만 기록하는 캔버스 — 선택 반전·밑줄·캐럿이 상자를 넘는지 검증.
    struct RecCtx(Vec<Rect>);
    impl crate::draw::DrawCtx for RecCtx {
        fn fill_rect(&mut self, r: Rect, _c: crate::theme::Color) {
            self.0.push(r);
        }
        fn text_opaque(
            &mut self,
            _x: i32,
            _y: i32,
            _clip: Rect,
            _t: &str,
            _f: crate::theme::Color,
            _b: crate::theme::Color,
        ) {
        }
        fn text(&mut self, _x: i32, _y: i32, _clip: Rect, _t: &str, _f: crate::theme::Color) {}
        fn text_width(&mut self, text: &str) -> i32 {
            text.chars().count() as i32 * 7
        }
    }

    /// text() 호출 문자열만 기록 — 공백 표시 마크가 실제로 그려지는지.
    struct TextRec(Vec<String>);
    impl crate::draw::DrawCtx for TextRec {
        fn fill_rect(&mut self, _r: Rect, _c: crate::theme::Color) {}
        fn text_opaque(
            &mut self,
            _x: i32,
            _y: i32,
            _clip: Rect,
            _t: &str,
            _f: crate::theme::Color,
            _b: crate::theme::Color,
        ) {
        }
        fn text(&mut self, _x: i32, _y: i32, _clip: Rect, t: &str, _f: crate::theme::Color) {
            self.0.push(t.to_string());
        }
        fn text_width(&mut self, text: &str) -> i32 {
            text.chars().count() as i32 * 7
        }
    }

    /// 공백 표시 = 전체(nexa-sql 사용자 09-17 "전체로 바꿔도 안 보임"): 선택이 없어도 모든 줄의 공백·줄끝 마크가 그려져야 한다.
    #[test]
    fn whitespace_all_mode_draws_marks_without_selection() {
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
        t.set_text(
            "a b
c  d",
        );
        t.set_whitespace(WhitespaceStyle {
            mode: WhitespaceMode::All,
            space: '.',
            tab: '>',
            eol: '$',
            color: None,
            alpha: 0.4,
        });
        let mut rec = TextRec(Vec::new());
        t.paint(&mut rec, &crate::theme::Theme::dark());
        let dots = rec.0.iter().filter(|s| s.as_str() == ".").count();
        let eols = rec.0.iter().filter(|s| s.as_str() == "$").count();
        assert_eq!((dots, eols), (3, 1), "그린 글자: {:?}", rec.0);
    }

    /// 탭 표식은 **칸 안에만**(nexa-sql 09-29): 표식의 클립 폭 = 그 탭 칸 폭(뷰 전체가 아니다) — 글리프가 다음 글자를 덮지 않는다.
    #[test]
    fn narrow_tab_mark_never_covers_next_char() {
        struct ClipRec(Vec<(String, i32)>);
        impl DrawCtx for ClipRec {
            fn fill_rect(&mut self, _r: Rect, _c: crate::theme::Color) {}
            fn text_opaque(
                &mut self,
                _x: i32,
                _y: i32,
                _c: Rect,
                _t: &str,
                _f: crate::theme::Color,
                _b: crate::theme::Color,
            ) {
            }
            fn text(&mut self, _x: i32, _y: i32, clip: Rect, t: &str, _f: crate::theme::Color) {
                self.0.push((t.to_string(), clip.w));
            }
            fn text_width(&mut self, text: &str) -> i32 {
                text.chars().count() as i32 * 7
            }
        }
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
        t.set_indent(4, false);
        t.set_tab_stops(true);
        // "abc\tX" = 탭이 3열에서 4열까지 1칸 · "a\tX" = 3칸.
        t.set_text("abc\tX\na\tX");
        t.set_whitespace(WhitespaceStyle {
            mode: WhitespaceMode::All,
            space: '.',
            tab: '>',
            eol: '\0',
            color: None,
            alpha: 0.4,
        });
        let mut rec = ClipRec(Vec::new());
        t.paint(&mut rec, &crate::theme::Theme::dark());
        let clips: Vec<i32> = rec
            .0
            .iter()
            .filter(|(s, _)| s == ">")
            .map(|(_, w)| *w)
            .collect();
        // 시험 기록기는 글자마다 7px(탭도 한 글자) → 두 탭 모두 한 칸 폭 7로 클립(뷰 폭 380이 아니다).
        assert_eq!(clips, vec![7, 7], "표식 클립 = 탭 칸 폭: {:?}", rec.0);
    }

    /// 선택 모드 = 모든 구간(열 선택·다중 구간)에 공백 표시(nexa-sql 09-28 — 종전엔 마지막 캐럿 구간만) · 줄끝 `$`는 구간이 개행을 담을 때만.
    #[test]
    fn whitespace_selection_mode_covers_every_region() {
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
        t.set_text("a\tb\nc\td\ne f");
        t.set_whitespace(WhitespaceStyle {
            mode: WhitespaceMode::Selection,
            space: '.',
            tab: '>',
            eol: '$',
            color: None,
            alpha: 0.4,
        });
        // 열 선택 흉내: 줄 1·2의 탭만 두 구간으로(개행 없음).
        t.set_regions_pub(&[(1, 2), (5, 6)]);
        let mut rec = TextRec(Vec::new());
        t.paint(&mut rec, &crate::theme::Theme::dark());
        let tabs = rec.0.iter().filter(|s| s.as_str() == ">").count();
        let eols = rec.0.iter().filter(|s| s.as_str() == "$").count();
        assert_eq!(
            (tabs, eols),
            (2, 0),
            "두 구간 모두 · 개행 없으면 $ 없음: {:?}",
            rec.0
        );
        // 줄을 넘는 한 구간 = 개행을 담으므로 첫 줄 끝 $.
        t.set_regions_pub(&[(1, 6)]);
        let mut rec = TextRec(Vec::new());
        t.paint(&mut rec, &crate::theme::Theme::dark());
        let eols = rec.0.iter().filter(|s| s.as_str() == "$").count();
        assert_eq!(eols, 1, "{:?}", rec.0);
    }

    #[test]
    fn selection_highlight_clipped_to_box() {
        // 08-13 실기 — 가로 스크롤 상태의 전체 선택 하이라이트가 컨트롤 좌우로
        // 삐져나왔다(fill_rect는 클립을 모른다 — 뷰포트로 직접 잘라야 한다).
        let (mut t, _inv) = tb();
        t.set_text(&"가나다라마바사아자차".repeat(10)); // 260px 상자를 확실히 넘긴다
        t.base.focused = true;
        t.edit.key(EditKey::SelectAll, false); // 선택 끝(=캐럿)이 오른쪽 밖
        let mut rec = RecCtx(Vec::new());
        let theme = crate::theme::Theme::dark();
        t.paint(&mut rec, &theme);
        let b = t.bounds();
        assert!(!rec.0.is_empty(), "선택 반전이 그려져야 한다");
        for r in &rec.0 {
            assert!(
                r.x >= b.x && r.right() <= b.right(),
                "채움이 상자 밖으로 나갔다: {r:?} vs 상자 {b:?}"
            );
        }
        // ★ 08-14 실기 — 하이라이트가 **뷰포트를 정확히 채워야** 한다(글자 클립과
        // 동일 범위). 좌 10px·우 24px 어긋남이 "좌우 글자 반전 누락"으로 보였다.
        let (vx0, vx1) = (b.x + 10, b.right() - 24); // scale 1.0 기준 s(10)·s(24)
        assert!(
            rec.0.iter().any(|r| r.x == vx0 && r.right() == vx1),
            "전체 선택(스크롤 중) 하이라이트가 뷰포트 전폭이어야 한다: {:?}",
            rec.0
        );
        // 왼쪽 밖 케이스 — 캐럿을 앞으로 옮겨 스크롤을 왼쪽 끝으로 되돌린 뒤
        // 다시 전체 선택(앵커 끝 유지 → 선택이 왼쪽 밖까지 걸치는 상태).
        t.edit.set_caret(0, true);
        let mut rec = RecCtx(Vec::new());
        t.paint(&mut rec, &theme);
        for r in &rec.0 {
            assert!(
                r.x >= b.x && r.right() <= b.right(),
                "왼쪽 케이스 — 채움이 상자 밖: {r:?} vs {b:?}"
            );
        }
    }

    #[test]
    fn hscroll_follows_caret_and_resets_when_fits() {
        // ① — 긴 텍스트에서 캐럿이 항상 보인다(그전엔 오른쪽 밖으로 사라졌다).
        let (mut t, _inv) = tb();
        t.set_text(&"m".repeat(200)); // 260px 상자를 확실히 넘긴다
        t.base.focused = true;
        t.edit.set_caret(200, false);
        measure(&t); // 페인트가 스크롤을 조정한다
        assert!(t.hscroll.get() > 0, "캐럿(끝)이 보이려면 스크롤돼야 한다");
        t.set_text("short");
        measure(&t);
        assert_eq!(t.hscroll.get(), 0, "다 들어가면 스크롤 없음");
    }

    /// nexa-sql 09-18: 포커스 없는 상자는 앞부분부터 · 가로 스크롤 표시는 스크롤할 때만 뜨고 시간이 지나면 사라진다.
    #[test]
    fn unfocused_shows_start_and_hbar_auto_hides() {
        let (mut t, mut inv) = tb();
        t.set_text(&"m".repeat(200));
        t.edit.set_caret(200, false);
        measure(&t);
        assert_eq!(t.hscroll.get(), 0, "포커스 없음 = 첫 글자부터");
        assert!(!t.ml_bars.is_visible(), "스크롤 전에는 표시 없음");
        assert!(!t.is_animating());
        t.on_event(&InputEvent::Wheel { delta: -120 }, &mut inv);
        assert!(t.hscroll.get() > 0);
        assert!(t.ml_bars.is_visible(), "스크롤하면 표시");
        assert!(t.is_animating(), "사라질 때까지 틱을 요청한다");
        t.tick(1_000);
        let late = 1_000 + crate::controls::scroll::hide_delay_ms() + 10;
        t.tick(late);
        assert!(!t.ml_bars.is_visible(), "시간이 지나면 사라진다");
        measure(&t);
        assert!(t.hscroll.get() > 0, "사용자가 옮긴 위치는 유지");
    }

    #[test]
    fn tab_key_and_paste_follow_stops_or_fixed() {
        // 사용자 09-16 — 정지점(Golden): "AND" 뒤 Tab = 1칸 · 절대: 늘 4칸.
        let mut inv = Invalidations::default();
        for (stops, want_key, want_paste) in
            [(true, "AND ", "AND x"), (false, "AND    ", "AND    x")]
        {
            let mut t = TextBox::new("p").with_multiline();
            t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
            t.set_focused(true);
            t.set_indent(4, true);
            t.set_tab_stops(stops);
            t.set_text("AND");
            t.on_event(&InputEvent::Char { c: '\t', now_ms: 0 }, &mut inv);
            assert_eq!(t.text(), want_key, "stops={stops}");
            t.set_text("AND");
            t.paste("\tx", &mut inv);
            assert_eq!(t.text(), want_paste, "stops={stops} 붙여넣기");
        }
    }

    #[test]
    fn paste_expands_tabs_when_indent_spaces() {
        // 사용자 09-15 — 공백 들여쓰기 탭에 붙여넣는 탭 문자는 **탭 폭만큼 공백**이 된다.
        let mut t = TextBox::new("p").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
        t.set_focused(true);
        t.set_indent(4, true);
        t.paste(
            "a	b
	c", &mut inv,
        );
        assert_eq!(
            t.text(),
            "a   b
    c",
            "탭 정지까지 채운다(a 뒤는 3칸)"
        );
        // 탭 들여쓰기 탭은 그대로 둔다.
        let mut t2 = TextBox::new("p").with_multiline();
        t2.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
        t2.set_focused(true);
        t2.set_indent(4, false);
        t2.paste("a	b", &mut inv);
        assert_eq!(t2.text(), "a	b");
        // 폭 2도 설정대로.
        let mut t3 = TextBox::new("p").with_multiline();
        t3.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
        t3.set_focused(true);
        t3.set_indent(2, true);
        t3.paste("	x", &mut inv);
        assert_eq!(t3.text(), "  x");
    }

    #[test]
    fn slow_second_click_starts_drag_not_word_select() {
        // 사용자 09-15 — 같은 자리를 한참 뒤에 다시 누르면 더블클릭이 아니라 새 클릭이다
        // (그전엔 단어가 선택되고 드래그가 시작되지 않았다).
        let (mut t, mut inv) = tb();
        t.set_text("select x;");
        t.on_event(&click(200, 15), &mut inv);
        assert!(t.dragging, "첫 클릭 = 드래그 시작");
        t.on_event(&InputEvent::MouseUp { x: 200, y: 15 }, &mut inv);
        // 더블클릭 간격을 넘긴 두 번째 클릭(시각을 과거로 돌려 흉내).
        t.last_click_at = Some(
            std::time::Instant::now() - std::time::Duration::from_millis(DOUBLE_CLICK_MS + 200),
        );
        t.on_event(&click(200, 15), &mut inv);
        assert!(t.dragging, "간격을 넘긴 클릭은 드래그 시작이어야 한다");
        assert!(t.edit.selection().is_none(), "단어 선택이 되면 안 된다");
    }

    /// 레인보우 쌍 표 · 형제/상위/하위 이동 · 자동 닫기/감싸기/건너뛰기/빈 쌍 삭제(docs/51).
    #[test]
    fn brackets_navigation_and_auto_close() {
        let mut t = TextBox::new("p")
            .with_multiline()
            .with_text("f(a, [bb], {c})");
        t.set_focused(true);
        let mut inv = Invalidations::default();
        t.edit.set_caret(7, false); // bb 사이 (`[bb]` 안 · 괄호 옆이면 "괄호 위"로 본다)
        assert!(t.goto_bracket_parent(false));
        assert_eq!(t.edit.caret(), 5, "감싸는 [ 로");
        assert!(t.goto_bracket_parent(false));
        assert_eq!(t.edit.caret(), 1, "부모 ( 로");
        assert!(t.goto_bracket_child(false));
        assert_eq!(t.edit.caret(), 5, "첫 자식 [");
        assert!(t.goto_bracket_sibling(true, false));
        assert_eq!(t.edit.caret(), 11, "다음 형제 중괄호");
        assert!(t.goto_bracket_sibling(false, false));
        assert_eq!(t.edit.caret(), 5);
        assert!(!t.goto_bracket_sibling(false, false), "더 없음");
        // 자동 닫기
        let mut a = TextBox::new("p").with_multiline().with_text("");
        a.set_focused(true);
        for c in ['(', 'x'] {
            a.on_event(&InputEvent::Char { c, now_ms: 0 }, &mut inv);
        }
        assert_eq!(a.text(), "(x)");
        a.on_event(&InputEvent::Char { c: ')', now_ms: 0 }, &mut inv);
        assert_eq!(
            (a.text().as_str(), a.edit.caret()),
            ("(x)", 3),
            "닫힘 건너뛰기"
        );
        a.on_event(&InputEvent::Char { c: '"', now_ms: 0 }, &mut inv);
        assert_eq!(a.text(), "(x)\"\"");
        a.on_event(
            &InputEvent::Char {
                c: '\u{8}',
                now_ms: 0,
            },
            &mut inv,
        );
        assert_eq!(a.text(), "(x)", "빈 쌍 Backspace = 둘 다");
        // 감싸기
        a.edit.set_selection(1, 2);
        a.on_event(&InputEvent::Char { c: '[', now_ms: 0 }, &mut inv);
        assert_eq!(a.text(), "([x])");
        assert_eq!(a.edit.selection(), Some((2, 3)));
        // 끄면 그냥 삽입
        let mut b = TextBox::new("p").with_multiline().with_text("");
        b.set_bracket_opts(BracketOpts {
            auto_close: false,
            ..BracketOpts::default()
        });
        b.set_focused(true);
        b.on_event(&InputEvent::Char { c: '(', now_ms: 0 }, &mut inv);
        assert_eq!(b.text(), "(");
    }

    /// T-117: LCS 표 상한(1500줄)을 넘는 구간 — 멀리 떨어진 곳만 바뀌면 그 줄만 표시(종전 = 사이 전체 Modified) · 작은 구간의
    /// 종전 결과와 같은 뜻(수정 · 추가 · 삭제 쐐기) · 차이가 너무 크면 종전처럼 구간 전체 Modified.
    #[test]
    fn diff_lines_over_cap_marks_only_changed_lines() {
        let base: Vec<String> = (0..6000).map(|i| format!("line {i}")).collect();
        let mut cur_s = base.clone();
        cur_s[10] = "changed near top".into();
        cur_s.insert(3000, "inserted in the middle".into());
        cur_s.remove(5500);
        let cur: Vec<&str> = cur_s.iter().map(String::as_str).collect();
        assert_eq!(
            diff_lines(&base, &cur),
            vec![
                (10, DiffKind::Modified),
                (3000, DiffKind::Added),
                (5500, DiffKind::DeletedAbove),
            ]
        );
        // 줄 해시로도 같은 결과(편집기가 실제로 쓰는 길).
        let hb: Vec<u64> = base.iter().map(|l| line_hash(l)).collect();
        let hc: Vec<u64> = cur.iter().map(|l| line_hash(l)).collect();
        assert_eq!(diff_seq_hint(&hb, &hc, None), diff_lines(&base, &cur));
        // 전혀 다른 큰 구간 = Myers 포기 → 종전처럼 전체 Modified.
        let other_s: Vec<String> = (0..4000).map(|i| format!("other {i}")).collect();
        let other: Vec<&str> = other_s.iter().map(String::as_str).collect();
        let d = diff_lines(&base, &other);
        assert_eq!(d.len(), 4000);
        assert!(d.iter().all(|(_, k)| *k == DiffKind::Modified));
    }

    /// 줄 변경 표시(기준선 디프): 수정 · 추가 · 삭제 쐐기 · 저장하면 사라짐.
    #[test]
    fn diff_marks_added_modified_deleted() {
        let base: Vec<String> = ["a", "b", "c", "d"].iter().map(|s| s.to_string()).collect();
        let cur = ["a", "B", "c", "x", "d"];
        let d = diff_lines(&base, &cur);
        assert_eq!(d, vec![(1, DiffKind::Modified), (3, DiffKind::Added)]);
        let cur2 = ["a", "d"];
        assert_eq!(diff_lines(&base, &cur2), vec![(1, DiffKind::DeletedAbove)]);
        // 빈 줄 묶음 안 삽입(사용자 09-23): 힌트 없이는 묶음 끝(4), 힌트(캐럿 1)면 편집한 자리(1).
        let base2: Vec<String> = ["x", "", "", "", "y"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let cur3 = ["x", "", "", "", "", "y"];
        assert_eq!(diff_lines(&base2, &cur3), vec![(4, DiffKind::Added)]);
        assert_eq!(
            diff_lines_hint(&base2, &cur3, Some(1)),
            vec![(1, DiffKind::Added)]
        );
        assert_eq!(
            diff_lines_hint(&base2, &cur3, Some(2)),
            vec![(2, DiffKind::Added)]
        );
        assert_eq!(
            diff_lines_hint(&base2, &cur3, Some(9)),
            vec![(4, DiffKind::Added)],
            "힌트가 뒤면 그대로"
        );
        let cur4 = ["x", "", "", "y"];
        assert_eq!(
            diff_lines_hint(&base2, &cur4, Some(1)),
            vec![(1, DiffKind::DeletedAbove)]
        );
        let mut t = TextBox::new("p").with_multiline().with_text("a\nb");
        t.set_baseline(Some("a\nb"));
        assert!(t.diff_marks().is_empty());
        t.set_focused(true);
        t.edit.set_caret(3, false);
        let mut inv = Invalidations::default();
        t.on_event(
            &InputEvent::Key {
                key: Key::Enter,
                shift: false,
                primary: false,
            },
            &mut inv,
        );
        t.on_event(&InputEvent::Char { c: 'z', now_ms: 0 }, &mut inv);
        assert_eq!(t.diff_marks(), vec![(2, DiffKind::Added)]);
        t.set_baseline(Some(&t.text()));
        assert!(t.diff_marks().is_empty(), "저장 = 기준선 갱신 → 표시 없음");
        // 사건 경로를 지나지 않는 편집(명령 · 사용자 09-23 줄 복제)도 본문 세대로 잡는다.
        t.edit.set_caret(0, false);
        assert!(t.edit_command(crate::edit::EditCommand::DuplicateLines));
        assert_eq!(
            t.diff_marks(),
            vec![(1, DiffKind::Added)],
            "복제한 줄에 표시"
        );
    }

    /// ★ T-145 난수 대조: 해시 증분 경로(`diff_marks`) == 종전 전체 경로(`diff_lines_hint`(줄 글)) — 삽입·삭제·개행·되돌리기를 섞은 편집 400회.
    fn feed_chars(t: &mut TextBox, inv: &mut Invalidations, s: &str) {
        for c in s.chars() {
            t.on_event(&InputEvent::Char { c, now_ms: 0 }, inv);
        }
    }

    #[test]
    fn diff_marks_incremental_matches_full_model() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = move |n: usize| -> usize {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let base_text: String = (0..60)
            .map(|i| match i % 7 {
                0 => String::new(),
                1 => "SELECT 1 FROM T;".to_string(),
                _ => format!("line {i} 한글 ({i})"),
            })
            .collect::<Vec<_>>()
            .join("\n");
        let base_lines: Vec<String> = base_text.lines().map(str::to_string).collect();
        let mut t = TextBox::new("p").with_multiline().with_text(&base_text);
        t.set_baseline(Some(&base_text));
        t.set_focused(true);
        let mut inv = Invalidations::default();
        for step in 0..400 {
            let len = t.edit.len();
            let pos = rnd(len + 1);
            t.edit.set_caret(pos, false);
            match rnd(6) {
                0 => feed_chars(&mut t, &mut inv, "\n"),
                1 => feed_chars(&mut t, &mut inv, "x"),
                2 => feed_chars(&mut t, &mut inv, "SELECT 1 FROM T;"),
                3 if pos > 0 => {
                    // Backspace = `Char('\u{8}')`.
                    t.on_event(
                        &InputEvent::Char {
                            c: '\u{8}',
                            now_ms: 0,
                        },
                        &mut inv,
                    );
                }
                4 if step % 9 == 0 => {
                    assert!(t.edit_command(crate::edit::EditCommand::DuplicateLines));
                }
                _ => feed_chars(&mut t, &mut inv, "한"),
            }
            let text = t.text();
            let cur: Vec<&str> = text.lines().collect();
            let hint = t.edit.buf().line_of(t.edit.caret());
            let expect = diff_lines_hint(&base_lines, &cur, Some(hint));
            assert_eq!(t.diff_marks(), expect, "step {step} text={text:?}");
        }
        // 통째 교체(epoch) 뒤에도 같다.
        t.set_text("new\nbody\n");
        let text = t.text();
        let cur: Vec<&str> = text.lines().collect();
        let hint = t.edit.buf().line_of(t.edit.caret());
        assert_eq!(
            t.diff_marks(),
            diff_lines_hint(&base_lines, &cur, Some(hint))
        );
    }

    /// Ctrl+M 괄호 짝 이동 · Ctrl+Shift+M 괄호 안 → 괄호 포함 확장(Sublime · T-114) · 주석 뒤 키워드는 들여쓰기 규칙에서 제외.
    #[test]
    fn bracket_goto_and_expand() {
        let mut t = TextBox::new("p")
            .with_multiline()
            .with_text("f(a, (b), c) x");
        t.set_focused(true);
        t.edit.set_caret(1, false); // '(' 앞
        assert!(t.goto_bracket(false));
        assert_eq!(t.edit.caret(), 12, "짝 닫힘 뒤로");
        assert!(t.goto_bracket(false));
        assert_eq!(t.edit.caret(), 1, "다시 열림으로");
        t.edit.set_caret(7, false); // 'b' 위(안쪽 괄호 안)
        assert!(t.expand_to_brackets());
        assert_eq!(t.edit.selection(), Some((6, 7)), "안쪽 괄호 안");
        assert!(t.expand_to_brackets());
        assert_eq!(t.edit.selection(), Some((5, 8)), "괄호 포함");
        assert!(t.expand_to_brackets());
        assert_eq!(t.edit.selection(), Some((2, 11)), "바깥 괄호 안");
        // 주석 뒤 BEGIN은 증가 규칙 아님
        let mut c = TextBox::new("p").with_multiline().with_text("x -- BEGIN");
        c.set_indent(2, true);
        c.set_focused(true);
        c.edit.set_caret(10, false);
        let mut inv = Invalidations::default();
        c.on_event(
            &InputEvent::Key {
                key: Key::Enter,
                shift: false,
                primary: false,
            },
            &mut inv,
        );
        assert_eq!(c.text(), "x -- BEGIN\n");
    }

    /// T-115: 문자열·줄 주석 안의 괄호·낱말은 들여쓰기 규칙에서 뺀다 — 코드 자리 판정 + Enter 결과.
    #[test]
    fn auto_indent_ignores_brackets_in_strings_and_comments() {
        let m = |s: &str| {
            let (mask, end) = indent_code_mask(s);
            (
                s.chars()
                    .zip(mask)
                    .filter(|(_, ok)| *ok)
                    .map(|(c, _)| c)
                    .collect::<String>(),
                end,
            )
        };
        assert_eq!(m("a = '(' + b"), ("a =  + b".to_string(), 11));
        assert_eq!(m("x '--' y -- (z"), ("x  y ".to_string(), 9));
        assert_eq!(m("a - b \"(\" c"), ("a - b  c".to_string(), 11));
        assert_eq!(m("it''s ( -- c"), ("its ( ".to_string(), 8));
        assert_eq!(m("f('abc ("), ("f(".to_string(), 8));
        let enter = InputEvent::Key {
            key: Key::Enter,
            shift: false,
            primary: false,
        };
        let run = |text: &str| {
            let mut t = TextBox::new("p").with_multiline().with_text(text);
            t.set_indent(4, true);
            t.set_focused(true);
            let mut inv = Invalidations::default();
            t.edit.set_caret(text.chars().count(), false);
            t.on_event(&enter, &mut inv);
            t.text()
        };
        // 문자열 안의 여는 괄호로 끝나는 줄 = 유지(들여쓰지 않는다).
        assert_eq!(
            run("  WHERE c = '('"),
            "  WHERE c = '('
  "
        );
        assert_eq!(
            run("  WHERE c = 'x ("),
            "  WHERE c = 'x (
  "
        );
        // 주석 안의 괄호·낱말 = 유지 · 문자열 안의 `--`는 주석이 아니다(그 뒤의 진짜 괄호는 규칙대로).
        assert_eq!(
            run("  x -- note ("),
            "  x -- note (
  "
        );
        assert_eq!(
            run("  x -- BEGIN"),
            "  x -- BEGIN
  "
        );
        assert_eq!(
            run("  f('--', ("),
            "  f('--', (
      "
        );
        // 코드의 여는 괄호로 끝나는 줄 = 종전대로 증가.
        assert_eq!(
            run("  f("),
            "  f(
      "
        );
        assert_eq!(
            run("  BEGIN"),
            "  BEGIN
      "
        );
    }

    /// Auto indent(docs/49): 유지 · 증가 · 괄호 사이 · 닫힘 내어쓰기 · 이탈 시 비움.
    #[test]
    fn auto_indent_enter_close_and_trim() {
        let mut t = TextBox::new("p").with_multiline().with_text("");
        t.set_indent(4, true);
        t.set_focused(true);
        let mut inv = Invalidations::default();
        let enter = InputEvent::Key {
            key: Key::Enter,
            shift: false,
            primary: false,
        };
        let type_str = |t: &mut TextBox, s: &str, inv: &mut Invalidations| {
            for c in s.chars() {
                t.on_event(&InputEvent::Char { c, now_ms: 0 }, inv);
            }
        };
        type_str(&mut t, "    SELECT a", &mut inv);
        t.on_event(&enter, &mut inv);
        assert_eq!(t.text(), "    SELECT a\n    ", "유지");
        type_str(&mut t, "BEGIN", &mut inv);
        t.on_event(&enter, &mut inv);
        assert_eq!(
            t.text(),
            "    SELECT a\n    BEGIN\n        ",
            "키워드 뒤 증가"
        );
        type_str(&mut t, "END", &mut inv);
        assert_eq!(
            t.text(),
            "    SELECT a\n    BEGIN\n    END",
            "END 입력 = 내어쓰기"
        );
        // 괄호 사이
        let mut b = TextBox::new("p").with_multiline().with_text("f()");
        b.set_indent(2, true);
        b.set_focused(true);
        b.edit.set_caret(2, false);
        b.on_event(&enter, &mut inv);
        assert_eq!(b.text(), "f(\n  \n)", "indentOutdent");
        assert_eq!(b.edit.caret(), 5);
        // 이탈 시 자동 공백 비움
        let mut c = TextBox::new("p").with_multiline().with_text("  x");
        c.set_indent(2, true);
        c.set_focused(true);
        c.edit.set_caret(3, false);
        c.on_event(&enter, &mut inv);
        assert_eq!(c.text(), "  x\n  ");
        c.on_event(
            &InputEvent::Key {
                key: Key::Up,
                shift: false,
                primary: false,
            },
            &mut inv,
        );
        assert_eq!(c.text(), "  x\n", "떠나면 공백만 남은 줄은 비움");
        // 끄면 개행만
        let mut d = TextBox::new("p").with_multiline().with_text("  x");
        d.set_auto_indent(
            AutoIndent {
                enabled: false,
                ..AutoIndent::default()
            },
            IndentRules::sql(),
        );
        d.set_focused(true);
        d.edit.set_caret(3, false);
        d.on_event(&enter, &mut inv);
        assert_eq!(d.text(), "  x\n");
    }

    /// 단어/서브워드 키 · 스마트 Home · Ctrl+Home/End(사용자 09-17 Sublime 커서 규칙).
    #[test]
    fn word_keys_smart_home_and_doc_edges() {
        let mut t = TextBox::new("p")
            .with_multiline()
            .with_text("    sales_customer x\nnext");
        let key = |k: Key, shift: bool, primary: bool| InputEvent::Key {
            key: k,
            shift,
            primary,
        };
        let mut inv = Invalidations::default();
        t.set_focused(true);
        t.edit.set_caret(4, false);
        t.on_event(&key(Key::WordRight, false, false), &mut inv);
        assert_eq!(t.edit.caret(), 18, "sales_customer|");
        t.edit.set_caret(4, false);
        t.on_event(&key(Key::SubwordRight, false, false), &mut inv);
        assert_eq!(t.edit.caret(), 9, "sales|_");
        t.on_event(&key(Key::SubwordLeft, true, false), &mut inv);
        assert_eq!(t.edit.selection(), Some((4, 9)), "Shift = 선택 확장");
        // 스마트 Home: 첫 글자 → 열 0 → 첫 글자
        t.edit.set_caret(10, false);
        t.on_event(&key(Key::Home, false, false), &mut inv);
        assert_eq!(t.edit.caret(), 4);
        t.on_event(&key(Key::Home, false, false), &mut inv);
        assert_eq!(t.edit.caret(), 0);
        t.on_event(&key(Key::Home, false, false), &mut inv);
        assert_eq!(t.edit.caret(), 4);
        t.on_event(&key(Key::End, false, true), &mut inv);
        assert_eq!(t.edit.caret(), 25, "Ctrl+End = 문서 끝");
        t.on_event(&key(Key::Home, false, true), &mut inv);
        assert_eq!(t.edit.caret(), 0, "Ctrl+Home = 문서 처음");
    }

    /// 뒤→앞으로 드래그한 선택(캐럿이 앞)에서 Ctrl+D → 추가 구간도 캐럿이 앞(사용자 09-17).
    #[test]
    fn ctrl_d_keeps_reversed_caret_side() {
        let mut t = TextBox::new("p").with_multiline().with_text("ab cd ab cd");
        t.edit.set_selection(2, 0);
        assert!(t.edit.selection_reversed());
        assert!(t.select_next_occurrence());
        assert_eq!(t.edit.selection(), Some((6, 8)));
        assert_eq!(t.edit.caret(), 6, "새 구간도 캐럿이 앞");
        assert!(t.edit.selection_reversed());
    }

    #[test]
    fn ctrl_d_selects_word_then_next_occurrence() {
        // 사용자 09-15 — Sublime Ctrl+D.
        let mut t = TextBox::new("p").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
        t.set_focused(true);
        t.set_text("sum a sum b sum");
        t.edit.set_caret(1, false); // 첫 "sum" 안
        assert!(t.select_next_occurrence(), "첫 누름 = 단어 선택");
        assert_eq!(t.edit.selection(), Some((0, 3)));
        assert!(t.select_next_occurrence(), "두 번째 = 다음 출현 추가");
        assert_eq!(t.edit.regions(), vec![(0, 3), (6, 9)]);
        assert!(t.select_next_occurrence());
        assert_eq!(t.selection_count(), 3);
        assert!(!t.select_next_occurrence(), "더 없으면 false");
        // 타이핑은 세 곳 모두에.
        t.on_event(&ch('X'), &mut inv);
        assert_eq!(t.text(), "X a X b X");
        // Esc = 접기.
        assert!(t.clear_multi());
        assert!(!t.has_multi());
    }

    /// Ctrl+K,Ctrl+D = 건너뛰기: 하나뿐이면 옮기고 · 여럿이면 마지막 것을 버리고 다음을 더한다 · 더 없으면 그대로.
    #[test]
    fn skip_next_occurrence_replaces_last_region() {
        let mut t = TextBox::new("p").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
        t.set_focused(true);
        t.set_text("sum a sum b sum c sum");
        t.edit.set_caret(1, false);
        assert!(t.skip_next_occurrence(), "선택이 없으면 Ctrl+D와 같다");
        assert_eq!(t.edit.regions(), vec![(0, 3)]);
        assert!(t.skip_next_occurrence(), "하나뿐이면 다음으로 옮긴다");
        assert_eq!(t.edit.regions(), vec![(6, 9)]);
        assert!(t.select_next_occurrence());
        assert_eq!(t.edit.regions(), vec![(6, 9), (12, 15)]);
        assert!(
            t.skip_next_occurrence(),
            "마지막(12..15)을 버리고 다음(18..21)"
        );
        assert_eq!(t.edit.regions(), vec![(6, 9), (18, 21)]);
        assert!(t.select_next_occurrence(), "끝이면 처음으로 되돌아 0..3");
        assert_eq!(t.edit.regions(), vec![(0, 3), (6, 9), (18, 21)]);
        assert!(
            t.select_next_occurrence(),
            "건너뛴 12..15도 다시 잡을 수 있다"
        );
        assert_eq!(t.selection_count(), 4);
        assert!(!t.skip_next_occurrence(), "더 없으면 false · 선택 유지");
        assert_eq!(t.selection_count(), 4);
    }

    #[test]
    fn alt_shift_drag_makes_column_selection() {
        let mut t = TextBox::new("p").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
        t.set_focused(true);
        t.set_text("abcd\nefgh\nijkl");
        measure(&t); // 줄 배치 기록(히트테스트 근거)
        let lay: Vec<(i32, usize)> = t
            .line_lay
            .borrow()
            .iter()
            .map(|l| (l.top, l.start_idx))
            .collect();
        assert_eq!(lay.len(), 3, "세 줄이 배치돼야 한다");
        let x1 = t.line_lay.borrow()[0].xs[1]; // 첫 줄 1열 경계 x
        let x3 = t.line_lay.borrow()[0].xs[3]; // 첫 줄 3열 경계 x
        t.set_column_mode(true);
        t.on_event(
            &InputEvent::MouseDown {
                x: x1,
                y: lay[0].0 + 2,
                shift: true,
                primary: false,
            },
            &mut inv,
        );
        assert!(t.column_dragging());
        t.on_event(
            &InputEvent::MouseMove {
                x: x3,
                y: lay[2].0 + 2,
            },
            &mut inv,
        );
        assert_eq!(t.selection_count(), 3, "세 줄에 걸친 블록");
        t.on_event(
            &InputEvent::MouseUp {
                x: x3,
                y: lay[2].0 + 2,
            },
            &mut inv,
        );
        assert!(!t.column_dragging());
        t.on_event(&ch('.'), &mut inv);
        assert_eq!(t.text(), "a.d\ne.h\ni.l", "블록이 한 번에 대체된다");
    }
}

#[cfg(test)]
mod long_line_tests {
    use super::*;
    use crate::controls::ProbeCtx;

    /// 긴 줄을 보이는 구간만 그려도(T-555) 클릭 → 글자 · 캐럿 x · 세로 이동이 줄 전체로 그린 것과 같다 — 가로로 여러 자리에 옮겨 가며 대조.
    #[test]
    fn long_line_window_matches_full_layout() {
        let theme = crate::theme::Theme::dark();
        let mut inv = Invalidations::default();
        let mk = |window: bool| {
            let mut t = TextBox::new("").with_multiline();
            t.long_window = window;
            let mut inv = Invalidations::default();
            t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
            // 한글이 섞인 긴 줄(바이트 ≠ 글자) + 짧은 줄.
            let long: String = "ab 가나 cd,".repeat(LONG_LINE / 4);
            t.set_text(&format!("short\n{long}\ntail"));
            t
        };
        let (mut a, mut b) = (mk(true), mk(false));
        let n = a.text().lines().nth(1).map_or(0, |l| l.chars().count());
        for hs in [0, 37, 4_000, 31_111, 1_000_000_000] {
            for t in [&mut a, &mut b] {
                t.mhscroll.set(hs);
                t.paint(&mut ProbeCtx, &theme);
            }
            // 가로 스크롤은 페인트가 범위 안으로 맞춘다 — 둘이 같은 값이어야 한다.
            assert_eq!(a.mhscroll.get(), b.mhscroll.get());
            let (la, lb) = (a.line_lay.borrow().clone(), b.line_lay.borrow().clone());
            assert_eq!(la.len(), lb.len());
            // 짧은 줄은 그대로 · 긴 줄은 구간만(끝까지 스크롤하지 않았으면 더 짧다).
            assert_eq!(
                (la[0].start_idx, la[0].xs.clone()),
                (lb[0].start_idx, lb[0].xs.clone())
            );
            assert_eq!(la[1].row_start, lb[1].start_idx);
            assert!(la[1].xs.len() <= lb[1].xs.len() && lb[1].xs.len() == n + 1);
            let off = la[1].start_idx - la[1].row_start;
            assert_eq!(la[1].xs[..], lb[1].xs[off..off + la[1].xs.len()]);
            // 화면 안 어디를 눌러도 같은 글자 · 같은 캐럿 x.
            let y = la[1].top + 2;
            for x in (0..400).step_by(7) {
                let (ia, ib) = (a.ml_caret_at(x, y), b.ml_caret_at(x, y));
                assert_eq!(ia, ib, "hs={hs} x={x}");
                assert_eq!(a.caret_x_of(ia), b.caret_x_of(ib));
                assert_eq!(
                    a.idx_at_x_in_line(la[1].row_start, x),
                    b.idx_at_x_in_line(lb[1].start_idx, x)
                );
            }
        }
        // 구간 밖 글자의 좌표는 없다(None) — 패닉하지 않는다.
        a.mhscroll.set(0);
        a.paint(&mut ProbeCtx, &theme);
        let row = a.line_lay.borrow()[1].row_start;
        assert_eq!(a.caret_x_of(row + n), None);
        assert!(a.caret_x_of(row + 1).is_some());
        // 긴 줄에 캐럿 · 선택 · 입력이 있어도 그린다(가운데 · 끝).
        a.set_focused(true);
        for at in [row + n / 2, row + n] {
            a.edit.set_caret(at, false);
            a.edit.set_caret(at.saturating_sub(3000), true);
            a.paint(&mut ProbeCtx, &theme);
            a.on_event(&InputEvent::Char { c: 'x', now_ms: 0 }, &mut inv);
            a.paint(&mut ProbeCtx, &theme);
        }
    }

    /// 캐럿이 보이는 구간 밖(긴 줄 끝)에 있고 사용자가 줄 앞으로 스크롤해 두었으면 캐럿을 그리지 않는다 — 종전엔 구간에 없는
    /// 좌표를 0으로 읽어 **줄 첫머리에 가짜 캐럿**을 그렸다(줄 전체로 그리면 캐럿은 화면 밖이다 · nexa-sql T-555).
    #[test]
    fn caret_outside_the_long_window_is_not_drawn() {
        use crate::controls::RecordCtx;
        let theme = crate::theme::Theme::dark();
        let mk = |window: bool| {
            let mut t = TextBox::new("").with_multiline();
            t.long_window = window;
            let mut inv = Invalidations::default();
            t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
            t.set_focused(true);
            t.set_text(&"ab 가나 cd,".repeat(LONG_LINE));
            let end = t.text().chars().count();
            t.edit.set_caret(end, false);
            // 사용자가 줄 앞으로 되돌려 스크롤한 상태(캐럿을 따라가지 않는다).
            t.ml_user_scrolled = true;
            t.mhscroll.set(0);
            t
        };
        let carets = |t: &TextBox| {
            let mut rc = RecordCtx {
                line_h: 16,
                ..RecordCtx::default()
            };
            t.paint(&mut rc, &theme);
            assert_eq!(t.mhscroll.get(), 0, "스크롤은 그대로");
            rc.fills
                .iter()
                .filter(|(r, c)| *c == theme.text && r.w <= 2)
                .map(|(r, _)| *r)
                .collect::<Vec<Rect>>()
        };
        let (win, full) = (carets(&mk(true)), carets(&mk(false)));
        assert!(full.is_empty(), "줄 전체로 그리면 캐럿은 화면 밖: {full:?}");
        assert_eq!(win, full, "구간 그리기도 같아야 한다");
    }

    /// 그린 것을 **화면에 보이는 것**으로 줄인 꼴 — 글자마다 (x, y, 글자, 색) · 채움 · 둥근 채움 · 외곽선. 줄 전체로 그리면 화면 밖
    /// 글자까지 기록에 남으므로 클립에 걸친 글자만 남긴다(기록기의 글자 폭 = 7).
    type Seen = (Vec<(i32, i32, char, String)>, Vec<String>);

    fn seen(t: &TextBox, theme: &Theme) -> Seen {
        let mut rc = crate::controls::RecordCtx {
            line_h: 16,
            ..crate::controls::RecordCtx::default()
        };
        t.paint(&mut rc, theme);
        let mut glyphs = Vec::new();
        for ((x, y, clip, text), col) in rc.texts.iter().zip(&rc.text_colors) {
            for (i, ch) in text.chars().enumerate() {
                let gx = x + 7 * i as i32;
                if gx + 7 > clip.x && gx < clip.x + clip.w && clip.h > 0 {
                    glyphs.push((gx, *y, ch, format!("{col:?}")));
                }
            }
        }
        glyphs.sort();
        // 도형도 화면(상자) 안에 걸친 것만 — 줄 전체로 그리면 화면 밖 자리의 밑줄 채움이 기록에 남는다.
        let on_screen = |r: &Rect| r.x < 400 && r.x + r.w > 0 && r.w > 0 && r.h > 0;
        let mut shapes: Vec<String> = rc
            .fills
            .iter()
            .filter(|f| on_screen(&f.0))
            .map(|f| format!("fill {f:?}"))
            .chain(
                rc.round_rects
                    .iter()
                    .filter(|f| on_screen(&f.0))
                    .map(|f| format!("round {f:?}")),
            )
            .chain(
                rc.strokes
                    .iter()
                    .filter(|f| on_screen(&f.0))
                    .map(|f| format!("stroke {f:?}")),
            )
            .collect();
        shapes.sort();
        (glyphs, shapes)
    }

    fn rng(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    /// ★ T-555 다: 조합 중에도 긴 줄을 보이는 구간만 그린다 — 줄 전체로 그린 것(`long_window` 끔)과 화면에 보이는 글자 · 색 · 채움 ·
    /// 캐럿 · 클릭 좌표가 같다. 조합 자리(조합 줄 앞 · 긴 줄의 앞 · 띠 경계 · 가운데 · 끝 · 뒤 줄) × 조합 글(1~3자 · 바뀜 · 취소) ×
    /// ASCII · 한글 × 가로 스크롤(캐럿 따라감 · 사용자 스크롤 난수) × 찾기 표시 · 선택을 지우며 시작하는 조합.
    #[test]
    fn preedit_long_line_window_matches_full_paint() {
        let theme = Theme::dark();
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        for (unit, unit2) in [
            ("sel(a, [b]) from t; ", "x = (1); "),
            ("값(가나) abc; ", "한글 [줄] 둘; "),
        ] {
            let long = unit.repeat(LONG_LINE * 3 / unit.chars().count() + 3);
            let long2 = unit2.repeat(LONG_LINE * 2 / unit2.chars().count() + 1);
            let text = format!("short ab\n{long}\nmid 가나\n{long2}\ntail");
            let starts: Vec<usize> = std::iter::once(0)
                .chain(
                    text.chars()
                        .enumerate()
                        .filter(|(_, c)| *c == '\n')
                        .map(|(i, _)| i + 1),
                )
                .collect();
            let n1 = long.chars().count();
            let mk = |window: bool, caret: usize, sel: usize| {
                let mut t = TextBox::new("").with_multiline();
                t.long_window = window;
                let mut inv = Invalidations::default();
                t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
                t.set_focused(true);
                t.set_text(&text);
                t.set_find_marks(vec![
                    (caret.saturating_sub(4), caret + 3),
                    (starts[3] + 5, starts[3] + 9),
                ]);
                t.edit.set_caret(caret.saturating_sub(sel), false);
                t.edit.set_caret(caret, true);
                t
            };
            let spots = [
                (0usize, 8usize),
                (1, 0),
                (1, 8),
                (1, LONG_LINE - 1),
                (1, LONG_LINE),
                (1, LONG_LINE + 1),
                (1, n1 / 2),
                (1, n1 - 1),
                (1, n1),
                (2, 3),
                (3, LONG_LINE + 17),
            ];
            for (k, (line, col)) in spots.into_iter().enumerate() {
                let caret = starts[line] + col;
                // 셋에 하나는 선택(긴 줄에 걸친 3000자)을 지우며 조합을 시작한다.
                let sel = if k % 3 == 2 { 3000.min(col) } else { 0 };
                let (mut a, mut b) = (mk(true, caret, sel), mk(false, caret, sel));
                let mut inv = Invalidations::default();
                for pre in ["ㄱ", "가", "각", "가나다", "가", ""] {
                    let n = pre.chars().count();
                    a.set_preedit(pre, &mut inv);
                    b.set_preedit(pre, &mut inv);
                    for round in 0..4 {
                        // 0 = 캐럿을 따라간다 · 그 밖 = 사용자가 스크롤해 둔 자리(0 · 띠 경계 근처 · 아무 데나).
                        let hs = match round {
                            0 => None,
                            1 => Some(0),
                            2 => Some((LONG_LINE as i32) * 7 - 200 + (rng(&mut seed) % 400) as i32),
                            _ => Some((rng(&mut seed) % (n1 as u64 * 7 + 900)) as i32),
                        };
                        for t in [&mut a, &mut b] {
                            t.ml_user_scrolled = hs.is_some();
                            if let Some(hs) = hs {
                                t.mhscroll.set(hs);
                            }
                        }
                        let tag = format!(
                            "unit={unit:?} spot={line}:{col} sel={sel} pre={pre:?} hs={hs:?}"
                        );
                        let (sa, sb) = (seen(&a, &theme), seen(&b, &theme));
                        assert_eq!(a.mhscroll.get(), b.mhscroll.get(), "{tag}");
                        assert_eq!(sa.0, sb.0, "글자: {tag}");
                        assert_eq!(sa.1, sb.1, "도형: {tag}");
                        // 좌표: 행의 진짜 시작(표시 좌표) = 조합 줄까지는 버퍼 줄 시작 · 조합 줄 뒤는 조합 글 수만큼 밀린다.
                        let (la, lb) = (a.line_lay.borrow().clone(), b.line_lay.borrow().clone());
                        assert_eq!(la.len(), lb.len(), "{tag}");
                        let caret_line = a.edit.buf().line_of(a.edit.caret());
                        for (i, (ra, rb)) in la.iter().zip(&lb).enumerate() {
                            let want =
                                a.edit.buf().line_start(i) + if i > caret_line { n } else { 0 };
                            assert_eq!(ra.row_start, want, "행 {i} 시작: {tag}");
                            assert_eq!(rb.start_idx, want, "행 {i} 시작(줄 전체): {tag}");
                            let off = ra.start_idx - ra.row_start;
                            assert_eq!(off % LONG_LINE, 0, "구간 시작은 띠 눈금: {tag}");
                            assert_eq!(
                                ra.xs[..],
                                rb.xs[off..off + ra.xs.len()],
                                "행 {i} 좌표: {tag}"
                            );
                        }
                        for x in (0..400).step_by(23) {
                            for row in &la {
                                let y = row.top + 2;
                                assert_eq!(a.ml_caret_at(x, y), b.ml_caret_at(x, y), "x={x} {tag}");
                            }
                        }
                        // 조합을 접으면(빈 조합 글) 조합한 적 없는 상자와 같다.
                        if pre.is_empty() {
                            let mut c = TextBox::new("").with_multiline();
                            c.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
                            c.set_focused(true);
                            c.set_text(&a.text());
                            c.set_find_marks(a.find_marks.clone());
                            c.edit.set_caret(a.edit.caret(), false);
                            c.ml_user_scrolled = hs.is_some();
                            c.mhscroll.set(a.mhscroll.get());
                            c.vscroll.set(a.vscroll.get());
                            assert_eq!(sa, seen(&c, &theme), "조합 취소 뒤: {tag}");
                        }
                    }
                }
            }
        }
    }

    /// ★ T-555 다: 다른 줄에서 조합하는 동안 긴 줄의 띠 표는 **캐시 그대로**다(조합 줄 뒤의 긴 줄도 — 열쇠의 줄 시작은 버퍼 좌표) ·
    /// 긴 줄 안에서 조합하면 그 줄의 표는 매번 새로 재되 캐시에 넣지 않는다(조합 글이 바뀌어도 묵은 표가 없다).
    #[test]
    fn preedit_keeps_long_line_tables_cached() {
        let theme = Theme::dark();
        let mut inv = Invalidations::default();
        let mut t = TextBox::new("").with_multiline();
        t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
        t.set_focused(true);
        let (long, long2) = (
            "ab 가나 cd,".repeat(LONG_LINE / 2),
            "xy(z) ".repeat(LONG_LINE),
        );
        t.set_text(&format!("short\n{long}\ntail\n{long2}"));
        let tabs = |t: &TextBox| -> Vec<*const LongTab> {
            t.long_w
                .borrow()
                .iter()
                .map(|(_, w)| Rc::as_ptr(w))
                .collect()
        };
        t.edit.set_caret(5, false);
        t.paint(&mut ProbeCtx, &theme);
        let before = tabs(&t);
        assert_eq!(before.len(), 2, "보이는 긴 줄 둘의 표");
        let tail = t.text().chars().count() - long2.chars().count() - 1;
        for caret in [5, tail, 6 + 10, 6 + long.chars().count()] {
            t.edit.set_caret(caret, false);
            for pre in ["ㄱ", "가", "각", "가나"] {
                t.set_preedit(pre, &mut inv);
                t.paint(&mut ProbeCtx, &theme);
                assert_eq!(tabs(&t), before, "caret={caret} pre={pre:?}");
            }
            t.set_preedit("", &mut inv);
            t.paint(&mut ProbeCtx, &theme);
            assert_eq!(tabs(&t), before, "조합 취소 뒤 caret={caret}");
        }
    }

    /// ★ T-555 사: 긴 한 줄에 글자를 치고 지워도 편집기의 쌍 표(줄 안 체크포인트에서 글자 단위로 다시 읽는다)는 처음부터 만든
    /// 표와 같다 — 줄 앞 · 가운데 · 끝 · 괄호와 인용부호를 넣는 편집 · 강조기 있음/없음.
    #[test]
    fn long_line_typing_keeps_pair_table_equal_to_full_build() {
        use crate::controls::pairs::PairTable;
        for hl in [false, true] {
            let mut inv = Invalidations::default();
            let mut t = TextBox::new("").with_multiline();
            t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
            t.set_focused(true);
            if hl {
                t.set_highlighter(Some(Rc::new(crate::SyntaxSpec::sql())));
            }
            let long = "sel(a, [b]) 'x y' from t; ".repeat(LONG_LINE * 12 / 26);
            t.set_text(&format!("head (\n{long}\n) tail"));
            let n = long.chars().count();
            let splices0 = crate::controls::pairs::CHAR_SPLICES.with(std::cell::Cell::get);
            assert!(t.pair_table().is_some());
            for (k, at) in [7 + 3, 7 + n / 2, 7 + n - 2, 7 + n / 3, 7 + 20_000]
                .into_iter()
                .enumerate()
            {
                t.edit.set_caret(at, false);
                for c in [']', 'x', ' ', '(', 'y', ')', '}', '\'', 'z', '-', '-'] {
                    t.on_event(&InputEvent::Char { c, now_ms: 0 }, &mut inv);
                    let text = t.text();
                    let full =
                        PairTable::build(&text, t.highlighter.as_deref(), t.bracket_opts.pairs);
                    let inc = t.pair_table().expect("table");
                    assert_eq!(inc.pairs, full.pairs, "hl={hl} k={k} c={c:?}");
                    assert_eq!(inc.unmatched, full.unmatched, "hl={hl} k={k} c={c:?}");
                }
                for _ in 0..4 {
                    t.on_event(
                        &InputEvent::Char {
                            c: '\u{8}',
                            now_ms: 0,
                        },
                        &mut inv,
                    );
                    let full =
                        PairTable::build(&t.text(), t.highlighter.as_deref(), t.bracket_opts.pairs);
                    let inc = t.pair_table().expect("table");
                    assert_eq!(inc.pairs, full.pairs, "hl={hl} k={k} backspace");
                    assert_eq!(inc.unmatched, full.unmatched, "hl={hl} k={k} backspace");
                }
            }
            // 괄호 하나를 지운다(스택이 달라져 다음 체크포인트에서 수렴하지 않는 편집) → 다시 넣는다.
            for unit in [100usize, 900, 1_500] {
                t.edit.set_caret(7 + 26 * unit + 4, false);
                for c in ['\u{8}', '['] {
                    t.on_event(&InputEvent::Char { c, now_ms: 0 }, &mut inv);
                    let full =
                        PairTable::build(&t.text(), t.highlighter.as_deref(), t.bracket_opts.pairs);
                    let inc = t.pair_table().expect("table");
                    assert_eq!(inc.pairs, full.pairs, "hl={hl} unit={unit} c={c:?}");
                    assert_eq!(inc.unmatched, full.unmatched, "hl={hl} unit={unit} c={c:?}");
                }
            }
            assert_ne!(t.text().chars().count(), n + 14, "편집이 실제로 들어갔다");
            let splices =
                crate::controls::pairs::CHAR_SPLICES.with(std::cell::Cell::get) - splices0;
            assert!(
                splices >= 20,
                "hl={hl}: 글자 단위 수렴 {splices}번 — 편집기가 새 길을 타지 않는다"
            );
        }
    }

    /// 띠 표(T-555 2단계): 한글이 섞인 줄(바이트 ≠ 글자) · 띠 경계에 걸친 구간 · 끝 구간의 좌표와 바이트 범위가 줄 전체로 잰 것과 같다.
    #[test]
    fn long_tab_spans_match_full_prefix_widths() {
        for line in [
            "ab 가나 cd,".repeat(LONG_LINE / 2),
            "x".repeat(LONG_LINE * 3),
            "가".repeat(LONG_LINE + 7),
            "abc".repeat(LONG_LINE / 3 + 1),
        ] {
            let mut fresh = Vec::new();
            DrawCtx::text_prefix_widths(&mut ProbeCtx, &line, &mut fresh);
            let tab = LongTab::build(&mut ProbeCtx, &line);
            let n = line.chars().count();
            assert_eq!((tab.n, tab.total()), (n, *fresh.last().unwrap()));
            assert_eq!(tab.anchors.len(), n.div_ceil(LONG_LINE) + 1);
            let byte_of = |c: usize| line.char_indices().nth(c).map_or(line.len(), |(i, _)| i);
            for (c0, c1) in [
                (0, 0),
                (0, 10),
                (0, n),
                (LONG_LINE - 3, LONG_LINE + 3),
                (LONG_LINE, LONG_LINE),
                (LONG_LINE, n),
                (n.saturating_sub(5), n),
                (n, n),
                (17, LONG_LINE * 2 + 1),
            ] {
                let (c0, c1) = (c0.min(n), c1.min(n));
                let (xs, (b0, b1)) = tab.span(&mut ProbeCtx, &line, c0, c1);
                assert_eq!(xs[..], fresh[c0..=c1], "c0={c0} c1={c1}");
                assert_eq!((b0, b1), (byte_of(c0), byte_of(c1)), "c0={c0} c1={c1}");
            }
            // 구간 찾기: 시작은 띠 눈금 · 끝은 hi를 넘는 첫 글자(줄 끝을 넘지 않는다) · 구간이 [lo, hi]를 덮는다.
            for (lo, hi) in [
                (0, 50),
                (fresh[n / 2] - 30, fresh[n / 2] + 30),
                (tab.total() - 5, tab.total() + 500),
                (-100, -1),
            ] {
                let (c0, c1) = tab.window(&mut ProbeCtx, &line, lo, hi);
                assert!(c0 % LONG_LINE == 0 && c0 <= c1 && c1 <= n);
                assert!(fresh[c0] <= lo.max(0));
                assert!(c1 == n || fresh[c1] > hi, "lo={lo} hi={hi} c1={c1}");
            }
        }
    }

    /// 긴 줄의 접두 폭은 캐시에서 온다 — 값은 새로 잰 것과 같고, 글이 바뀌면 다시 잰다(nexa-sql T-182).
    #[test]
    fn long_line_prefix_widths_are_cached_and_follow_edits() {
        let theme = crate::theme::Theme::dark();
        let mut inv = Invalidations::default();
        let mut t = TextBox::new("").with_multiline();
        t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
        let long: String = "ab ".repeat(LONG_LINE);
        t.set_text(&format!("{long}\nshort"));
        t.paint(&mut ProbeCtx, &theme);
        // 긴 줄 하나만 캐시에 든다(짧은 줄은 넣지 않는다) · 다시 그려도 늘지 않는다.
        assert_eq!(t.long_w.borrow().len(), 1);
        t.paint(&mut ProbeCtx, &theme);
        assert_eq!(t.long_w.borrow().len(), 1);
        let cached = t.long_w.borrow()[0].1.clone();
        let mut fresh = Vec::new();
        DrawCtx::text_prefix_widths(&mut ProbeCtx, &long, &mut fresh);
        // 띠 표 = 띠마다 시작 x 하나(줄 전체 좌표 배열이 아니다) · 전체 폭과 임의 글자의 x는 새로 잰 것과 같다.
        assert_eq!(cached.n + 1, fresh.len());
        assert_eq!(cached.anchors.len(), cached.n.div_ceil(LONG_LINE) + 1);
        assert_eq!(cached.total(), *fresh.last().unwrap());
        for c in [
            0,
            1,
            LONG_LINE - 1,
            LONG_LINE,
            LONG_LINE + 1,
            cached.n / 2,
            cached.n,
        ] {
            assert_eq!(cached.x_at(&mut ProbeCtx, &long, c), fresh[c], "c={c}");
        }
        // 화면 좌표는 보이는 구간(± 화면 한 폭)만 — 줄 전체가 아니다 · 값은 같은 폭에서 나온다(구간 첫 글자 기준으로 대조).
        let lay = t.line_lay.borrow();
        assert!(
            lay[0].xs.len() < fresh.len(),
            "{} < {}",
            lay[0].xs.len(),
            fresh.len()
        );
        assert_eq!(lay[0].row_start, 0);
        let off = lay[0].start_idx - lay[0].row_start;
        let x0 = lay[0].xs[0] - fresh[off];
        for (i, x) in lay[0].xs.iter().enumerate() {
            assert_eq!(*x, x0 + fresh[off + i]);
        }
        drop(lay);
        // 글을 고치면 열쇠(편집 판 · 길이)가 달라져 새로 잰다.
        t.set_focused(true);
        t.on_event(&InputEvent::Char { c: 'x', now_ms: 0 }, &mut inv);
        t.paint(&mut ProbeCtx, &theme);
        let n = t.text().lines().next().map_or(0, |l| l.chars().count());
        assert!(t.long_w.borrow().iter().any(|(_, w)| w.n == n));
        // 지난 편집 판의 폭 표는 남지 않는다(고칠 때마다 쌓이지 않는다) · 여러 번 고쳐도 하나.
        assert_eq!(t.long_w.borrow().len(), 1);
        for _ in 0..3 {
            t.on_event(&InputEvent::Char { c: 'y', now_ms: 0 }, &mut inv);
            t.paint(&mut ProbeCtx, &theme);
        }
        assert_eq!(t.long_w.borrow().len(), 1);
        // 캐시 회수 = 긴 줄 폭 표도 놓는다(다음 페인트에서 다시 만든다).
        t.release_caches();
        assert!(t.long_w.borrow().is_empty());
        t.paint(&mut ProbeCtx, &theme);
        assert_eq!(t.long_w.borrow().len(), 1);
        // 통째로 갈아 끼우면 캐시를 비운다.
        t.set_text("x");
        assert!(t.long_w.borrow().is_empty());
    }

    // ── T-588: 탭이 든 긴 줄 · 탭 설정 변경 ──────────────────────────────────────────────────────────
    /// 탭 정지점이 있는 시험용 그리기 문맥 — 글자 7px · 탭 = 원점 기준 다음 `tabw` 배수(정지점 위면 한 칸 전체 · nexa-gfx 와 같은 규칙).
    /// 측정(`text_width` · `text_prefix_widths`)의 원점 = 문자열 시작 · 그리기의 원점 = `set_tab_origin`(없으면 호출의 x).
    #[derive(Default)]
    struct TabCtx {
        tabw: i32,
        origin: Option<i32>,
        last_origin: i32,
        /// (x, y, 글자, 클립 안인가)
        glyphs: Vec<(i32, i32, char, bool)>,
        /// 채움 사각형(색과 함께 · 조합 밑줄 판정).
        fills: Vec<(Rect, Color)>,
        /// 줄 전체 측정(`text_prefix_widths`)을 실제 래스터처럼 f32 누계로(2^24 px 뒤에서 정밀도를 잃는다 · T-588).
        lossy: bool,
    }

    fn tab_px(text: &str, tabw: i32) -> Vec<i32> {
        let mut v = vec![0];
        let mut x = 0;
        for c in text.chars() {
            x = if c == '\t' {
                x + (tabw - x % tabw)
            } else {
                x + 7
            };
            v.push(x);
        }
        v
    }

    impl DrawCtx for TabCtx {
        fn fill_rect(&mut self, r: Rect, c: Color) {
            self.fills.push((r, c));
        }
        fn text_opaque(&mut self, x: i32, y: i32, clip: Rect, t: &str, f: Color, _b: Color) {
            self.text(x, y, clip, t, f);
        }
        fn text(&mut self, x: i32, y: i32, clip: Rect, t: &str, _f: Color) {
            let origin = self.origin.unwrap_or(x);
            let mut pen = x;
            for ch in t.chars() {
                if ch == '\t' {
                    let rel = pen - origin;
                    pen = origin + rel + (self.tabw - rel.rem_euclid(self.tabw));
                    continue;
                }
                let vis = pen + 7 > clip.x && pen < clip.x + clip.w && clip.h > 0;
                self.glyphs.push((pen, y, ch, vis));
                pen += 7;
            }
        }
        fn text_width(&mut self, text: &str) -> i32 {
            tab_px(text, self.tabw).last().copied().unwrap_or(0)
        }
        fn text_prefix_widths(&mut self, text: &str, out: &mut Vec<i32>) {
            if self.lossy {
                out.clear();
                out.push(0);
                let mut x = 0f32;
                for _ in text.chars() {
                    x += 7.0;
                    out.push(x as i32);
                }
                return;
            }
            *out = tab_px(text, self.tabw);
        }
        fn text_prefix_widths_from(&mut self, text: &str, start_rel: i32, out: &mut Vec<i32>) {
            out.clear();
            let mut x = start_rel;
            out.push(0);
            for c in text.chars() {
                x = if c == '\t' {
                    x + (self.tabw - x % self.tabw)
                } else {
                    x + 7
                };
                out.push(x - start_rel);
            }
        }
        fn set_tab_origin(&mut self, x: Option<i32>) {
            self.origin = x;
            if let Some(x) = x {
                self.last_origin = x;
            }
        }
    }

    /// T-588: x 가 2^24 px 을 넘는 한 줄의 접는 자리 — 줄 전체를 f32 누계로 재면 그 뒤의 행 길이가 어긋난다(글자 7 px · 폭 700 =
    /// 행마다 정확히 100자여야 한다). 긴 줄은 띠 표(정수 좌표 · 캐럿 · 그리기와 같은 값)로 재므로 끝까지 100자씩.
    #[test]
    fn wrap_breaks_stay_exact_past_2_pow_24_px() {
        // 7 px × 260만 자 = 1820만 px > 2^24(1677만).
        let n = 2_600_000usize;
        let line = "a".repeat(n);
        let mut cx = TabCtx {
            tabw: 28,
            lossy: true,
            ..TabCtx::default()
        };
        let breaks = TextBox::wrap_breaks(&mut cx, &line, 700);
        assert_eq!(breaks.len(), n / 100);
        let bad = breaks
            .iter()
            .enumerate()
            .find(|(i, b)| **b as usize != (i + 1) * 100);
        assert_eq!(bad, None, "행이 100자가 아니다(처음 어긋난 행 · 끝 자리)");
        // 짧은 줄 · 공백 경계 선호는 종전 그대로.
        let mut cx = TabCtx {
            tabw: 28,
            ..TabCtx::default()
        };
        assert_eq!(
            TextBox::wrap_breaks(&mut cx, "aaaa bbbb cccc", 70),
            vec![10, 14]
        );
    }

    /// T-588 ⓐ: 탭이 든 긴 줄 — 띠 표의 좌표(캐럿 · 클릭)와 그려진 글자 자리가 "줄 시작을 탭 원점으로 잰 참값"과 같아야 한다.
    #[test]
    fn long_line_tabs_keep_line_start_origin_across_bands() {
        let theme = Theme::dark();
        let tabw = 28;
        let mut bad = 0usize;
        for (name, long) in [
            ("min", format!("\t{}\tb", "a".repeat(LONG_LINE))),
            ("band0", format!("\t{}\tb", "a".repeat(LONG_LINE - 200))),
            ("mixed", "abcde\tfg hij\t".repeat(LONG_LINE * 3 / 13 + 3)),
        ] {
            let text = format!("short\n{long}\ntail");
            let truth = tab_px(&long, tabw);
            let n = long.chars().count();
            for window in [true, false] {
                let mut t = TextBox::new("").with_multiline();
                t.long_window = window;
                let mut inv = Invalidations::default();
                t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
                t.set_focused(true);
                t.set_text(&text);
                for want in [0, truth[LONG_LINE.min(n)] - 150, truth[n] - 300] {
                    t.ml_user_scrolled = true;
                    t.mhscroll.set(want.max(0));
                    let mut cx = TabCtx {
                        tabw,
                        ..TabCtx::default()
                    };
                    t.paint(&mut cx, &theme);
                    let hs = t.mhscroll.get();
                    let dx = cx.last_origin;
                    let lay = t.line_lay.borrow().clone();
                    let off = lay[1].start_idx - lay[1].row_start;
                    // 좌표: 띠 표의 xs 대 참값.
                    let mut xs_bad = 0usize;
                    let mut first_xs = None;
                    for (i, &x) in lay[1].xs.iter().enumerate() {
                        if off + i <= n && x - dx != truth[off + i] {
                            xs_bad += 1;
                            first_xs.get_or_insert((off + i, x - dx, truth[off + i]));
                        }
                    }
                    // 글자: 화면에 보이는 긴 줄의 글자가 참 자리에 그려졌는가.
                    let (y0, y1) = (lay[1].top, lay[2].top);
                    let expect: std::collections::HashSet<(i32, char)> = long
                        .chars()
                        .enumerate()
                        .filter(|(_, c)| *c != '\t')
                        .map(|(i, c)| (dx + truth[i], c))
                        .collect();
                    let seen: Vec<(i32, char)> = cx
                        .glyphs
                        .iter()
                        .filter(|g| g.3 && g.1 >= y0 && g.1 < y1)
                        .map(|g| (g.0, g.2))
                        .collect();
                    let g_bad: Vec<&(i32, char)> =
                        seen.iter().filter(|g| !expect.contains(g)).collect();
                    eprintln!(
                        "T588a name={name} n={n} window={window} hs={hs} dx={dx} off={off} xs={} xs_bad={xs_bad} first(col,table,truth)={first_xs:?} glyphs={} glyph_bad={} first_glyph_bad={:?} table_total={:?} truth_total={}",
                        lay[1].xs.len(),
                        seen.len(),
                        g_bad.len(),
                        g_bad.first(),
                        lay[1].xs.last().map(|x| x - dx),
                        truth[n],
                    );
                    bad += xs_bad + g_bad.len();
                }
            }
        }
        assert_eq!(bad, 0, "띠 표 좌표 · 글자 자리가 참값과 다르다(위 줄들)");
    }

    /// nexa-sql T-589: 여러 줄 편집기의 조합 밑줄 — 조합 글자 바로 아래, 글자를 그린 좌표와 같은 x 범위(빈 문서 · 여러 줄 ·
    ///   긴 줄 끝 · 탭 뒤 · 접힌 두 행에 걸칠 때는 행마다). 조합이 없으면 그리지 않는다.
    #[test]
    fn multiline_preedit_is_underlined_under_its_glyphs() {
        let theme = Theme::dark();
        let long = "a".repeat(LONG_LINE + 1);
        let wrapped = "a".repeat(200);
        let mut split_rows = 0usize;
        let mut cases: Vec<(&str, String, usize, bool)> = vec![
            ("empty", String::new(), 0, false),
            ("lines", "first\nsecond line\nthird".into(), 9, false),
            (
                "long-end",
                format!("x\n{long}\ny"),
                2 + LONG_LINE + 1,
                false,
            ),
            ("tab", "\tab\n\t\tcd".into(), 1, false),
            ("tab2", "\tab\n\t\tcd".into(), 6, false),
        ];
        for c in 30..80 {
            cases.push(("wrap", wrapped.clone(), c, true));
        }
        for (name, text, caret, wrap) in cases {
            let mut t = TextBox::new("").with_multiline();
            let mut inv = Invalidations::default();
            t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
            t.set_wrap(wrap);
            t.set_focused(true);
            t.set_text(&text);
            t.edit.set_caret(caret, false);
            let mut cx = TabCtx {
                tabw: 28,
                ..TabCtx::default()
            };
            // 조합 전 = 밑줄 없음(기준: 흐린 글 색의 1 px 채움 수).
            t.paint(&mut cx, &theme);
            let th = cx.text_height();
            let lines = |cx: &TabCtx| -> Vec<Rect> {
                cx.fills
                    .iter()
                    .filter(|(r, c)| r.h == 1 && *c == theme.text_dim)
                    .map(|(r, _)| *r)
                    .collect()
            };
            let before = lines(&cx);
            t.set_preedit("한글", &mut inv);
            let mut cx = TabCtx {
                tabw: 28,
                ..TabCtx::default()
            };
            t.paint(&mut cx, &theme);
            let under: Vec<Rect> = lines(&cx)
                .into_iter()
                .filter(|r| !before.contains(r))
                .collect();
            let glyphs: Vec<(i32, i32)> = cx
                .glyphs
                .iter()
                .filter(|g| (g.2 == '한' || g.2 == '글') && g.3)
                .map(|g| (g.0, g.1))
                .collect();
            assert_eq!(
                glyphs.len(),
                2,
                "{name}@{caret}: 조합 글자 둘이 보여야 한다"
            );
            for &(gx, gy) in &glyphs {
                assert!(
                    under
                        .iter()
                        .any(|r| r.y == gy + th && r.x <= gx && r.right() >= gx + 7),
                    "{name}@{caret}: 글자 ({gx},{gy}) 아래에 밑줄이 없다 {under:?}"
                );
            }
            let total: i32 = under.iter().map(|r| r.w).sum();
            assert_eq!(total, 14, "{name}@{caret}: 밑줄 폭 = 조합 글 폭 {under:?}");
            let rows = if glyphs[0].1 == glyphs[1].1 { 1 } else { 2 };
            assert_eq!(under.len(), rows, "{name}@{caret}: 행마다 하나 {under:?}");
            if rows == 2 {
                split_rows += 1;
            }
            // 조합이 끝나면 밑줄도 없다.
            t.set_preedit("", &mut inv);
            let mut cx = TabCtx {
                tabw: 28,
                ..TabCtx::default()
            };
            t.paint(&mut cx, &theme);
            assert_eq!(lines(&cx).len(), before.len(), "{name}@{caret}");
        }
        assert!(
            split_rows >= 1,
            "접힌 두 행에 걸친 조합을 한 번은 지나야 한다"
        );
    }

    /// T-588 ⓑ: 탭 폭 설정이 바뀌면(편집 없음) 긴 줄의 띠 표를 다시 재야 한다 — 새로 만든 상자와 좌표 · 가로 스크롤 끝이 같다.
    #[test]
    fn tab_setting_change_drops_stale_widths() {
        let theme = Theme::dark();
        let long = "ab\tc\t".repeat(LONG_LINE / 5 + 3);
        let text = format!("short\ta\n{long}\ntail");
        let mk = || {
            let mut t = TextBox::new("").with_multiline();
            let mut inv = Invalidations::default();
            t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
            t.set_focused(true);
            t.set_text(&text);
            t.ml_user_scrolled = true;
            t
        };
        let shot = |t: &TextBox, tabw: i32, hs: i32| {
            t.mhscroll.set(hs);
            let mut cx = TabCtx {
                tabw,
                ..TabCtx::default()
            };
            t.paint(&mut cx, &theme);
            let lay = t.line_lay.borrow().clone();
            eprintln!(
                "T588b shot tabw={tabw} want_hs={hs} hs={} rows={} off={} xs={} x0={:?} x_end={:?} long_w={} content={:?}",
                t.mhscroll.get(),
                lay.len(),
                lay[1].start_idx - lay[1].row_start,
                lay[1].xs.len(),
                lay[1].xs.first().map(|x| x - cx.last_origin),
                lay[1].xs.last().map(|x| x - cx.last_origin),
                t.long_w.borrow().len(),
                t.ml_content.get(),
            );
            (lay[0].xs.clone(), lay[1].xs.clone(), t.mhscroll.get())
        };
        let mut a = mk();
        let _ = shot(&a, 28, 0);
        a.set_indent(8, false);
        let (a0, a1, _) = shot(&a, 56, 0);
        let (_, _, a_max) = shot(&a, 56, i32::MAX / 4);
        let mut b = mk();
        b.set_indent(8, false);
        let (b0, b1, _) = shot(&b, 56, 0);
        let (_, _, b_max) = shot(&b, 56, i32::MAX / 4);
        let diff = a1.iter().zip(&b1).filter(|(x, y)| x != y).count();
        let first = a1.iter().zip(&b1).enumerate().find(|(_, (x, y))| x != y);
        eprintln!(
            "T588b short_same={} long_xs={} / {} diff={diff} first(col,(stale,fresh))={first:?} stale_end={:?} fresh_end={:?} hscroll_max stale={a_max} fresh={b_max} cache_entries={}",
            a0 == b0,
            a1.len(),
            b1.len(),
            a1.last(),
            b1.last(),
            a.long_w.borrow().len(),
        );
        assert_eq!(a0, b0, "짧은 줄");
        assert_eq!(a_max, b_max, "가로 스크롤 끝");
        assert_eq!(a1, b1, "긴 줄 좌표");
    }
}

#[cfg(test)]
mod minimap_tests {
    use super::*;
    use crate::controls::ProbeCtx;

    /// `image` 블릿과 fill을 기록하는 캔버스 — 미니맵이 띠 안에만 그려지는지.
    struct BlitCtx {
        images: Vec<(i32, i32, u32, u32, Rect)>,
        fills: Vec<Rect>,
    }
    impl crate::draw::DrawCtx for BlitCtx {
        fn fill_rect(&mut self, r: Rect, _c: Color) {
            self.fills.push(r);
        }
        fn text_opaque(&mut self, _x: i32, _y: i32, _c: Rect, _t: &str, _f: Color, _b: Color) {}
        fn text(&mut self, _x: i32, _y: i32, _c: Rect, _t: &str, _f: Color) {}
        fn text_width(&mut self, text: &str) -> i32 {
            text.chars().count() as i32 * 7
        }
        fn image(&mut self, x: i32, y: i32, img: &IconImage, clip: Rect) {
            self.images.push((x, y, img.w, img.h, clip));
        }
    }

    /// ★ `token_kind_at`(nexa-sql 키맵 `selector` · 10-30): 줄을 넘는 블록 주석 상태가 이어지고 · 문자열/키워드/숫자 ·
    /// 편집 뒤에는 바뀐 줄부터만 다시 잰다(캐시 `scanned`) · 강조기 없음 = Plain.
    #[test]
    fn token_kind_at_tracks_strings_comments_and_edits() {
        use crate::highlight::TokenKind as K;
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 400, 300), &mut inv);
        t.set_text("select 'a' /* b\nc */ 42 x\nfrom t\n");
        assert_eq!(t.token_kind_at(3), K::Plain, "강조기 없음 = Plain");
        t.set_highlighter(Some(Rc::new(crate::highlight::SyntaxSpec::sql())));
        assert_eq!(t.token_kind_at(0), K::Keyword, "select");
        assert_eq!(t.token_kind_at(8), K::Str, "'a' 안");
        assert_eq!(t.token_kind_at(12), K::Comment, "/* 첫 줄");
        assert_eq!(
            t.token_kind_at(16),
            K::Comment,
            "둘째 줄 'c' = 블록 주석 이어짐"
        );
        assert_eq!(t.token_kind_at(21), K::Number, "42");
        assert_eq!(t.token_kind_at(24), K::Plain, "x");
        assert_eq!(t.token_kind_at(26), K::Keyword, "from");
        let scanned = t.line_hl_cache.borrow().scanned;
        assert_eq!(t.token_kind_at(26), K::Keyword);
        assert_eq!(
            t.line_hl_cache.borrow().scanned,
            scanned,
            "같은 본문 두 번째 조회 = 다시 훑지 않음"
        );
        // 둘째 줄의 `*/`를 지우면 그 뒤가 전부 주석 — 변경 기록으로 둘째 줄부터만 다시 잰다.
        t.edit.set_caret(18, false);
        t.edit.set_selection(18, 20);
        t.edit.insert_str("  ");
        assert_eq!(
            t.token_kind_at(26),
            K::Comment,
            "닫히지 않은 블록 주석이 셋째 줄까지"
        );
        assert!(t.line_hl_cache.borrow().scanned > scanned);
        assert_eq!(t.token_kind_at(0), K::Keyword, "첫 줄은 그대로");
        let n = t.buf().len();
        assert_eq!(
            t.token_kind_at(n - 1),
            K::Comment,
            "줄 끝(개행 자리) = 그 줄 마지막 스팬"
        );
        assert_eq!(t.token_kind_at(n), K::Plain, "끝의 빈 줄 = Plain");
    }

    /// ★ 좁은 창 자동 숨김(T-110 2-5 · 10-30): 열 수 규칙 0 = 늘 띠 · 큰 값 = 400px 창에서 숨김(설정 `minimap`은 켠 채) · 작은 값 = 다시 띠.
    #[test]
    fn minimap_hides_when_too_narrow() {
        let mut t = editor(10);
        t.set_minimap(true);
        paint(&t);
        assert!(t.minimap_rect().w > 0, "규칙 없음 = 띠");
        t.set_minimap_min_cols(500);
        paint(&t);
        assert_eq!(t.minimap_rect().w, 0, "400px 창은 500열이 안 된다");
        assert!(t.minimap(), "켬 설정은 그대로");
        t.set_minimap_min_cols(5);
        paint(&t);
        assert!(t.minimap_rect().w > 0, "5열이면 다시 띠");
    }

    /// ★ 저장 뒤 수정 줄(docs/46 2-4 · 10-30): 기준선 대비 diff가 미니맵 그리기 경로를 지나도 패닉 없음 · 끄면 영향 없음 · 기준선 없으면 빈 목록.
    #[test]
    fn minimap_diff_marks_paint_without_panic() {
        let mut t = editor(12);
        t.set_minimap(true);
        t.set_minimap_diff(true);
        assert!(t.diff_marks().is_empty(), "기준선 없음");
        let base = t.text();
        t.set_baseline(Some(&base));
        // 둘째 줄 끝에 글자 추가 = Modified · 끝에 줄 추가 = Added.
        let l1_end = t.buf().line_end(1);
        t.edit.set_caret(l1_end, false);
        t.edit.insert_str(" -- x");
        let n = t.buf().len();
        t.edit.set_caret(n, false);
        t.edit.insert_str("select 1\n");
        let d = t.diff_marks();
        assert!(
            d.iter()
                .any(|(l, k)| *l == 1 && matches!(k, DiffKind::Modified)),
            "{d:?}"
        );
        assert!(d.iter().any(|(_, k)| matches!(k, DiffKind::Added)), "{d:?}");
        paint(&t);
        assert!(t.minimap_rect().w > 0);
        t.set_minimap_diff(false);
        paint(&t);
    }

    /// ★ git 변경 줄(docs/46 2-3 · 10-30): 둘째 기준선은 저장 기준선과 독립 · 편집 뒤 재계산 · 끄면 그리기 경로 영향 없음.
    #[test]
    fn minimap_git_marks_independent_of_save_baseline() {
        let mut t = editor(8);
        let head = t.text();
        // 저장본 = 현재(저장 diff 없음) · HEAD = 둘째 줄이 다름(git diff 있음).
        t.set_baseline(Some(&head));
        let mut old = head.clone();
        let l1 = t.buf().line_start(1);
        old.insert_str(l1, "-- head only\n");
        t.set_git_baseline(Some(&old));
        assert!(t.diff_marks().is_empty(), "저장 diff 없음");
        let g = t.git_marks();
        assert!(!g.is_empty(), "HEAD 대비 변경: {g:?}");
        t.set_minimap(true);
        t.set_minimap_git(true);
        paint(&t);
        assert!(t.minimap_rect().w > 0);
        t.set_git_baseline(None);
        assert!(t.git_marks().is_empty());
        paint(&t);
    }

    /// 동일 출현 상자(시험): 둥근 꼴로 그리게 해 기록의 `strokes` 로 센다(강조를 끈 그림과의 차 · 위에서 아래 순).
    fn occ_boxes(t: &mut TextBox) -> Vec<Rect> {
        let theme = crate::theme::Theme::dark();
        t.set_occurrence_style(OccurrenceStyle {
            round: true,
            ..OccurrenceStyle::default()
        });
        let strokes = |t: &TextBox| -> Vec<Rect> {
            let mut rec = crate::RecordCtx::default();
            t.paint(&mut rec, &theme);
            rec.strokes.iter().map(|(r, _, _)| *r).collect()
        };
        t.set_occurrence_highlight(false);
        let base = strokes(t);
        t.set_occurrence_highlight(true);
        let mut v: Vec<Rect> = strokes(t)
            .into_iter()
            .filter(|r| !base.contains(r))
            .collect();
        v.sort_by_key(|r| (r.y, r.x));
        v
    }

    fn occ_box(text: &str, sel: (usize, usize), max: usize, multi: bool) -> (TextBox, Vec<Rect>) {
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 600, 600), &mut inv);
        t.set_text(text);
        t.set_occurrence_limits(max, multi);
        t.select_range(sel.0, sel.1, &mut inv);
        let v = occ_boxes(&mut t);
        (t, v)
    }

    /// ★ 동일 출현 — 여러 줄 선택(nexa-sql 사용자 12-29): 두 줄 블록이 두 번 있는 문서에서 첫 블록을 고르면 둘째 블록의 두 행에
    /// 상자가 그려진다 · 한 줄 선택은 종전과 같다 · 한도와 `multiline` 끔 · 빈 줄 낀 블록 · 긴 줄 · 캐시.
    #[test]
    fn occurrence_boxes_cover_multiline_selection() {
        let two = "ab cd\nef gh\nxx\nab cd\nef gh\nyy\n";
        // 한 줄(회귀): 다른 출현 하나에 상자 하나.
        let (_, one) = occ_box(two, (0, 2), 200, false);
        assert_eq!(one.len(), 1, "{one:?}");
        let (_, one_m) = occ_box(two, (0, 2), 200, true);
        assert_eq!(one_m, one, "한 줄 선택은 여러 줄 허용과 무관하게 같은 상자");
        // 두 줄 블록.
        let (_, off) = occ_box(two, (0, 11), 200, false);
        assert!(off.is_empty(), "여러 줄을 끄면 표시 없음: {off:?}");
        let (_, b) = occ_box(two, (0, 11), 200, true);
        assert_eq!(b.len(), 2, "둘째 블록의 두 행: {b:?}");
        assert!(b[0].y > one[0].y - 1 && b[1].y > b[0].y && b[0].x == b[1].x);
        assert_eq!(
            b[0].y, one[0].y,
            "첫 상자 = 넷째 줄(한 줄 선택의 상자와 같은 행)"
        );
        // 한도: 같으면 표시 · 하나 넘으면 없음.
        assert_eq!(occ_box(two, (0, 11), 11, true).1.len(), 2);
        assert!(occ_box(two, (0, 11), 10, true).1.is_empty());
        assert_eq!(occ_box(two, (0, 5), 5, false).1.len(), 1);
        assert!(occ_box(two, (0, 5), 4, false).1.is_empty());
        // 여덟 줄 블록.
        let blk = "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8";
        let eight = format!("{blk}\n--\n{blk}\n");
        let n = blk.chars().count();
        assert_eq!(occ_box(&eight, (0, n), 500, true).1.len(), 8);
        // 빈 줄 낀 블록: 빈 줄도 한 칸 폭 상자로 잇는다.
        let (_, e) = occ_box("a\n\nb\nzz\na\n\nb\n", (0, 4), 200, true);
        assert_eq!(e.len(), 3, "{e:?}");
        assert!(e[1].w > 0 && e[1].y > e[0].y && e[2].y > e[1].y);
        // 긴 줄(4096자 이상) 안의 출현.
        let long = format!("needle\nneedle{}\n", "y".repeat(5000));
        assert_eq!(occ_box(&long, (0, 6), 200, false).1.len(), 1);
    }

    /// 동일 출현 — 블록이 화면 위에서 시작해 걸친 경우(보이는 행만 그린다) · 접기 모드에서 접힌 자리에 걸친 출현 · 캐시.
    #[test]
    fn occurrence_boxes_partial_block_wrap_and_cache() {
        let filler: String = (0..80).map(|i| format!("f{i}\n")).collect();
        let text = format!("ab cd\nef gh\nm1\nm2\nm3\nab cd\nef gh\n{filler}");
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 600, 200), &mut inv);
        t.set_text(&text);
        t.set_occurrence_limits(500, true);
        t.select_range(0, 11, &mut inv);
        t.ml_user_scrolled = true;
        t.vscroll.set(6);
        let part = occ_boxes(&mut t);
        assert_eq!(part.len(), 1, "둘째 블록의 둘째 줄만 보인다: {part:?}");
        // 캐시: 같은 화면을 다시 그리면 다시 찾지 않는다 · 선택이 바뀌면 다시 찾는다.
        let theme = crate::theme::Theme::dark();
        let paint = |t: &TextBox| {
            let mut rec = crate::RecordCtx::default();
            t.paint(&mut rec, &theme);
        };
        paint(&t);
        let s0 = t.occ_scans.get();
        paint(&t);
        paint(&t);
        assert_eq!(t.occ_scans.get(), s0, "같은 열쇠 = 검색 0회");
        t.select_range(0, 5, &mut inv);
        t.ml_user_scrolled = true;
        paint(&t);
        assert_eq!(t.occ_scans.get(), s0 + 1);
        // 접기: 한 줄 선택이 접힌 자리에 걸친 다른 출현 = 걸친 행마다 상자.
        let line = "aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj";
        let mut w = TextBox::new("").with_multiline();
        w.set_bounds(Rect::new(0, 0, 160, 400), &mut inv);
        w.set_wrap(true);
        w.set_text(&format!("{line}\nq\n{line}\n"));
        w.set_occurrence_limits(500, false);
        w.select_range(0, line.chars().count(), &mut inv);
        let wb = occ_boxes(&mut w);
        assert!(wb.len() >= 2, "접힌 행마다 상자: {wb:?}");
    }

    /// ★ 접기 캐시(nexa-sql 사용자 11-21): 본문이 그대로면 다시 접지 않고 · 한 줄을 고치면 그 줄만 다시 접으며 ·
    ///   폭이 바뀌면 전부 다시 접는다 · 결과(행 글)는 캐시가 없을 때와 같다.
    #[test]
    fn wrap_cache_remeasures_only_changed_lines() {
        let theme = crate::theme::Theme::dark();
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 220, 400), &mut inv);
        t.set_wrap(true);
        t.set_text(concat!(
            "one two three four five six seven eight nine ten eleven twelve\n",
            "\n",
            "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda\n",
            "short\n",
        ));
        let texts = |t: &TextBox| -> Vec<String> {
            let mut rec = crate::RecordCtx::default();
            t.paint(&mut rec, &theme);
            rec.texts.iter().map(|(_, _, _, s)| s.clone()).collect()
        };
        let first = texts(&t);
        let m0 = t.wrap_cache.borrow().measured;
        assert_eq!(m0, 3, "빈 줄을 뺀 세 줄을 한 번씩 접는다");
        assert!(first.len() > 4, "긴 줄은 여러 행으로 접힌다: {first:?}");
        // 같은 본문 = 다시 접지 않는다 · 그림도 같다.
        assert_eq!(texts(&t), first);
        assert_eq!(t.wrap_cache.borrow().measured, m0);
        // 마지막 줄만 고치면 그 줄만 다시 접는다.
        let n = t.buf().len();
        t.edit.set_caret(n - 1, false);
        t.edit.insert_str("er");
        let after = texts(&t);
        assert_eq!(t.wrap_cache.borrow().measured, m0 + 1);
        assert!(after.iter().any(|s| s.contains("shorter")), "{after:?}");
        // 캐시를 버리고 처음부터 접은 것과 같다.
        *t.wrap_cache.borrow_mut() = WrapCache::default();
        assert_eq!(texts(&t), after);
        // 폭이 바뀌면 전부 다시.
        let m1 = t.wrap_cache.borrow().measured;
        t.set_bounds(Rect::new(0, 0, 150, 400), &mut inv);
        let _ = texts(&t);
        assert_eq!(t.wrap_cache.borrow().measured, m1 + 3);
    }

    /// 접기 모드에서 넘어간 조각도 논리 줄의 구문 색을 잇는다(nexa-sql 사용자 11-14 "줄바꿈으로 넘어간 주석이 일반 글자색") —
    /// 줄 주석·문자열이 조각 경계를 넘고 · 다음 논리 줄은 새로 시작하며 · 블록 주석 상태는 종전처럼 줄을 넘는다.
    #[test]
    fn wrapped_rows_keep_logical_line_syntax_colors() {
        let theme = crate::theme::Theme::dark();
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 220, 400), &mut inv);
        t.set_highlighter(Some(Rc::new(crate::highlight::SyntaxSpec::sql())));
        t.set_wrap(true);
        t.set_text(concat!(
            "select a -- 주석 one two three four five six seven eight nine ten\n",
            "select 'aa bb cc dd ee ff gg hh ii jj kk ll mm nn oo pp qq' from t\n",
            "/* 블록 one two three four five six seven eight nine\n",
            "still block */ select b\n",
        ));
        let mut rec = crate::RecordCtx::default();
        t.paint(&mut rec, &theme);
        // (y, 글, 색) — 낱말이 든 조각을 찾는다.
        let find = |word: &str| -> (i32, Color) {
            rec.texts
                .iter()
                .zip(&rec.text_colors)
                .find(|((_, _, _, s), _)| s.contains(word))
                .map(|((_, y, _, _), c)| (*y, *c))
                .unwrap_or_else(|| panic!("no run with {word:?}: {:?}", rec.texts))
        };
        let (y_first, c_kw) = find("select");
        assert_eq!(c_kw, theme.syn_keyword);
        // 줄 주석: 첫 조각과 넘어간 조각 모두 주석색.
        assert_eq!(find("주석").1, theme.syn_comment);
        let (y_ten, c_ten) = find("ten");
        assert!(
            y_ten > y_first,
            "the comment must have wrapped: {:?}",
            rec.texts
        );
        assert_eq!(c_ten, theme.syn_comment);
        // 문자열: 넘어간 조각도 문자열색 · 닫힌 뒤의 `from`은 키워드.
        let (y_qq, c_qq) = find("qq");
        assert_eq!(c_qq, theme.syn_string);
        assert!(
            y_qq > find("aa").0,
            "the string must have wrapped: {:?}",
            rec.texts
        );
        assert_eq!(find("from").1, theme.syn_keyword);
        // 블록 주석: 넘어간 조각과 다음 논리 줄까지 주석 · 닫힌 뒤는 다시 일반 토큰.
        assert_eq!(find("nine").1, theme.syn_comment);
        assert_eq!(find("still").1, theme.syn_comment);
        let last_select = rec
            .texts
            .iter()
            .zip(&rec.text_colors)
            .rfind(|((_, _, _, s), _)| s.contains("select"))
            .map(|(_, c)| *c);
        assert_eq!(last_select, Some(theme.syn_keyword));
    }

    /// ★ nexa-sql T-588 ⓒ: 긴 줄([`LONG_LINE`] 이상)은 강조하지 않고 지나가지만 **줄 상태는 전진**해야 한다 — 긴 줄 안에서 열린 블록
    /// 주석이 같은 화면의 뒤 줄에 이어진다. 긴 줄이 화면 위로 나갔을 때(줄 상태 캐시가 이어 준다)와 뒤 줄 색이 같다.
    #[test]
    fn long_line_advances_highlight_state_for_following_rows() {
        let theme = crate::theme::Theme::dark();
        let colors = |top: usize| -> Vec<(String, Color)> {
            let mut t = TextBox::new("").with_multiline();
            let mut inv = Invalidations::default();
            t.set_bounds(Rect::new(0, 0, 400, 300), &mut inv);
            t.set_highlighter(Some(Rc::new(crate::highlight::SyntaxSpec::sql())));
            let long = format!("select {}/* open", "ab 가나 cd, ".repeat(LONG_LINE / 4));
            assert!(long.len() >= LONG_LINE);
            t.set_text(&format!(
                "{long}\nstill block */ update b\n{long}\nmore */ from t\n"
            ));
            t.vscroll.set(top);
            t.ml_user_scrolled = true;
            let mut rec = crate::RecordCtx::default();
            t.paint(&mut rec, &theme);
            ["still", "update", "more", "from"]
                .iter()
                .map(|word| {
                    rec.texts
                        .iter()
                        .zip(&rec.text_colors)
                        .find(|((_, _, _, s), _)| s.contains(word))
                        .map(|((_, _, _, s), c)| (s.clone(), *c))
                        .unwrap_or_else(|| panic!("no run with {word:?} (top {top})"))
                })
                .collect()
        };
        let on_screen = colors(0);
        assert_eq!(
            on_screen[0].1, theme.syn_comment,
            "긴 줄에서 열린 주석: {on_screen:?}"
        );
        assert_eq!(on_screen[1].1, theme.syn_keyword, "닫힌 뒤: {on_screen:?}");
        assert_eq!(
            on_screen[2].1, theme.syn_comment,
            "둘째 긴 줄 뒤: {on_screen:?}"
        );
        assert_eq!(on_screen[3].1, theme.syn_keyword, "{on_screen:?}");
        // 긴 줄이 화면 위로 나가도 같은 색.
        assert_eq!(colors(1), on_screen);
        assert_eq!(colors(3)[2..], on_screen[2..]);
    }

    /// 미니맵 화소(RGBA)와 열 수 — `cut` = 긴 줄 앞머리 자르기 켬/끔.
    fn mm_pixels(text: &str, cut: bool, top: usize) -> (Vec<u8>, usize, u64) {
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 400, 300), &mut inv);
        t.set_minimap(true);
        t.set_highlighter(Some(Rc::new(crate::highlight::SyntaxSpec::sql())));
        t.mm_long_cut = cut;
        t.set_text(text);
        t.vscroll.set(top);
        t.ml_user_scrolled = true;
        t.paint(&mut ProbeCtx, &crate::theme::Theme::dark());
        let cache = t.minimap_cache.borrow();
        let c = cache.as_ref().unwrap();
        let cols = (c.key.w / c.key.cw.max(1)).max(1) as usize;
        let scanned = t.line_hl_cache.borrow().scanned;
        (c.img.rgba.clone(), cols, scanned)
    }

    /// ★ nexa-sql T-555: 미니맵은 긴 줄([`LONG_LINE`] 이상)의 **앞머리만** 토큰화한다 — 줄 전체를 토큰화한 것(`mm_long_cut` 끔)과
    /// 화소가 같다. 자르는 자리를 걸치는 문자열(따옴표 종류) · 블록 주석 · 줄 주석 · 백슬래시 · 여러 글자 기호 · 한글 · 탭 ·
    /// 블록 주석 상태로 시작하는 긴 줄 · 긴 줄을 가로지르는 블록 주석 · 줄 구분자처럼 보이는 앞머리를, 자르는 자리가 재료를 한
    /// 글자씩 훑도록 앞 채움을 바꿔 가며 본다.
    #[test]
    fn minimap_long_line_head_matches_whole_line_pixels() {
        let (_, cols, _) = mm_pixels("x", true, 0);
        let filler = " ab 가나 cd, f(x) 'q r' 12".repeat(LONG_LINE / 20);
        let pieces = [
            "'str ing with spa ces' tail",
            "\"dq str ing here\" tail",
            "`bq name here` tail",
            "/* block com ment */ select",
            "-- line com ment words",
            "a \\ b \\' c 'x \\ y' z",
            "a -- b /* c */ d - - e / * f",
            "x -- y",
            "x /* y",
            "select count (x) , :bind @v 1.5e10 from",
            "'가 나 다' 라 /* 마 바 */ 사",
            "a\tb\t'c\td' e",
            "*/ select 'after close' from",
            "still in */ update t set",
        ];
        let openers = ["", "select 1 /* open\n", "-- above\n"];
        let tails = ["", "\nstill */ select 'x' from t\nupdate t set a = 1\n"];
        let mut cut_applied = 0usize;
        for (pi, piece) in pieces.iter().enumerate() {
            for pad in 0..=cols + 6 {
                // 자르는 자리(앞 `cols`글자 뒤)가 재료의 모든 글자를 지나게 앞을 채운다.
                let lead = format!(
                    "{}{}",
                    "x".repeat(pad.saturating_sub(1)),
                    " ".repeat(pad.min(1))
                );
                let long = format!("{lead}{piece}{filler}");
                assert!(long.len() >= LONG_LINE);
                // 자르는 자리 = 공백 | 비공백 경계(낱말 · 여러 글자 기호 한가운데가 아니다).
                let n = TextBox::minimap_head(&long, cols);
                if n < long.len() {
                    cut_applied += 1;
                    assert!(long[..n].ends_with(char::is_whitespace), "{pi}/{pad}");
                    assert!(!long[n..].starts_with(char::is_whitespace), "{pi}/{pad}");
                    assert!(long[..n].chars().count() > cols, "{pi}/{pad}");
                }
                let opener = openers[(pi + pad) % openers.len()];
                let tail = tails[(pi / 2 + pad) % tails.len()];
                let text = format!("{opener}{long}{tail}");
                let top = (pad % 2) * 2; // 긴 줄이 화면 안 · 화면 위
                assert_eq!(
                    mm_pixels(&text, true, top).0,
                    mm_pixels(&text, false, top).0,
                    "piece {pi} pad {pad} opener {opener:?} tail {tail:?}"
                );
            }
        }
        assert!(cut_applied > pieces.len() * cols / 2, "{cut_applied}");
        // 긴 줄을 가로지르는 블록 주석(여는 자리가 앞머리 밖) · 긴 줄 둘이 이어짐.
        let across = format!(
            "select 1{filler} /* far open\nin comment 'x'\n{filler} */ select 2 /* again\nstill\n*/ select 3\n"
        );
        for top in [0, 1, 2, 4] {
            assert_eq!(
                mm_pixels(&across, true, top).0,
                mm_pixels(&across, false, top).0,
                "{top}"
            );
        }
        // 줄 구분자: 앞머리만 보면 `GO`인 긴 줄(뒤에 글이 있음 = 구분자 아님) · 통째로 구분자인 긴 줄(공백 꼬리).
        for long in [
            format!("GO{}x 'y'", " ".repeat(LONG_LINE)),
            format!("GO{}", " ".repeat(LONG_LINE)),
            format!("  /{}", " ".repeat(LONG_LINE)),
            format!("go {filler}"),
        ] {
            let text = format!("select 1\n{long}\nselect 'x' from t\n");
            assert_eq!(
                mm_pixels(&text, true, 0).0,
                mm_pixels(&text, false, 0).0,
                "{:?}",
                &long[..8]
            );
        }
        // 공백이 없는 긴 줄 = 자를 자리가 없다 = 종전 길 그대로.
        let blob = "x".repeat(LONG_LINE * 2);
        assert_eq!(TextBox::minimap_head(&blob, cols), blob.len());
        assert_eq!(mm_pixels(&blob, true, 0).0, mm_pixels(&blob, false, 0).0);
    }

    /// 짧은 줄 문서는 그대로다 — 화소 · 줄 상태 캐시를 훑은 횟수 모두 스위치와 무관.
    #[test]
    fn minimap_short_lines_are_untouched_by_the_long_line_head() {
        let text: String = (1..=80)
            .map(|i| format!("select col_{i} /* c{i} */ from t where x = '{i}' -- n\n"))
            .collect();
        for top in [0, 30] {
            let (a, b) = (mm_pixels(&text, true, top), mm_pixels(&text, false, top));
            assert_eq!(a.0, b.0);
            assert_eq!(a.2, b.2);
            assert_eq!(a.2, top as u64, "화면 첫 줄까지만 훑는다");
        }
    }

    /// ★ nexa-sql T-555 아: 긴 줄의 끝 상태를 조각으로 고친 줄 상태 캐시 == 캐시 없이 처음부터 훑은 것. 긴 줄 둘 + 짧은 줄 본문에
    /// 난수 편집(긴 줄 안 한 건 · 줄바꿈 넣기/지우기 · 다른 줄 · 열린 주석 · 인용부호 · 백슬래시 · 구분자)을 하고 매번 모든 줄의 시작
    /// 상태를 대조한다. 조합 글(버퍼에 없는 글을 끼운 줄)도 같은 식으로 본다. 조각 스캔 미지원 강조기는 늘 처음부터(같은 결과).
    #[test]
    fn long_line_end_state_incremental_matches_full_scan() {
        use crate::highlight::{Highlighter, SyntaxSpec};
        let mut alt = SyntaxSpec::sql();
        alt.name = "alt".into();
        alt.line_comments = vec!["--".into(), "#".into()];
        alt.block_comments = vec![("/*".into(), "*/".into()), ("{-".into(), "-}".into())];
        alt.strings = vec!['\'', '"', '`'];
        alt.escape_backslash = true;
        alt.line_delimiters = vec!["/".into(), "GO".into()];
        let mut spaced = SyntaxSpec::sql();
        spaced.name = "spaced".into();
        spaced.line_comments = vec!["-- ".into()];
        assert!(alt.fragment_scan() && !spaced.fragment_scan());
        let specs: Vec<(Rc<dyn Highlighter>, bool)> = vec![
            (Rc::new(SyntaxSpec::sql()), true),
            (Rc::new(alt), true),
            (Rc::new(spaced), false),
        ];
        let base = [
            "ab",
            "x1",
            " ",
            " ",
            " ",
            "\t",
            "(",
            ")",
            "''",
            "1e-5",
            "값",
            "한글 ",
            ";",
            ",",
            ":b",
            "GO",
            "/* c ( */",
            "'s [ t'",
            "\"q\"",
            "select",
        ];
        let pieces = [
            "ab",
            " ",
            " ",
            "\t",
            "'",
            "''",
            "\"",
            "`",
            "\\",
            "\\ ",
            "--",
            "-- ",
            "/*",
            "*/",
            "#",
            "{-",
            "-}",
            "값",
            "한글 ",
            ";",
            "GO",
            "/",
            "x y z",
            " /* k */ ",
            " 'q' ",
        ];
        let mut seed = 0x5eed_1234_u64;
        let mut rng = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for (si, (h, frag)) in specs.iter().enumerate() {
            let mut inv = Invalidations::default();
            let mut t = TextBox::new("").with_multiline();
            t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
            t.set_highlighter(Some(h.clone()));
            let mut long = |min: usize| {
                let mut s = String::new();
                while s.chars().count() < min {
                    s.push_str(base[(rng() % base.len() as u64) as usize]);
                }
                s
            };
            let text = format!(
                "select 1 /* open\nstill */ x\n{}\nmid 'a' -- c\n{}\ntail /* t */\nGO\nend",
                long(40_000),
                long(34_000 + si * 3_000)
            );
            t.set_text(&text);
            // 기준 = 버퍼의 줄을 처음부터 구조 스캔.
            let reference = |t: &TextBox| -> Vec<u32> {
                let (mut st, mut sp, mut out) = (0u32, Vec::new(), vec![0u32]);
                for line in t.text().split('\n') {
                    sp.clear();
                    h.structure_spans(line, &mut st, &mut sp);
                    out.push(st);
                }
                out
            };
            let check = |t: &TextBox, tag: &str| {
                let n = t.edit.buf().line_count();
                let last = t.line_hl_state(h, n - 1);
                let want = reference(t);
                assert_eq!(last, want[n - 1], "{tag}");
                assert_eq!(t.line_hl_cache.borrow().states[..n], want[..n], "{tag}");
            };
            check(&t, "first");
            // ① 순한 편집(낱말 · 공백 · 닫힌 덩어리 넣기 · 조합 글 "가")은 조각 스캔 지원 강조기에서 **한 번도** 처음부터 훑지 않는다.
            let full0 = t.line_hl_cache.borrow().long_full;
            let calm = 40u64;
            for step in 0..calm {
                let li = if step % 2 == 0 { 2 } else { 4 };
                let (ls, le) = (t.edit.buf().line_start(li), t.edit.buf().line_end(li));
                let a = ls + (rng() % ((le - ls) as u64 + 1)) as usize;
                let ins =
                    ["ab", " ", "값", " x y ", "(1)", " /* k */ ", " 'q' "][(rng() % 7) as usize];
                t.replace_range(a, a, ins, &mut inv);
                check(&t, &format!("spec {si} calm {step}: {a} {ins:?}"));
                let line = t.edit.buf().line_text(li).into_owned();
                let at = (rng() % (line.chars().count() as u64 + 1)) as usize;
                let bi = line.char_indices().nth(at).map_or(line.len(), |x| x.0);
                let composed = format!("{}가{}", &line[..bi], &line[bi..]);
                let start = t.line_hl_state(h, li);
                let (mut st, mut sp) = (start, Vec::new());
                t.line_hl_cache.borrow_mut().line_end(
                    h.as_ref(),
                    t.edit.buf(),
                    li,
                    &composed,
                    Some((at, 1)),
                    &mut st,
                    &mut sp,
                );
                let mut want = start;
                sp.clear();
                h.structure_spans(&composed, &mut want, &mut sp);
                assert_eq!(st, want, "spec {si} calm {step} preedit at {at}");
            }
            let full = t.line_hl_cache.borrow().long_full - full0;
            if *frag {
                assert_eq!(
                    full, 0,
                    "spec {si}: 순한 편집 {calm}번에 처음부터 훑음 {full}번"
                );
            } else {
                assert!(
                    full >= calm,
                    "spec {si}: 미지원 강조기는 늘 처음부터 ({full})"
                );
            }
            // ①-2 한 프레임에 묶인 편집(그리기 사이에 같은 줄 2~4건 · 넣기 · 방금 넣은 것의 일부 지우기 = 겹침 · 다른 줄 섞임)도
            //   하나로 합쳐 조각만 훑는다 — 종전엔 기록이 두 건이면 항목을 버리고 줄 전체를 다시 훑었다(느린 프레임 → 타가 또 묶임).
            let full0 = t.line_hl_cache.borrow().long_full;
            for step in 0..30u64 {
                let li = if step % 2 == 0 { 2 } else { 4 };
                for k in 0..2 + rng() % 3 {
                    // 넷에 하나는 **뒤** 줄(짧은 줄)의 편집을 끼운다 — 줄 번호가 그대로라 긴 줄 항목은 살아야 한다.
                    let li = if k == 1 && step % 4 == 3 { 5 } else { li };
                    let (ls, le) = (t.edit.buf().line_start(li), t.edit.buf().line_end(li));
                    let a = ls + (rng() % ((le - ls) as u64 + 1)) as usize;
                    let ins = ["ab", " ", "값", " x y ", "(1)"][(rng() % 5) as usize];
                    t.replace_range(a, a, ins, &mut inv);
                    if rng() % 3 == 0 && ins != " " {
                        t.replace_range(a, a + 1, "", &mut inv);
                    }
                }
                check(&t, &format!("spec {si} batch {step}"));
            }
            let full = t.line_hl_cache.borrow().long_full - full0;
            if *frag {
                assert_eq!(full, 0, "spec {si}: 묶인 편집에 처음부터 훑음 {full}번");
            }
            // ①-3 묶인 거친 편집(아무 글자나 지우기 · 열린 주석 넣기 · 앞 줄 편집 섞임) — 결과만 대조한다.
            for step in 0..40u64 {
                for _ in 0..2 + rng() % 3 {
                    let li = [0usize, 2, 2, 4, 4, 5][(rng() % 6) as usize];
                    let (ls, le) = (t.edit.buf().line_start(li), t.edit.buf().line_end(li));
                    let a = ls + (rng() % ((le - ls) as u64 + 1)) as usize;
                    let b = (a + (rng() % 6) as usize).min(le);
                    let ins = ["", "/*", "*/", "'", "--", " ", "값 "][(rng() % 7) as usize];
                    t.replace_range(a, b, ins, &mut inv);
                }
                check(&t, &format!("spec {si} rough batch {step}"));
            }
            // ② 거친 편집(열린 주석 · 인용부호 · 줄 수 변화 포함) — 결과만 대조한다.
            let steps = 160;
            for step in 0..steps {
                let buf_len = t.edit.buf().len();
                let lines = t.edit.buf().line_count();
                // 대부분 긴 줄(2 · 4번째) 안 · 가끔 아무 데나.
                let (from, to, ins): (usize, usize, String) = match rng() % 10 {
                    0 => {
                        let a = (rng() % (buf_len as u64 + 1)) as usize;
                        (a, (a + (rng() % 3) as usize).min(buf_len), "\n".into())
                    }
                    1 => {
                        let a = (rng() % (buf_len as u64 + 1)) as usize;
                        let b = (a + (rng() % 40) as usize).min(buf_len);
                        (a, b, pieces[(rng() % pieces.len() as u64) as usize].into())
                    }
                    _ => {
                        let li = if lines > 4 && rng() % 2 == 0 {
                            4
                        } else {
                            2.min(lines - 1)
                        };
                        let (ls, le) = (t.edit.buf().line_start(li), t.edit.buf().line_end(li));
                        let a = ls + (rng() % ((le - ls) as u64 + 1)) as usize;
                        let b = (a + [0, 0, 1, 2, 30][(rng() % 5) as usize]).min(le);
                        let mut ins = String::new();
                        for _ in 0..rng() % 3 {
                            ins.push_str(pieces[(rng() % pieces.len() as u64) as usize]);
                        }
                        (a, b, ins)
                    }
                };
                t.replace_range(from, to, &ins, &mut inv);
                let tag = format!("spec {si} step {step}: {from}..{to} {ins:?}");
                check(&t, &tag);
                // 조합 글: 긴 줄 항목에 "넣은 편집"으로 얹은 끝 상태 == 끼운 글을 처음부터 훑은 것(항목은 그대로).
                let li = 2.min(t.edit.buf().line_count() - 1);
                let line = t.edit.buf().line_text(li).into_owned();
                if line.len() >= LONG_LINE {
                    let at = (rng() % (line.chars().count() as u64 + 1)) as usize;
                    let pre = ["ㄱ", "가", "각 ", "'", "/*"][(rng() % 5) as usize];
                    let bi = line.char_indices().nth(at).map_or(line.len(), |x| x.0);
                    let composed = format!("{}{pre}{}", &line[..bi], &line[bi..]);
                    let start = t.line_hl_state(h, li);
                    let (mut st, mut sp) = (start, Vec::new());
                    let buf = t.edit.buf();
                    t.line_hl_cache.borrow_mut().line_end(
                        h.as_ref(),
                        buf,
                        li,
                        &composed,
                        Some((at, pre.chars().count())),
                        &mut st,
                        &mut sp,
                    );
                    let mut want = start;
                    sp.clear();
                    h.structure_spans(&composed, &mut want, &mut sp);
                    assert_eq!(st, want, "{tag} preedit {pre:?} at {at}");
                    check(&t, &format!("{tag} after preedit"));
                }
            }
        }
    }

    /// T-555 아: 표식 바로 앞의 공백을 지워 두 글자 기호가 이어 붙는 편집(`/ *` → `/*`) — 그 표식은 새 글에서 앞 글자가 공백이
    /// 아니므로 조각의 끝으로 쓰지 않는다(쓰면 조각이 `/`에서 깨끗하게 끝난 것으로 보여 끝 상태가 틀린다).
    #[test]
    fn long_line_end_state_rejects_a_mark_that_lost_its_space() {
        let h: Rc<dyn crate::highlight::Highlighter> = Rc::new(crate::highlight::SyntaxSpec::sql());
        let mut inv = Invalidations::default();
        let mut t = TextBox::new("").with_multiline();
        t.set_bounds(Rect::new(0, 0, 400, 200), &mut inv);
        t.set_highlighter(Some(h.clone()));
        // 글자 16,383개(끝 = 공백) + `/` + 공백 + `*` … → 첫 표식이 `*` 자리(16,385)에 놓인다.
        let head = "ab ".repeat(HL_MARK_CHARS / 3);
        assert_eq!(head.len(), HL_MARK_CHARS - 1);
        let long = format!("{head}/ * never closed {}", "cd ".repeat(8_000));
        t.set_text(&format!("select 1\n{long}\nnext line\n"));
        assert_eq!(t.line_hl_state(&h, 2), 0);
        {
            let c = t.line_hl_cache.borrow();
            let e = c.long.iter().find(|e| e.line == 1).expect("긴 줄 항목");
            assert_eq!(
                e.marks.first(),
                Some(&(HL_MARK_CHARS + 1, HL_MARK_CHARS + 1))
            );
            assert!(e.marks.len() >= 2);
        }
        let ls = t.edit.buf().line_start(1);
        t.replace_range(ls + HL_MARK_CHARS, ls + HL_MARK_CHARS + 1, "", &mut inv);
        assert_ne!(t.line_hl_state(&h, 2), 0, "`/*`가 열렸다 — 뒤 줄은 주석 안");
        // 다시 띄우면 닫힌다.
        t.replace_range(ls + HL_MARK_CHARS, ls + HL_MARK_CHARS, " ", &mut inv);
        assert_eq!(t.line_hl_state(&h, 2), 0);
    }

    fn editor(lines: usize) -> TextBox {
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 400, 300), &mut inv);
        let text: String = (1..=lines)
            .map(|i| format!("select col_{i} from t where x = '{i}'\n"))
            .collect();
        t.set_text(&text);
        t.base.focused = true;
        t.edit.set_caret(0, false);
        t
    }
    fn paint(t: &TextBox) {
        let theme = crate::theme::Theme::dark();
        t.paint(&mut ProbeCtx, &theme);
    }

    /// T-142 그리기: 보이는 줄만 꺼내도 줄 배치(행 시작 글자 · 경계 수)가 본문과 맞다 · **조합 중 글자는 캐럿 줄 하나에만**
    /// 끼고 그 뒤 줄들의 시작이 조합 글자 수만큼 밀린다 · 조합이 끝나면 원래대로 · 편집 뒤에는 바뀐 줄만 다시 잰다.
    #[test]
    fn rows_come_from_buffer_lines_and_preedit_shifts_only_later_rows() {
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 400, 300), &mut inv);
        t.set_text("ab\ncd\n한글 ef\n");
        t.base.focused = true;
        t.edit.set_caret(4, false); // c|d
        paint(&t);
        let lay = |t: &TextBox| -> Vec<(usize, usize)> {
            t.line_lay
                .borrow()
                .iter()
                .map(|l| (l.start_idx, l.xs.len()))
                .collect()
        };
        assert_eq!(lay(&t), vec![(0, 3), (3, 3), (6, 6), (12, 1)]);
        let measured0 = t.paint_work().1;
        assert_eq!(measured0, 4, "처음 = 전 줄");
        // 조합 시작: 캐럿 줄만 한 글자 늘고 뒤 줄들은 시작이 1 밀린다(본문·폭 캐시는 그대로).
        t.set_preedit("ㅎ", &mut inv);
        paint(&t);
        assert_eq!(lay(&t), vec![(0, 3), (3, 4), (7, 6), (13, 1)]);
        assert_eq!(t.text(), "ab\ncd\n한글 ef\n");
        assert_eq!(t.paint_work().1, measured0, "조합은 폭을 다시 재지 않는다");
        // 조합 끝(확정 없이): 원래대로.
        t.set_preedit("", &mut inv);
        paint(&t);
        assert_eq!(lay(&t), vec![(0, 3), (3, 3), (6, 6), (12, 1)]);
        // 편집: 한 줄 고치기 = 그 줄만 · 줄 나누기 = 새 두 줄만 다시 잰다.
        t.on_event(&InputEvent::Char { c: 'x', now_ms: 0 }, &mut inv);
        paint(&t);
        assert_eq!(t.paint_work().1, measured0 + 1);
        assert_eq!(lay(&t), vec![(0, 3), (3, 4), (7, 6), (13, 1)]);
        t.on_event(
            &InputEvent::Key {
                key: Key::Enter,
                shift: false,
                primary: false,
            },
            &mut inv,
        );
        paint(&t);
        assert_eq!(t.paint_work().1, measured0 + 3);
        assert_eq!(lay(&t), vec![(0, 3), (3, 3), (6, 2), (8, 6), (14, 1)]);
        // 되돌리기 두 번 = 처음 본문 · 줄 배치도 처음과 같다.
        assert!(t.edit.undo() && t.edit.undo());
        paint(&t);
        assert_eq!(lay(&t), vec![(0, 3), (3, 3), (6, 6), (12, 1)]);
    }
    fn down(x: i32, y: i32) -> InputEvent {
        InputEvent::MouseDown {
            x,
            y,
            shift: false,
            primary: false,
        }
    }

    /// ★ 220차(10-21): 줄 간격 방식 — Auto = 상자 + 4 · 배수 = 글꼴 px × k(16 px × 1.2 = 19) · 고정 · 최소(상자가 크면 상자) · 바닥 8×배율 ·
    /// 글꼴을 모르면(0) 배수도 Auto · 배율 2.
    #[test]
    fn line_height_modes() {
        use super::{line_h_for, LineSpacing as L};
        assert_eq!(line_h_for(L::Auto, 20, 16.0, 1.0), 24, "종전 값");
        assert_eq!(line_h_for(L::Auto, 3, 8.0, 1.0), 8, "바닥");
        assert_eq!(
            line_h_for(L::Multiple(1.2), 20, 16.0, 1.0),
            19,
            "16 px × 1.2"
        );
        assert_eq!(
            line_h_for(L::Multiple(1.2), 10, 8.0, 1.0),
            10,
            "8 px × 1.2 = 10(바닥 8 위)"
        );
        assert_eq!(
            line_h_for(L::Multiple(1.2), 30, 24.0, 1.0),
            29,
            "24 px × 1.2"
        );
        assert_eq!(line_h_for(L::Multiple(1.5), 20, 16.0, 1.0), 24);
        assert_eq!(
            line_h_for(L::Multiple(1.2), 20, 0.0, 1.0),
            24,
            "글꼴 모름 = Auto"
        );
        assert_eq!(
            line_h_for(L::Multiple(0.0), 20, 16.0, 1.0),
            24,
            "0배 = Auto"
        );
        assert_eq!(line_h_for(L::Exact(30), 20, 16.0, 1.0), 30);
        assert_eq!(
            line_h_for(L::Exact(5), 20, 16.0, 1.0),
            8,
            "고정도 바닥 아래로는 안 감"
        );
        assert_eq!(
            line_h_for(L::AtLeast(14), 20, 16.0, 1.0),
            20,
            "최소 < 상자 = 상자"
        );
        assert_eq!(
            line_h_for(L::AtLeast(26), 20, 16.0, 1.0),
            26,
            "최소 > 상자 = 최소"
        );
        assert_eq!(line_h_for(L::Multiple(1.2), 40, 16.0, 2.0), 38, "배율 2");
        assert_eq!(line_h_for(L::Exact(19), 40, 16.0, 2.0), 38);
    }

    /// ① 켜면 본문 가용 폭이 미니맵 폭 + 여백만큼 줄고, 띠는 스크롤바 안쪽(오른쪽 13px 앞)에 놓인다.
    #[test]
    fn minimap_narrows_text_area_and_sits_inside_scrollbar() {
        let mut t = editor(50);
        paint(&t);
        let avail_off = t.ml_avail.get();
        assert!(t.minimap_rect().is_empty(), "기본은 꺼짐");
        t.set_minimap(true);
        paint(&t);
        let band = t.minimap_rect();
        assert_eq!(band.w, MINIMAP_DEFAULT_WIDTH, "기본 폭 160(배율 1)");
        assert_eq!(band.right(), 400 - 13, "스크롤바(11+2) 안쪽");
        assert_eq!(band.y, 1);
        assert_eq!(band.h, 298);
        let avail_on = t.ml_avail.get();
        // 종전 오른쪽 여백 10 → 띠 앞 4 + 띠(기본 폭) + 스크롤바 13.
        assert_eq!(
            avail_off - avail_on,
            MINIMAP_DEFAULT_WIDTH + 4 + 13 - 10,
            "본문 폭이 그만큼 준다"
        );
        t.set_minimap_width(120);
        paint(&t);
        assert_eq!(t.minimap_rect().w, 120);
        assert_eq!(avail_off - t.ml_avail.get(), 120 + 7);
        // 단일 행 상자에는 그려지지 않는다.
        let mut s = TextBox::new("p");
        s.set_minimap(true);
        s.set_bounds(Rect::new(0, 0, 200, 30), &mut Invalidations::default());
        paint(&s);
        assert!(s.minimap_rect().is_empty());
    }

    /// ② 미니맵 클릭 = 그 자리가 뷰포트 가운데 오도록 스크롤 · 드래그 = 따라감 · 캐럿·선택은 불변.
    /// 단일행: 긴 값은 휠/HWheel로 가로 이동(범위 클램프 · 자유 스크롤 → 캐럿 따라가기 중지 · 키 입력이 풀어 준다).
    /// 휠로 부분 줄이 위에 걸린 상태(잔여 px)에서 **보이는 줄을 클릭**하면 캐럿만 옮기고 화면(첫 줄 · 잔여)은 그대로 —
    /// 캐럿이 안 보이는 곳으로 가야만 화면이 움직인다(09-22).
    #[test]
    fn click_on_visible_line_keeps_pixel_scroll() {
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 300, 120), &mut inv);
        let text: String = (1..=200).map(|i| format!("line {i}\n")).collect();
        t.set_text(&text);
        paint(&t);
        let lh = t.line_h();
        // 휠로 5.5줄 내려간다 → 잔여 = 반 줄.
        t.on_event(
            &InputEvent::Wheel {
                delta: -(lh * 5 + lh / 2) * 3,
            },
            &mut inv,
        );
        paint(&t);
        let (top, rem) = (t.vscroll.get(), t.ml_wheel_rem.get());
        assert!(top >= 5 && rem > 0, "top {top} rem {rem}");
        // 보이는 줄(둘째 보이는 행)을 클릭 → 캐럿만.
        let y = 8 + lh + lh / 2;
        t.on_event(
            &InputEvent::MouseDown {
                x: 40,
                y,
                shift: false,
                primary: false,
            },
            &mut inv,
        );
        t.on_event(&InputEvent::MouseUp { x: 40, y }, &mut inv);
        paint(&t);
        assert_eq!(
            (t.vscroll.get(), t.ml_wheel_rem.get()),
            (top, rem),
            "클릭은 화면을 옮기지 않는다"
        );
        // 다시 그려도 그대로(왔다갔다 없음).
        paint(&t);
        assert_eq!((t.vscroll.get(), t.ml_wheel_rem.get()), (top, rem));
        // 캐럿을 화면 밖(맨 위)으로 보내면 그때는 따라간다.
        t.edit.set_caret(0, false);
        t.ml_user_scrolled = false;
        paint(&t);
        assert_eq!(t.vscroll.get(), 0);
    }

    /// 휠로 **끝까지** 내려 잔여 px가 남은 상태(첫 행이 반쯤 위로 밀리고 그만큼 아래 한 행이 더 들어옴)에서 온전히 보이는
    /// **마지막 줄을 클릭**하면 캐럿만 옮기고 화면은 그대로 — 줄 단위 판정으로 줄 경계에 맞추며 다시 그리지 않는다
    /// (nexa-sql 사용자 09-23 "굳이 다시 그릴 필요 없다").
    #[test]
    fn click_on_last_line_at_scroll_end_keeps_pixel_scroll() {
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 300, 120), &mut inv);
        let text: String = (1..=200).map(|i| format!("line {i}\n")).collect();
        t.set_text(&text);
        paint(&t);
        let lh = t.line_h();
        // 줄 수 = 201(마지막 빈 줄) · 콘텐츠 높이 = 201·lh + 16 · 뷰포트 120 → 끝 오프셋이 줄 경계에 안 떨어진다.
        t.on_event(
            &InputEvent::Wheel {
                delta: -lh * 3 * 400,
            },
            &mut inv,
        );
        paint(&t);
        let (top, rem) = (t.vscroll.get(), t.ml_wheel_rem.get());
        assert!(
            rem > 0,
            "끝에서 잔여 px가 남아야 시나리오가 성립 (top {top} rem {rem})"
        );
        let rows = ((120 - 12) / lh) as usize;
        // 잔여만큼 아래로 들어온 행 = top + rows(줄 단위로는 "안 보이는" 행) — 바닥 안에 온전히 있다.
        let last = top + rows;
        assert!(
            (rows as i32 + 1) * lh - rem <= 120 - 12,
            "마지막 행이 온전히 보인다"
        );
        let y = 8 + (rows as i32) * lh - rem + lh / 2;
        t.on_event(
            &InputEvent::MouseDown {
                x: 40,
                y,
                shift: false,
                primary: false,
            },
            &mut inv,
        );
        t.on_event(&InputEvent::MouseUp { x: 40, y }, &mut inv);
        paint(&t);
        assert_eq!(t.buf().line_of(t.edit.caret()), last, "클릭한 줄로 캐럿");
        assert_eq!(
            (t.vscroll.get(), t.ml_wheel_rem.get()),
            (top, rem),
            "이미 보이는 줄 = 화면을 옮기지 않는다"
        );
        paint(&t);
        assert_eq!((t.vscroll.get(), t.ml_wheel_rem.get()), (top, rem));
        // 캐럿이 화면 밖(맨 위)으로 가면 그때는 따라간다(줄 경계 · 잔여 0).
        t.edit.set_caret(0, false);
        paint(&t);
        assert_eq!((t.vscroll.get(), t.ml_wheel_rem.get()), (0, 0));
    }

    /// 멀티라인(편집기): 줄바꿈이 꺼진 긴 줄은 HWheel로 가로 이동하고 **다음 그리기에서 되돌아오지 않는다**
    /// (사용자 09-22 "편집기 가로 스크롤이 동작하지 않는다" 재현 — 캐럿이 0열이어도 사용자 스크롤은 유지).
    #[test]
    fn multiline_hwheel_scrolls_and_paint_keeps_it() {
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 200, 100), &mut inv);
        t.set_text(&format!(
            "{}
short
",
            "0123456789".repeat(40)
        ));
        paint(&t);
        let (cw, _) = t.ml_content.get();
        assert!(cw > 200, "긴 줄의 내용 폭 {cw}");
        t.on_event(&InputEvent::HWheel { delta: 90 }, &mut inv);
        let hs = t.mhscroll.get();
        assert!(hs > 0, "HWheel 뒤 가로 오프셋 {hs}");
        assert!(t.ml_user_scrolled);
        // 마우스가 움직여도(hover) · 다시 그려도 오프셋이 남는다.
        t.on_event(&InputEvent::MouseMove { x: 50, y: 50 }, &mut inv);
        paint(&t);
        assert_eq!(t.mhscroll.get(), hs, "그리기가 캐럿 열로 되돌리면 안 된다");
        // 세로 휠은 가로 오프셋을 건드리지 않는다(가로/세로 독립).
        t.on_event(&InputEvent::Wheel { delta: -30 }, &mut inv);
        assert_eq!(t.mhscroll.get(), hs);
        // 끝까지 돌리면 **정확히 줄 끝**(max_hs = 내용 폭 − 가용 폭)에 선다 — 거터만큼 못 미치지도, 너머 빈 곳까지 가지도 않는다(09-22).
        t.on_event(&InputEvent::HWheel { delta: 90000 }, &mut inv);
        let max_hs = t.ml_content.get().0 - t.ml_avail.get();
        assert_eq!(t.mhscroll.get(), max_hs, "휠 끝 = max_hs");
        paint(&t);
        assert_eq!(t.mhscroll.get(), max_hs, "그리기도 같은 끝");
        // 반대로 돌리면 0으로.
        t.on_event(&InputEvent::HWheel { delta: -90000 }, &mut inv);
        assert_eq!(t.mhscroll.get(), 0);
    }

    #[test]
    fn single_line_wheel_scrolls_horizontally() {
        let mut t = TextBox::new("").with_text("0123456789".repeat(20).as_str());
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 100, 24), &mut inv);
        t.sl_range.set((1000, 80)); // paint가 캐시하는 값(총 1000px · 가용 80px)
        t.on_event(&InputEvent::HWheel { delta: -30 }, &mut inv);
        assert_eq!(t.hscroll.get(), 10);
        assert!(t.ml_user_scrolled);
        t.on_event(&InputEvent::Wheel { delta: -3000 }, &mut inv);
        assert_eq!(t.hscroll.get(), 920, "끝에서 클램프");
        t.on_event(&InputEvent::HWheel { delta: 9000 }, &mut inv);
        assert_eq!(t.hscroll.get(), 0);
        // 다 들어가면 무시.
        t.sl_range.set((50, 80));
        t.on_event(&InputEvent::HWheel { delta: -30 }, &mut inv);
        assert_eq!(t.hscroll.get(), 0);
    }

    #[test]
    fn minimap_click_and_drag_scroll_without_moving_caret() {
        let mut t = editor(200);
        t.set_minimap(true);
        paint(&t);
        let band = t.minimap_rect();
        let lh = t.line_h();
        let rows = ((300 - 12) / lh) as usize; // 14
        let mut inv = Invalidations::default();
        // 문서 200행 × 2px = 400 > 띠 298 → 띠 자체 스크롤이 있으나 top=0이면 오프셋 0.
        t.on_event(&down(band.x + 10, band.y + 250), &mut inv);
        paint(&t);
        assert_eq!(t.vscroll.get(), 125 - rows / 2, "클릭 행 125가 가운데");
        assert_eq!(t.edit.caret(), 0, "캐럿 불변");
        assert!(t.edit.selection().is_none(), "선택 시작 없음");
        assert!(!t.dragging, "텍스트 드래그가 아니다");
        assert!(!inv.is_empty());
        // 드래그(띠 밖 x라도 y로 따라간다) — 띠가 스크롤됐으므로 오프셋을 더한 행.
        let (off, row_h, _, _) = t.minimap_lay.get();
        assert!(off > 0, "비례 스크롤로 띠가 밀렸다");
        t.on_event(
            &InputEvent::MouseMove {
                x: band.x - 30,
                y: band.y + 40,
            },
            &mut inv,
        );
        paint(&t);
        let want = ((40 + off) / row_h) as usize - rows / 2;
        assert_eq!(t.vscroll.get(), want, "드래그 = 따라감");
        t.on_event(
            &InputEvent::MouseUp {
                x: band.x - 30,
                y: band.y + 40,
            },
            &mut inv,
        );
        assert!(!t.minimap_drag);
        // 띠가 끝까지 밀린 상태에서 맨 아래 클릭 = max_top으로 클램프(띠 오프셋을 더해 매핑한다).
        t.ml_user_scrolled = true;
        t.vscroll.set(10_000);
        paint(&t);
        t.on_event(&down(band.x + 1, band.bottom() - 1), &mut inv);
        paint(&t);
        assert_eq!(t.vscroll.get(), 201 - rows, "끝(201행)을 넘지 않는다");
        // 띠 밖(본문) 클릭은 종전대로 캐럿 이동.
        t.on_event(&down(20, 20), &mut inv);
        assert!(t.dragging, "본문 클릭 = 텍스트 드래그 시작");
    }

    /// ★ 드래그 선택 중 마우스가 **편집기 옆(왼쪽·오른쪽) 밖**으로 나가도 세로 위치를 따라 **줄 단위**로 선택된다
    /// (nexa-sql 사용자 09-21: 왼쪽 탐색기 위에서 위/아래로 끌면 한 글자씩만 움직였다 — x가 밖이면 y를 무시하고 사건마다
    /// 한 글자 왼쪽으로 갔다). 왼쪽 밖 = 그 줄의 처음 · 오른쪽 밖 = 그 줄의 끝 · 같은 줄에서 가려진 글이 있을 때만 한 글자씩(가로 자동 스크롤).
    /// 포인터가 아래 밖에 **멈춰 있어도** tick이 선택을 이어 간다 · 간격 안에서는 걷지 않는다 · 놓으면 멈춘다(T-158).
    #[test]
    fn drag_autoscroll_continues_while_pointer_rests_outside() {
        let mut t = editor(200);
        let mut inv = Invalidations::default();
        paint(&t);
        let lh = t.line_h();
        let bottom = t.bounds().bottom();
        t.on_event(&down(120, lh / 2), &mut inv);
        assert!(!t.drag_autoscroll_active(), "안에서는 아니다");
        t.on_event(
            &InputEvent::MouseMove {
                x: 120,
                y: bottom + 3 * lh,
            },
            &mut inv,
        );
        assert!(t.drag_autoscroll_active());
        let c0 = t.edit.caret();
        assert!(!t.tick(10), "간격 전에는 걷지 않는다");
        assert_eq!(t.edit.caret(), c0);
        assert!(t.tick(1_000));
        let c1 = t.edit.caret();
        assert!(c1 > c0, "가만히 있어도 선택이 늘어난다");
        assert!(t.tick(2_000));
        assert!(t.edit.caret() > c1);
        t.on_event(
            &InputEvent::MouseUp {
                x: 120,
                y: bottom + 3 * lh,
            },
            &mut inv,
        );
        assert!(!t.drag_autoscroll_active());
        let c2 = t.edit.caret();
        assert!(!t.tick(3_000));
        assert_eq!(t.edit.caret(), c2);
    }

    #[test]
    fn drag_outside_left_or_right_still_follows_rows() {
        let mut t = editor(40);
        let mut inv = Invalidations::default();
        paint(&t);
        let lh = t.line_h();
        // 3번째 줄 가운데에서 드래그 시작.
        t.on_event(&down(120, 2 * lh + lh / 2), &mut inv);
        assert!(t.dragging);
        let anchor = t.edit.caret();
        assert_eq!(t.edit.buf().line_of(anchor), 2);
        // 왼쪽 밖(x = -200)에서 아래로 8번째 줄 높이까지 — 사건 하나로 그 줄의 처음에 가 있어야 한다.
        t.on_event(
            &InputEvent::MouseMove {
                x: -200,
                y: 7 * lh + lh / 2,
            },
            &mut inv,
        );
        let c = t.edit.caret();
        assert_eq!(
            t.edit.buf().line_of(c),
            7,
            "왼쪽 밖이어도 y의 줄을 따라간다"
        );
        assert_eq!(c, t.edit.buf().line_start(7), "왼쪽 밖 = 그 줄의 처음");
        // 다시 위로(1번째 줄 높이) — 역시 사건 하나로.
        t.on_event(&InputEvent::MouseMove { x: -200, y: lh / 2 }, &mut inv);
        assert_eq!(t.edit.caret(), 0);
        // 오른쪽 밖 = 그 줄의 끝.
        t.on_event(
            &InputEvent::MouseMove {
                x: 5000,
                y: 5 * lh + lh / 2,
            },
            &mut inv,
        );
        let c = t.edit.caret();
        assert_eq!(c, t.edit.buf().line_end(5), "오른쪽 밖 = 그 줄의 끝");
        // 앵커는 그대로(선택이 이어진다).
        assert_eq!(t.edit.selection().map(|(a, _)| a), Some(anchor.min(c)));
        // 아래 밖: 가까이 = 한 줄 · 멀리 = 여러 줄(최대 12).
        let bottom = t.base.bounds.bottom();
        let before = t.edit.buf().line_of(t.edit.caret());
        t.on_event(
            &InputEvent::MouseMove {
                x: 100,
                y: bottom + 2,
            },
            &mut inv,
        );
        let near = t.edit.buf().line_of(t.edit.caret());
        assert_eq!(near, before + 1);
        t.on_event(
            &InputEvent::MouseMove {
                x: 100,
                y: bottom + lh * 5,
            },
            &mut inv,
        );
        let far = t.edit.buf().line_of(t.edit.caret());
        assert_eq!(far, near + 6, "거리 ÷ 줄 높이 + 1");
        t.on_event(
            &InputEvent::MouseMove {
                x: 100,
                y: bottom + lh * 500,
            },
            &mut inv,
        );
        assert_eq!(t.edit.buf().line_of(t.edit.caret()), far + 12, "상한 12줄");
    }

    /// ③ 캐시는 텍스트·폭·테마가 안 바뀌면 재생성되지 않는다(캐럿 깜빡임·캐럿 이동·hover는 블릿만).
    #[test]
    fn minimap_cache_rebuilds_only_on_content_or_key_change() {
        let mut t = editor(60);
        t.set_minimap(true);
        t.set_highlighter(Some(Rc::new(crate::highlight::SyntaxSpec::sql())));
        let theme = crate::theme::Theme::dark();
        let mut probe = ProbeCtx;
        t.paint(&mut probe, &theme);
        assert_eq!(t.minimap_builds(), 1, "첫 페인트가 만든다");
        for _ in 0..5 {
            t.paint(&mut probe, &theme);
        }
        assert_eq!(t.minimap_builds(), 1, "변경 없음 = 블릿만");
        // 캐럿 이동·선택은 오버레이(캐시 밖).
        t.edit.set_caret(30, false);
        t.edit.set_selection(7, 12);
        t.paint(&mut probe, &theme);
        assert_eq!(t.minimap_builds(), 1, "캐럿·선택은 재생성 사유가 아니다");
        // 타이핑 = 재생성.
        let mut inv = Invalidations::default();
        t.on_event(&InputEvent::Char { c: 'Z', now_ms: 0 }, &mut inv);
        t.paint(&mut probe, &theme);
        assert_eq!(t.minimap_builds(), 2, "텍스트 변경 = 1회 재생성");
        t.paint(&mut probe, &theme);
        assert_eq!(t.minimap_builds(), 2);
        // 폭·테마 변경 = 재생성.
        t.set_minimap_width(100);
        t.paint(&mut probe, &theme);
        assert_eq!(t.minimap_builds(), 3, "폭 변경");
        t.paint(&mut ProbeCtx, &crate::theme::Theme::light());
        assert_eq!(t.minimap_builds(), 4, "테마 변경");
        // 끄면 캐시를 비우고 띠도 없다.
        t.set_minimap(false);
        t.paint(&mut probe, &theme);
        assert!(t.minimap_cache.borrow().is_none());
        assert!(t.minimap_rect().is_empty());
    }

    /// 비트맵은 띠 크기·행 높이에 맞고(줄당 2px · 글자당 1px) 띠 안으로만 블릿된다 · 공백은 투명.
    #[test]
    fn minimap_bitmap_geometry_and_blit_clip() {
        let mut t = editor(20);
        t.set_minimap(true);
        let theme = crate::theme::Theme::dark();
        let mut rec = BlitCtx {
            images: Vec::new(),
            fills: Vec::new(),
        };
        t.paint(&mut rec, &theme);
        let band = t.minimap_rect();
        assert_eq!(rec.images.len(), 1, "블릿 한 번");
        let (x, y, w, h, clip) = rec.images[0];
        assert_eq!((x, y), (band.x, band.y), "짧은 문서 = 오프셋 0");
        assert_eq!(w as i32, band.w);
        assert_eq!(h, 21 * 2, "20행 + 마지막 빈 줄 = 21행 × 2px");
        assert_eq!(clip, band, "띠로 클립");
        let img = &t.minimap_cache.borrow().as_ref().map(|c| c.img.clone());
        let img = img.as_ref().expect("캐시");
        // 첫 행 "select ..." — 0열은 글자(불투명) · 6열(공백)은 투명 · 2번째 px 행(틈)은 투명.
        let px = |cx: u32, cy: u32| img.rgba[((cy * img.w + cx) * 4 + 3) as usize];
        assert!(px(0, 0) > 0, "글자 자리 불투명");
        assert_eq!(px(6, 0), 0, "공백은 투명");
        assert_eq!(px(0, 1), 0, "행 사이 틈");
        assert!(px(0, 2) > 0, "둘째 행");
        // 뷰포트 상자·미니맵 배경 등 채움은 띠 밖으로 나가지 않는다(본문 채움 제외 — 띠 안 x만 검사).
        for r in rec.fills.iter().filter(|r| r.x >= band.x) {
            assert!(
                r.right() <= band.right() + 1 && r.y >= band.y && r.bottom() <= band.bottom(),
                "띠 밖 채움 {r:?} vs {band:?}"
            );
        }
    }

    /// 긴 문서 — 띠가 비례 스크롤되어 마지막 행에서 뷰포트 상자가 띠 끝에 닿고 hover 페이드가 tick으로 움직인다.
    #[test]
    fn minimap_proportional_scroll_and_hover() {
        let mut t = editor(1000);
        t.set_minimap(true);
        t.edit.set_caret(t.text().chars().count(), false); // 끝으로 → 캐럿 추종
        paint(&t);
        let (off, row_h, lines, rows) = t.minimap_lay.get();
        assert_eq!(lines, 1001);
        assert_eq!(row_h, 2);
        let band = t.minimap_rect();
        assert_eq!(off, lines as i32 * row_h - band.h, "끝 = 띠 오프셋 최대");
        assert!(rows > 0);
        // hover — 띠 위로 이동하면 목표 on · tick이 값을 올린다.
        let mut inv = Invalidations::default();
        t.on_event(
            &InputEvent::MouseMove {
                x: band.x + 5,
                y: band.y + 5,
            },
            &mut inv,
        );
        assert!(t.is_animating(), "목표 on = 움직이는 중");
        t.tick(0); // 기준 시각
        t.tick(2000);
        assert!(t.minimap_hover.value() > 0.9, "hover 진행");
        t.on_event(&InputEvent::MouseMove { x: 5, y: 5 }, &mut inv);
        assert!(t.is_animating(), "띠를 벗어나면 꺼지는 중");
    }

    /// 캐럿 좌표는 마지막 그리기 뒤에 글자를 쳐도 그 줄에 남는다(nexa-sql 09-23 완성 팝업이 창 원점으로 튀던 결함).
    #[test]
    fn caret_point_survives_typing_between_paints() {
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 300, 120), &mut inv);
        let text = "SELECT\n  *\nFROM\n  M4S_";
        t.set_text(text);
        t.base.focused = true;
        t.edit.set_caret(text.chars().count(), false);
        paint(&t);
        let before = t.caret_point().expect("그린 뒤 캐럿");
        // 접두 시작 글자의 좌표(팝업 앵커 · nexa-sql 09-23 "처음 자리 유지")도 같은 줄이고 캐럿보다 왼쪽.
        let start = t.point_at(text.chars().count() - 4).expect("접두 시작");
        assert!(start.y == before.y && start.x < before.x);
        // 글자를 친 뒤 다시 그리기 전 = 좌표 없음(옛 배치로 다음 줄에 붙지 않게 · 09-24) → 호스트가 그린 뒤로 미룬다.
        for c in "2040".chars() {
            t.on_event(&InputEvent::Char { c, now_ms: 0 }, &mut inv);
            assert!(
                t.caret_point().is_none(),
                "낡은 배치로는 좌표를 주지 않는다"
            );
        }
        paint(&t);
        let after = t.caret_point().expect("그린 뒤");
        assert!(after.x > before.x && after.y == before.y);
        // 줄 끝(글자수 == 인덱스)도 배치 안(경계 배열).
        assert!(t.point_at(t.buf().len()).is_some());
    }

    /// T-588 ⓔ 진단(협업 세션 · 미커밋): 미니맵 창 안 행의 앞 `cols` 글자 **밖**에서 블록 주석이 닫히면(또는 열리면) 뒤 행의 색이
    /// 바뀌므로 미니맵을 다시 그려야 한다 — 같은 글로 새로 만든 상자와 화소가 같다.
    #[test]
    fn minimap_follows_comment_change_beyond_cols() {
        let (_, cols, _) = mm_pixels("x", true, 0);
        let mut bad = 0usize;
        for (name, fill) in [("short", 20usize), ("long", LONG_LINE)] {
            let line = format!("{} {}/* open", "x".repeat(cols + 20), "y ".repeat(fill / 2));
            let text = format!("select 1\n{line}\nselect a from t\nupdate t set b = 2\nx y z\n");
            let mut t = TextBox::new("").with_multiline();
            let mut inv = Invalidations::default();
            t.set_bounds(Rect::new(0, 0, 400, 300), &mut inv);
            t.set_minimap(true);
            t.set_highlighter(Some(Rc::new(crate::highlight::SyntaxSpec::sql())));
            t.set_text(&text);
            t.set_focused(true);
            t.ml_user_scrolled = true;
            let theme = crate::theme::Theme::dark();
            t.paint(&mut ProbeCtx, &theme);
            let before = t.minimap_cache.borrow().as_ref().unwrap().img.rgba.clone();
            let builds0 = t.minimap_builds();
            // "/*" 사이에 공백 하나 = 주석이 열리지 않는다 → 뒤 세 줄이 주석색에서 보통 색으로.
            let at = text.find("/*").unwrap() + 1;
            t.edit.set_caret(at, false);
            t.on_event(&InputEvent::Char { c: ' ', now_ms: 0 }, &mut inv);
            t.ml_user_scrolled = true;
            t.vscroll.set(0);
            t.mhscroll.set(0);
            t.paint(&mut ProbeCtx, &theme);
            let after = t.minimap_cache.borrow().as_ref().unwrap().img.rgba.clone();
            let builds1 = t.minimap_builds();
            let (fresh, _, _) = mm_pixels(&t.text(), true, 0);
            let px =
                |a: &[u8], b: &[u8]| a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x != y).count();
            eprintln!(
                "T588e name={name} cols={cols} line_len={} comment_col={} builds {builds0}->{builds1} px(before,after)={} px(after,fresh)={} px(before,fresh)={} len after={} fresh={}",
                line.len(),
                line.find("/*").unwrap(),
                px(&before, &after),
                px(&after, &fresh),
                px(&before, &fresh),
                after.len(),
                fresh.len(),
            );
            if after != fresh {
                bad += 1;
            }
        }
        assert_eq!(bad, 0, "편집 뒤 미니맵이 새로 그린 것과 다르다(위 줄들)");
    }
}

#[cfg(test)]
mod scroll_sim_tests {
    use super::*;
    use crate::controls::ProbeCtx;

    /// 트랙패드 느린 스크롤(사건당 ±3 = 1px) 양방향 시뮬레이션 — 매 사건 뒤 paint(실제와 같은 순서)에서
    /// 표시 오프셋(줄×높이 + 잔여)이 정확히 1px씩 단조롭게 움직여야 한다(nexa-sql 사용자 09-16 "위로는 흔들리거나 안 움직임").
    #[test]
    fn slow_wheel_is_monotonic_both_directions_with_paint_between() {
        let mut t = TextBox::new("").with_multiline();
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 400, 300), &mut inv);
        let text: String = (1..=200).map(|i| format!("line {i}\n")).collect();
        t.set_text(&text);
        t.base.focused = true;
        t.edit.set_caret(0, false);
        let theme = crate::theme::Theme::dark();
        let mut probe = ProbeCtx;
        t.paint(&mut probe, &theme);
        let lh = t.line_h();
        let pos = |t: &TextBox| t.vscroll.get() as i32 * lh + t.ml_wheel_rem.get();
        assert_eq!(pos(&t), 0);
        // macOS winit은 휠마다 CursorMoved를 먼저 보낸다 — 이것이 잔여를 되돌리면 안 된다(09-16 실기 흔들림).
        let mv = InputEvent::MouseMove { x: 50, y: 50 };
        // 아래로(본문이 위로 = delta 음수) 1px씩 100번.
        for i in 1..=100 {
            t.on_event(&mv, &mut inv);
            t.on_event(&InputEvent::Wheel { delta: -3 }, &mut inv);
            t.paint(&mut probe, &theme);
            assert_eq!(pos(&t), i, "아래로 {i}번째");
        }
        // 위로 1px씩 60번 — 되돌아온다.
        for i in 1..=60 {
            t.on_event(&mv, &mut inv);
            t.on_event(&InputEvent::Wheel { delta: 3 }, &mut inv);
            t.paint(&mut probe, &theme);
            assert_eq!(pos(&t), 100 - i, "위로 {i}번째");
        }
        // 다시 아래로 — 방향 전환 뒤에도 1px.
        for i in 1..=5 {
            t.on_event(&mv, &mut inv);
            t.on_event(&InputEvent::Wheel { delta: -3 }, &mut inv);
            t.paint(&mut probe, &theme);
            assert_eq!(pos(&t), 40 + i, "재전환 {i}번째");
        }
        // 휠 delta 0(제스처 끝 사건)도 위치를 흔들지 않는다.
        t.on_event(&InputEvent::Wheel { delta: 0 }, &mut inv);
        t.paint(&mut probe, &theme);
        assert_eq!(pos(&t), 45);
    }
}

#[cfg(test)]
mod click_policy_tests {
    use super::*;

    fn down(x: i32) -> InputEvent {
        InputEvent::MouseDown {
            x,
            y: 10,
            shift: false,
            primary: false,
        }
    }

    /// 더블클릭 = 단어(`_` 포함/제외 설정) · 트리플 = 정책(줄/전체/없음) — 단일행 상자.
    #[test]
    fn double_click_word_underscore_policy_and_triple() {
        let mut inv = Invalidations::default();
        let mut tb = TextBox::new("");
        tb.set_scale(1.0);
        tb.set_bounds(Rect::new(0, 0, 400, 20), &mut inv);
        tb.set_focused(true);
        tb.set_text("MP_VRSN_ID x");
        // 페인트 없이 캐럿 x 표가 없으므로 caret_at_x = 0 → 첫 글자에서 단어 판정.
        set_click_policy(ClickAction::Word, ClickAction::All, true);
        tb.on_event(&down(1), &mut inv);
        tb.on_event(&down(1), &mut inv);
        assert_eq!(tb.copy_selection().as_deref(), Some("MP_VRSN_ID"), "_ 포함");
        tb.edit.set_caret(0, false);
        tb.last_click = (0, 0);
        tb.last_click_at = None;
        set_click_policy(ClickAction::Word, ClickAction::All, false);
        tb.on_event(&down(1), &mut inv);
        tb.on_event(&down(1), &mut inv);
        assert_eq!(
            tb.copy_selection().as_deref(),
            Some("MP"),
            "_ 제외 = 구분자"
        );
        tb.on_event(&down(1), &mut inv);
        assert_eq!(
            tb.copy_selection().as_deref(),
            Some("MP_VRSN_ID x"),
            "트리플 = 전체"
        );
        // 더블 = 없음이면 캐럿만.
        tb.edit.set_caret(0, false);
        tb.last_click = (0, 0);
        tb.last_click_at = None;
        set_click_policy(ClickAction::None, ClickAction::Line, true);
        tb.on_event(&down(1), &mut inv);
        tb.on_event(&down(1), &mut inv);
        assert_eq!(tb.copy_selection(), None);
        set_click_policy(ClickAction::Word, ClickAction::Line, true);
    }

    /// ★ Sublime 규칙(사용자 11-10): 같은 부류 묶음 — 공백 묶음 · 기호 묶음 · 줄 끝 뒤 = 꼬리 공백/마지막 단어 · 빈 줄 = 없음 ·
    ///   줄 바꿈은 넘지 않는다.
    #[test]
    fn double_click_sublime_classes() {
        let mut inv = Invalidations::default();
        let mut tb = TextBox::new("").with_multiline();
        tb.set_bounds(Rect::new(0, 0, 400, 80), &mut inv);
        tb.set_focused(true); // copy_selection은 포커스가 있을 때만
        set_click_policy(ClickAction::Word, ClickAction::Line, true);
        let pick = |tb: &mut TextBox, text: &str, idx: usize| -> Option<String> {
            tb.set_text(text);
            tb.select_word_at(idx);
            tb.copy_selection()
        };
        assert_eq!(
            pick(&mut tb, "abcd abcd ", 10).as_deref(),
            Some(" "),
            "EOF 뒤 = 꼬리 공백"
        );
        assert_eq!(
            pick(&mut tb, "abcd  \nxyz", 6).as_deref(),
            Some("  "),
            "줄 끝 뒤 = 꼬리 공백 묶음"
        );
        assert_eq!(
            pick(&mut tb, "abcd\nxyz", 4).as_deref(),
            Some("abcd"),
            "꼬리 공백 없음 = 마지막 단어"
        );
        assert_eq!(
            pick(&mut tb, "a ... b", 3).as_deref(),
            Some("..."),
            "기호 묶음"
        );
        assert_eq!(
            pick(&mut tb, "a   b", 2).as_deref(),
            Some("   "),
            "가운데 공백 묶음"
        );
        assert_eq!(pick(&mut tb, "ab\n\ncd", 3), None, "빈 줄 = 없음");
        assert_eq!(
            pick(&mut tb, "ab  \n  cd", 3).as_deref(),
            Some("  "),
            "공백 묶음은 줄 바꿈을 안 넘는다"
        );
        assert_eq!(
            pick(&mut tb, "x A_B y", 2).as_deref(),
            Some("A_B"),
            "단어(_ 포함) 종전과 같다"
        );
    }

    /// ★ 더블/트리플 클릭 뒤 드래그 = 단어/줄 단위 확장(Sublime/VS Code · 사용자 11-10): 앞으로 끌면 처음 단어 시작이 앵커 ·
    ///   뒤로 끌면 처음 단어 끝이 앵커 · 줄 모드는 줄 전체 · 놓으면 단위가 풀린다.
    #[test]
    fn double_click_drag_extends_by_word_and_line() {
        let mut inv = Invalidations::default();
        let mut tb = TextBox::new("").with_multiline();
        tb.set_bounds(Rect::new(0, 0, 400, 80), &mut inv);
        tb.set_focused(true);
        tb.set_text("foo bar baz\nqux quux");
        // 더블클릭 "bar"(4..7) → 앞으로 끌어 "baz" 안(9)으로.
        tb.apply_click_action(ClickAction::Word, 5, false);
        assert!(tb.is_dragging() && tb.drag_unit.is_some());
        tb.edit.set_caret(9, true);
        tb.apply_drag_unit();
        assert_eq!(
            tb.copy_selection().as_deref(),
            Some("bar baz"),
            "앞으로 = 단어 끝까지"
        );
        assert_eq!(tb.edit.selection(), Some((4, 11)));
        // 뒤로 끌어 "foo" 안(1)으로 → 앵커 = "bar" 끝(7) · 캐럿 = "foo" 시작(0).
        tb.edit.set_caret(1, true);
        tb.apply_drag_unit();
        assert_eq!(
            tb.copy_selection().as_deref(),
            Some("foo bar"),
            "뒤로 = 단어 시작까지"
        );
        assert_eq!(tb.edit.caret(), 0);
        // 놓으면 단위가 풀린다.
        tb.on_event(&InputEvent::MouseUp { x: 1, y: 1 }, &mut inv);
        assert!(!tb.is_dragging() && tb.drag_unit.is_none());
        // 트리플클릭(줄) → 아래 줄로 끌면 두 줄 전체.
        tb.apply_click_action(ClickAction::Line, 0, false);
        assert!(tb.drag_unit.is_some_and(|(u, ..)| u == DragUnit::Line));
        tb.edit.set_caret(14, true);
        tb.apply_drag_unit();
        assert_eq!(tb.edit.selection().map(|(a, _)| a), Some(0));
        assert!(tb
            .copy_selection()
            .as_deref()
            .is_some_and(|s| s.starts_with("foo bar baz") && s.ends_with("qux quux")));
    }
}

#[cfg(test)]
mod edit_menu_click_tests {
    use super::*;

    /// 우클릭 메뉴 항목 클릭 = 기능만(복사 요청) · 캐럿·선택은 그대로 · 메뉴는 닫힘(확정은 **MouseUp** · 92차) · Up 뒤에도 무해(nexa-sql 09-26).
    #[test]
    fn menu_item_click_does_not_move_caret() {
        let mut inv = Invalidations::default();
        let mut tb = TextBox::new("").with_multiline();
        tb.set_text("hello world\nsecond line");
        tb.set_read_only(true);
        tb.set_scale(1.0);
        tb.set_bounds(Rect::new(0, 0, 400, 300), &mut inv);
        tb.set_focused(true);
        tb.on_event(&InputEvent::SelectAll, &mut inv);
        let caret0 = tb.caret();
        let sel0 = tb.copy_selection();
        assert!(sel0.is_some());
        tb.on_event(&InputEvent::RightDown { x: 50, y: 50 }, &mut inv);
        assert!(tb.popup_open());
        let r = tb.ctx_menu.row_rect_of(0).expect("copy row");
        let (x, y) = (r.x + 8, r.y + r.h / 2);
        tb.on_event(
            &InputEvent::MouseDown {
                x,
                y,
                shift: false,
                primary: false,
            },
            &mut inv,
        );
        assert!(tb.popup_open(), "Down = 누름만(확정은 Up · 92차)");
        assert_eq!(tb.caret(), caret0, "캐럿 그대로");
        tb.on_event(&InputEvent::MouseUp { x, y }, &mut inv);
        assert!(!tb.popup_open(), "항목 선택(Up) = 닫힘");
        assert_eq!(tb.take_edit_ctx(), Some(EditCtxAction::Copy));
        assert_eq!(tb.caret(), caret0, "캐럿 그대로");
        assert_eq!(tb.copy_selection(), sel0, "선택 그대로");
        tb.on_event(&InputEvent::MouseUp { x, y }, &mut inv);
        assert_eq!(tb.caret(), caret0);
        assert_eq!(tb.copy_selection(), sel0);
    }
}

#[cfg(test)]
mod read_only_compose_tests {
    use super::*;

    /// 읽기 전용 상자는 자모를 조합하지 않는다(nexa-sql 09-26 객체 상세 창 "ㅇ" preedit).
    #[test]
    fn read_only_box_ignores_jamo_and_preedit() {
        set_hangul_app_compose(true);
        let mut tb = TextBox::new("").with_multiline();
        tb.set_text("== A ==");
        tb.set_read_only(true);
        tb.set_focused(true);
        let mut inv = Invalidations::default();
        tb.on_event(
            &InputEvent::Char {
                c: 'ㅇ', now_ms: 0
            },
            &mut inv,
        );
        assert_eq!(tb.display_text(), "== A ==");
        tb.set_preedit("ㅇ", &mut inv);
        assert_eq!(tb.display_text(), "== A ==");
        set_hangul_app_compose(false);
    }
}

#[cfg(test)]
mod hangul_compose_tests {
    use super::*;
    fn ch(c: char) -> InputEvent {
        InputEvent::Char { c, now_ms: 0 }
    }
    fn tb() -> (TextBox, Invalidations) {
        let mut t = TextBox::new("x");
        let mut inv = Invalidations::default();
        t.set_bounds(Rect::new(0, 0, 300, 30), &mut inv);
        t.set_focused(true);
        (t, inv)
    }
    fn feed(t: &mut TextBox, inv: &mut Invalidations, s: &str) {
        for c in s.chars() {
            t.on_event(&ch(c), inv);
        }
    }

    /// nexa-sql T-139 재현 입력: `가나다1234` · `가나다!@#$` — 자모가 풀리지 않고 · 한글 뒤 첫 ASCII가 남는다.
    #[test]
    fn jamo_compose_then_ascii_keeps_every_char() {
        set_hangul_app_compose(true);
        let (mut t, mut inv) = tb();
        feed(&mut t, &mut inv, "ㄱㅏㄴㅏㄷㅏ1234");
        assert_eq!(t.text(), "가나다1234");
        feed(&mut t, &mut inv, " ㄱㅏㄴㅏㄷㅏ!@#$");
        assert_eq!(t.text(), "가나다1234 가나다!@#$");
        set_hangul_app_compose(false);
    }

    /// 명령 앞 확정(nexa-sql 09-27 IME 전수 조사): 호스트가 키맵 명령(⌘S·⌘R)을 실행하기 전에 `commit_composition`을 부르면
    /// 조합 중 음절이 본문에 들어간다(종전 = preedit에만 있어 저장·실행에서 빠짐). 조합 중이 아니면 false · 비용 0.
    #[test]
    fn commit_composition_before_host_command() {
        set_hangul_app_compose(true);
        let (mut t, mut inv) = tb();
        feed(&mut t, &mut inv, "ㄱㅏㄴ");
        assert_eq!(t.text(), "", "조합 중 = 본문에 아직 없다");
        assert!(
            t.commit_composition(&mut inv),
            "조합 중이었으니 확정한 것이 있다"
        );
        assert_eq!(t.text(), "간");
        assert_eq!(t.display_text(), "간", "preedit 없음");
        assert!(!t.commit_composition(&mut inv), "두 번째는 할 일이 없다");
        feed(&mut t, &mut inv, "ㅏ");
        assert_eq!(t.text(), "간", "새 조합 시작(ㅏ) — 아직 본문 아님");
        assert!(t.commit_composition(&mut inv));
        assert_eq!(t.text(), "간ㅏ");
        set_hangul_app_compose(false);
    }

    /// nexa-sql 11-15: 값 확정 자리는 `display_text`로 조합 중 음절까지 읽고, 상자를 비우면(`set_text`) 조합기도 비워져
    /// 다음 자모에서 옛 음절이 되살아나지 않는다.
    #[test]
    fn set_text_drops_the_syllable_being_composed() {
        set_hangul_app_compose(true);
        let (mut t, mut inv) = tb();
        feed(&mut t, &mut inv, "ㄱㅏㄴㅏ");
        assert_eq!(
            (t.text().as_ref(), t.display_text().as_str()),
            ("가", "가나")
        );
        t.set_text("");
        assert_eq!(t.display_text(), "", "조합 중이던 '나'도 사라진다");
        feed(&mut t, &mut inv, "ㄷㅏ");
        assert_eq!(t.display_text(), "다", "옛 음절이 되살아나지 않는다");
        set_hangul_app_compose(false);
    }

    /// 시스템 IME 조합 글 확정(nexa-sql 11-15): preedit을 본문에 넣고 비운 뒤 그 글을 돌려준다 · 조합 글이 없으면 None.
    #[test]
    fn commit_preedit_moves_system_ime_text_into_the_body() {
        let (mut t, mut inv) = tb();
        feed(&mut t, &mut inv, "ab");
        assert_eq!(t.commit_preedit(&mut inv), None, "조합 글 없음");
        t.set_preedit("인", &mut inv);
        assert_eq!(
            (t.text().as_ref(), t.display_text().as_str()),
            ("ab", "ab인")
        );
        assert_eq!(t.commit_preedit(&mut inv).as_deref(), Some("인"));
        assert_eq!(
            (t.text().as_ref(), t.display_text().as_str()),
            ("ab인", "ab인")
        );
        assert_eq!(t.commit_preedit(&mut inv), None, "두 번째는 할 일이 없다");
        // OS의 뒤늦은 확정(호스트 = `set_preedit("")` + 글자) = 한 번 버린다 · 그다음 같은 글자는 들어간다.
        let before = t.text();
        t.set_preedit("", &mut inv);
        t.on_event(
            &InputEvent::Char {
                c: '인', now_ms: 0
            },
            &mut inv,
        );
        assert_eq!(t.text(), before, "뒤늦은 확정은 두 번 들어가지 않는다");
        t.set_preedit("", &mut inv);
        t.on_event(
            &InputEvent::Char {
                c: '인', now_ms: 0
            },
            &mut inv,
        );
        assert_eq!(t.text(), format!("{before}인"), "한 번만 버린다");
        // 조합 중에 글을 갈아 끼우면 조합 글도, 뒤늦은 확정도 버린다.
        t.set_preedit("가", &mut inv);
        t.set_text("");
        assert_eq!(t.display_text(), "");
        t.set_preedit("", &mut inv);
        t.on_event(
            &InputEvent::Char {
                c: '가', now_ms: 0
            },
            &mut inv,
        );
        assert_eq!(t.text(), "", "비운 상자에 옛 조합 글이 되살아나지 않는다");
        // IME가 조합을 이으면(새 조합 글) 버리지 않는다.
        t.set_preedit("나", &mut inv);
        t.set_text("");
        t.set_preedit("낙", &mut inv);
        t.set_preedit("", &mut inv);
        t.on_event(
            &InputEvent::Char {
                c: '낙', now_ms: 0
            },
            &mut inv,
        );
        assert_eq!(t.text(), "낙");
    }

    /// 조합 중 = preedit 표시(본문엔 아직 없음) · Backspace = 자모 단위 · 포커스 이탈 = 확정 · 도깨비불(받침 → 다음 초성).
    #[test]
    fn preedit_backspace_blur_and_dokkaebi() {
        set_hangul_app_compose(true);
        let (mut t, mut inv) = tb();
        feed(&mut t, &mut inv, "ㄱㅏㄴ");
        assert_eq!(t.text(), "", "조합 중 글자는 본문에 없다");
        assert_eq!(t.display_text(), "간");
        t.on_event(&ch('\u{8}'), &mut inv);
        assert_eq!(t.display_text(), "가", "자모 단위 Backspace");
        feed(&mut t, &mut inv, "ㄴㅏ"); // 간 + ㅏ → 가 + 나(도깨비불)
        assert_eq!(t.text(), "가");
        assert_eq!(t.display_text(), "가나");
        t.set_focused(false);
        assert_eq!(t.text(), "가나", "포커스 이탈 = 확정");
        assert_eq!(t.display_text(), "가나");
        // 이동 키도 먼저 확정한다.
        t.set_focused(true);
        feed(&mut t, &mut inv, "ㄷㅏ");
        t.on_event(
            &InputEvent::Key {
                key: Key::Home,
                shift: false,
                primary: false,
            },
            &mut inv,
        );
        assert_eq!(t.text(), "가나다");
        set_hangul_app_compose(false);
    }

    /// 스위치가 꺼져 있으면(Windows/Linux · 시스템 IME) 자모는 그대로 들어간다 — 종전 동작 불변.
    #[test]
    fn switch_off_is_untouched() {
        set_hangul_app_compose(false);
        let (mut t, mut inv) = tb();
        feed(&mut t, &mut inv, "ㄱㅏ1");
        assert_eq!(t.text(), "ㄱㅏ1");
    }
    /// 가린 입력란 = 복사·잘라내기 없음 · `take_secret_text`는 내용을 주고 상자를 비운다(되돌리기로도 돌아오지 않는다).
    #[test]
    fn masked_box_never_copies_and_wipes_on_take() {
        let mut inv = Invalidations::default();
        let mut tb = TextBox::new("");
        tb.set_masked(true);
        tb.set_focused(true);
        for c in "tiger".chars() {
            tb.on_event(&InputEvent::Char { c, now_ms: 0 }, &mut inv);
        }
        tb.on_event(&InputEvent::SelectAll, &mut inv);
        assert_eq!(tb.copy_selection(), None);
        assert_eq!(tb.cut_selection(&mut inv), None);
        assert_eq!(tb.text(), "tiger", "잘라내기가 본문을 지우지도 않는다");
        assert_eq!(tb.take_secret_text(), "tiger");
        assert_eq!(tb.text(), "");
        tb.on_event(&InputEvent::Undo, &mut inv);
        assert_eq!(tb.text(), "", "되돌리기 기록도 지워졌다");
    }

    /// ★ 보기보다 긴 줄의 **끝**에서 조합해도 캐럿과 조합 글이 보기 안에 그려진다(nexa-sql 실기 12-28 A③) — 줄 길이(짧은 줄 ·
    ///   긴 줄 경계 앞뒤 · 띠의 배수) × 줄 끝 글자 × 구간 그리기 × 글 종류. 종전엔 가로 스크롤 상한이 조합 글 폭을 빼고 잡혀
    ///   조합 글이 보기 오른쪽 끝 바로 밖에서 시작했다(확정할 때까지 안 보임 · 줄 길이와 무관).
    ///   `DIAG_LENS=2000000` 으로 길이를 바꿔 돌릴 수 있다(`-- --nocapture` 로 표).
    #[test]
    fn line_end_preedit_is_drawn_inside_the_view() {
        let theme = Theme::dark();
        let lens: Vec<usize> = std::env::var("DIAG_LENS")
            .ok()
            .map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect())
            .unwrap_or_else(|| vec![300, LONG_LINE - 1, LONG_LINE + 1, LONG_LINE * 3]);
        println!("len\tkind\tend\twindow\tcaret0\tcaret1\tglyph\ths\tcaret_px\tview_r\tcontent_w\tmax_hs\tglyph_x");
        for &n in &lens {
            for (kind, unit) in [("ascii", "sel(a, [b]) from t; "), ("ko", "값(가나) abc; ")] {
                for end in [' ', 'z'] {
                    for window in [true, false] {
                        let mut line: String = unit.chars().cycle().take(n - 1).collect();
                        line.push(end);
                        let text = format!("{line}\ns1 (a)\ns2 [b]\ns3\ns4");
                        let mut t = TextBox::new("").with_multiline();
                        t.long_window = window;
                        let mut inv = Invalidations::default();
                        t.set_bounds(Rect::new(0, 0, 950, 200), &mut inv);
                        t.set_focused(true);
                        t.set_text(&text);
                        t.edit.set_caret(n, false);
                        t.ml_user_scrolled = false;
                        let paint = |t: &TextBox| {
                            let mut rc = crate::controls::RecordCtx {
                                line_h: 16,
                                ..crate::controls::RecordCtx::default()
                            };
                            t.paint(&mut rc, &theme);
                            rc
                        };
                        // 캐럿 = 첫 행 높이에 걸친 폭 3 이하 채움 가운데 보기(0..950) 안에 든 것.
                        let caret_seen = |rc: &crate::controls::RecordCtx| {
                            rc.fills
                                .iter()
                                .filter(|(r, _)| r.w > 0 && r.w <= 3 && r.h >= 10 && r.y < 30)
                                .map(|(r, _)| r.x)
                                .filter(|x| *x >= 0 && *x < 950)
                                .max()
                        };
                        let rc0 = paint(&t);
                        let c0 = caret_seen(&rc0);
                        t.set_preedit("한", &mut inv);
                        let rc1 = paint(&t);
                        let c1 = caret_seen(&rc1);
                        // 조합 글 '한'(본문에는 없는 글자) — 클립 안에 온전히 든 x.
                        let mut gx_all: Vec<i32> = Vec::new();
                        let mut gx_in: Option<i32> = None;
                        let mut view_r = 0;
                        for (x, _y, clip, s) in &rc1.texts {
                            for (i, ch) in s.chars().enumerate() {
                                if ch == '한' {
                                    let w: i32 = s
                                        .chars()
                                        .take(i)
                                        .map(|_| 7) // RecordCtx 는 글자당 7(글 종류 무관)
                                        .sum();
                                    let gx = x + w;
                                    gx_all.push(gx);
                                    view_r = clip.x + clip.w;
                                    if gx >= clip.x && gx + 7 <= clip.x + clip.w && clip.h > 0 {
                                        gx_in = Some(gx);
                                    }
                                }
                            }
                        }
                        let (cw, _) = t.ml_content.get();
                        let caret_px = {
                            let lay = t.line_lay.borrow();
                            lay.first().and_then(|r| r.xs.last().copied()).unwrap_or(-1)
                        };
                        println!(
                            "{n}\t{kind}\t{end:?}\t{window}\t{}\t{}\t{}\t{}\t{caret_px}\t{view_r}\t{cw}\t{}\t{gx_all:?}",
                            c0.map_or("-".into(), |x| x.to_string()),
                            c1.map_or("-".into(), |x| x.to_string()),
                            gx_in.map_or("-".into(), |x| x.to_string()),
                            t.mhscroll.get(),
                            t.ml_bars_w.get() - 950,
                        );
                        let at = format!("{n} {kind} {end:?} window={window}");
                        assert!(c0.is_some(), "조합 전 캐럿이 보기 안: {at}");
                        assert!(c1.is_some(), "조합 중 캐럿이 보기 안: {at}");
                        assert!(gx_in.is_some(), "조합 글이 클립 안: {at} {gx_all:?}");
                        // 취소하면 다음 그리기가 상한으로 되돌린다(스크롤바 범위 밖에 남지 않는다).
                        t.set_preedit("", &mut inv);
                        let _ = paint(&t);
                        assert_eq!(
                            t.mhscroll.get(),
                            t.ml_bars_w.get() - 950,
                            "취소 뒤 상한: {at}"
                        );
                    }
                }
            }
        }
    }
}
