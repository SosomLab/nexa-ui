//! 구문 강조(09-14 사용자 요청 · Sublime Text 차용) — **데이터 주도 토크나이저** + 강조 규격 파일 + HTML 내보내기.
//!
//! - [`Highlighter`]: 편집기가 줄 단위로 부르는 포트(줄 시작 상태 `u32`를 이어 받는다 — 여러 줄 블록 주석).
//! - [`SyntaxSpec`]: 규격 하나 = 이름 · 확장자 · 키워드 · 줄/블록 주석 · 문자열 구분자. `.nexa-syntax` 텍스트 파일로
//!   기술하며(§파일 형식) 앱은 Sublime 패키지 배치(`Packages/<이름>/*.nexa-syntax`)로 **플러그인 설치**한다.
//!   정규식 기반 `.sublime-syntax` 전체 호환은 정규식 엔진(외부 크레이트 0 정책)이 필요해 후속.
//! - [`to_html`]: 강조 결과를 `<pre><span style>`로 — 서식 있는 복사(PPT 등에 색·굵기 유지).
//!
//! # 파일 형식(`.nexa-syntax`)
//! ```text
//! # 줄 첫 '#' = 주석
//! name = SQL
//! extensions = sql, ddl, dml, pks, pkb
//! case_insensitive = true
//! line_comment = --
//! block_comment = /* */
//! string = ' "
//! escape_backslash = false
//! ident_extra = _$#@
//! keywords = SELECT FROM WHERE ...      (여러 줄 반복 가능 · 공백/쉼표 구분)
//! ```

use crate::theme::{Color, Theme};
use std::collections::HashSet;

/// 토큰 종류 — 테마 색 4종 + 기본 + ★ 등급 2종(10-30 · nexa-sql T-266 Output 탭 줄 색: 오류 = danger · 경고 = warn · 읽기 전용 로그 상자가
/// 줄 단위로 쓴다 · SQL 규격은 내지 않는다).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Plain,
    Keyword,
    Str,
    Comment,
    Number,
    /// 오류 줄(테마 `danger`).
    Error,
    /// 경고 줄(테마 `warn`).
    Warn,
    /// ★ 260차(nexa-sql T-78): 자료형(`VARCHAR2` · `INT`).
    Datatype,
    /// 내장 함수·패키지(`COUNT` · `TO_CHAR`).
    Function,
    /// 바인드 변수·파라미터(`:name` · `?` · `@var` · `&var`).
    Bind,
    /// 문장 구분자(`;` · 줄에 홀로 있는 `/`·`GO`).
    Delimiter,
    /// 클라이언트/실행 명령(`EXEC` · `PRAGMA`).
    Command,
}

impl TokenKind {
    /// 테마 색 매핑.
    #[must_use]
    pub fn color(self, th: &Theme) -> Color {
        match self {
            TokenKind::Plain => th.text,
            TokenKind::Keyword => th.syn_keyword,
            TokenKind::Str => th.syn_string,
            TokenKind::Comment => th.syn_comment,
            TokenKind::Number => th.syn_number,
            TokenKind::Error => th.danger,
            TokenKind::Warn => th.warn,
            TokenKind::Datatype => th.syn_datatype,
            TokenKind::Function => th.syn_function,
            TokenKind::Bind => th.syn_bind,
            TokenKind::Delimiter => th.syn_delimiter,
            TokenKind::Command => th.syn_command,
        }
    }
}

/// 줄 단위 강조 포트. `state` = 줄 시작 상태(0 = 없음 · n = n번째 블록 주석 안) — 다음 줄로 이어진다.
/// `out` = (글자 수, 종류) 연속 스팬(줄 전체를 덮는다).
pub trait Highlighter: std::fmt::Debug {
    fn line_spans(&self, line: &str, state: &mut u32, out: &mut Vec<(usize, TokenKind)>);
    /// **구조만** — 토큰 경계와 줄 끝 상태는 [`Self::line_spans`]와 같고, 낱말의 종류(키워드 · 자료형 · 함수 · 명령)는 가리지
    /// 않아도 된다(그런 낱말은 `Plain`으로 내도 된다). 주석 · 문자열 구간과 상태만 쓰는 소비자(괄호 쌍 표)가 부른다 — 긴 한 줄을
    /// 편집할 때마다 낱말 수십만 개를 분류하지 않게(nexa-sql T-555 · 12-28). 기본 구현 = `line_spans` 그대로.
    fn structure_spans(&self, line: &str, state: &mut u32, out: &mut Vec<(usize, TokenKind)>) {
        self.line_spans(line, state, out);
    }
    /// 줄 안의 **조각**(한 구간)을 구조 스팬으로 — 쌍 표의 줄 안 체크포인트 재개가 부른다(nexa-sql T-555 사).
    /// `whole_line` = 조각이 줄 전체인가(줄 전체를 보고 정하는 판정 — 줄 구분자 — 은 참일 때만 한다). `whole_line`이 거짓인
    /// 호출은 [`Self::fragment_scan`]이 참인 강조기에만 온다. 기본 구현 = [`Self::structure_spans`].
    fn fragment_spans(
        &self,
        frag: &str,
        whole_line: bool,
        state: &mut u32,
        out: &mut Vec<(usize, TokenKind)>,
    ) {
        let _ = whole_line;
        self.structure_spans(frag, state, out);
    }
    /// 조각 스캔을 지원하는가 — 참이면: 주석 · 문자열 밖이고 바로 앞 글자가 공백 · 탭인 자리에서 상태 0으로 다시 토큰화한 결과가
    /// 줄 전체를 토큰화한 결과의 그 뒤쪽과 같다(왼쪽 문맥은 상태뿐 · 토큰이 공백을 걸치지 않는다). 줄 머리 글로 줄 전체의 종류를
    /// 정하는 강조기는 거짓(기본) — 그런 강조기에는 쌍 표가 줄 안 체크포인트를 놓지 않는다.
    fn fragment_scan(&self) -> bool {
        false
    }
    /// 줄 전체가 구분자 줄(`/` · `GO` 홀로)인가 — 줄 전체를 보아야 하는 판정이라 조각 스캔과 섞지 않는다(기본 거짓).
    fn is_delimiter_line(&self, _line: &str) -> bool {
        false
    }
    fn name(&self) -> &str;
    /// 이 구문에서 문자열 안의 **같은 인용부호 두 번**(`'O''Neil'` · `"a""b"`)이 한 글자 이스케이프인가 — 쌍 표([`super::PairTable`])가
    /// 그 자리를 문자열의 시작/끝으로 잡지 않게(nexa-sql 사용자 09-23 "SQL의 `''`는 `'` 하나를 전달하는 이스케이프 · 쌍 대상에서 제외").
    fn doubled_quote_escapes(&self) -> bool {
        false
    }
    /// 이 구문의 문자열이 줄을 넘는가 — `false`면 쌍 표가 **줄 끝에서 열린 인용부호를 버리고 다시 시작**한다(짝 찾기 fail-over ·
    /// JetBrains 렉서·Sublime 구문의 "문자열은 줄 끝에서 끝난다" 규칙 · nexa-sql 사용자 09-23 "`'` 하나가 전체 짝 찾기를 오염").
    fn strings_span_lines(&self) -> bool {
        true
    }
}

/// 강조 규격(데이터) — [`Highlighter`] 구현.
#[derive(Clone, Debug)]
pub struct SyntaxSpec {
    pub name: String,
    /// 소문자 · 점 없음.
    pub extensions: Vec<String>,
    /// `case_insensitive`면 대문자로 보관.
    pub keywords: HashSet<String>,
    pub case_insensitive: bool,
    pub line_comments: Vec<String>,
    pub block_comments: Vec<(String, String)>,
    /// 문자열 구분자(같은 문자 2개 = 이스케이프).
    pub strings: Vec<char>,
    pub escape_backslash: bool,
    /// 식별자에 허용되는 추가 문자.
    pub ident_extra: String,
    /// 숫자 리터럴을 칠하는가(`.nexa-syntax`의 `numbers = off`로 끔 · Plain Text = 끔 — 읽을거리의 버전 번호·날짜가
    /// 초록으로 칠해지던 것 · nexa-sql 사용자 09-19).
    pub numbers: bool,
    /// ★ 260차(nexa-sql T-78): 분류별 낱말 집합(키워드와 같은 대소문자 규칙) — 자료형 · 함수 · 명령(`datatypes =` · `functions =` · `commands =`).
    pub datatypes: HashSet<String>,
    pub functions: HashSet<String>,
    pub commands: HashSet<String>,
    /// 어디서나 구분자로 칠하는 토큰(`delimiters = ;`).
    pub delimiters: Vec<String>,
    /// 줄에 홀로 있을 때만 구분자(`line_delimiters = / GO` · 대소문자 규칙 적용).
    pub line_delimiters: Vec<String>,
    /// 바인드 접두 문자(`bind_prefix = : ? @ &`) — 뒤에 식별자가 오면 함께 바인드 · `?`는 홀로도.
    pub bind_prefix: Vec<char>,
}

impl SyntaxSpec {
    /// 강조 없음(Plain Text).
    #[must_use]
    pub fn plain() -> Self {
        SyntaxSpec {
            name: "Plain Text".into(),
            extensions: vec!["txt".into(), "log".into(), "md".into()],
            keywords: HashSet::new(),
            case_insensitive: false,
            line_comments: Vec::new(),
            block_comments: Vec::new(),
            strings: Vec::new(),
            escape_backslash: false,
            ident_extra: "_".into(),
            numbers: false,
            datatypes: HashSet::new(),
            functions: HashSet::new(),
            commands: HashSet::new(),
            delimiters: Vec::new(),
            line_delimiters: Vec::new(),
            bind_prefix: Vec::new(),
        }
    }

    /// 내장 SQL(Oracle·MSSQL·PostgreSQL 공통 키워드).
    #[must_use]
    pub fn sql() -> Self {
        Self::parse(SQL_SPEC).unwrap_or_else(|_| Self::plain())
    }

    /// ★ 내장 JSON(nexa-sql T-76 settings.json 내장 편집기 · `.sublime-keymap`·`.sublime-settings` 같은 JSON-with-comments 포함 · 10-30):
    /// 문자열 `"…"`(역슬래시 이스케이프) · `//`·`/* */` 주석 · 숫자 · 키워드 = `true`·`false`·`null`.
    #[must_use]
    pub fn json() -> Self {
        Self::parse(JSON_SPEC).unwrap_or_else(|_| Self::plain())
    }

    /// `.nexa-syntax` 텍스트 파싱.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut s = SyntaxSpec {
            name: String::new(),
            extensions: Vec::new(),
            keywords: HashSet::new(),
            case_insensitive: false,
            line_comments: Vec::new(),
            block_comments: Vec::new(),
            strings: Vec::new(),
            escape_backslash: false,
            ident_extra: "_".into(),
            numbers: true,
            datatypes: HashSet::new(),
            functions: HashSet::new(),
            commands: HashSet::new(),
            delimiters: Vec::new(),
            line_delimiters: Vec::new(),
            bind_prefix: Vec::new(),
        };
        let mut raw_keywords: Vec<String> = Vec::new();
        let mut raw_datatypes: Vec<String> = Vec::new();
        let mut raw_functions: Vec<String> = Vec::new();
        let mut raw_commands: Vec<String> = Vec::new();
        for (ln, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((k, v)) = line.split_once('=') else {
                return Err(format!("line {}: expected key = value", ln + 1));
            };
            let (k, v) = (k.trim(), v.trim());
            match k {
                "name" => s.name = v.to_string(),
                "extensions" => s.extensions.extend(
                    v.split(|c: char| c == ',' || c.is_whitespace())
                        .filter(|e| !e.is_empty())
                        .map(|e| e.trim_start_matches('.').to_lowercase()),
                ),
                "case_insensitive" => s.case_insensitive = matches!(v, "true" | "on" | "yes" | "1"),
                "escape_backslash" => s.escape_backslash = matches!(v, "true" | "on" | "yes" | "1"),
                "line_comment" => s.line_comments.push(v.to_string()),
                "block_comment" => {
                    let mut it = v.split_whitespace();
                    match (it.next(), it.next()) {
                        (Some(a), Some(b)) => s.block_comments.push((a.to_string(), b.to_string())),
                        _ => {
                            return Err(format!("line {}: block_comment = <open> <close>", ln + 1))
                        }
                    }
                }
                "string" => s
                    .strings
                    .extend(v.split_whitespace().filter_map(|t| t.chars().next())),
                "ident_extra" => s.ident_extra = v.to_string(),
                "numbers" => s.numbers = matches!(v, "true" | "on" | "yes" | "1"),
                "keywords" => raw_keywords.extend(words(v)),
                "datatypes" => raw_datatypes.extend(words(v)),
                "functions" => raw_functions.extend(words(v)),
                "commands" => raw_commands.extend(words(v)),
                "delimiters" => s
                    .delimiters
                    .extend(v.split_whitespace().map(str::to_string)),
                "line_delimiters" => s
                    .line_delimiters
                    .extend(v.split_whitespace().map(str::to_string)),
                "bind_prefix" => s
                    .bind_prefix
                    .extend(v.split_whitespace().filter_map(|t| t.chars().next())),
                other => return Err(format!("line {}: unknown key '{other}'", ln + 1)),
            }
        }
        if s.name.is_empty() {
            return Err("missing 'name'".into());
        }
        let ci = s.case_insensitive;
        let fold = |v: Vec<String>| -> HashSet<String> {
            v.into_iter()
                .map(|k| if ci { k.to_uppercase() } else { k })
                .collect()
        };
        s.keywords = fold(raw_keywords);
        s.datatypes = fold(raw_datatypes);
        s.functions = fold(raw_functions);
        s.commands = fold(raw_commands);
        if ci {
            for d in &mut s.line_delimiters {
                *d = d.to_uppercase();
            }
        }
        Ok(s)
    }

    fn is_ident_start(&self, c: char) -> bool {
        c.is_alphabetic() || self.ident_extra.contains(c)
    }

    fn is_ident(&self, c: char) -> bool {
        c.is_alphanumeric() || self.ident_extra.contains(c)
    }

    fn is_keyword(&self, word: &str) -> bool {
        if self.keywords.is_empty() {
            return false;
        }
        if self.case_insensitive {
            self.keywords.contains(&word.to_uppercase())
        } else {
            self.keywords.contains(word)
        }
    }

    /// ★ 260차: 낱말 → 종류(키워드 > 자료형 > 함수 > 명령 > 보통 · 대소문자 규칙은 집합 쪽에 맞춰 둠).
    fn word_kind(&self, word: &str) -> TokenKind {
        if self.is_keyword(word) {
            return TokenKind::Keyword;
        }
        let key = if self.case_insensitive {
            word.to_uppercase()
        } else {
            word.to_string()
        };
        if self.datatypes.contains(&key) {
            TokenKind::Datatype
        } else if self.functions.contains(&key) {
            TokenKind::Function
        } else if self.commands.contains(&key) {
            TokenKind::Command
        } else {
            TokenKind::Plain
        }
    }

    /// 줄이 통째로 줄 구분자(`/` · `GO`)인가.
    fn is_line_delimiter(&self, line: &str) -> bool {
        if self.line_delimiters.is_empty() {
            return false;
        }
        let t = line.trim();
        if t.is_empty() {
            return false;
        }
        // 구분자보다 훨씬 긴 줄은 대문자로 바꿔 보지 않는다(긴 한 줄을 통째로 복사하지 않게) — 대문자 변환은 바이트 수를 줄일 수
        //   있으므로(예: `ı` 2바이트 → `I` 1바이트 · 많아야 1/3) 가장 긴 구분자의 4배를 넘을 때만 거른다 = 결과는 같다.
        let longest = self
            .line_delimiters
            .iter()
            .map(String::len)
            .max()
            .unwrap_or(0);
        if t.len() > longest * 4 {
            return false;
        }
        let t = if self.case_insensitive {
            t.to_uppercase()
        } else {
            t.to_string()
        };
        self.line_delimiters.contains(&t)
    }
}

/// `keywords =` 류 값 → 낱말(쉼표·공백 구분).
fn words(v: &str) -> impl Iterator<Item = String> + '_ {
    v.split(|c: char| c == ',' || c.is_whitespace())
        .filter(|e| !e.is_empty())
        .map(str::to_string)
}

fn starts_with_at(chars: &[char], i: usize, pat: &str) -> bool {
    for (j, pc) in (i..).zip(pat.chars()) {
        if chars.get(j) != Some(&pc) {
            return false;
        }
    }
    true
}

fn push_span(out: &mut Vec<(usize, TokenKind)>, n: usize, k: TokenKind) {
    if n == 0 {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.1 == k {
            last.0 += n;
            return;
        }
    }
    out.push((n, k));
}

impl Highlighter for SyntaxSpec {
    fn name(&self) -> &str {
        &self.name
    }

    /// 규격이 문자열 구분자를 정의하면 두 번 = 이스케이프(`strings` 필드 규약 · SQL `''` · `""`).
    fn doubled_quote_escapes(&self) -> bool {
        !self.strings.is_empty()
    }
    /// 규격의 문자열 토큰은 줄 단위(`line_spans`가 줄마다 새로 시작 · 상태는 블록 주석만 이어진다).
    fn strings_span_lines(&self) -> bool {
        false
    }

    fn line_spans(&self, line: &str, state: &mut u32, out: &mut Vec<(usize, TokenKind)>) {
        self.spans_impl(line, state, out, true, true);
    }
    fn structure_spans(&self, line: &str, state: &mut u32, out: &mut Vec<(usize, TokenKind)>) {
        self.spans_impl(line, state, out, false, true);
    }
    fn fragment_spans(
        &self,
        frag: &str,
        whole_line: bool,
        state: &mut u32,
        out: &mut Vec<(usize, TokenKind)>,
    ) {
        self.spans_impl(frag, state, out, false, whole_line);
    }
    /// 규격의 기호 자료(주석 시작 · 끝 · 줄 주석 · 구분자 · 문자열 · 식별자 추가 글자 · 바인드 접두) 어디에도 공백류가 없을 때만 —
    /// 있으면 기호가 공백 경계를 걸칠 수 있다(예: 공백을 품은 줄 주석 기호). 빈 기호(어디서나 맞는다)도 거짓.
    fn fragment_scan(&self) -> bool {
        let clean = |t: &str| !t.is_empty() && !t.chars().any(char::is_whitespace);
        self.line_comments.iter().all(|t| clean(t))
            && self
                .block_comments
                .iter()
                .all(|(a, b)| clean(a) && clean(b))
            && self.delimiters.iter().all(|t| clean(t))
            && !self.strings.iter().any(|c| c.is_whitespace())
            && !self.bind_prefix.iter().any(|c| c.is_whitespace())
            && !self.ident_extra.chars().any(char::is_whitespace)
    }
    fn is_delimiter_line(&self, line: &str) -> bool {
        self.is_line_delimiter(line)
    }
}

impl SyntaxSpec {
    /// 줄 하나의 토큰 — `classify`가 거짓이면 낱말의 종류를 가리지 않고 `Plain`으로 낸다(경계 · 상태 전이는 같은 코드 · 낱말의
    /// 종류는 어떤 상태 전이에도 쓰이지 않는다).
    fn spans_impl(
        &self,
        line: &str,
        state: &mut u32,
        out: &mut Vec<(usize, TokenKind)>,
        classify: bool,
        whole_line: bool,
    ) {
        let chars: Vec<char> = line.chars().collect();
        let n = chars.len();
        let mut i = 0;
        // 이어지는 블록 주석
        if *state > 0 {
            let idx = (*state - 1) as usize;
            let close = self
                .block_comments
                .get(idx)
                .map(|b| b.1.clone())
                .unwrap_or_default();
            let mut j = i;
            let mut closed = false;
            while j < n {
                if !close.is_empty() && starts_with_at(&chars, j, &close) {
                    j += close.chars().count();
                    closed = true;
                    break;
                }
                j += 1;
            }
            push_span(out, j - i, TokenKind::Comment);
            i = j;
            if closed {
                *state = 0;
            } else {
                return;
            }
        }
        // ★ 260차: 줄에 홀로 있는 구분자(`/` · `GO`) = 줄 전체를 구분자로.
        //   줄 전체를 보는 판정이라 줄의 조각(`whole_line` 거짓)에서는 하지 않는다 — 조각 "GO" + 공백은 구분자 줄이 아니다.
        if i == 0 && whole_line && self.is_line_delimiter(line) {
            push_span(out, n, TokenKind::Delimiter);
            return;
        }
        'outer: while i < n {
            let c = chars[i];
            // 줄 주석
            for lc in &self.line_comments {
                if starts_with_at(&chars, i, lc) {
                    push_span(out, n - i, TokenKind::Comment);
                    i = n;
                    continue 'outer;
                }
            }
            // 블록 주석
            for (bi, (open, close)) in self.block_comments.iter().enumerate() {
                if starts_with_at(&chars, i, open) {
                    let mut j = i + open.chars().count();
                    let mut closed = false;
                    while j < n {
                        if starts_with_at(&chars, j, close) {
                            j += close.chars().count();
                            closed = true;
                            break;
                        }
                        j += 1;
                    }
                    push_span(out, j - i, TokenKind::Comment);
                    i = j;
                    if !closed {
                        *state = (bi + 1) as u32;
                        return;
                    }
                    continue 'outer;
                }
            }
            // 문자열
            if self.strings.contains(&c) {
                let q = c;
                let mut j = i + 1;
                while j < n {
                    if self.escape_backslash && chars[j] == '\\' {
                        j += 2;
                        continue;
                    }
                    if chars[j] == q {
                        if chars.get(j + 1) == Some(&q) {
                            j += 2;
                            continue;
                        }
                        j += 1;
                        break;
                    }
                    j += 1;
                }
                let j = j.min(n);
                push_span(out, j - i, TokenKind::Str);
                i = j;
                continue;
            }
            // ★ 260차: 구분자(`;`) — 어디서나.
            for d in &self.delimiters {
                if starts_with_at(&chars, i, d) {
                    let len = d.chars().count();
                    push_span(out, len, TokenKind::Delimiter);
                    i += len;
                    continue 'outer;
                }
            }
            // ★ 260차: 바인드(`:name` · `@var` · `&var` · 홀로 `?`) — 식별자보다 먼저(`@`가 ident_extra여도 바인드로).
            //   `::`(PostgreSQL 캐스트)·`:=`(PL/SQL 대입)는 바인드가 아니다.
            let pg_cast =
                c == ':' && (chars.get(i + 1) == Some(&':') || (i > 0 && chars[i - 1] == ':'));
            if self.bind_prefix.contains(&c) && !pg_cast {
                let next_ident = chars.get(i + 1).is_some_and(|&d| self.is_ident_start(d));
                if next_ident {
                    let mut j = i + 1;
                    while j < n && self.is_ident(chars[j]) {
                        j += 1;
                    }
                    push_span(out, j - i, TokenKind::Bind);
                    i = j;
                    continue;
                }
                if c == '?' {
                    push_span(out, 1, TokenKind::Bind);
                    i += 1;
                    continue;
                }
            }
            // 숫자
            if self.numbers
                && (c.is_ascii_digit()
                    || (c == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit)))
            {
                let mut j = i + 1;
                while j < n
                    && (chars[j].is_ascii_alphanumeric() || chars[j] == '.' || chars[j] == '_')
                {
                    j += 1;
                }
                push_span(out, j - i, TokenKind::Number);
                i = j;
                continue;
            }
            // 식별자/키워드
            if self.is_ident_start(c) {
                let mut j = i + 1;
                while j < n && self.is_ident(chars[j]) {
                    j += 1;
                }
                let k = if classify {
                    let word: String = chars[i..j].iter().collect();
                    self.word_kind(&word)
                } else {
                    TokenKind::Plain
                };
                push_span(out, j - i, k);
                i = j;
                continue;
            }
            push_span(out, 1, TokenKind::Plain);
            i += 1;
        }
    }
}

fn html_escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
}

fn hex(c: Color) -> String {
    format!("#{:06X}", c.0 & 0x00FF_FFFF)
}

/// 강조 결과를 HTML 조각으로(`<pre>` 하나 · 키워드 굵게 · 테마 색) — 서식 있는 복사용.
#[must_use]
pub fn to_html(
    text: &str,
    hl: &dyn Highlighter,
    th: &Theme,
    font_family: &str,
    font_px: i32,
) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    out.push_str(&format!(
        "<pre style=\"font-family:{font_family},monospace;font-size:{font_px}px;color:{};background:{};margin:0;white-space:pre\">",
        hex(th.text),
        hex(th.panel_bg)
    ));
    let mut state = 0u32;
    let mut spans = Vec::new();
    for (li, line) in text.split('\n').enumerate() {
        if li > 0 {
            out.push('\n');
        }
        spans.clear();
        hl.line_spans(line, &mut state, &mut spans);
        let chars: Vec<char> = line.chars().collect();
        let mut ci = 0;
        for (n, k) in &spans {
            let seg: String = chars[ci..(ci + n).min(chars.len())].iter().collect();
            ci += n;
            match k {
                TokenKind::Plain => html_escape(&seg, &mut out),
                TokenKind::Keyword => {
                    out.push_str(&format!(
                        "<span style=\"color:{};font-weight:bold\">",
                        hex(k.color(th))
                    ));
                    html_escape(&seg, &mut out);
                    out.push_str("</span>");
                }
                _ => {
                    out.push_str(&format!("<span style=\"color:{}\">", hex(k.color(th))));
                    html_escape(&seg, &mut out);
                    out.push_str("</span>");
                }
            }
        }
    }
    out.push_str("</pre>");
    out
}

/// 내장 SQL 규격 — 앱은 같은 형식의 파일을 `Packages/`에 두어 확장한다.
pub const SQL_SPEC: &str = r#"
name = SQL
extensions = sql, ddl, dml, pks, pkb, pls, plsql, prc, fnc, trg, vw, tsql, psql
case_insensitive = true
line_comment = --
block_comment = /* */
string = ' "
escape_backslash = false
ident_extra = _$#@
keywords = SELECT FROM WHERE AND OR NOT IN IS NULL LIKE BETWEEN EXISTS AS ON JOIN INNER LEFT RIGHT FULL OUTER CROSS NATURAL USING
keywords = GROUP BY HAVING ORDER ASC DESC LIMIT OFFSET FETCH FIRST NEXT ROWS ONLY TOP DISTINCT ALL UNION INTERSECT EXCEPT MINUS
keywords = INSERT INTO VALUES UPDATE SET DELETE MERGE MATCHED THEN WHEN CASE ELSE END IF ELSIF ELSEIF LOOP WHILE FOR RETURN RETURNING
keywords = CREATE ALTER DROP TABLE VIEW INDEX SEQUENCE SYNONYM TRIGGER PROCEDURE FUNCTION PACKAGE BODY TYPE SCHEMA DATABASE USER ROLE GRANT REVOKE
keywords = PRIMARY KEY FOREIGN REFERENCES UNIQUE CHECK DEFAULT CONSTRAINT CASCADE TRUNCATE RENAME TO ADD COLUMN MODIFY REPLACE TEMPORARY TEMP
keywords = BEGIN DECLARE EXCEPTION RAISE COMMIT ROLLBACK SAVEPOINT TRANSACTION WITH RECURSIVE OVER PARTITION WINDOW ROWNUM ROWID
keywords = TRUE FALSE CURSOR OPEN CLOSE INTO OUT INOUT ROWTYPE AUTONOMOUS_TRANSACTION
functions = CAST CONVERT COALESCE NVL NVL2 DECODE NULLIF IFNULL ISNULL COUNT SUM AVG MIN MAX ROUND TRUNC SUBSTR SUBSTRING INSTR LENGTH LEN TRIM LTRIM RTRIM UPPER LOWER
functions = TO_CHAR TO_DATE TO_NUMBER SYSDATE SYSTIMESTAMP GETDATE NOW CURRENT_DATE CURRENT_TIMESTAMP EXTRACT DATEADD DATEDIFF
datatypes = INT INTEGER BIGINT SMALLINT NUMBER NUMERIC DECIMAL FLOAT REAL DOUBLE PRECISION VARCHAR VARCHAR2 NVARCHAR NVARCHAR2 CHAR NCHAR TEXT CLOB BLOB DATE TIMESTAMP TIME BOOLEAN BOOL BIT SERIAL
commands = EXEC EXECUTE IMMEDIATE PRAGMA GO
delimiters = ;
line_delimiters = / GO
bind_prefix = : ? @ &
"#;

/// ★ 내장 JSON 규격(10-30 · nexa-sql T-76): 설정 파일·Sublime 패키지 파일(주석 허용 JSON).
pub const JSON_SPEC: &str = r#"
name = JSON
extensions = json, jsonc, sublime-keymap, sublime-settings, sublime-menu, sublime-commands, nexa-settings
case_insensitive = false
line_comment = //
block_comment = /* */
string = "
escape_backslash = true
ident_extra = _
numbers = true
keywords = true false null
"#;

#[cfg(test)]
mod tests {
    /// ★ T-555(12-28): `structure_spans`는 `line_spans`와 토큰 경계 · 줄 끝 상태가 같고 낱말 종류만 `Plain`이다 — 난수 줄(주석 ·
    /// 문자열 · 구분자 줄 · 바인드 · 숫자 · 한글 · 여러 줄 상태)을 규격 여럿에 돌려 대조한다.
    #[test]
    fn structure_spans_match_line_spans_except_word_kinds() {
        fn rng(seed: &mut u64) -> u64 {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            *seed
        }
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
        let pieces = [
            "select",
            "FROM",
            "varchar2",
            "count",
            "go",
            "GO",
            "/",
            "delimiter",
            " ",
            " ",
            "\t",
            "/*",
            "*/",
            "{-",
            "-}",
            "--",
            "#",
            "'",
            "''",
            "\"",
            "`",
            "\\",
            "(",
            ")",
            "[",
            "]",
            "{",
            "}",
            ";",
            ":name",
            "::",
            ":=",
            "@v",
            "&x",
            "?",
            "$tag$",
            "q'[",
            "N'",
            "E'",
            "12.5",
            ".5",
            "1e3",
            "값",
            "한글_이름",
            "ı",
            "ß",
            "x1",
            ",",
            "=",
            "*",
            "-",
            ".",
        ];
        let coarse = |spans: &[(usize, TokenKind)]| {
            let mut out: Vec<(usize, TokenKind)> = Vec::new();
            for &(n, k) in spans {
                let k = match k {
                    TokenKind::Keyword
                    | TokenKind::Datatype
                    | TokenKind::Function
                    | TokenKind::Command => TokenKind::Plain,
                    k => k,
                };
                push_span(&mut out, n, k);
            }
            out
        };
        for spec in [
            SyntaxSpec::sql(),
            SyntaxSpec::json(),
            SyntaxSpec::plain(),
            alt,
            cs,
        ] {
            let mut seed = 0x9E37_79B9_7F4A_7C15u64 ^ spec.name.len() as u64;
            let (mut st_full, mut st_coarse) = (0u32, 0u32);
            let mut classified = 0usize;
            for row in 0..4_000 {
                // 열에 하나는 긴 줄(띠 문턱 4096바이트를 넘는다) · 가끔 구분자만 있는 줄.
                let n = match rng(&mut seed) % 10 {
                    0 => 1_500,
                    1 => 1,
                    _ => rng(&mut seed) % 24,
                };
                let mut line = String::new();
                for _ in 0..n {
                    line.push_str(pieces[(rng(&mut seed) as usize) % pieces.len()]);
                }
                let (mut full, mut fast) = (Vec::new(), Vec::new());
                spec.line_spans(&line, &mut st_full, &mut full);
                spec.structure_spans(&line, &mut st_coarse, &mut fast);
                assert_eq!(st_full, st_coarse, "{} row {row}: {line:?}", spec.name);
                assert_eq!(coarse(&full), fast, "{} row {row}: {line:?}", spec.name);
                classified += full
                    .iter()
                    .filter(|s| {
                        matches!(
                            s.1,
                            TokenKind::Keyword | TokenKind::Datatype | TokenKind::Function
                        )
                    })
                    .count();
            }
            // 재료가 실제로 분류를 탔는지(SQL 계열) — 대조가 빈말이 아니게.
            if !spec.keywords.is_empty() && !spec.name.eq_ignore_ascii_case("json") {
                assert!(classified > 100, "{} classified {classified}", spec.name);
            }
        }
    }

    use super::*;

    /// ★ JSON 규격(10-30 · nexa-sql T-76): 문자열(역슬래시 이스케이프) · `//` 주석 · 숫자 · true/false/null · 대소문자 구분.
    #[test]
    fn json_spec_tokens() {
        let j = SyntaxSpec::json();
        assert_eq!(j.name, "JSON");
        assert!(j.extensions.iter().any(|e| e == "sublime-keymap"));
        let mut st = 0;
        let v = spans(&j, r#"{"a\"b": true, "n": 12} // c"#, &mut st);
        let kinds: Vec<TokenKind> = v.iter().map(|(_, k)| *k).collect();
        assert!(kinds.contains(&TokenKind::Str));
        assert!(kinds.contains(&TokenKind::Keyword), "true");
        assert!(kinds.contains(&TokenKind::Number), "12");
        assert_eq!(kinds.last(), Some(&TokenKind::Comment), "// c");
        // 이스케이프된 따옴표는 문자열을 끝내지 않는다 → 첫 문자열 스팬이 `"a\"b"` 전체(6글자).
        let first_str = v
            .iter()
            .find(|(_, k)| *k == TokenKind::Str)
            .map(|(n, _)| *n);
        assert_eq!(first_str, Some(6));
        let v = spans(&j, "TRUE", &mut st);
        assert_eq!(v[0].1, TokenKind::Plain, "대소문자 구분");
    }

    fn spans(spec: &SyntaxSpec, line: &str, state: &mut u32) -> Vec<(usize, TokenKind)> {
        let mut out = Vec::new();
        spec.line_spans(line, state, &mut out);
        out
    }

    /// Plain Text = 숫자도 칠하지 않는다 · 규격 파일은 `numbers = off`로 끈다(기본 켬).
    #[test]
    fn plain_text_has_no_number_tokens() {
        let mut st = 0;
        let s = spans(&SyntaxSpec::plain(), "Rainbow Pairs 1.0.0 and 42", &mut st);
        assert!(s.iter().all(|(_, k)| *k == TokenKind::Plain), "{s:?}");
        let off = SyntaxSpec::parse("name = X\nnumbers = off").unwrap();
        let on = SyntaxSpec::parse("name = Y").unwrap();
        assert!(!off.numbers && on.numbers);
    }

    #[test]
    fn sql_keywords_strings_comments() {
        let sql = SyntaxSpec::sql();
        let mut st = 0;
        let s = spans(&sql, "select 'a''b' -- hi", &mut st);
        assert_eq!(s[0], (6, TokenKind::Keyword));
        assert_eq!(s[1], (1, TokenKind::Plain));
        assert_eq!(s[2], (6, TokenKind::Str));
        assert_eq!(s.last().copied(), Some((5, TokenKind::Comment)));
        assert_eq!(st, 0);
    }

    /// ★ 260차(T-78): 분류 5종 — 함수 · 자료형 · 바인드(`:id` · `?` · `@v`) · 구분자(`;` · 줄 단독 `/`·`GO`) · 명령 · 키워드 우선.
    #[test]
    fn sql_token_classes() {
        let sql = SyntaxSpec::sql();
        let mut st = 0;
        let kinds = |line: &str| -> Vec<(usize, TokenKind)> { spans(&sql, line, &mut 0) };
        let s = kinds("SELECT COUNT(*) FROM t WHERE id = :id AND n = ? AND v = @v;");
        assert_eq!(s[0], (6, TokenKind::Keyword));
        assert_eq!(s[2], (5, TokenKind::Function), "{s:?}");
        assert!(s.contains(&(3, TokenKind::Bind)), ":id · {s:?}");
        assert!(s.contains(&(1, TokenKind::Bind)), "? · {s:?}");
        assert!(s.contains(&(2, TokenKind::Bind)), "@v · {s:?}");
        assert_eq!(s.last().copied(), Some((1, TokenKind::Delimiter)));
        let s = kinds("CREATE TABLE t (a VARCHAR2(10), b INT)");
        assert!(
            s.contains(&(8, TokenKind::Datatype)) && s.contains(&(3, TokenKind::Datatype)),
            "{s:?}"
        );
        assert_eq!(kinds("  /  "), vec![(5, TokenKind::Delimiter)]);
        assert_eq!(kinds("go"), vec![(2, TokenKind::Delimiter)]);
        let s = kinds("EXEC p(1)");
        assert_eq!(s[0], (4, TokenKind::Command));
        // 블록 주석 이어짐 속에서는 줄 구분자가 아니다.
        let _ = spans(&sql, "x /* open", &mut st);
        let s = spans(&sql, "/", &mut st);
        assert_eq!(s[0].1, TokenKind::Comment);
        // 스펙 키 파싱.
        let p = SyntaxSpec::parse("name = X\ncase_insensitive = true\ndatatypes = int\nfunctions = f\ncommands = go\ndelimiters = ;\nline_delimiters = go\nbind_prefix = :").unwrap();
        assert!(
            p.datatypes.contains("INT") && p.functions.contains("F") && p.commands.contains("GO")
        );
        assert_eq!(p.line_delimiters, vec!["GO".to_string()]);
        assert_eq!(p.bind_prefix, vec![':']);
    }

    #[test]
    fn block_comment_spans_lines() {
        let sql = SyntaxSpec::sql();
        let mut st = 0;
        let s = spans(&sql, "x /* open", &mut st);
        assert_eq!(st, 1);
        assert_eq!(s.last().copied(), Some((7, TokenKind::Comment)));
        let s = spans(&sql, "still */ 42", &mut st);
        assert_eq!(st, 0);
        assert_eq!(s[0], (8, TokenKind::Comment));
        assert_eq!(s.last().copied(), Some((2, TokenKind::Number)));
    }

    #[test]
    fn spans_cover_whole_line() {
        let sql = SyntaxSpec::sql();
        let line = "SELECT a.b, 1.5e3, \"q\" FROM t WHERE x=1;";
        let mut st = 0;
        let s = spans(&sql, line, &mut st);
        let total: usize = s.iter().map(|x| x.0).sum();
        assert_eq!(total, line.chars().count());
    }

    #[test]
    fn parse_rejects_unknown_key() {
        assert!(SyntaxSpec::parse("name = X\nfoo = 1").is_err());
        assert!(SyntaxSpec::parse("extensions = x").is_err());
        let ok = SyntaxSpec::parse("name = Ini\nextensions = .ini, cfg\nline_comment = ;").unwrap();
        assert_eq!(ok.extensions, vec!["ini", "cfg"]);
    }

    #[test]
    fn html_has_bold_keyword() {
        let sql = SyntaxSpec::sql();
        let h = to_html("select 1 -- c", &sql, &Theme::light(), "Consolas", 14);
        assert!(h.contains("font-weight:bold\">select</span>"));
        let esc = to_html("a<b", &sql, &Theme::light(), "Consolas", 14);
        assert!(esc.contains("a&lt;b"));
    }
}
