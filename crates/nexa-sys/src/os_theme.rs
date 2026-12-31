//! OS의 밝게/어둡게(앱 테마 선호)를 **직접** 읽는다 — 프로세스를 띄우지 않고 읽을 수 있는 OS만(지금은 Windows).
//! 이식 원본: nexa-sql `crates/nexa-sql/src/theme.rs` · nexa-dir3 `crates/nexa-dir/src/theme.rs`의 Windows `imp`
//! (nexa-clip `nclip-plat` · nexa-beep `nbeep-plat`의 `theme.rs`도 같은 레지스트리 값을 읽는다). nexa-link가 다섯 번째
//! 소비자가 되어 공용으로 올렸다(nexa-link 사용자 요청 2027-01-01).
//!
//! **왜 창의 값으로 모자란가**(Windows): winit 0.30.13의 `Window::theme()`는 창을 만들 때의 판정이 고정된다 —
//! `set_theme()`는 `current_theme`을 갱신하지 않는다. 어둡게 뜬 창을 "시스템"으로 바꾸면 창의 값은 계속 어둡고, OS 테마가
//! 바뀌어도 `ThemeChanged`가 오지 않을 수 있다. 그래서 Windows의 소비 앱은 이 값을 **먼저** 보고(창의 값은 그다음),
//! "시스템"을 따르는 동안 가끔 다시 읽는다(읽기 한 번 = 레지스트리 조회 ≈ µs).
//!
//! macOS · Linux는 winit의 값이 더 정확하고, 그것이 없을 때의 폴백은 외부 명령(`defaults` · `gsettings`)이다 —
//! 이 크레이트는 프로세스를 만들지 않으므로(`Cargo.toml`의 규칙) 그 길은 소비 앱이 제 깔때기로 간다. 여기서는 `None`.
//!
//! `gui` feature와 무관하게 늘 있다 · 외부 crate 0 · raw `extern "system"`(advapi32).

/// OS가 어두운 앱 테마를 고르고 있으면 `Some(true)`, 밝은 테마면 `Some(false)`.
/// 읽지 못했거나(값이 없는 옛 Windows 등) 프로세스 없이 읽을 길이 없는 OS면 `None` — 호출자는 창의 값으로 넘어간다.
#[must_use]
pub fn prefers_dark() -> Option<bool> {
    #[cfg(windows)]
    {
        win::prefers_dark()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 레지스트리 값 `AppsUseLightTheme`(DWORD)의 뜻(순수): 0 = 어둡게 · 그 밖 = 밝게.
#[cfg_attr(not(windows), allow(dead_code))]
const fn dark_of(apps_use_light_theme: u32) -> bool {
    apps_use_light_theme == 0
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod win {
    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            hkey: isize,
            sub_key: *const u16,
            options: u32,
            sam_desired: u32,
            result: *mut isize,
        ) -> i32;
        fn RegQueryValueExW(
            hkey: isize,
            value_name: *const u16,
            reserved: *mut u32,
            value_type: *mut u32,
            data: *mut u8,
            data_len: *mut u32,
        ) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
    }
    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const KEY_QUERY_VALUE: u32 = 0x0001;
    const REG_DWORD: u32 = 4;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub(super) fn prefers_dark() -> Option<bool> {
        let sub = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let name = wide("AppsUseLightTheme");
        let mut hkey: isize = 0;
        // SAFETY: 널 종료 wide 문자열 + 출력 핸들. 성공 시 아래에서 닫는다.
        if unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                sub.as_ptr(),
                0,
                KEY_QUERY_VALUE,
                &mut hkey,
            )
        } != 0
        {
            return None;
        }
        let mut ty = 0u32;
        let mut data = [0u8; 4];
        let mut len = 4u32;
        // SAFETY: 열린 핸들 · 4바이트 버퍼와 길이 포인터 유효.
        let rc = unsafe {
            RegQueryValueExW(
                hkey,
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut ty,
                data.as_mut_ptr(),
                &mut len,
            )
        };
        // SAFETY: 위에서 연 핸들.
        unsafe {
            RegCloseKey(hkey);
        }
        if rc != 0 || ty != REG_DWORD || len != 4 {
            return None;
        }
        Some(super::dark_of(u32::from_le_bytes(data)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_means_dark_and_anything_else_light() {
        assert!(dark_of(0));
        assert!(!dark_of(1) && !dark_of(2));
    }

    /// 실제 OS 설정은 읽기만 한다(바꾸지 않는다): Windows 밖에서는 늘 `None`, Windows에서는 죽지 않고 답이 한결같다.
    #[test]
    fn reading_is_none_off_windows_and_steady_on_it() {
        let first = prefers_dark();
        if cfg!(windows) {
            assert_eq!(prefers_dark(), first);
        } else {
            assert_eq!(first, None);
        }
    }
}
