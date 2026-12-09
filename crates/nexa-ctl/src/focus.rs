//! 포커스 순회 — 창 · 패널이 Tab / Shift+Tab으로 "포커스를 받을 수 있는 칸" 사이를 옮길 때 쓰는 순수 함수(그리기 · 창 없음).
//! 칸의 목록(보이고 활성인 것만 · 화면 순서)은 호스트가 만든다 — 여기는 "지금 칸에서 다음이 어디인가"만 답한다.
//! 포커스 링은 한 창에 하나 이하(호스트가 다음 칸만 `set_focused(true)` · 나머지는 끈다).
//! 첫 사용처 = nexa-sql 라이선스 창(12-06) → 둘째(접속 폼 · 가져오기 · 객체 찾기 · 트랜잭션 로그 · 12-10)에서 부품으로 올림.

/// Tab 이동의 다음 칸 — `cur`(지금 포커스 칸 · 없으면 `None`) · 칸 수 `n` · `back` = Shift+Tab.
/// 포커스가 없으면 앞으로는 첫 칸, 뒤로는 마지막 칸 · 끝에서는 돌아간다 · `cur`가 범위 밖이면 포커스 없음으로 본다.
/// `n == 0`이면 `None`(옮길 칸이 없다).
pub fn tab_next(cur: Option<usize>, n: usize, back: bool) -> Option<usize> {
    if n == 0 {
        return None;
    }
    Some(match (cur.filter(|&i| i < n), back) {
        (None, false) => 0,
        (None, true) => n - 1,
        (Some(i), false) => (i + 1) % n,
        (Some(i), true) => (i + n - 1) % n,
    })
}

#[cfg(test)]
mod tests {
    use super::tab_next;

    #[test]
    fn tab_next_cycles_both_ways() {
        // 포커스 유무 × 방향 = 네 갈래 전부.
        assert_eq!(tab_next(None, 2, false), Some(0));
        assert_eq!(tab_next(None, 2, true), Some(1));
        assert_eq!(tab_next(Some(0), 2, false), Some(1));
        assert_eq!(tab_next(Some(1), 2, false), Some(0));
        assert_eq!(tab_next(Some(0), 2, true), Some(1));
        assert_eq!(tab_next(Some(1), 2, true), Some(0));
    }

    #[test]
    fn tab_next_edges() {
        // 칸이 없으면 옮기지 않는다 · 하나면 제자리 · 범위 밖 = 포커스 없음.
        assert_eq!(tab_next(None, 0, false), None);
        assert_eq!(tab_next(Some(3), 0, true), None);
        assert_eq!(tab_next(Some(0), 1, false), Some(0));
        assert_eq!(tab_next(Some(0), 1, true), Some(0));
        assert_eq!(tab_next(Some(9), 3, false), Some(0));
        assert_eq!(tab_next(Some(9), 3, true), Some(2));
    }
}
