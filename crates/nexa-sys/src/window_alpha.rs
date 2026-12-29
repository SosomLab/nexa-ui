//! ★ 창 투명도(창 전체를 OS 합성으로 흐리게) — 소비 앱의 winit 창 핸들에 건다.
//! 이식 원본: nexa-clip `crates/nclip-plat/src/opacity.rs`(← nexa-dir3 T-102). nexa-link가 네 번째 소비자가 되어 공용으로
//! 올렸다(12-30 · 사용자 "nexa-ui 기준으로 공통화"). 이 크레이트 규칙(외부 crate 0)에 맞춰 macOS는 `objc_msgSend` 직접 호출로 옮겼다.
//!
//! - **Windows** = 레이어드 창 알파(`WS_EX_LAYERED` + `SetLayeredWindowAttributes(LWA_ALPHA)`). 불투명(255)이면 레이어드를
//!   **떼어** 종전 그대로(합성 비용 0).
//! - **macOS** = 창 틀 뷰(`contentView.superview` = NSThemeFrame)의 `alphaValue` + 비불투명 창 + 투명 배경.
//!   ★ `NSWindow.alphaValue`를 쓰지 않는다(nexa-clip 12-12 Shottr 실측): 창 알파가 1 미만이면 창 서버의 `kCGWindowAlpha`가
//!   1 미만으로 보고되고 화면 캡처 도구의 "활성 창 캡처"가 그 창을 **후보에서 뺀다**(다른 창이 찍힌다). 틀 뷰 알파는 창 안
//!   합성이라 창 서버가 보는 창 알파는 1.0 그대로다(nexa-dir3 12-22 실측: `screencapture -l` 성공 · 찍힌 그림에는 반투명이 남는다).
//! - **Linux** = 여기에 없다. X11의 `_NET_WM_WINDOW_OPACITY`는 지속 연결 + 동기 확인이 필요하고(nexa-dir3 GAP-028 — 매번 연결을
//!   열고 닫으면 쓰기가 가끔 버려진다) 그 구현은 X 프로토콜 crate에 기댄다 — 외부 crate 0인 이 크레이트 밖(소비 앱)에 둔다.
//!   Wayland에는 창 알파를 청하는 프로토콜이 없다.
//!
//! 순수 변환 [`alpha_of`]는 3-OS 공통이다. `window-alpha` feature로 켠다(macOS에서 `objc`를 링크하므로 CLI 소비자는 켜지 않는다).

/// 투명도 상한(%) — 그 이상은 창이 거의 보이지 않아 다시 끌 수 없게 된다(형제 앱 공통 0~90).
pub const TRANSPARENCY_MAX_PCT: u32 = 90;

/// 투명도(% · 0 = 불투명) → 불투명도 0~255(0 % = 255 · 90 % = 25 · 상한을 넘으면 상한으로).
#[must_use]
pub fn alpha_of(pct: u32) -> u8 {
    let p = pct.min(TRANSPARENCY_MAX_PCT);
    // 255 - 반올림(255 × p / 100) — p ≤ 90이라 25 아래로 내려가지 않는다.
    u8::try_from(255 - (255 * p + 50) / 100).unwrap_or(u8::MAX)
}

/// Windows — 창의 불투명도를 정한다. `hwnd` = winit `RawWindowHandle::Win32`의 `hwnd.get()` · 창을 만든 스레드에서 부른다.
/// 반환 = 성공 여부(다른 OS = `false`).
pub fn set_hwnd_alpha(hwnd: isize, alpha: u8) -> bool {
    #[cfg(windows)]
    {
        win::set(hwnd, alpha)
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd, alpha);
        false
    }
}

/// macOS — 창의 불투명도를 정한다. `ns_view` = winit `RawWindowHandle::AppKit`의 `ns_view.as_ptr()` · **메인 스레드**에서 부른다.
/// 반환 = 걸었는가(창에 아직 붙지 않은 뷰 · 다른 OS = `false`).
pub fn set_ns_view_alpha(ns_view: *mut core::ffi::c_void, alpha: u8) -> bool {
    #[cfg(target_os = "macos")]
    {
        mac::set(ns_view, alpha)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (ns_view, alpha);
        false
    }
}

#[cfg(windows)]
mod win {
    type Hwnd = *mut core::ffi::c_void;

    #[link(name = "user32")]
    extern "system" {
        fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
        fn SetLayeredWindowAttributes(hwnd: Hwnd, key: u32, alpha: u8, flags: u32) -> i32;
    }

    const GWL_EXSTYLE: i32 = -20;
    const WS_EX_LAYERED: isize = 0x0008_0000;
    const LWA_ALPHA: u32 = 0x0000_0002;

    pub(super) fn set(hwnd: isize, alpha: u8) -> bool {
        if hwnd == 0 {
            return false;
        }
        let hwnd = hwnd as Hwnd;
        // SAFETY: 호출자가 준 살아 있는 최상위 창의 HWND · 확장 스타일을 읽고 쓰기만 한다 · 레이어드 속성은 알파만.
        unsafe {
            let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
            if alpha == u8::MAX {
                // 불투명 = 레이어드를 떼어 종전 그대로(합성 비용 0).
                if ex & WS_EX_LAYERED != 0 {
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex & !WS_EX_LAYERED);
                }
                return true;
            }
            if ex & WS_EX_LAYERED == 0 {
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | WS_EX_LAYERED);
            }
            SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA) != 0
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use core::ffi::{c_char, c_void, CStr};

    type Id = *mut c_void;
    /// 같은 크레이트의 다른 선언(`layer_present`)과 같은 꼴이어야 한다(같은 기호를 두 꼴로 선언하면 clippy가 막는다).
    type Sel = *const c_void;

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_msgSend();
    }

    fn sel(name: &'static CStr) -> Sel {
        // SAFETY: NUL로 끝나는 정적 글.
        unsafe { sel_registerName(name.as_ptr()) }
    }

    /// 인자 없는 객체 반환 메시지(`nil` 수신 = `nil`).
    unsafe fn get(obj: Id, s: Sel) -> Id {
        let f: unsafe extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s)
    }

    pub(super) fn set(ns_view: *mut c_void, alpha: u8) -> bool {
        if ns_view.is_null() {
            return false;
        }
        let level = f64::from(alpha) / 255.0;
        let opaque = alpha == u8::MAX;
        // SAFETY: 호출자가 준 살아 있는 NSView(메인 스레드) · `window`/`contentView`/`superview`는 객체나 nil ·
        //   `setAlphaValue:`는 CGFloat(f64) · `setOpaque:`는 BOOL(i8) · `setBackgroundColor:`는 자동 해제되는 NSColor.
        unsafe {
            let set_f64: unsafe extern "C" fn(Id, Sel, f64) =
                std::mem::transmute(objc_msgSend as *const ());
            let set_bool: unsafe extern "C" fn(Id, Sel, i8) =
                std::mem::transmute(objc_msgSend as *const ());
            let set_id: unsafe extern "C" fn(Id, Sel, Id) =
                std::mem::transmute(objc_msgSend as *const ());
            let void: unsafe extern "C" fn(Id, Sel) =
                std::mem::transmute(objc_msgSend as *const ());
            let win = get(ns_view, sel(c"window"));
            if win.is_null() {
                return false;
            }
            let content = get(win, sel(c"contentView"));
            let frame = if content.is_null() {
                content
            } else {
                get(content, sel(c"superview"))
            };
            if frame.is_null() {
                // 틀 뷰를 찾지 못하면 창 알파로라도 건다(투명도는 지키되 창 캡처에서는 빠질 수 있다).
                set_f64(win, sel(c"setAlphaValue:"), level);
                return true;
            }
            // 창 알파는 늘 1.0(창 서버가 보는 값) — 흐리기는 틀 뷰가 한다.
            set_f64(win, sel(c"setAlphaValue:"), 1.0);
            let colors = objc_getClass(c"NSColor".as_ptr());
            let color = get(
                colors,
                if opaque {
                    sel(c"windowBackgroundColor")
                } else {
                    sel(c"clearColor")
                },
            );
            set_bool(win, sel(c"setOpaque:"), i8::from(opaque));
            set_id(win, sel(c"setBackgroundColor:"), color);
            set_f64(frame, sel(c"setAlphaValue:"), level);
            void(win, sel(c"invalidateShadow"));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 투명도 % → 알파의 경계와 반올림(nexa-clip `opacity_alpha_bounds_and_rounding`과 같은 값).
    #[test]
    fn alpha_bounds_and_rounding() {
        assert_eq!(alpha_of(0), 255);
        assert_eq!(alpha_of(5), 242);
        assert_eq!(alpha_of(10), 229);
        assert_eq!(alpha_of(50), 127);
        assert_eq!(alpha_of(90), 25);
        // 상한을 넘으면 90으로 — 창이 사라져 되돌릴 수 없는 값은 만들지 않는다.
        assert_eq!(alpha_of(100), 25);
        assert_eq!(alpha_of(u32::MAX), 25);
    }

    /// 핸들이 없으면 걸지 않는다(어느 OS에서든 OS를 부르지 않고 `false`).
    #[test]
    fn a_missing_handle_is_refused() {
        assert!(!set_hwnd_alpha(0, 128));
        assert!(!set_ns_view_alpha(core::ptr::null_mut(), 128));
    }
}
