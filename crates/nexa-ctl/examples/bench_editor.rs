//! 편집기 페인트·캐럿 이동 벤치(nexa-sql 사용자 09-19 "커서 이동이 느린 것 같다" 실측용).
//! `cargo run --release -p nexa-ctl --example bench_editor [lines]` — 2 MB급 본문을 멀티라인 TextBox에 넣고
//! `BENCH_LONGLINE=1` = 긴 한 줄(2 MB · ASCII · 한글 섞임)의 타이핑 · IME 조합 · 깜빡임 페인트와 줄 전체 측정 · 복사 값.
//! ① 오프스크린 페인트 30회 평균 ② ↓ 키 100회 평균 ③ Home/End 100회 평균 ④ text()+collect 1회를 ms로 찍는다.
use nexa_ctl::controls::TextBox;
use nexa_ctl::event::{InputEvent, Key};
use nexa_ctl::geom::Rect;
use nexa_ctl::raster::RasterCtx;
use nexa_ctl::theme::{FontPrefs, SlotFont, Theme};
use nexa_ctl::widget::{Invalidations, Widget};
use nexa_ctl::Control;
use nexa_gfx::Surface;
use std::time::Instant;

fn main() {
    // `BENCH_LONGLINE=1` = 긴 **한 줄**(줄바꿈 없는 2 MB) 타이핑 · 조합의 몫 분해(nexa-sql T-555 · 12-28) — 아래 함수만 돌고 끝낸다.
    if std::env::var_os("BENCH_LONGLINE").is_some() {
        long_line_bench();
        return;
    }
    let lines: usize = std::env::args()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(20_000);
    let mut text = String::new();
    // `BENCH_ASCII=1` = 한글 없는 본문(덤프·마이그레이션 SQL의 보통 모습 — 고정폭 지름길이 듣는 경우).
    let ascii = std::env::var_os("BENCH_ASCII").is_some();
    // `BENCH_PARENS=1` = 줄마다 괄호 쌍을 섞는다(괄호 표 비용 측정 · T-145 — 기본 본문엔 괄호가 없어 바닥값만 잡힌다).
    let parens = std::env::var_os("BENCH_PARENS").is_some();
    for i in 0..lines {
        if ascii {
            text.push_str(&format!(
                "SELECT COL_{} AS C{i}, 'plain ascii text {i}' AS K, SYSDATE FROM DUAL WHERE ROWNUM <= {} AND 1=1;
",
                i % 97,
                i % 50
            ));
            continue;
        }
        text.push_str(&format!(
            "SELECT COL_{} AS C{i}, '한글 문자열 {i}' AS K, SYSDATE FROM DUAL WHERE ROWNUM <= {} AND 1=1;\n",
            i % 97,
            i % 50
        ));
    }
    let text = if parens {
        text.replace("AND 1=1;", "AND (A IN (1, 2) OR (B = 'x' AND (C > 0)));")
    } else {
        text
    };
    println!("text: {} bytes · {} lines", text.len(), lines);
    // 괄호 표 직접 측정(T-145 · 10-26): 전체 스캔 ↔ 마지막 줄/중간 줄 편집 뒤 증분 재스캔(SQL 강조기).
    if parens {
        use nexa_ctl::controls::pairs::{PairOpts, PairTable};
        let spec = nexa_ctl::SyntaxSpec::sql();
        let t = Instant::now();
        let table = PairTable::build(&text, Some(&spec), PairOpts::default());
        println!(
            "pairs full build: {:.3} ms ({} pairs · {} checkpoints)",
            t.elapsed().as_secs_f64() * 1000.0,
            table.len(),
            table.checkpoint_count()
        );
        for (label, line) in [
            ("last line", lines - 1),
            ("middle", lines / 2),
            ("first line", 0),
        ] {
            let t = Instant::now();
            for _ in 0..20 {
                let _ = table.rebuild(&text, Some(&spec), PairOpts::default(), line);
            }
            println!(
                "pairs rebuild from {label}: {:.3} ms",
                t.elapsed().as_secs_f64() * 1000.0 / 20.0
            );
        }
    }
    let Some(mono) = nexa_font::mono_font(None) else {
        eprintln!("no mono font");
        return;
    };
    let (w, h) = (1600usize, 1000usize);
    let mut buf = vec![0u32; w * h];
    let theme = Theme::default();
    let mut tb = TextBox::new("").with_multiline();
    let mut inv = Invalidations::default();
    tb.set_bounds(Rect::new(0, 0, w as i32, h as i32), &mut inv);
    tb.set_focused(true);
    // `BENCH_PREPARED=1` = 작업 스레드가 미리 준비한 본문을 옮겨 넣는 길(nexa-sql 큰 파일 적재) — UI 스레드 몫만 잰다.
    if std::env::var_os("BENCH_PREPARED").is_some() {
        let t_prep = Instant::now();
        let prep = nexa_ctl::PreparedText::new(text.clone());
        println!(
            "PreparedText::new (worker thread): {:.1} ms",
            t_prep.elapsed().as_secs_f64() * 1000.0
        );
        let t_set = Instant::now();
        tb.set_prepared(prep);
        println!(
            "set_prepared (UI thread): {:.3} ms",
            t_set.elapsed().as_secs_f64() * 1000.0
        );
    } else {
        let t_set = Instant::now();
        tb.set_text(&text);
        println!("set_text: {:.1} ms", t_set.elapsed().as_secs_f64() * 1000.0);
    }
    let prefs = FontPrefs {
        base: SlotFont {
            size: 14.0,
            bold: false,
            italic: false,
        },
        ..FontPrefs::default()
    };
    let paint = |tb: &TextBox, buf: &mut [u32]| {
        let mut s = Surface::new(buf, w, h);
        let mut dc = RasterCtx::new(&mut s, &mono.font, 1.0).with_fonts(prefs);
        tb.paint(&mut dc, &theme);
    };
    // 앱과 같은 구성(nexa-sql 09-19 "기능을 켠 실제 비용"): 둘째 인자 = 켤 기능(쉼표 · all = 전부).
    //   hl = SQL 구문 · ln = 줄번호+변경 띠 · base = 줄 변경 기준선 · mm = 미니맵 · occ = 선택어 강조 · br = 괄호 짝
    let feats = std::env::args().nth(2).unwrap_or_default();
    let on = |f: &str| feats == "all" || feats.split(',').any(|x| x == f);
    if on("hl") {
        tb.set_highlighter(Some(std::rc::Rc::new(nexa_ctl::SyntaxSpec::sql())));
    }
    if on("ln") {
        tb.set_line_numbers(true);
        tb.set_gutter_marks(true);
    }
    if on("base") {
        tb.set_baseline(Some(&text));
    }
    if on("mm") {
        tb.set_minimap(true);
    }
    if on("occ") {
        tb.set_occurrence_highlight(true);
    }
    if on("br") {
        tb.set_bracket_opts(nexa_ctl::BracketOpts::default());
    }
    println!(
        "features: {}",
        if feats.is_empty() { "(none)" } else { &feats }
    );
    // 워밍업(글리프 캐시) = **첫 페인트**(본문 스냅샷 · 행 해시 · 행 폭을 처음 만든다 — 큰 파일 열기 시간의 대부분).
    let t_first = Instant::now();
    paint(&tb, &mut buf);
    println!(
        "first paint: {:.1} ms",
        t_first.elapsed().as_secs_f64() * 1000.0
    );
    let t = Instant::now();
    for _ in 0..30 {
        paint(&tb, &mut buf);
    }
    println!(
        "paint avg: {:.2} ms",
        t.elapsed().as_secs_f64() * 1000.0 / 30.0
    );
    let key = |k| InputEvent::Key {
        key: k,
        shift: false,
        primary: false,
    };
    tb.select_range(0, 0, &mut inv);
    let t = Instant::now();
    for _ in 0..100 {
        tb.on_event(&key(Key::Down), &mut inv);
    }
    println!(
        "Down ×100 avg: {:.3} ms",
        t.elapsed().as_secs_f64() * 1000.0 / 100.0
    );
    let t = Instant::now();
    for _ in 0..50 {
        tb.on_event(&key(Key::End), &mut inv);
        tb.on_event(&key(Key::Home), &mut inv);
    }
    println!(
        "Home/End ×100 avg: {:.3} ms",
        t.elapsed().as_secs_f64() * 1000.0 / 100.0
    );
    let t = Instant::now();
    let s = tb.text();
    let n = s.chars().count();
    println!(
        "text()+count once: {:.3} ms ({n} chars)",
        t.elapsed().as_secs_f64() * 1000.0
    );
    // 드래그 선택 — 편집기 **왼쪽 밖**에서 위아래로(nexa-sql 09-21: 종전에는 사건마다 본문 전체를 문자열로 떠 개행을 셌고
    // y를 무시하고 한 글자씩만 움직였다). 사건 하나 = 마우스 이동 하나.
    paint(&tb, &mut buf);
    tb.on_event(
        &InputEvent::MouseDown {
            x: 200,
            y: 100,
            shift: false,
            primary: false,
        },
        &mut inv,
    );
    let t = Instant::now();
    for i in 0..200 {
        tb.on_event(
            &InputEvent::MouseMove {
                x: -300,
                y: 40 + (i % 30) * 15,
            },
            &mut inv,
        );
    }
    let per = t.elapsed().as_secs_f64() * 1000.0 / 200.0;
    tb.on_event(&InputEvent::MouseUp { x: -300, y: 100 }, &mut inv);
    println!("drag outside-left ×200 avg: {per:.3} ms/move");
    // 페인트 + Down 을 섞은 "키 하나당" 비용(실제 프레임 = on_event + paint).
    let t = Instant::now();
    for _ in 0..20 {
        tb.on_event(&key(Key::Down), &mut inv);
        paint(&tb, &mut buf);
    }
    println!(
        "Down+paint avg: {:.2} ms",
        t.elapsed().as_secs_f64() * 1000.0 / 20.0
    );
    // 글자 입력 + 페인트(세대가 바뀌는 프레임 = 캐시를 다시 만드는 비용) — 파일 끝 / 파일 처음.
    for (label, at) in [("end", usize::MAX), ("start", 0usize)] {
        let n = tb.text().chars().count();
        let pos = at.min(n);
        tb.select_range(pos, pos, &mut inv);
        paint(&tb, &mut buf);
        let (mut ev_ms, mut paint_ms) = (0.0f64, 0.0f64);
        let t = Instant::now();
        for _ in 0..20 {
            let t1 = Instant::now();
            tb.on_event(&InputEvent::Char { c: 'x', now_ms: 0 }, &mut inv);
            ev_ms += t1.elapsed().as_secs_f64() * 1000.0;
            let t2 = Instant::now();
            paint(&tb, &mut buf);
            paint_ms += t2.elapsed().as_secs_f64() * 1000.0;
        }
        println!(
            "  on_event {:.2} ms · paint {:.2} ms",
            ev_ms / 20.0,
            paint_ms / 20.0
        );
        println!(
            "type+paint at {label} avg: {:.2} ms",
            t.elapsed().as_secs_f64() * 1000.0 / 20.0
        );
    }
    let (scanned, measured) = tb.paint_work();
    println!(
        "paint work total: hl rows {scanned} · measured rows {measured} · approx {:.1} MB",
        tb.approx_bytes() as f64 / 1048576.0
    );
}

/// 긴 한 줄의 몫 분해(nexa-sql T-555): 캐럿 자리 셋(앞 · 가운데 · 끝)에서 ① 그대로 다시 그리기(= 캐럿 깜빡임) ② 한 글자 입력 +
/// 그리기 ③ 조합 글을 바꾸며 그리기 ④ 조합 중 그대로 다시 그리기, 그리고 다른 줄에서 조합할 때 보이는 긴 줄의 값.
/// 페인트 안쪽은 공개 API로 가를 수 없어, 같은 줄의 "줄 전체 접두 폭 한 번" · "문자열 복사" · "글자 배열 만들기"를 따로 잰다.
fn long_line_bench() {
    use nexa_ctl::draw::DrawCtx;
    let Some(mono) = nexa_font::mono_font(None) else {
        eprintln!("no mono font");
        return;
    };
    let (w, h) = (1600usize, 1000usize);
    let mut buf = vec![0u32; w * h];
    let theme = Theme::default();
    let prefs = FontPrefs {
        base: SlotFont {
            size: 14.0,
            bold: false,
            italic: false,
        },
        ..FontPrefs::default()
    };
    let ms = |t: Instant, n: usize| t.elapsed().as_secs_f64() * 1000.0 / n as f64;
    let paint = |tb: &TextBox, buf: &mut [u32]| {
        let mut s = Surface::new(buf, w, h);
        let mut dc = RasterCtx::new(&mut s, &mono.font, 1.0).with_fonts(prefs);
        tb.paint(&mut dc, &theme);
    };
    let paints = |tb: &TextBox, buf: &mut [u32], n: usize| {
        let t = Instant::now();
        for _ in 0..n {
            paint(tb, buf);
        }
        ms(t, n)
    };
    const N: usize = 8;
    for (kind, unit, reps) in [
        (
            "ascii",
            "select col_a, col_b from t where x = 1; ",
            50_000usize,
        ),
        ("ko", "값 가나다 abc where x = 1; ", 74_075usize),
        // 괄호가 많은 긴 줄(쌍 10만 개) — 쌍 표의 밀기 · 조립 비용이 얼마 남는지(nexa-sql T-555 사).
        ("pairs", "f(a, [b]) ", 50_000usize),
    ] {
        let line = unit.repeat(reps);
        let chars = line.chars().count();
        println!(
            "== long line [{kind}]: {} bytes · {chars} chars",
            line.len()
        );
        // 따로 잰 조각(계산용).
        {
            let mut s = Surface::new(&mut buf, w, h);
            let mut dc = RasterCtx::new(&mut s, &mono.font, 1.0).with_fonts(prefs);
            let mut out = Vec::new();
            dc.text_prefix_widths(&line, &mut out); // 워밍업(전진 폭 캐시)
            let t = Instant::now();
            for _ in 0..3 {
                out.clear();
                dc.text_prefix_widths(&line, &mut out);
            }
            println!(
                "  piece: prefix widths of the whole line once = {:.2} ms",
                ms(t, 3)
            );
            // 띠(4096글자)마다 따로 잰 접두 폭 + 띠 시작 누적 = 줄 전체 접두 폭과 같은가(탭 원점 의심 · 흉내 — 제품 코드를 부르지 않는다).
            let tabbed: String = line
                .chars()
                .enumerate()
                .map(|(i, c)| if i % 53 == 17 { '\t' } else { c })
                .collect();
            let mut whole = Vec::new();
            dc.text_prefix_widths(&tabbed, &mut whole);
            let cs: Vec<char> = tabbed.chars().collect();
            let (mut diff, mut first, mut x0) = (0usize, None, 0i32);
            for (b, chunk) in cs.chunks(4096).enumerate() {
                let piece: String = chunk.iter().collect();
                let mut xs = Vec::new();
                dc.text_prefix_widths(&piece, &mut xs);
                for (k, x) in xs.iter().enumerate() {
                    if whole[b * 4096 + k] != x0 + x {
                        diff += 1;
                        first.get_or_insert((b * 4096 + k, whole[b * 4096 + k], x0 + x));
                    }
                }
                x0 += xs.last().copied().unwrap_or(0);
            }
            println!(
                "  tab check (band origin vs line origin · emulated): {diff} of {} prefix x differ · first = {first:?}",
                whole.len()
            );
        }
        let t = Instant::now();
        for _ in 0..5 {
            std::hint::black_box(line.clone());
        }
        println!("  piece: String copy of the line = {:.2} ms", ms(t, 5));
        let t = Instant::now();
        for _ in 0..5 {
            std::hint::black_box(line.chars().collect::<Vec<char>>());
        }
        println!("  piece: Vec<char> of the line = {:.2} ms", ms(t, 5));
        // 괄호 쌍 표의 몫(T-555 바-1): 구조 스팬만 · 낱말 분류까지(견줌) · 표 전체(강조기 있음 = 구조 스팬 + 쌍 스캐너) · 강조기 없는 표.
        {
            use nexa_ctl::Highlighter;
            let spec = nexa_ctl::SyntaxSpec::sql();
            let mut spans = Vec::new();
            for (name, structure) in [("structure_spans", true), ("line_spans", false)] {
                let t = Instant::now();
                for _ in 0..5 {
                    spans.clear();
                    let mut st = 0u32;
                    if structure {
                        spec.structure_spans(&line, &mut st, &mut spans);
                    } else {
                        spec.line_spans(&line, &mut st, &mut spans);
                    }
                }
                println!(
                    "  piece: {name} of the line = {:.2} ms ({} spans)",
                    ms(t, 5),
                    spans.len()
                );
            }
            let opts = nexa_ctl::PairOpts::default();
            for (name, hl) in [
                ("with highlighter", Some(&spec as &dyn Highlighter)),
                ("no highlighter", None),
            ] {
                let t = Instant::now();
                let mut n = 0;
                for _ in 0..5 {
                    n = nexa_ctl::PairTable::build(&line, hl, opts).len();
                }
                println!(
                    "  piece: PairTable::build ({name}) = {:.2} ms ({n} pairs)",
                    ms(t, 5)
                );
            }
        }
        let mut inv = Invalidations::default();
        let mut tb = TextBox::new("").with_multiline();
        tb.set_bounds(Rect::new(0, 0, w as i32, h as i32), &mut inv);
        tb.set_focused(true);
        // `BENCH_LONG_FEATS=hl,ln,base,mm,occ,br|all` = 앱이 켜는 기능을 얹은 값(위 main의 둘째 인자와 같은 이름).
        let feats = std::env::var("BENCH_LONG_FEATS").unwrap_or_default();
        // `all`은 다른 이름과 함께 써도 된다(`all,nobr` = 전부 켜고 쌍 표만 끔).
        let on = |f: &str| feats.split(',').any(|x| x == f || x == "all");
        // 끄는 스위치는 "all"에 딸려 오지 않는다(종전: all = nobr 까지 참 → "전부 켬"이 쌍 표를 끈 값이었다 · T-555 바-1).
        let off = |f: &str| feats.split(',').any(|x| x == f);
        if on("hl") {
            tb.set_highlighter(Some(std::rc::Rc::new(nexa_ctl::SyntaxSpec::sql())));
        }
        if on("ln") {
            tb.set_line_numbers(true);
            tb.set_gutter_marks(true);
        }
        if on("mm") {
            tb.set_minimap(true);
        }
        if on("occ") {
            tb.set_occurrence_highlight(true);
        }
        if on("br") {
            tb.set_bracket_opts(nexa_ctl::BracketOpts::default());
        }
        // `nobr` = 괄호 쌍 표를 끈다(기본값은 켜져 있다 — 긴 줄에서 편집마다 줄 전체를 훑는 몫을 가르는 스위치 · T-555).
        if off("nobr") {
            tb.set_bracket_opts(nexa_ctl::BracketOpts {
                rainbow: false,
                match_mode: 0,
                ..nexa_ctl::BracketOpts::default()
            });
        }
        // `BENCH_LONG_TAIL=<n>` = 긴 줄 뒤에 짧은 줄 n개를 붙인다(긴 줄의 **끝 상태**가 필요한 문서 — 뒤 줄 색 · 미니맵 · T-555).
        let tail: usize = std::env::var("BENCH_LONG_TAIL")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let line = if tail == 0 {
            line
        } else {
            println!("  tail: {tail} short lines after the long line");
            format!("{line}{}", "\nselect a, 'b' from t; -- tail".repeat(tail))
        };
        let t = Instant::now();
        tb.set_text(&line);
        let set_ms = ms(t, 1);
        if on("base") {
            tb.set_baseline(Some(&line));
        }
        if !feats.is_empty() {
            println!("  features: {feats}");
        }
        let t = Instant::now();
        paint(&tb, &mut buf);
        println!("  set_text {set_ms:.1} ms · first paint {:.1} ms", ms(t, 1));
        for (label, pos) in [("front", 8usize), ("middle", chars / 2), ("end", chars)] {
            let pos = pos.min(tb.text().chars().count());
            tb.select_range(pos, pos, &mut inv);
            paint(&tb, &mut buf);
            let idle = paints(&tb, &mut buf, N);
            let (mut ev, mut pt) = (0.0f64, 0.0f64);
            for _ in 0..N {
                let t = Instant::now();
                tb.on_event(&InputEvent::Char { c: 'x', now_ms: 0 }, &mut inv);
                ev += ms(t, 1);
                let t = Instant::now();
                paint(&tb, &mut buf);
                pt += ms(t, 1);
            }
            let (mut pe, mut pp) = (0.0f64, 0.0f64);
            let ime_n = if std::env::var_os("BENCH_LONG_NOIME").is_some() {
                0
            } else {
                N
            };
            for i in 0..ime_n {
                let t = Instant::now();
                tb.set_preedit(["ㄱ", "가", "각"][i % 3], &mut inv);
                pe += ms(t, 1);
                let t = Instant::now();
                paint(&tb, &mut buf);
                pp += ms(t, 1);
            }
            let pidle = if ime_n == 0 {
                0.0
            } else {
                paints(&tb, &mut buf, N)
            };
            tb.set_preedit("", &mut inv);
            paint(&tb, &mut buf);
            let n = N as f64;
            println!(
                "  [{kind} · caret {label}] repaint(blink) {idle:.2} · type: event {:.2} + paint {:.2} · preedit: set {:.2} + paint {:.2} · preedit repaint(blink) {pidle:.2}  (ms)",
                ev / n,
                pt / n,
                pe / n,
                pp / n
            );
        }
        // 다른 줄에서 조합: 긴 줄 + 짧은 줄 · 캐럿은 짧은 줄 끝(긴 줄은 화면에 보인다).
        tb.set_text(&format!("{line}\nshort"));
        let end = tb.text().chars().count();
        tb.select_range(end, end, &mut inv);
        paint(&tb, &mut buf);
        let idle = paints(&tb, &mut buf, N);
        let mut pp = 0.0f64;
        for i in 0..N {
            tb.set_preedit(["ㄱ", "가", "각"][i % 3], &mut inv);
            let t = Instant::now();
            paint(&tb, &mut buf);
            pp += ms(t, 1);
        }
        let pidle = paints(&tb, &mut buf, N);
        tb.set_preedit("", &mut inv);
        println!(
            "  [{kind} · preedit on another line] repaint {idle:.2} · preedit paint {:.2} · preedit repaint(blink) {pidle:.2}  (ms)",
            pp / N as f64
        );
    }
}
