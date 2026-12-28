//! **괄호·인용부호 쌍 표**(nexa-sql docs/51 §2·§8 — 사용자 09-17 "레인보우 괄호 · 짝/형제/상위/하위 이동 · 자동 닫기").
//!
//! 한 번 스캔(O(n))해 표를 만들고, 색칠·현재 쌍 강조·이동 명령·자동 닫기가 **같은 표**를 읽는다.
//! 강조기 토큰을 따라 걷는다: 주석은 건너뛰고, 문자열은 **양 끝 인용부호만** 쌍으로 등록(안쪽은 스캔 안 함).
//! 편집기 밖(UI 없음)이라 테스트가 쉽다.

use crate::highlight::{Highlighter, TokenKind};
use std::borrow::Cow;

/// 쌍 종류.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum PairKind {
    Round,
    Square,
    Curly,
    Angle,
    DQuote,
    SQuote,
    BQuote,
}

impl PairKind {
    #[must_use]
    pub fn open_char(self) -> char {
        match self {
            PairKind::Round => '(',
            PairKind::Square => '[',
            PairKind::Curly => '{',
            PairKind::Angle => '<',
            PairKind::DQuote => '"',
            PairKind::SQuote => '\'',
            PairKind::BQuote => '`',
        }
    }
    #[must_use]
    pub fn close_char(self) -> char {
        match self {
            PairKind::Round => ')',
            PairKind::Square => ']',
            PairKind::Curly => '}',
            PairKind::Angle => '>',
            PairKind::DQuote => '"',
            PairKind::SQuote => '\'',
            PairKind::BQuote => '`',
        }
    }
    #[must_use]
    pub fn from_open(c: char) -> Option<PairKind> {
        Some(match c {
            '(' => PairKind::Round,
            '[' => PairKind::Square,
            '{' => PairKind::Curly,
            '<' => PairKind::Angle,
            '"' => PairKind::DQuote,
            '\'' => PairKind::SQuote,
            '`' => PairKind::BQuote,
            _ => return None,
        })
    }
    #[must_use]
    pub fn from_close(c: char) -> Option<PairKind> {
        Some(match c {
            ')' => PairKind::Round,
            ']' => PairKind::Square,
            '}' => PairKind::Curly,
            '>' => PairKind::Angle,
            _ => return None,
        })
    }
    #[must_use]
    pub fn is_quote(self) -> bool {
        matches!(self, PairKind::DQuote | PairKind::SQuote | PairKind::BQuote)
    }
    /// [`PairOpts::kinds`]의 비트.
    #[must_use]
    pub fn bit(self) -> u8 {
        1 << (self as u8)
    }
    /// 일곱 종류 전부(열림 글자 순).
    pub const ALL: [PairKind; 7] = [
        PairKind::Round,
        PairKind::Square,
        PairKind::Curly,
        PairKind::Angle,
        PairKind::DQuote,
        PairKind::SQuote,
        PairKind::BQuote,
    ];
}

/// 쌍 하나(문자 인덱스).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pair {
    pub open: usize,
    pub close: usize,
    pub depth: u16,
    pub kind: PairKind,
    /// 감싸는 쌍(표 인덱스).
    pub parent: Option<u32>,
}

/// 스캔 옵션 — **편집 코어 설정**(nexa-sql `editor.pair_kinds` · `editor.pair_in_strings` · 사용자 09-23 "Rainbow 확장이 아니라
/// 기본 기능 설정으로 · 강조 대상을 지정해서").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PairOpts {
    /// 쌍으로 다룰 종류의 비트 집합([`PairKind::bit`]) — 기본 = `< >` 빼고 전부.
    pub kinds: u8,
    /// 문자열 **안**의 `{ ( [` 와 다른 인용부호도 쌍으로(그 문자열 안에서만 · 기본 켬). 끄면 문자열 안에서는
    /// 그 문자열의 인용부호 쌍만 보이고 안쪽은 보지 않는다.
    pub in_strings: bool,
}

impl Default for PairOpts {
    fn default() -> Self {
        PairOpts {
            kinds: PairOpts::ALL & !PairKind::Angle.bit(),
            in_strings: true,
        }
    }
}

impl PairOpts {
    /// 일곱 종류 전부.
    pub const ALL: u8 = 0x7F;

    /// 이 종류를 쌍으로 다루는가.
    #[must_use]
    pub fn has(self, k: PairKind) -> bool {
        self.kinds & k.bit() != 0
    }

    /// 인용부호 종류가 하나라도 켜져 있는가.
    #[must_use]
    pub fn any_quote(self) -> bool {
        PairKind::ALL.iter().any(|k| k.is_quote() && self.has(*k))
    }

    /// 설정 문자열(`() [] {} <> "" '' ``` · 공백/콤마 구분 · 토큰의 첫 글자 = 열림 글자) → 비트 집합. 모르는 토큰은 무시.
    #[must_use]
    pub fn kinds_from_spec(spec: &str) -> u8 {
        spec.split(|c: char| c.is_whitespace() || c == ',')
            .filter_map(|t| t.chars().next())
            .filter_map(PairKind::from_open)
            .fold(0, |acc, k| acc | k.bit())
    }
}

/// 체크포인트 간격(줄) — 증분 재스캔은 바뀐 첫 줄 **앞**의 가장 가까운 체크포인트에서 시작한다(T-145 · 10-26).
const CK_EVERY: usize = 64;
/// ★ **줄 안 체크포인트** 간격(글자 · nexa-sql T-555 사): 이보다 긴 줄(바이트) 안에서는 직전 체크포인트(또는 줄 시작)에서 이만큼
/// 지난 뒤의 첫 자격 자리에 체크포인트를 하나 더 놓는다 — 줄바꿈 없는 긴 한 줄을 편집할 때 줄 전체가 아니라 편집 자리 앞
/// 체크포인트부터 수렴 지점까지만 다시 읽게([`PairTable::rebuild_chars`]). 자격 = 주석 · 문자열 구간 밖 + 바로 앞 글자가 공백 · 탭 +
/// 그 앞 글자가 백슬래시 아님 + 강조기가 조각 스캔을 지원([`Highlighter::fragment_scan`]) + 줄 전체가 구분자 줄이 아님.
/// 이보다 짧은 줄만 있는 본문의 체크포인트는 종전과 같다(64줄마다 줄 시작).
const CK_CHARS: usize = 16_384;

#[cfg(test)]
thread_local! {
    /// 시험: 글자 단위 수렴([`PairTable::rebuild_chars`])이 줄 안에서 멈춘 횟수.
    pub(crate) static CHAR_SPLICES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `col`번째 글자의 바이트 자리(줄 끝 = 글자 수와 같으면 바이트 길이 · 넘으면 `None`).
fn byte_at(s: &str, col: usize) -> Option<usize> {
    if s.is_ascii() {
        return (col <= s.len()).then_some(col);
    }
    match s.char_indices().nth(col) {
        Some((b, _)) => Some(b),
        None => (s.chars().count() == col).then_some(s.len()),
    }
}

/// 닫힌 쌍 한 건(스캔 순서 · open, close, kind, parent_open).
type Done = (usize, usize, PairKind, Option<usize>);

/// ★ T-91 수렴 재스캔의 입력 — 편집이 닿은 줄 구간(새 줄 번호 · `[lo, hi)`)과 `hi`번째 줄의 시작 글자 인덱스(끝이면 본문 길이).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub lo: usize,
    pub hi: usize,
    pub end_char: usize,
}

/// 옛 표 → 새 본문으로 결과를 밀 때의 차이(줄 수 · 글자 수)와 새 본문의 길이·줄 수.
#[derive(Clone, Copy, Debug)]
struct Shift {
    line_delta: isize,
    char_delta: isize,
    len: usize,
    lines: usize,
    /// 글자 단위 수렴(같은 줄 안): 이 옛 줄 번호의 줄 안 체크포인트는 줄 안 자리(`col`)도 `char_delta`만큼 민다.
    col_line: Option<usize>,
}

/// 스캐너 상태 스냅숏 — `line`번째 줄의 `col`번째 글자를 읽기 **직전**의 상태(`col` = 0 = 줄 시작 · 0보다 크면 줄 안
/// 체크포인트 = 그 자리의 강조 상태는 늘 0).
#[derive(Clone, Debug)]
struct Checkpoint {
    line: usize,
    col: usize,
    base: usize,
    state: u32,
    stack: Vec<(usize, PairKind)>,
    floors: Vec<usize>,
    done_len: usize,
    unmatched_len: usize,
}

/// 쌍 표 — `pairs`는 열림 위치 오름차순.
#[derive(Clone, Debug, Default)]
pub struct PairTable {
    pub pairs: Vec<Pair>,
    /// 닫힘 위치 순 인덱스.
    close_order: Vec<u32>,
    /// 짝 없는 괄호(위치 · 종류).
    pub unmatched: Vec<(usize, PairKind)>,
    /// 모든 괄호 글자 (위치, 깊이, 짝 없음) 정렬 — 페인트의 색 조회.
    marks: Vec<(usize, u16, bool)>,
    /// ★ 증분 재스캔 재료(T-145): 스캔 순서 그대로의 닫힌 쌍·짝 없음과 줄 체크포인트. 같은 강조기·옵션의 다음 본문에서
    ///   바뀐 첫 줄 앞 체크포인트부터 다시 읽는다([`PairTable::rebuild`]).
    done_raw: Vec<Done>,
    unmatched_raw: Vec<(usize, PairKind)>,
    checkpoints: Vec<Checkpoint>,
    /// 표를 만든 조건(강조기 이름 · 옵션) — 다르면 `rebuild`는 전체 스캔으로.
    sig: (Option<String>, PairOpts),
    /// ★ T-91(11-03) 수렴 재스캔 재료: 끝까지 안 닫힌 코드 층 열림(스캔 순서 · `finish`가 짝 없음에 더하는 것) ·
    ///   표를 만든 본문의 글자 수와 줄 수(편집 뒤 위치·줄 번호를 미는 데 씀 · [`PairTable::rebuild_lines`]).
    tail_unmatched: Vec<(usize, PairKind)>,
    len: usize,
    lines: usize,
}

/// 한 줄씩 걷는 스캐너 — [`PairTable::build`](전체)와 [`PairTable::rebuild`](체크포인트 재개)가 같은 코드를 쓴다.
struct Scanner<'a> {
    hl: Option<&'a dyn Highlighter>,
    opts: PairOpts,
    doubled: bool,
    span_lines: bool,
    // (열림, 종류)
    stack: Vec<(usize, PairKind)>,
    floors: Vec<usize>, // 열린 인용부호의 스택 인덱스(안쪽이 뒤)
    done: Vec<Done>,
    unmatched: Vec<(usize, PairKind)>,
    state: u32,
    spans: Vec<(usize, TokenKind)>,
    chars: Vec<char>,
    base: usize,
    line: usize,
    checkpoints: Vec<Checkpoint>,
    /// 강조기가 조각 스캔을 지원하는가(강조기 없음 = 평문 = 지원).
    frag_ok: bool,
    /// 지금 줄 안에서 읽은 글자 수(`base` = 줄 시작 + `col`).
    col: usize,
    /// 줄 안 체크포인트 간격의 기준 자리 — 직전 체크포인트와 줄 시작 가운데 나중 것(글자 인덱스).
    ck_from: usize,
    /// 조각 경계의 왼쪽 문맥: (바로 앞 글자가 주석 · 문자열 밖의 공백 · 탭인가, 그 앞 글자가 백슬래시인가).
    edge: (bool, bool),
}

/// 조각 하나를 버리고 되돌릴 때의 스캐너 상태([`Scanner::scan_frag`]가 "깨끗하지 않은 끝"을 돌려준 경우).
struct Snap {
    stack: Vec<(usize, PairKind)>,
    floors: Vec<usize>,
    done_len: usize,
    unmatched_len: usize,
    state: u32,
    ck_len: usize,
    base: usize,
    col: usize,
    ck_from: usize,
    edge: (bool, bool),
}

impl<'a> Scanner<'a> {
    fn new(hl: Option<&'a dyn Highlighter>, opts: PairOpts) -> Self {
        Scanner {
            hl,
            opts,
            // ★ 구문이 "같은 인용부호 두 번 = 이스케이프"(SQL `'O''Neil'`)이면 열린 문자열 안의 `''`는 시작/끝이 아니다(사용자 09-23).
            doubled: hl.is_some_and(Highlighter::doubled_quote_escapes),
            span_lines: hl.is_some_and(Highlighter::strings_span_lines),
            stack: Vec::new(),
            floors: Vec::new(),
            done: Vec::new(),
            unmatched: Vec::new(),
            state: 0,
            spans: Vec::new(),
            chars: Vec::new(),
            base: 0,
            line: 0,
            checkpoints: Vec::new(),
            frag_ok: hl.is_none_or(Highlighter::fragment_scan),
            col: 0,
            ck_from: 0,
            edge: (false, false),
        }
    }

    fn snap(&self) -> Snap {
        Snap {
            stack: self.stack.clone(),
            floors: self.floors.clone(),
            done_len: self.done.len(),
            unmatched_len: self.unmatched.len(),
            state: self.state,
            ck_len: self.checkpoints.len(),
            base: self.base,
            col: self.col,
            ck_from: self.ck_from,
            edge: self.edge,
        }
    }

    fn restore(&mut self, s: Snap) {
        self.stack = s.stack;
        self.floors = s.floors;
        self.done.truncate(s.done_len);
        self.unmatched.truncate(s.unmatched_len);
        self.state = s.state;
        self.checkpoints.truncate(s.ck_len);
        self.base = s.base;
        self.col = s.col;
        self.ck_from = s.ck_from;
        self.edge = s.edge;
    }

    /// 체크포인트에서 재개 — 그 앞 결과(`done`·`unmatched`·체크포인트)는 종전 표에서 잘라 온다.
    fn resume(
        hl: Option<&'a dyn Highlighter>,
        opts: PairOpts,
        prev: &PairTable,
        ck_idx: usize,
    ) -> Self {
        let ck = &prev.checkpoints[ck_idx];
        let mut sc = Scanner::new(hl, opts);
        sc.stack = ck.stack.clone();
        sc.floors = ck.floors.clone();
        sc.done = prev.done_raw[..ck.done_len].to_vec();
        sc.unmatched = prev.unmatched_raw[..ck.unmatched_len].to_vec();
        sc.state = ck.state;
        sc.base = ck.base;
        sc.line = ck.line;
        sc.col = ck.col;
        sc.ck_from = ck.base;
        sc.checkpoints = prev.checkpoints[..ck_idx].to_vec();
        if ck.col > 0 {
            // 줄 안 체크포인트에서 재개 — 줄 시작 체크포인트는 `scan_line`이 다시 찍지만 이것은 여기서 넣는다.
            //   그 자리의 왼쪽 = 공백 · 탭이고 그 앞은 백슬래시가 아니다(자격).
            sc.checkpoints.push(ck.clone());
            sc.edge = (true, false);
        }
        sc
    }

    fn checkpoint(&mut self) {
        self.ck_from = self.base;
        self.checkpoints.push(Checkpoint {
            line: self.line,
            col: self.col,
            base: self.base,
            state: self.state,
            stack: self.stack.clone(),
            floors: self.floors.clone(),
            done_len: self.done.len(),
            unmatched_len: self.unmatched.len(),
        });
    }

    /// 줄 하나(개행 제외)를 읽는다.
    fn scan_line(&mut self, line: &str) {
        if self.line % CK_EVERY == 0 {
            self.checkpoint();
        }
        let allow = self.allow_inline(line);
        self.scan_frag(line, true, true, allow);
    }

    /// 이 줄에 줄 안 체크포인트를 놓아도 되는가 — 긴 줄 + 조각 스캔 지원 + 줄 전체가 구분자 줄이 아님.
    fn allow_inline(&self, line: &str) -> bool {
        self.frag_ok && line.len() > CK_CHARS && !self.hl.is_some_and(|h| h.is_delimiter_line(line))
    }

    /// 줄의 **조각** 하나를 읽는다(줄 전체 = `whole_line` · `to_end` = 조각이 줄 끝에 닿는다). 돌려주는 값 = 조각 끝이
    /// **깨끗한가**(강조 상태 0 · 마지막 구간이 주석 · 문자열이 아님 — 줄 끝에 닿으면 늘 참). 깨끗하지 않으면 부른 쪽이
    /// [`Scanner::restore`]로 되돌리고 줄 끝까지 한 번에 다시 읽는다. `allow_ck` = 줄 안 체크포인트를 놓는다([`CK_CHARS`]).
    fn scan_frag(&mut self, line: &str, whole_line: bool, to_end: bool, allow_ck: bool) -> bool {
        // ★ 문자열 안도 스캔한다(사용자 09-23 "' 안이라도 { " 등의 쌍을 보여 달라"): 열린 인용부호를 스택에 올려 **바닥**으로
        //   삼는다 — 문자열 안의 괄호는 그 문자열 안에서만 짝이 되고(바닥 아래로는 내려가지 않음), 문자열이 닫힐 때
        //   안에 남은 열림은 **조용히 버린다**(짝 없음 표시는 코드 층에서만 · `'('` 같은 문자열이 빨갛게 되지 않게).
        //   같은 인용부호가 겹치면 가장 안쪽부터 닫는다 · `\"` 이스케이프는 닫지 않는다.
        let opts = self.opts;
        self.chars.clear();
        self.chars.extend(line.chars());
        self.spans.clear();
        if let Some(h) = self.hl {
            // 주석 · 문자열 구간과 줄 끝 상태만 쓴다 → 낱말 분류를 건너뛰는 길로(긴 한 줄 편집마다의 비용 · T-555).
            if whole_line {
                h.structure_spans(line, &mut self.state, &mut self.spans);
            } else {
                h.fragment_spans(line, false, &mut self.state, &mut self.spans);
            }
        } else {
            self.spans.push((self.chars.len(), TokenKind::Plain));
        }
        let chars = &self.chars;
        let (stack, floors, done, unmatched, checkpoints) = (
            &mut self.stack,
            &mut self.floors,
            &mut self.done,
            &mut self.unmatched,
            &mut self.checkpoints,
        );
        let (base, line_no, col0, edge) = (self.base, self.line, self.col, self.edge);
        let mut ck_from = self.ck_from;
        // 줄 안 체크포인트: `i`번째 글자를 읽기 직전 — 간격이 찼고(싼 비교 먼저) 왼쪽 글자가 주석 · 문자열 밖의 공백 · 탭이며 그 앞이
        //   백슬래시가 아닐 때. 그 자리의 강조 상태는 0이다(주석 밖). `prev_plain` = `i - 1`번째 글자가 주석 · 문자열 구간 밖인가.
        let mut try_ck = |i: usize,
                          prev_plain: bool,
                          stack: &Vec<(usize, PairKind)>,
                          floors: &Vec<usize>,
                          done_len: usize,
                          unmatched_len: usize| {
            if !allow_ck || base + i < ck_from + CK_CHARS {
                return;
            }
            let ok = if i == 0 {
                edge.0 && !edge.1
            } else {
                prev_plain
                    && matches!(chars[i - 1], ' ' | '\t')
                    && !(i >= 2 && chars[i - 2] == '\\')
            };
            if ok {
                ck_from = base + i;
                checkpoints.push(Checkpoint {
                    line: line_no,
                    col: col0 + i,
                    base: base + i,
                    state: 0,
                    stack: stack.clone(),
                    floors: floors.clone(),
                    done_len,
                    unmatched_len,
                });
            }
        };
        let plain_mode = self.hl.is_none();
        let mut prev_span_plain = true;
        let mut ci = 0usize;
        for &(n, kind) in &self.spans {
            let end = (ci + n).min(chars.len());
            // 이 구간이 주석 · 문자열 밖인가(평문 모드는 구간이 하나뿐 = 밖).
            let span_plain = plain_mode || !matches!(kind, TokenKind::Comment | TokenKind::Str);
            if matches!(kind, TokenKind::Comment) {
                if end > ci {
                    try_ck(
                        ci,
                        prev_span_plain,
                        stack,
                        floors,
                        done.len(),
                        unmatched.len(),
                    );
                    prev_span_plain = false;
                }
                ci = end;
                continue;
            }
            // 인용부호가 구분자로 작동하는 곳 = 강조기의 문자열 토큰 · 평문 모드 전부.
            let quotes_here = plain_mode || matches!(kind, TokenKind::Str);
            let mut i = ci;
            while i < end {
                let c = chars[i];
                let pos = base + i;
                try_ck(
                    i,
                    if i > ci { span_plain } else { prev_span_plain },
                    stack,
                    floors,
                    done.len(),
                    unmatched.len(),
                );
                let in_string = !floors.is_empty();
                if quotes_here && matches!(c, '"' | '\'' | '`') && !(i > 0 && chars[i - 1] == '\\')
                {
                    let k = PairKind::from_open(c).expect("quote kind");
                    if !opts.has(k) {
                        i += 1;
                        continue;
                    }
                    // 안쪽을 보지 않는 모드(`in_strings` 끔)에서는 지금 열린 인용부호와 같은 것만 닫는다.
                    if !opts.in_strings
                        && in_string
                        && floors.last().is_some_and(|&f| stack[f].1 != k)
                    {
                        i += 1;
                        continue;
                    }
                    match floors.iter().rposition(|&f| stack[f].1 == k) {
                        // 같은 인용부호로 열린 문자열 안에서 그 인용부호가 두 번 = 이스케이프 → 둘 다 건너뛴다.
                        Some(_) if self.doubled && chars.get(i + 1) == Some(&c) => {
                            i += 2;
                            continue;
                        }
                        Some(fi) => {
                            let f = floors[fi];
                            stack.truncate(f + 1);
                            floors.truncate(fi);
                            let (o, _) = stack.pop().expect("quote open");
                            done.push((o, pos, k, stack.last().map(|s| s.0)));
                        }
                        None => {
                            floors.push(stack.len());
                            stack.push((pos, k));
                        }
                    }
                    i += 1;
                    continue;
                }
                if in_string && !opts.in_strings {
                    // 종전 동작: 문자열 안쪽의 괄호는 보지 않는다.
                    i += 1;
                    continue;
                }
                if let Some(k) = PairKind::from_open(c).filter(|k| !k.is_quote()) {
                    if opts.has(k) {
                        stack.push((pos, k));
                    }
                } else if let Some(k) = PairKind::from_close(c) {
                    if !opts.has(k) {
                        i += 1;
                        continue;
                    }
                    let floor = floors.last().map_or(0, |&f| f + 1);
                    match stack[floor..]
                        .iter()
                        .rposition(|(_, sk)| *sk == k)
                        .map(|si| si + floor)
                    {
                        Some(si) if si + 1 == stack.len() => {
                            let (o, _) = stack.pop().expect("top");
                            done.push((o, pos, k, stack.last().map(|s| s.0)));
                        }
                        Some(si) => {
                            // 사이에 닫히지 않은 열림들 = 짝 없음(문자열 안이면 조용히).
                            for (o, ok) in stack.drain(si + 1..) {
                                if floor == 0 {
                                    unmatched.push((o, ok));
                                }
                            }
                            let (o, _) = stack.pop().expect("top");
                            done.push((o, pos, k, stack.last().map(|s| s.0)));
                        }
                        None if floor == 0 => unmatched.push((pos, k)),
                        None => {}
                    }
                }
                i += 1;
            }
            if end > ci {
                prev_span_plain = span_plain;
            }
            ci = end;
        }
        self.ck_from = ck_from;
        let n = self.chars.len();
        if !to_end {
            // 조각 끝이 깨끗한가 — 상태 0이고 마지막 구간이 주석 · 문자열이 아니다(끝나지 않은 문자열 · 줄 주석은 조각 끝에 닿는다).
            let clean = plain_mode
                || (self.state == 0
                    && !matches!(
                        self.spans.last().map(|s| s.1),
                        Some(TokenKind::Comment | TokenKind::Str)
                    ));
            if clean && n > 0 {
                self.edge = (
                    prev_span_plain && matches!(self.chars[n - 1], ' ' | '\t'),
                    n >= 2 && self.chars[n - 2] == '\\',
                );
            }
            self.base += n;
            self.col += n;
            return clean;
        }
        let (stack, floors) = (&mut self.stack, &mut self.floors);
        // ★ 줄 끝 재동기화(fail-over · 사용자 09-23): 평문, 그리고 문자열이 줄을 넘지 않는 구문(`strings_span_lines` = false ·
        //   SQL 규격)에서는 줄 끝에 남은 열린 인용부호와 그 안을 버리고 다음 줄은 코드 층에서 다시 시작한다 — 짝 없는 `'` 하나가
        //   파일 끝까지 짝을 뒤집어 놓지 않는다(JetBrains 렉서·Sublime 구문의 "문자열은 줄 끝에서 끝난다" 규칙).
        if !self.span_lines {
            if let Some(&f) = floors.first() {
                stack.truncate(f);
            }
            floors.clear();
        }
        self.base += n + 1;
        self.line += 1;
        self.col = 0;
        self.ck_from = self.base;
        self.edge = (false, false);
        true
    }

    fn finish(mut self) -> PairTable {
        // 끝까지 안 닫힌 문자열과 그 안은 버리고, 코드 층에 남은 열림만 짝 없음.
        if let Some(&f) = self.floors.first() {
            self.stack.truncate(f);
        }
        let len = if self.line == 0 { 0 } else { self.base - 1 };
        let lines = self.line;
        let sig = (self.hl.map(|h| h.name().to_string()), self.opts);
        PairTable::assemble(
            self.done,
            self.unmatched,
            std::mem::take(&mut self.stack),
            self.checkpoints,
            sig,
            len,
            lines,
        )
    }

    /// ★ T-91(11-03) 수렴 이어 붙이기: 지금 상태가 옛 표의 체크포인트 `j`(옛 줄 번호)와 같아졌다 — 그 뒤 옛 결과(닫힌 쌍 ·
    ///   짝 없음 · 체크포인트 · 꼬리 열림)를 위치(`map`)·줄 번호(`line_delta`)만 밀어 그대로 쓴다. 결과는 끝까지 읽은 것과 같다.
    fn splice(
        mut self,
        old: &PairTable,
        j: usize,
        sh: Shift,
        map: &dyn Fn(usize) -> usize,
    ) -> PairTable {
        let Shift {
            line_delta,
            char_delta,
            len,
            lines,
            col_line,
        } = sh;
        let ck = &old.checkpoints[j];
        let done_off = self.done.len() as isize - ck.done_len as isize;
        let unm_off = self.unmatched.len() as isize - ck.unmatched_len as isize;
        self.done.extend(
            old.done_raw[ck.done_len..]
                .iter()
                .map(|d| (map(d.0), map(d.1), d.2, d.3.map(map))),
        );
        self.unmatched.extend(
            old.unmatched_raw[ck.unmatched_len..]
                .iter()
                .map(|&(p, k)| (map(p), k)),
        );
        self.checkpoints
            .extend(old.checkpoints[j..].iter().map(|c| Checkpoint {
                line: (c.line as isize + line_delta) as usize,
                col: if c.col > 0 && col_line == Some(c.line) {
                    (c.col as isize + char_delta) as usize
                } else {
                    c.col
                },
                base: (c.base as isize + char_delta) as usize,
                state: c.state,
                stack: c.stack.iter().map(|&(p, k)| (map(p), k)).collect(),
                floors: c.floors.clone(),
                done_len: (c.done_len as isize + done_off) as usize,
                unmatched_len: (c.unmatched_len as isize + unm_off) as usize,
            }));
        let tail: Vec<(usize, PairKind)> = old
            .tail_unmatched
            .iter()
            .map(|&(p, k)| (map(p), k))
            .collect();
        let sig = (self.hl.map(|h| h.name().to_string()), self.opts);
        PairTable::assemble(
            self.done,
            self.unmatched,
            tail,
            self.checkpoints,
            sig,
            len,
            lines,
        )
    }
}

impl PairTable {
    /// 스캔 결과 → 표(쌍 · 닫힘 순 · 짝 없음 · 표시 열) — `finish`(끝까지 읽음)와 `splice`(수렴)가 같은 조립을 쓴다.
    fn assemble(
        done: Vec<Done>,
        unmatched_raw: Vec<(usize, PairKind)>,
        tail: Vec<(usize, PairKind)>,
        checkpoints: Vec<Checkpoint>,
        sig: (Option<String>, PairOpts),
        len: usize,
        lines: usize,
    ) -> PairTable {
        // 꼬리의 짝 없음은 스캔 순서 기록(`unmatched_raw`)에 넣지 않는다 — 재개 때 스택에서 다시 나온다.
        let mut unmatched = unmatched_raw.clone();
        unmatched.extend(tail.iter().copied());
        unmatched.sort_unstable();
        // `done`은 **닫힘 위치 순**(닫힐 때 기록) → 열림 순 인덱스 하나만 정렬하면 `close_order`는 그 역치환이다.
        let mut by_open: Vec<u32> = (0..done.len() as u32).collect();
        by_open.sort_unstable_by_key(|&i| done[i as usize].0);
        let mut close_order: Vec<u32> = vec![0; done.len()];
        for (pi, &di) in by_open.iter().enumerate() {
            close_order[di as usize] = pi as u32;
        }
        let index_of = |open: usize| {
            by_open
                .binary_search_by_key(&open, |&i| done[i as usize].0)
                .ok()
        };
        let mut pairs: Vec<Pair> = Vec::with_capacity(done.len());
        for &di in &by_open {
            let d = &done[di as usize];
            let parent = d.3.and_then(index_of).map(|i| i as u32);
            pairs.push(Pair {
                open: d.0,
                close: d.1,
                depth: 0,
                kind: d.2,
                parent,
            });
        }
        // 깊이 = 부모 사슬 길이(부모는 항상 앞 인덱스라 한 번에).
        for i in 0..pairs.len() {
            pairs[i].depth = match pairs[i].parent {
                Some(p) => pairs[p as usize].depth + 1,
                None => 0,
            };
        }
        // marks = 열림(열림 순) · 닫힘(닫힘 순 = `done` 순) · 짝 없음(정렬됨) 세 오름차순 열의 병합 — 정렬 없이 O(n).
        let mut marks: Vec<(usize, u16, bool)> =
            Vec::with_capacity(pairs.len() * 2 + unmatched.len());
        let (mut a, mut b, mut c) = (0usize, 0usize, 0usize);
        loop {
            let ka = pairs.get(a).map(|p| p.open);
            let kb = close_order.get(b).map(|&pi| pairs[pi as usize].close);
            let kc = unmatched.get(c).map(|u| u.0);
            // 🔧 nexa-sql 11-22: `Option`의 순서는 `None < Some(_)`이라 `ka.min(kb).min(kc)`는 세 열 중 **하나라도 비면** `None` →
            //   곧바로 끝났다. 짝 없는 괄호가 없는 보통 본문은 처음부터 `kc`가 `None`이라 marks가 통째로 비어 레인보우 괄호 색이
            //   하나도 칠해지지 않았다(5169a3f 병합 도입 · 종전 시험은 본문 끝에 짝 없는 `)`가 있어 앞쪽만 채워져 통과).
            //   남은 열의 값끼리만 비교한다.
            let Some(m) = [ka, kb, kc].into_iter().flatten().min() else {
                break;
            };
            if ka == Some(m) {
                marks.push((m, pairs[a].depth, false));
                a += 1;
            } else if kb == Some(m) {
                marks.push((m, pairs[close_order[b] as usize].depth, false));
                b += 1;
            } else {
                marks.push((m, 0, true));
                c += 1;
            }
        }
        PairTable {
            pairs,
            close_order,
            unmatched,
            marks,
            done_raw: done,
            unmatched_raw,
            checkpoints,
            sig,
            tail_unmatched: tail,
            len,
            lines,
        }
    }

    /// 텍스트 전체 스캔. `hl`이 없으면 전부 평문으로 본다(인용부호는 문자열 시작/끝으로 직접 판정).
    #[must_use]
    pub fn build(text: &str, hl: Option<&dyn Highlighter>, opts: PairOpts) -> PairTable {
        Self::build_lines(text.split('\n'), hl, opts)
    }

    /// 줄 단위 전체 스캔(개행 제외한 줄들) — 본문 전체 문자열을 만들지 않아도 된다(T-91 · 편집 버퍼의 줄 슬라이스).
    #[must_use]
    pub fn build_lines<'t>(
        lines: impl IntoIterator<Item = impl AsRef<str> + 't>,
        hl: Option<&dyn Highlighter>,
        opts: PairOpts,
    ) -> PairTable {
        let mut sc = Scanner::new(hl, opts);
        for line in lines {
            sc.scan_line(line.as_ref());
        }
        sc.finish()
    }

    /// ★ 증분 재스캔(T-145 · 10-26): `text`의 `first_changed_line` **앞 줄들이 이 표를 만든 본문과 같다**는 전제로, 그 줄 앞의
    /// 가장 가까운 체크포인트(64줄 단위)부터만 다시 읽는다. 강조기·옵션이 다르거나 체크포인트가 없으면 전체 스캔.
    /// 결과는 [`PairTable::build`]와 **동일**(무작위 대조 시험). 바뀐 구간의 끝을 모르므로 끝까지 읽는다 — 끝을 알면
    /// [`PairTable::rebuild_lines`](수렴 · T-91)가 훨씬 싸다.
    #[must_use]
    pub fn rebuild(
        &self,
        text: &str,
        hl: Option<&dyn Highlighter>,
        opts: PairOpts,
        first_changed_line: usize,
    ) -> PairTable {
        let lines: Vec<&str> = text.split('\n').collect();
        let n = lines.len();
        let len = text.chars().count();
        self.rebuild_lines(
            |l| Cow::Borrowed(lines[l]),
            n,
            len,
            hl,
            opts,
            Region {
                lo: first_changed_line,
                hi: n,
                end_char: len,
            },
        )
    }

    /// ★ T-91(11-03) **수렴 재스캔**: 편집이 새 줄 번호 `[changed.0, changed.1)` 안에만 있었다는 전제(그 앞·뒤 줄은 옛 본문과
    /// 같다)로 — ① 바뀐 첫 줄 앞 체크포인트에서 재개 ② `changed.1`부터는 줄을 읽기 전에 옛 표의 같은 자리 체크포인트(옛 줄 =
    /// 새 줄 − 줄 수 차이)와 상태(강조 상태 · 괄호 스택 · 문자열 바닥 · 글자 위치)가 같은지 보고, 같아지는 **첫 자리에서 멈춘다**
    /// ③ 나머지는 옛 결과를 글자 수 차이만큼 밀어 붙인다([`Scanner::splice`]). 보통 바뀐 줄 + 64줄 안에서 끝난다 —
    /// 종전 `rebuild`는 바뀐 줄부터 **끝까지** 읽어 2 MB 본문 앞쪽에서 글자 하나 칠 때마다 50 ms가 들었다(journal 11-03 §9).
    /// `line_at(l)` = 새 본문의 `l`번째 줄(개행 제외) · `line_count`/`len` = 새 본문의 줄 수·글자 수 ·
    /// `changed` = [`Region`](바뀐 줄 구간 `[lo, hi)` + `hi`번째 줄 시작 글자 인덱스 · 끝이면 `len`).
    /// 상태가 끝까지 안 맞으면(괄호를 열어 두는 편집 등) 끝까지 읽는다 = `build`와 같다. 결과는 늘 `build`와 **동일**.
    #[must_use]
    pub fn rebuild_lines<'b, F>(
        &self,
        line_at: F,
        line_count: usize,
        len: usize,
        hl: Option<&dyn Highlighter>,
        opts: PairOpts,
        changed: Region,
    ) -> PairTable
    where
        F: Fn(usize) -> Cow<'b, str>,
    {
        let same = self.sig.1 == opts && self.sig.0.as_deref() == hl.map(Highlighter::name);
        let (lo, hi) = (changed.lo.min(line_count), changed.hi.min(line_count));
        // **줄 시작** 체크포인트만 — 바뀐 첫 줄 이하의 마지막 것(줄 안 체크포인트는 건너뛴다: 줄 단위 길은 줄 처음부터 읽는다).
        let ck_idx = same
            .then(|| {
                let n = self.checkpoints.partition_point(|c| c.line <= lo);
                self.checkpoints[..n].iter().rposition(|c| c.col == 0)
            })
            .flatten();
        let Some(ck_idx) = ck_idx else {
            return Self::build_lines((0..line_count).map(&line_at), hl, opts);
        };
        let line_delta = line_count as isize - self.lines as isize;
        let char_delta = len as isize - self.len as isize;
        // 옛 본문에서 "바뀌지 않은 꼬리"가 시작하는 글자 인덱스 — 그 앞 위치는 그대로, 그 뒤는 `char_delta`만큼 민다.
        let old_end = changed.end_char as isize - char_delta;
        let map = move |p: usize| -> usize {
            if (p as isize) < old_end {
                p
            } else {
                (p as isize + char_delta) as usize
            }
        };
        let from = self.checkpoints[ck_idx].line;
        let sc = Scanner::resume(hl, opts, self, ck_idx);
        let sh = Shift {
            line_delta,
            char_delta,
            len,
            lines: line_count,
            col_line: None,
        };
        self.converge_lines(sc, &line_at, from, hi, sh, &map)
    }

    /// 줄 단위 수렴(T-91): `from`번째 줄부터 읽되 `hi`부터는 줄을 읽기 전에 옛 표의 같은 자리 **줄 시작** 체크포인트와 상태가
    /// 같은지 보고, 같아지는 첫 자리에서 멈춰 나머지를 옛 결과로 잇는다. 스캐너는 `from`번째 줄의 시작에 있어야 한다.
    fn converge_lines<'b, F>(
        &self,
        mut sc: Scanner<'_>,
        line_at: &F,
        from: usize,
        hi: usize,
        sh: Shift,
        map: &dyn Fn(usize) -> usize,
    ) -> PairTable
    where
        F: Fn(usize) -> Cow<'b, str>,
    {
        let (line_delta, char_delta) = (sh.line_delta, sh.char_delta);
        // 수렴 후보 = 옛 줄 번호가 `hi - line_delta` 이상인 첫 체크포인트부터 차례로.
        let mut j = self
            .checkpoints
            .partition_point(|c| (c.line as isize) < hi as isize - line_delta);
        for l in from..sh.lines {
            if l >= hi {
                let ol = l as isize - line_delta;
                while j < self.checkpoints.len() && (self.checkpoints[j].line as isize) < ol {
                    j += 1;
                }
                if let Some(ck) = self
                    .checkpoints
                    .get(j)
                    .filter(|c| c.line as isize == ol && c.col == 0)
                {
                    if Self::same_state(&sc, ck, char_delta, map) {
                        return sc.splice(self, j, sh, map);
                    }
                }
            }
            sc.scan_line(&line_at(l));
        }
        sc.finish()
    }

    /// 스캐너의 지금 상태가 옛 체크포인트(위치는 `map`으로 민 값)와 같은가 — 강조 상태 · 문자열 바닥 · 글자 위치 · 괄호 스택.
    fn same_state(
        sc: &Scanner<'_>,
        ck: &Checkpoint,
        char_delta: isize,
        map: &dyn Fn(usize) -> usize,
    ) -> bool {
        sc.state == ck.state
            && sc.floors == ck.floors
            && sc.base as isize == ck.base as isize + char_delta
            && sc.stack.len() == ck.stack.len()
            && sc
                .stack
                .iter()
                .zip(&ck.stack)
                .all(|(a, b)| a.1 == b.1 && a.0 == map(b.0))
    }

    /// ★ nexa-sql T-555 사 — **글자 단위 수렴 재스캔**: 편집이 한 줄 안의 한 건(`line`번째 줄 · 줄 수 그대로 · 글자 인덱스 `at`에서
    /// `del` 글자를 지우고 `ins` 글자를 넣음)일 때, 편집 자리 앞의 가장 가까운 체크포인트(줄 안 포함)에서 재개해 편집 뒤의 줄 안
    /// 체크포인트 자리마다 끊어 읽고, 조각 끝이 깨끗하고 상태가 옛 체크포인트와 같아지는 첫 자리에서 멈춘다(나머지는 옛 결과를
    /// 글자 수 차이만큼 밀어 붙인다). 줄 끝까지 수렴하지 못하면 줄 단위 수렴으로 이어 간다. 결과는 늘 [`PairTable::build`]와 **동일**.
    /// 이 길을 탈 수 없으면(강조기 · 옵션이 다름 · 조각 스캔 미지원 강조기 · 편집 뒤의 줄 전체가 구분자 줄 · 크기 불일치) `None` —
    /// 부른 쪽이 [`PairTable::rebuild_lines`]로 간다. `line_at(l)` = 새 본문의 `l`번째 줄 · `line_start` = 그 줄의 시작 글자 인덱스.
    #[must_use]
    #[allow(clippy::too_many_arguments)]
    pub fn rebuild_chars<'b, F>(
        &self,
        line_at: F,
        line_count: usize,
        len: usize,
        hl: Option<&dyn Highlighter>,
        opts: PairOpts,
        line: usize,
        line_start: usize,
        (at, del, ins): (usize, usize, usize),
    ) -> Option<PairTable>
    where
        F: Fn(usize) -> Cow<'b, str>,
    {
        let same = self.sig.1 == opts && self.sig.0.as_deref() == hl.map(Highlighter::name);
        if !same
            || !hl.is_none_or(Highlighter::fragment_scan)
            || line_count != self.lines
            || len + del != self.len + ins
            || line >= line_count
            || at < line_start
        {
            return None;
        }
        let text = line_at(line);
        let text: &str = &text;
        // 편집 뒤의 줄 전체가 구분자 줄이면 조각 스캔으로는 볼 수 없다 → 줄 단위 길(줄 전체 스캔).
        if hl.is_some_and(|h| h.is_delimiter_line(text)) {
            return None;
        }
        let ck_idx = self
            .checkpoints
            .partition_point(|c| c.base <= at)
            .checked_sub(1)?;
        let start = &self.checkpoints[ck_idx];
        if start.line > line {
            return None;
        }
        let char_delta = ins as isize - del as isize;
        let map = move |p: usize| -> usize {
            if p < at {
                p
            } else {
                (p as isize + char_delta) as usize
            }
        };
        let sh = Shift {
            line_delta: 0,
            char_delta,
            len,
            lines: line_count,
            col_line: Some(line),
        };
        let mut sc = Scanner::resume(hl, opts, self, ck_idx);
        // 체크포인트가 편집한 줄보다 앞 줄에 있으면 그 줄들은 그대로다 — 줄 안 체크포인트였으면 그 줄의 나머지부터, 이어서 줄 전체씩.
        for l in start.line..line {
            let prev = line_at(l);
            if sc.col > 0 {
                let from = byte_at(&prev, sc.col)?;
                let allow = sc.allow_inline(&prev);
                sc.scan_frag(&prev[from..], false, true, allow);
            } else {
                sc.scan_line(&prev);
            }
        }
        if sc.col == 0 && sc.line % CK_EVERY == 0 {
            sc.checkpoint();
        }
        let allow = sc.allow_inline(text);
        // 글자 자리 → 바이트 자리(지금 자리에서 앞으로만 걷는다 · ASCII 줄은 같은 값).
        let ascii = text.is_ascii();
        let byte_of = |from_b: usize, from_c: usize, to_c: usize| -> Option<usize> {
            if ascii {
                return (to_c <= text.len()).then_some(to_c);
            }
            let rest = &text[from_b..];
            match rest.char_indices().nth(to_c - from_c) {
                Some((b, _)) => Some(from_b + b),
                None => (rest.chars().count() == to_c - from_c).then_some(text.len()),
            }
        };
        let mut cur_c = sc.col;
        let mut cur_b = byte_at(text, cur_c)?;
        // 수렴 후보 = 이 줄의, 옛 자리가 지운 구간 뒤(`at + del` 이상)인 줄 안 체크포인트 — 새 자리는 글자 수 차이만큼 민 곳.
        let mut j = self.checkpoints.partition_point(|c| c.base < at + del);
        while let Some(ck) = self
            .checkpoints
            .get(j)
            .filter(|c| c.line == line && c.col > 0)
        {
            let new_c = (ck.col as isize + char_delta) as usize;
            if new_c < cur_c {
                j += 1;
                continue;
            }
            let new_b = byte_of(cur_b, cur_c, new_c)?;
            // 새 본문에서도 그 자리의 왼쪽이 공백 · 탭이고 그 앞이 백슬래시가 아니어야 한다(넣은 글의 끝이 닿는 경우).
            let mut back = text[..new_b].chars().rev();
            let boundary = matches!(back.next(), Some(' ' | '\t')) && back.next() != Some('\\');
            if !boundary {
                j += 1;
                continue;
            }
            let snap = sc.snap();
            if !sc.scan_frag(&text[cur_b..new_b], false, false, allow) {
                // 조각 끝이 주석 · 문자열 안 — 버리고 아래에서 줄 끝까지 한 번에.
                sc.restore(snap);
                break;
            }
            (cur_b, cur_c) = (new_b, new_c);
            if Self::same_state(&sc, ck, char_delta, &map) {
                #[cfg(test)]
                CHAR_SPLICES.with(|c| c.set(c.get() + 1));
                return Some(sc.splice(self, j, sh, &map));
            }
            j += 1;
        }
        sc.scan_frag(&text[cur_b..], cur_c == 0, true, allow);
        Some(self.converge_lines(sc, &line_at, line + 1, line + 1, sh, &map))
    }

    /// 체크포인트 수(시험·벤치).
    #[must_use]
    pub fn checkpoint_count(&self) -> usize {
        self.checkpoints.len()
    }

    /// `[from, to)` 안의 괄호 글자 표시(위치 · 깊이 · 짝 없음).
    #[must_use]
    pub fn marks_in(&self, from: usize, to: usize) -> &[(usize, u16, bool)] {
        let lo = self.marks.partition_point(|m| m.0 < from);
        let hi = self.marks.partition_point(|m| m.0 < to);
        &self.marks[lo..hi]
    }

    /// 캐럿 옆(바로 뒤 또는 바로 앞) 괄호의 쌍 인덱스.
    #[must_use]
    pub fn pair_at(&self, caret: usize) -> Option<usize> {
        for pos in [caret.checked_sub(1), Some(caret)].into_iter().flatten() {
            if let Ok(i) = self.pairs.binary_search_by_key(&pos, |p| p.open) {
                return Some(i);
            }
            if let Ok(k) = self
                .close_order
                .binary_search_by_key(&pos, |&i| self.pairs[i as usize].close)
            {
                return Some(self.close_order[k] as usize);
            }
        }
        None
    }

    /// 캐럿을 감싸는 가장 안쪽 쌍(`open < caret <= close`).
    #[must_use]
    pub fn enclosing(&self, caret: usize) -> Option<usize> {
        let hi = self.pairs.partition_point(|p| p.open < caret);
        (0..hi).rev().find(|&i| self.pairs[i].close >= caret)
    }

    #[must_use]
    pub fn parent(&self, i: usize) -> Option<usize> {
        self.pairs.get(i)?.parent.map(|p| p as usize)
    }

    /// 첫 자식(열림 순).
    #[must_use]
    pub fn first_child(&self, i: usize) -> Option<usize> {
        let close = self.pairs.get(i)?.close;
        (i + 1..self.pairs.len())
            .take_while(|&j| self.pairs[j].open < close)
            .find(|&j| self.pairs[j].parent == Some(i as u32))
    }

    /// 같은 부모 아래 다음/이전 형제.
    #[must_use]
    pub fn sibling(&self, i: usize, next: bool) -> Option<usize> {
        let p = self.pairs.get(i)?.parent;
        if next {
            (i + 1..self.pairs.len()).find(|&j| self.pairs[j].parent == p)
        } else {
            (0..i).rev().find(|&j| self.pairs[j].parent == p)
        }
    }

    #[must_use]
    pub fn get(&self, i: usize) -> Option<&Pair> {
        self.pairs.get(i)
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.pairs.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::*;

    /// 표의 관찰 가능한 내용(증분 ↔ 전체 대조용).
    type Observable = (
        Vec<Pair>,
        Vec<u32>,
        Vec<(usize, PairKind)>,
        Vec<(usize, u16, bool)>,
    );

    fn observable(t: &PairTable) -> Observable {
        (
            t.pairs.clone(),
            t.close_order.clone(),
            t.unmatched.clone(),
            t.marks.clone(),
        )
    }

    /// 결정적 의사 난수(xorshift) — 시험이 재현되게.
    fn rng(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    /// ★ T-145 증분 재스캔 = 전체 스캔과 동일(무작위 대조 · 평문 + SQL 강조기 · 500줄 · 편집 200회 ·
    /// 삽입/삭제/줄 추가/줄 삭제가 바뀐 첫 줄 앞 체크포인트에서 재개돼도 결과가 같다).
    #[test]
    fn rebuild_matches_full_build_randomly() {
        let alphabet: Vec<char> = "ab (([[{{}}]])) '\"` x\\\n\n,;--".chars().collect();
        for (hl, seed0) in [
            (None, 0x9E37_79B9_7F4A_7C15u64),
            (
                Some(crate::highlight::SyntaxSpec::sql()),
                0xD1B5_4A32_D192_ED03u64,
            ),
        ] {
            let hl: Option<&dyn Highlighter> = hl.as_ref().map(|h| h as &dyn Highlighter);
            let mut seed = seed0;
            let mut text: Vec<char> = Vec::new();
            for _ in 0..500 {
                for _ in 0..(rng(&mut seed) % 40) {
                    text.push(alphabet[(rng(&mut seed) as usize) % alphabet.len()]);
                }
                text.push('\n');
            }
            for opts in [
                PairOpts::default(),
                PairOpts {
                    kinds: PairOpts::ALL,
                    in_strings: false,
                },
            ] {
                let s: String = text.iter().collect();
                let mut table = PairTable::build(&s, hl, opts);
                assert!(
                    table.checkpoint_count() >= 8,
                    "체크포인트 {}",
                    table.checkpoint_count()
                );
                let mut cur = text.clone();
                for step in 0..200 {
                    // 편집 하나: 위치·길이 무작위(삭제 0..6 · 삽입 0..6 · 개행 포함).
                    let at = (rng(&mut seed) as usize) % (cur.len() + 1);
                    let del = ((rng(&mut seed) as usize) % 6).min(cur.len() - at);
                    let ins: Vec<char> = (0..(rng(&mut seed) % 6))
                        .map(|_| alphabet[(rng(&mut seed) as usize) % alphabet.len()])
                        .collect();
                    let first_line = cur[..at].iter().filter(|&&c| c == '\n').count();
                    cur.splice(at..at + del, ins);
                    let s: String = cur.iter().collect();
                    let full = PairTable::build(&s, hl, opts);
                    let inc = table.rebuild(&s, hl, opts, first_line);
                    assert_eq!(
                        observable(&inc),
                        observable(&full),
                        "step {step} · line {first_line} · hl {}",
                        hl.is_some()
                    );
                    assert_eq!(
                        inc.checkpoint_count(),
                        full.checkpoint_count(),
                        "step {step} 체크포인트 수"
                    );
                    table = inc;
                }
            }
        }
    }

    /// ★ T-555(12-28): 쌍 표는 강조기의 `structure_spans`(낱말 분류 없음)로 만든다 — `line_spans`만 가진 강조기(기본 구현)로 만든
    /// 표와 같다(여러 줄 주석이 긴 줄을 가로지르는 경우 · 문자열 안 괄호 · 줄 구분자 포함).
    #[test]
    fn table_from_structure_spans_equals_table_from_line_spans() {
        /// `structure_spans`를 따로 두지 않은 강조기 = 종전 길(`line_spans`).
        #[derive(Debug)]
        struct Full(crate::highlight::SyntaxSpec);
        impl Highlighter for Full {
            fn line_spans(&self, line: &str, state: &mut u32, out: &mut Vec<(usize, TokenKind)>) {
                self.0.line_spans(line, state, out);
            }
            fn name(&self) -> &str {
                self.0.name()
            }
            fn doubled_quote_escapes(&self) -> bool {
                self.0.doubled_quote_escapes()
            }
            fn strings_span_lines(&self) -> bool {
                self.0.strings_span_lines()
            }
        }
        let pieces = [
            "select ", "from ", "count", "(", "(", ")", ")", "[", "]", "{", "}", "/*", "*/", "--",
            "'", "''", "\"", " ", "x", "값", ";", "\n", "\n", "/\n", "go\n", ",",
        ];
        for spec in [
            crate::highlight::SyntaxSpec::sql(),
            crate::highlight::SyntaxSpec::json(),
        ] {
            let full = Full(spec.clone());
            let mut seed = 0xA076_1D64_78BD_642Fu64;
            for round in 0..30 {
                let mut text = String::new();
                for _ in 0..600 {
                    text.push_str(pieces[(rng(&mut seed) as usize) % pieces.len()]);
                }
                // 긴 줄 하나(4096바이트 초과)를 가운데에 — 앞에서 연 주석 · 괄호가 가로지를 수 있다.
                text.push_str("\n(a, /* c */ ");
                for _ in 0..1_200 {
                    let p = pieces[(rng(&mut seed) as usize) % pieces.len()];
                    if !p.contains('\n') {
                        text.push_str(p);
                    }
                }
                text.push_str("\n) x */ ]\n");
                for _ in 0..300 {
                    text.push_str(pieces[(rng(&mut seed) as usize) % pieces.len()]);
                }
                for opts in [
                    PairOpts::default(),
                    PairOpts {
                        kinds: PairOpts::ALL,
                        in_strings: false,
                    },
                ] {
                    let a = PairTable::build(&text, Some(&spec), opts);
                    let b = PairTable::build(&text, Some(&full), opts);
                    assert_eq!(
                        observable(&a),
                        observable(&b),
                        "{} round {round}",
                        spec.name
                    );
                    assert_eq!(a.checkpoint_count(), b.checkpoint_count());
                }
            }
        }
    }

    /// 줄 머리 글자로 **줄 전체**의 종류를 정하는 흉내 강조기(조각 스캔 미지원 = 기본값) — `!`로 시작하는 줄은 통째로 주석.
    #[derive(Debug)]
    struct HeadHl(crate::highlight::SyntaxSpec);
    impl Highlighter for HeadHl {
        fn line_spans(&self, line: &str, state: &mut u32, out: &mut Vec<(usize, TokenKind)>) {
            if line.starts_with('!') {
                out.push((line.chars().count(), TokenKind::Comment));
            } else {
                self.0.line_spans(line, state, out);
            }
        }
        fn name(&self) -> &str {
            "head"
        }
        fn doubled_quote_escapes(&self) -> bool {
            true
        }
        fn strings_span_lines(&self) -> bool {
            false
        }
    }

    /// 편집 한 건을 [`TextBox::ensure_pairs`]와 같은 차례로 표에 반영한다 — 한 줄 안의 편집이면 글자 단위 수렴을 먼저, 안 되면
    /// 줄 단위 수렴. `cur` = 편집 뒤 본문 · `at`/`del`/`ins` = 글자 좌표 · `nl` = 지운 글이나 넣은 글에 개행이 있었나.
    fn apply_edit(
        table: &PairTable,
        cur: &[char],
        (at, del, ins): (usize, usize, usize),
        nl: bool,
        hl: Option<&dyn Highlighter>,
        opts: PairOpts,
    ) -> PairTable {
        let s: String = cur.iter().collect();
        let lines: Vec<&str> = s.split('\n').collect();
        let (n, len) = (lines.len(), cur.len());
        let lo = cur[..at].iter().filter(|&&c| c == '\n').count();
        let line_start = cur[..at]
            .iter()
            .rposition(|&c| c == '\n')
            .map_or(0, |i| i + 1);
        let line_at = |l: usize| Cow::Borrowed(lines[l]);
        if !nl {
            if let Some(t) =
                table.rebuild_chars(line_at, n, len, hl, opts, lo, line_start, (at, del, ins))
            {
                return t;
            }
        }
        let hi = (cur[..at + ins].iter().filter(|&&c| c == '\n').count() + 1).min(n);
        let end_char: usize = lines[..hi].iter().map(|l| l.chars().count() + 1).sum();
        table.rebuild_lines(
            line_at,
            n,
            len,
            hl,
            opts,
            Region {
                lo,
                hi,
                end_char: end_char.min(len),
            },
        )
    }

    /// ★ T-555 사 안전망: 긴 줄(줄 안 체크포인트)이 든 본문에 편집을 한 건씩 수백 번 — 매번 **증분 표 == 처음부터 만든 표**.
    /// 규격 = SQL · JSON · plain · 변형 둘(백슬래시 이스케이프 · `{- -}` · 줄 구분자 셋) · 강조기 없음 · 조각 스캔 미지원 강조기 ·
    /// 공백을 품은 줄 주석 기호(지원 = 거짓) × 옵션 둘. 편집 = 넣기 · 지우기 · 바꾸기(1~40자 · 구조 글자 · 개행 포함) ·
    /// 자리 = 아무 데 · 체크포인트 바로 앞뒤 · 줄 맨 앞 · 맨 끝(구분자 줄 "GO" + 긴 공백 꼬리의 끝 포함).
    #[test]
    fn rebuild_chars_matches_full_build_randomly() {
        rebuild_chars_random(40, 34_000, 16_000, 40, false);
    }

    /// 같은 시험의 무거운 판(긴 줄 4만~20만 자 · 편집 300번 · 몇 분) — 쌍 표 · 강조기를 고친 뒤 손으로 돌린다:
    /// `cargo test -p nexa-ctl --lib rebuild_chars_heavy -- --ignored`.
    #[test]
    #[ignore = "몇 분 걸린다 — 쌍 표 · 강조기를 고친 뒤 손으로"]
    fn rebuild_chars_heavy() {
        rebuild_chars_random(300, 40_000, 160_000, 300, true);
    }

    /// `heavy`가 아니면 옵션 둘째 조합(모든 종류 · 문자열 안 안 봄)은 규격 셋에만 돌리고 긴 줄은 둘까지(시험 시간).
    /// `steps` = 구성마다의 편집 수 · 긴 줄 길이 = `long_min` + 난수(`long_var` 미만) · `min_splices` = 글자 단위 수렴의 최소 횟수.
    fn rebuild_chars_random(
        steps: usize,
        long_min: usize,
        long_var: u64,
        min_splices: usize,
        heavy: bool,
    ) {
        use crate::highlight::SyntaxSpec;
        let mut alt = SyntaxSpec::sql();
        alt.name = "alt".into();
        alt.line_comments = vec!["--".into(), "#".into()];
        alt.block_comments = vec![("/*".into(), "*/".into()), ("{-".into(), "-}".into())];
        alt.strings = vec!['\'', '"', '`'];
        alt.escape_backslash = true;
        alt.line_delimiters = vec!["/".into(), "GO".into(), "DELIMITER".into()];
        let mut cs = alt.clone();
        cs.name = "cs".into();
        cs.case_insensitive = false;
        // 공백을 품은 줄 주석 기호 → 조각 스캔 지원 = 거짓(줄 안 체크포인트 없음 = 종전 길).
        let mut spaced = SyntaxSpec::sql();
        spaced.name = "spaced".into();
        spaced.line_comments = vec!["-- ".into()];
        assert!(!spaced.fragment_scan() && alt.fragment_scan());
        assert!(SyntaxSpec::sql().fragment_scan() && SyntaxSpec::json().fragment_scan());
        let head = HeadHl(SyntaxSpec::sql());
        assert!(!head.fragment_scan());
        let hls: Vec<(Option<&dyn Highlighter>, bool)> = vec![
            (None, true),
            (Some(&alt), true),
            (Some(&cs), true),
            (Some(&spaced), false),
            (Some(&head), false),
        ];
        let sql = SyntaxSpec::sql();
        let (json, plain) = (SyntaxSpec::json(), SyntaxSpec::plain());
        let mut hls = hls;
        hls.push((Some(&sql), true));
        hls.push((Some(&json), true));
        hls.push((Some(&plain), true));
        let pieces = [
            "ab", "x1", " ", " ", " ", "\t", "(", ")", "(", ")", "[", "]", "{", "}", "<", ">", "'",
            "''", "\"", "`", "\\", "--", "-- ", "/*", "*/", "#", "{-", "-}", "1e-5", "값", "한글 ",
            ";", ",", ":b", "GO", "/", "!",
        ];
        // 본문을 만드는 재료 — 주석 · 문자열은 닫힌 덩어리로만(열어 둔 줄 주석 하나가 긴 줄의 나머지를 통째로 주석으로 만들면
        //   줄 안 체크포인트가 생기지 않는다). 편집은 위의 `pieces` 전부를 쓴다(열린 주석 · 인용부호 포함).
        let base = [
            "ab",
            "x1",
            " ",
            " ",
            " ",
            "\t",
            "(",
            ")",
            "(",
            ")",
            "[",
            "]",
            "{",
            "}",
            "<",
            ">",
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
            "{- k -}",
        ];
        let mut seed = 0x6A09_E667_F3BC_C908u64;
        let mut total_splices = 0usize;
        for (hi_idx, &(hl, frag)) in hls.iter().enumerate() {
            let all = PairOpts {
                kinds: PairOpts::ALL,
                in_strings: false,
            };
            let second = (heavy || hi_idx % 3 == 0).then_some(all);
            for opts in std::iter::once(PairOpts::default()).chain(second) {
                // 본문: 짧은 줄 · 긴 줄(4만~7만 자) 1~3개 · 구분자 + 긴 공백 꼬리 줄.
                let mut cur: Vec<char> = Vec::new();
                let long_lines = 1 + (rng(&mut seed) % if heavy { 3 } else { 2 }) as usize;
                let push_line = |cur: &mut Vec<char>, seed: &mut u64, chars: usize| {
                    let from = cur.len();
                    while cur.len() - from < chars {
                        cur.extend(base[(rng(seed) as usize) % base.len()].chars());
                    }
                    cur.push('\n');
                };
                push_line(&mut cur, &mut seed, 30);
                for k in 0..long_lines {
                    let long_n = long_min + (rng(&mut seed) % long_var) as usize;
                    push_line(&mut cur, &mut seed, long_n);
                    push_line(&mut cur, &mut seed, 12);
                    let d = ["GO", "/", "DELIMITER"][k % 3];
                    cur.extend(d.chars());
                    cur.extend(std::iter::repeat_n(' ', 17_000));
                    cur.push('\n');
                }
                push_line(&mut cur, &mut seed, 20);
                cur.pop();
                let s: String = cur.iter().collect();
                let mut table = PairTable::build(&s, hl, opts);
                let inline = table.checkpoints.iter().filter(|c| c.col > 0).count();
                if frag {
                    assert!(
                        inline >= long_lines,
                        "hl {hi_idx} 줄 안 체크포인트 {inline}"
                    );
                } else {
                    assert_eq!(inline, 0, "조각 스캔 미지원 강조기는 줄 안 체크포인트 없음");
                }
                CHAR_SPLICES.with(|c| c.set(0));
                for step in 0..steps {
                    // 자리: 0 = 아무 데 · 1 = 체크포인트 앞뒤 · 2 = 줄 맨 앞/맨 끝.
                    let at = match rng(&mut seed) % 4 {
                        0 | 1 => (rng(&mut seed) as usize) % (cur.len() + 1),
                        2 if !table.checkpoints.is_empty() => {
                            let b = table.checkpoints
                                [(rng(&mut seed) as usize) % table.checkpoints.len()]
                            .base;
                            (b + (rng(&mut seed) % 5) as usize)
                                .saturating_sub(2)
                                .min(cur.len())
                        }
                        _ => {
                            let nls: Vec<usize> =
                                (0..cur.len()).filter(|&i| cur[i] == '\n').collect();
                            let p = nls[(rng(&mut seed) as usize) % nls.len()];
                            (p + (rng(&mut seed) % 2) as usize).min(cur.len())
                        }
                    };
                    // 넷에 셋은 한 줄 안의 편집(지우는 구간과 넣는 글에 개행 없음) · 나머지는 개행을 넣거나 지운다.
                    let single = rng(&mut seed) % 4 != 0;
                    let mut del = ((rng(&mut seed) as usize) % 41).min(cur.len() - at);
                    if rng(&mut seed) % 3 == 0 {
                        del = del.min(1);
                    }
                    if single {
                        del = cur[at..at + del]
                            .iter()
                            .position(|&c| c == '\n')
                            .unwrap_or(del);
                    }
                    let mut ins: Vec<char> = Vec::new();
                    let want =
                        (rng(&mut seed) % 41) as usize * usize::from(rng(&mut seed) % 4 != 0);
                    while ins.len() < want {
                        ins.extend(pieces[(rng(&mut seed) as usize) % pieces.len()].chars());
                    }
                    if !single && rng(&mut seed) % 2 == 0 {
                        ins.push('\n');
                    }
                    let nl = cur[at..at + del].contains(&'\n') || ins.contains(&'\n');
                    let ins_n = ins.len();
                    cur.splice(at..at + del, ins);
                    let inc = apply_edit(&table, &cur, (at, del, ins_n), nl, hl, opts);
                    let s: String = cur.iter().collect();
                    let full = PairTable::build(&s, hl, opts);
                    assert_eq!(
                        observable(&inc),
                        observable(&full),
                        "hl {hi_idx} · step {step} · at {at} del {del} ins {ins_n} nl {nl}"
                    );
                    assert!(
                        inc.checkpoints.windows(2).all(|w| w[0].base < w[1].base),
                        "step {step} 체크포인트 자리 증가"
                    );
                    assert_eq!((inc.len, inc.lines), (full.len, full.lines), "step {step}");
                    table = inc;
                }
                let splices = CHAR_SPLICES.with(std::cell::Cell::get);
                if frag {
                    total_splices += splices;
                } else {
                    assert_eq!(
                        splices, 0,
                        "조각 스캔 미지원 강조기는 글자 단위 수렴을 타지 않는다"
                    );
                }
            }
        }
        assert!(
            total_splices > min_splices,
            "글자 단위 수렴이 거의 없었다: {total_splices}"
        );
    }

    /// ★ T-555 사(F): 긴 줄 "GO" + 공백 꼬리 + `x`에서 끝의 `x`를 지우면 줄이 **구분자 줄**로 바뀐다 — 조각 스캔으로는 볼 수 없으니
    /// 줄 단위 길로 가서 처음부터 만든 표와 같아야 한다(반대 방향도). 구분자 줄에는 줄 안 체크포인트를 놓지 않는다.
    #[test]
    fn delimiter_line_edits_take_the_line_path() {
        let mut spec = crate::highlight::SyntaxSpec::sql();
        spec.line_delimiters = vec!["GO".into(), "/".into()];
        let hl: Option<&dyn Highlighter> = Some(&spec);
        let opts = PairOpts::default();
        let tail = " ".repeat(40_000);
        let delim = format!("( a\nGO{tail}\n) b");
        let t0 = PairTable::build(&delim, hl, opts);
        assert!(
            t0.checkpoints.iter().all(|c| c.col == 0),
            "구분자 줄엔 줄 안 체크포인트 없음"
        );
        // 구분자 줄 → 아님(꼬리 끝에 `(` 넣기) → 다시 구분자 줄(지우기).
        let mut cur: Vec<char> = delim.chars().collect();
        let at = 4 + 2 + 40_000;
        cur.insert(at, '(');
        let t1 = apply_edit(&t0, &cur, (at, 0, 1), false, hl, opts);
        let s1: String = cur.iter().collect();
        assert_eq!(
            observable(&t1),
            observable(&PairTable::build(&s1, hl, opts))
        );
        assert!(
            t1.checkpoints.iter().any(|c| c.col > 0),
            "보통 줄이 되면 줄 안 체크포인트"
        );
        cur.remove(at);
        let before = CHAR_SPLICES.with(std::cell::Cell::get);
        let t2 = apply_edit(&t1, &cur, (at, 1, 0), false, hl, opts);
        assert_eq!(
            CHAR_SPLICES.with(std::cell::Cell::get),
            before,
            "글자 단위 길을 타지 않는다"
        );
        assert_eq!(observable(&t2), observable(&t0));
        assert!(t2.checkpoints.iter().all(|c| c.col == 0));
    }

    /// 조건이 다르면(강조기 · 옵션) 증분이 아니라 전체 스캔으로 — 결과는 역시 전체와 같다.
    #[test]
    fn rebuild_falls_back_when_signature_differs() {
        let text = "f(a, [b]) 'x(' {c}\n(d)\n";
        let plain = PairTable::build(text, None, PairOpts::default());
        let sql = crate::highlight::SyntaxSpec::sql();
        let inc = plain.rebuild(text, Some(&sql), PairOpts::default(), 0);
        let full = PairTable::build(text, Some(&sql), PairOpts::default());
        assert_eq!(observable(&inc), observable(&full));
        let narrow = PairOpts {
            kinds: PairKind::Round.bit(),
            in_strings: true,
        };
        let inc2 = plain.rebuild(text, None, narrow, 1);
        assert_eq!(
            observable(&inc2),
            observable(&PairTable::build(text, None, narrow))
        );
    }

    /// ★ T-91 수렴 재스캔(`rebuild_lines`) = 전체 스캔과 동일(무작위 대조 · 평문 + SQL · 500줄 · 편집 200회 · 구간 = 실제 바뀐 줄) ·
    /// 체크포인트 줄은 늘 증가 · 길이·줄 수 기록 일치 · 수렴(끝까지 안 읽음)이 실제로 일어난다.
    #[test]
    fn rebuild_lines_converges_and_matches_build() {
        let alphabet: Vec<char> = "ab (([[{{}}]])) '\"` x\\\n\n,;--".chars().collect();
        for (hl, seed0) in [
            (None, 0x1234_5678_9ABC_DEF1u64),
            (
                Some(crate::highlight::SyntaxSpec::sql()),
                0x0F1E_2D3C_4B5A_6978u64,
            ),
        ] {
            let hl: Option<&dyn Highlighter> = hl.as_ref().map(|h| h as &dyn Highlighter);
            let mut seed = seed0;
            let mut cur: Vec<char> = Vec::new();
            for _ in 0..500 {
                for _ in 0..(rng(&mut seed) % 40) {
                    cur.push(alphabet[(rng(&mut seed) as usize) % alphabet.len()]);
                }
                cur.push('\n');
            }
            let opts = PairOpts::default();
            let mut table = PairTable::build(&cur.iter().collect::<String>(), hl, opts);
            let mut converged = 0usize;
            for step in 0..200 {
                let at = (rng(&mut seed) as usize) % (cur.len() + 1);
                let del = ((rng(&mut seed) as usize) % 6).min(cur.len() - at);
                let ins: Vec<char> = (0..(rng(&mut seed) % 6))
                    .map(|_| alphabet[(rng(&mut seed) as usize) % alphabet.len()])
                    .collect();
                let lo = cur[..at].iter().filter(|&&c| c == '\n').count();
                let ins_n = ins.len();
                cur.splice(at..at + del, ins);
                // 바뀐 구간 끝 = 삽입 끝이 속한 줄 + 1(새 줄 번호 · 보수적).
                let hi = cur[..at + ins_n].iter().filter(|&&c| c == '\n').count() + 1;
                let s: String = cur.iter().collect();
                let lines: Vec<&str> = s.split('\n').collect();
                let n = lines.len();
                let len = cur.len();
                let hi = hi.min(n);
                let end_char: usize = lines[..hi].iter().map(|l| l.chars().count() + 1).sum();
                let end_char = end_char.min(len);
                let scanned = std::cell::Cell::new(0usize);
                let inc = table.rebuild_lines(
                    |l| {
                        scanned.set(scanned.get() + 1);
                        Cow::Borrowed(lines[l])
                    },
                    n,
                    len,
                    hl,
                    opts,
                    Region { lo, hi, end_char },
                );
                let full = PairTable::build(&s, hl, opts);
                assert_eq!(
                    observable(&inc),
                    observable(&full),
                    "step {step} · [{lo}, {hi}) · hl {}",
                    hl.is_some()
                );
                assert!(
                    inc.checkpoints.windows(2).all(|w| w[0].line < w[1].line),
                    "step {step} 체크포인트 줄 증가"
                );
                assert_eq!((inc.len, inc.lines), (len, n), "step {step} 길이·줄 수");
                if scanned.get() < n.saturating_sub(lo) {
                    converged += 1;
                }
                table = inc;
            }
            assert!(converged > 0, "수렴 0/200 (hl {})", hl.is_some());
        }
    }

    /// ★ T-91 결정적: 1000줄 SQL에서 1행에 글자 하나 → 다음 체크포인트(64행)에서 멈춘다 · 줄 삽입(개행 · 줄 수 차이 1)도
    /// 수렴한다 · 결과는 전체 스캔과 같다.
    #[test]
    fn rebuild_lines_stops_at_next_checkpoint_after_edit() {
        let line = "SELECT f(a, [b], {c}) FROM t WHERE x = 'y(' AND z = (1 + (2));";
        let hl = crate::highlight::SyntaxSpec::sql();
        let opts = PairOpts::default();
        let text = std::iter::repeat_n(line, 1000)
            .collect::<Vec<_>>()
            .join("\n");
        let table = PairTable::build(&text, Some(&hl), opts);
        let mut lines: Vec<String> = text.split('\n').map(String::from).collect();
        lines[0].push('a');
        let n = lines.len();
        let len = text.chars().count() + 1;
        let scanned = std::cell::Cell::new(0usize);
        let inc = table.rebuild_lines(
            |l| {
                scanned.set(scanned.get() + 1);
                Cow::Borrowed(lines[l].as_str())
            },
            n,
            len,
            Some(&hl),
            opts,
            Region {
                lo: 0,
                hi: 1,
                end_char: lines[0].chars().count() + 1,
            },
        );
        let full = PairTable::build(&lines.join("\n"), Some(&hl), opts);
        assert_eq!(observable(&inc), observable(&full));
        assert!(
            scanned.get() <= CK_EVERY,
            "읽은 줄 {}(≤ {CK_EVERY})",
            scanned.get()
        );
        // 줄 삽입(개행) → 줄 수 차이 1에서도 옛 체크포인트(옛 64행 = 새 65행)에서 수렴.
        lines.insert(1, "-- new".to_string());
        let n2 = lines.len();
        let len2 = len + "-- new".len() + 1;
        let end2: usize = lines[..2].iter().map(|l| l.chars().count() + 1).sum();
        let scanned2 = std::cell::Cell::new(0usize);
        let inc2 = inc.rebuild_lines(
            |l| {
                scanned2.set(scanned2.get() + 1);
                Cow::Borrowed(lines[l].as_str())
            },
            n2,
            len2,
            Some(&hl),
            opts,
            Region {
                lo: 1,
                hi: 2,
                end_char: end2,
            },
        );
        let full2 = PairTable::build(&lines.join("\n"), Some(&hl), opts);
        assert_eq!(observable(&inc2), observable(&full2));
        assert!(
            scanned2.get() <= CK_EVERY + 2,
            "읽은 줄 {}(≤ {})",
            scanned2.get(),
            CK_EVERY + 2
        );
        assert!(inc2.checkpoints.windows(2).all(|w| w[0].line < w[1].line));
        // 그 뒤 편집(3행 끝 글자)도 밀린 체크포인트에서 수렴.
        lines[3].push('b');
        let len3 = len2 + 1;
        let end3: usize = lines[..4].iter().map(|l| l.chars().count() + 1).sum();
        let scanned3 = std::cell::Cell::new(0usize);
        let inc3 = inc2.rebuild_lines(
            |l| {
                scanned3.set(scanned3.get() + 1);
                Cow::Borrowed(lines[l].as_str())
            },
            n2,
            len3,
            Some(&hl),
            opts,
            Region {
                lo: 3,
                hi: 4,
                end_char: end3,
            },
        );
        assert_eq!(
            observable(&inc3),
            observable(&PairTable::build(&lines.join("\n"), Some(&hl), opts))
        );
        assert!(scanned3.get() <= CK_EVERY + 2, "읽은 줄 {}", scanned3.get());
    }

    /// 🔧 nexa-sql 11-22 회귀: 짝 없는 괄호가 **없는** 본문에서도 모든 괄호 글자가 marks에 든다(열림·닫힘 · 위치 오름차순 · 깊이) ·
    /// 짝 없는 괄호가 중간에 있어도 그 뒤의 괄호가 빠지지 않는다 · 강조기 유무와 무관.
    #[test]
    fn marks_cover_every_bracket_without_unmatched() {
        let text = "SELECT ((((1)))) FROM ((((dual))));
SELECT (((((2))))) FROM dual;";
        let n = text.chars().count();
        let brackets: Vec<usize> = text
            .chars()
            .enumerate()
            .filter(|(_, c)| matches!(c, '(' | ')'))
            .map(|(i, _)| i)
            .collect();
        let spec = crate::highlight::SyntaxSpec::sql();
        for hl in [None, Some(&spec as &dyn Highlighter)] {
            let t = PairTable::build(text, hl, PairOpts::default());
            assert_eq!(t.pairs.len(), 13);
            let m = t.marks_in(0, n);
            assert_eq!(m.iter().map(|x| x.0).collect::<Vec<_>>(), brackets);
            assert!(m.iter().all(|x| !x.2), "짝 없음 표시 없음");
            // 깊이: 첫 묶음 `((((1))))` = 0,1,2,3 | 3,2,1,0.
            assert_eq!(
                m[..8].iter().map(|x| x.1).collect::<Vec<_>>(),
                vec![0, 1, 2, 3, 3, 2, 1, 0]
            );
            assert_eq!(t.marks_in(7, 11).len(), 4, "구간 조회");
        }
        // 짝 없는 `)`가 앞에 있어도 뒤 괄호가 전부 남는다(열 하나가 먼저 끝나는 경우).
        let u = PairTable::build(") (a) (b)", None, PairOpts::default());
        let um = u.marks_in(0, 9);
        assert_eq!(
            um.iter().map(|x| x.0).collect::<Vec<_>>(),
            vec![0, 2, 4, 6, 8]
        );
        assert_eq!(
            um.iter().map(|x| x.2).collect::<Vec<_>>(),
            vec![true, false, false, false, false]
        );
    }

    /// 평문 스캔: 깊이 · 인용부호 쌍 · 짝 없음 · 조회(옆/감싸는/부모/자식/형제).
    #[test]
    fn scan_depth_quotes_unmatched_and_navigation() {
        //           0123456789012345678901234
        let text = "f(a, [b, 'x)'], {c}) )";
        let t = PairTable::build(text, None, PairOpts::default());
        let opens: Vec<(usize, u16)> = t.pairs.iter().map(|p| (p.open, p.depth)).collect();
        assert_eq!(
            opens,
            vec![(1, 0), (5, 1), (9, 2), (16, 1)],
            "열림 순 · 깊이"
        );
        assert_eq!(
            t.unmatched,
            vec![(21, PairKind::Round)],
            "마지막 `)`는 짝 없음"
        );
        assert_eq!(t.pair_at(2), Some(0), "( 뒤");
        assert_eq!(t.pair_at(20), Some(0), ") 앞");
        assert_eq!(t.enclosing(7), Some(1), "[ 안");
        assert_eq!(t.parent(1), Some(0));
        assert_eq!(t.first_child(0), Some(1));
        assert_eq!(t.sibling(1, true), Some(3), "대괄호 → 중괄호");
        assert_eq!(t.sibling(3, false), Some(1));
        assert_eq!(t.sibling(0, true), None);
        let m = t.marks_in(0, 6);
        assert_eq!(m.iter().map(|x| x.0).collect::<Vec<_>>(), vec![1, 5]);
        // 인용부호 안 `)`는 세지 않는다.
        assert!(t.pairs.iter().all(|p| p.open != 11));
        // 꺾쇠는 기본 제외
        let a = PairTable::build("a < b > c", None, PairOpts::default());
        assert!(a.is_empty() && a.unmatched.is_empty());
        let b = PairTable::build(
            "a < b > c",
            None,
            PairOpts {
                kinds: PairOpts::ALL,
                in_strings: true,
            },
        );
        assert_eq!(b.len(), 1);
    }

    /// 종류 지정(설정 문자열) — 고른 종류만 쌍 · 나머지 글자는 없는 것처럼.
    #[test]
    fn kinds_spec_selects_pairs() {
        assert_eq!(
            PairOpts::kinds_from_spec("() [] {} \"\" '' ``"),
            PairOpts::default().kinds
        );
        assert_eq!(
            PairOpts::kinds_from_spec("(),{}, <>"),
            PairKind::Round.bit() | PairKind::Curly.bit() | PairKind::Angle.bit()
        );
        assert_eq!(PairOpts::kinds_from_spec("zz"), 0);
        let only_round = PairOpts {
            kinds: PairKind::Round.bit(),
            in_strings: true,
        };
        let t = PairTable::build("f([a], 'b', {c})", None, only_round);
        assert_eq!(t.pairs.len(), 1);
        assert_eq!((t.pairs[0].open, t.pairs[0].close), (1, 15));
        assert!(
            t.unmatched.is_empty(),
            "고르지 않은 종류는 짝 없음으로도 세지 않는다"
        );
        assert!(!only_round.any_quote());
    }

    /// `in_strings` 끔 = 종전 동작(문자열은 양 끝 인용부호만 · 안쪽 괄호·인용부호 무시).
    #[test]
    fn in_strings_off_keeps_legacy_behaviour() {
        let text = "awk '{printf \"%s\", $1}' (x)";
        let t = PairTable::build(
            text,
            None,
            PairOpts {
                in_strings: false,
                ..PairOpts::default()
            },
        );
        let opens: Vec<usize> = t.pairs.iter().map(|p| p.open).collect();
        assert_eq!(opens, vec![4, 24], "'…' 와 바깥 ( ) 만");
        assert!(t.unmatched.is_empty());
    }

    /// 문자열 안의 괄호·다른 인용부호도 쌍(그 문자열 안에서만) · 안에 남은 짝 없음은 조용히(사용자 09-23).
    #[test]
    fn pairs_inside_strings_are_scoped_and_quiet() {
        //           0         1         2         3
        //           0123456789012345678901234567890123
        let text = "awk '{printf \"%s_%s\", $1}' x ( '(' )";
        let t = PairTable::build(text, None, PairOpts::default());
        let find = |open: usize| t.pairs.iter().find(|p| p.open == open).copied();
        let sq = find(4).expect("'…' 쌍");
        assert_eq!((sq.close, sq.kind), (25, PairKind::SQuote));
        let curly = find(5).expect("문자열 안 { }");
        assert_eq!(
            (curly.close, curly.parent),
            (24, Some(0)),
            "부모 = 인용부호 쌍"
        );
        let dq = find(13).expect("문자열 안 \" \"");
        assert_eq!((dq.close, dq.kind, dq.depth), (19, PairKind::DQuote, 2));
        // 바깥 ( … ) 는 문자열 안의 `(`와 짝짓지 않는다 · 안의 `(`는 짝 없음으로 표시하지 않는다.
        let round = find(29).expect("바깥 괄호");
        assert_eq!(round.close, 35);
        assert!(t.unmatched.is_empty(), "문자열 안의 짝 없음은 조용히");
        // 이스케이프 `\"`는 닫지 않는다.
        let e = PairTable::build("\"a\\\"b\" (", None, PairOpts::default());
        assert_eq!(e.pairs.len(), 1);
        assert_eq!((e.pairs[0].open, e.pairs[0].close), (0, 5));
        assert_eq!(e.unmatched, vec![(7, PairKind::Round)]);
    }

    /// SQL처럼 "같은 인용부호 두 번 = 이스케이프"인 구문에서는 문자열 안의 `''`가 시작/끝이 아니다(사용자 09-23
    /// "`'O''Neil'`의 `''`는 `'` 하나를 전달하는 이스케이프 · 쌍 대상에서 제외"). 빈 문자열 `''`과 `'a'''`(= a')는 그대로 쌍.
    #[test]
    fn doubled_quote_is_escape_in_sql() {
        let sql = crate::highlight::SyntaxSpec::sql();
        assert!(sql.doubled_quote_escapes());
        //          0         1         2
        //          012345678901234567890123456
        let text = "DEFINE who = 'O''Neil' ('')";
        let t = PairTable::build(text, Some(&sql), PairOpts::default());
        let quotes: Vec<(usize, usize)> = t
            .pairs
            .iter()
            .filter(|p| p.kind == PairKind::SQuote)
            .map(|p| (p.open, p.close))
            .collect();
        assert_eq!(
            quotes,
            vec![(13, 21), (24, 25)],
            "'O''Neil' 하나 · 빈 문자열 하나"
        );
        let round = t
            .pairs
            .iter()
            .find(|p| p.kind == PairKind::Round)
            .expect("( )");
        assert_eq!((round.open, round.close), (23, 26));
        // `'a'''` = a' — 끝의 `''`가 이스케이프고 마지막 `'`가 닫는다.
        let t = PairTable::build("x 'a''' y", Some(&sql), PairOpts::default());
        assert_eq!(t.pairs.len(), 1);
        assert_eq!((t.pairs[0].open, t.pairs[0].close), (2, 6));
        // 평문(구문 없음)은 종전대로 — `''`는 열고 닫는 빈 쌍.
        let p = PairTable::build("'O''Neil'", None, PairOpts::default());
        let opens: Vec<usize> = p.pairs.iter().map(|p| p.open).collect();
        assert_eq!(opens, vec![0, 3]);
    }

    /// `"O'Neil"` — SQL 규격에서 `"`도 문자열이라 안의 `'`는 그 문자열이 닫히며 조용히 버려진다 · 짝 없는 `'`가 남은 줄은 **줄 끝에서
    /// 재동기화**되어 다음 줄의 짝이 뒤집히지 않는다(사용자 09-23 "`'` 하나가 전체 짝 찾기를 오염" · fail-over).
    #[test]
    fn dq_string_apostrophe_and_eol_resync() {
        let sql = crate::highlight::SyntaxSpec::sql();
        assert!(!sql.strings_span_lines());
        //          0         1         2         3
        //          0123456789012345678901234567890123456
        let text = "DEFINE who = \"O'Neil\"\nSELECT 'a' || 'b';";
        let t = PairTable::build(text, Some(&sql), PairOpts::default());
        let q: Vec<(usize, usize, PairKind)> = t
            .pairs
            .iter()
            .filter(|p| p.kind.is_quote())
            .map(|p| (p.open, p.close, p.kind))
            .collect();
        assert_eq!(
            q,
            vec![
                (13, 20, PairKind::DQuote),
                (29, 31, PairKind::SQuote),
                (36, 38, PairKind::SQuote)
            ]
        );
        // 짝 없는 `'`(첫 줄) → 그 줄에서 버려지고 둘째 줄의 `'y'`·`( )`는 정상.
        let text2 = "x = 'broken\n('y')";
        let t = PairTable::build(text2, Some(&sql), PairOpts::default());
        let opens: Vec<(usize, PairKind)> = t.pairs.iter().map(|p| (p.open, p.kind)).collect();
        assert_eq!(
            opens,
            vec![(12, PairKind::Round), (13, PairKind::SQuote)],
            "둘째 줄부터 다시 코드 층"
        );
        assert!(
            t.unmatched.is_empty(),
            "버려진 `'`는 짝 없음으로도 세지 않는다"
        );
    }
}
