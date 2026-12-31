//! `nexa-tray` — 시스템 트레이 아이콘(아이콘 · 툴팁 · 메뉴). nexa 계열 공용(nexa-link DR-25).
//!
//! | OS | 무엇으로 | 누르면 |
//! |---|---|---|
//! | Windows | `Shell_NotifyIconW` + 보이지 않는 창(전용 스레드) | 왼쪽 = [`TrayEvent::Activate`] · 오른쪽 = 메뉴 |
//! | macOS | `NSStatusItem`(메뉴 막대 · **메인 스레드**) | 어느 쪽이든 메뉴(mac 관례) — `Activate`는 오지 않는다 |
//! | 그 밖(Linux 등) | 없음 — [`spawn`] = `None` | [`failure_hint`]가 까닭을 말한다 |
//!
//! 이식 원본 = nexa-clip `crates/nclip-plat/src/tray.rs`(← nexa-beep). 거기서 배운 것을 그대로 지킨다:
//! - Windows 콜백은 창 프로시저로만 온다 → 전용 스레드 + 보이지 않는 **일반** 창. 메시지 전용 창(`HWND_MESSAGE`)은
//!   `TaskbarCreated` 브로드캐스트를 못 받아 explorer가 다시 뜬 뒤 아이콘을 되살리지 못한다.
//! - 메뉴 앞에 `SetForegroundWindow` — 안 하면 바깥을 눌러도 메뉴가 닫히지 않는다(MSDN).
//! - 아이콘은 RGBA → BGRA 32bpp + `CreateIconIndirect` · 바꾼 뒤 옛 `HICON`을 지운다.
//! - AppKit은 메인 스레드에서만 — macOS의 [`spawn`] · [`TrayHandle::update`] · [`TrayHandle::remove`]는 메인 스레드
//!   밖에서 부르면 아무것도 하지 않는다(`spawn`은 `None`).
//!
//! 규칙(크레이트 머리): 외부 crate 0 · 프로세스 생성 0 · 실패 = `None`/무동작 · 트레이는 프로세스에 하나.
//! 앱 도메인을 모른다 — 글 · 그림 · 메뉴 항목은 호스트가 만들어 넘기고, 고른 항목은 호스트가 준 id로 돌아온다.

/// 트레이에서 온 사용자 행동. 콜백은 **트레이 쪽 스레드**에서 불린다(Windows = 전용 스레드 · macOS = 메인 스레드) —
/// 호스트는 여기서 일을 하지 말고 제 이벤트 루프로 넘긴다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// 아이콘을 눌렀다(Windows 왼쪽 클릭). 보통 "창 열기".
    Activate,
    /// 메뉴 항목을 골랐다 — 값 = 그 항목의 [`TrayItem::Action`] `id`.
    Item(u32),
}

/// 메뉴 한 줄.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrayItem {
    /// 고를 수 있는 항목. `enabled = false`면 흐리게 보이고 고를 수 없다(머리말 줄로도 쓴다).
    Action {
        /// 고르면 [`TrayEvent::Item`]으로 돌아오는 값.
        id: u32,
        /// 보이는 글.
        label: String,
        /// 고를 수 있는가.
        enabled: bool,
    },
    /// 구분선.
    Separator,
}

/// 트레이에 보일 것 — 호스트가 만들어 넘긴다.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TrayContent {
    /// 정사각 RGBA(straight alpha) — `side × side × 4` 바이트. 권장 32×32.
    pub rgba: Vec<u8>,
    /// 한 변의 픽셀 수.
    pub side: u32,
    /// 마우스를 올리면 보이는 글(Windows는 127 UTF-16 단위에서 잘린다).
    pub tooltip: String,
    /// 메뉴(위에서 아래로).
    pub items: Vec<TrayItem>,
    /// macOS: 그림을 메뉴 막대 색(밝은/어두운)에 맞춰 단색으로 그리게 한다(template image). 다른 OS는 보지 않는다.
    pub template: bool,
}

/// 떠 있는 트레이 아이콘. 프로세스에 하나 — 내용은 [`TrayHandle::update`]로 바꾸고, 끝낼 때 [`TrayHandle::remove`].
#[derive(Debug)]
pub struct TrayHandle {
    _priv: (),
}

/// 트레이 아이콘을 띄운다. `None` = 이 OS에는 없다 · 이미 떠 있다 · (macOS) 메인 스레드가 아니다.
///
/// Windows는 스레드를 띄우고 곧바로 돌아온다 — 아이콘 등록이 실패해도(셸이 아직 없음) `Some`이며, 셸이 뜨면
/// (`TaskbarCreated`) 그때 등록된다.
pub fn spawn<F: Fn(TrayEvent) + Send + Sync + 'static>(
    content: TrayContent,
    on_event: F,
) -> Option<TrayHandle> {
    imp::spawn(content, Box::new(on_event)).then_some(TrayHandle { _priv: () })
}

impl TrayHandle {
    /// 보이는 것을 통째로 바꾼다(그림 · 툴팁 · 메뉴).
    pub fn update(&self, content: TrayContent) {
        imp::update(content);
    }

    /// 아이콘이 지금 OS에 올라 있는가 — Windows = 셸이 아이콘 등록(`NIM_ADD`)을 받아들였다 · macOS = 메뉴 막대
    /// 항목과 그 버튼이 만들어졌다. Windows는 [`spawn`] 직후에는 아직 `false`일 수 있다(전용 스레드가 올린다) —
    /// 셸이 없으면 계속 `false`이고, 셸이 뜨면 `true`가 된다. 사용자의 눈에 보이는지(넘침 영역에 접혔는지)는 모른다.
    #[must_use]
    pub fn is_shown(&self) -> bool {
        imp::is_shown()
    }

    /// 아이콘을 지운다. 프로세스를 끝내기 전에 부른다 — 안 부르면 Windows 알림 영역에 마우스를 올릴 때까지
    /// 죽은 아이콘이 남는다. 지운 뒤의 [`TrayHandle::update`]는 아무것도 하지 않고, 다시 띄울 수는 없다.
    pub fn remove(&self) {
        imp::remove();
    }
}

/// 앱 아이콘을 넣는다(macOS의 Dock · ⌘Tab) — 묶음(`.app`) 없이 띄운 실행 파일은 Dock에 기본 exec 그림이 뜨므로
/// 호스트가 제 그림을 넘긴다. `rgba` = 정사각 RGBA(straight alpha) `side × side × 4` 바이트(권장 256).
/// **메인 스레드 · 이벤트 루프가 돈 뒤**에 부른다. `false` = 넣지 못했다(다른 OS · 메인 스레드가 아님 · 크기가 안 맞음) —
/// Windows · Linux의 창 아이콘은 호스트가 창을 만들 때 준다(winit `with_window_icon`).
pub fn set_app_icon(rgba: &[u8], side: u32) -> bool {
    imp::set_app_icon(rgba, side)
}

/// 앱을 Dock과 앱 전환기(⌘Tab)에 보이거나 숨긴다(macOS — `NSApplication`의 activation policy: 보임 = Regular ·
/// 숨김 = Accessory = 메뉴 막대 아이콘만). 숨겨도 창은 그대로 띄울 수 있다. 호스트는 **트레이 아이콘이 떠 있을 때만**
/// 숨긴다(다시 열 길이 없는 앱이 되지 않게). 보이게 할 때는 앱을 앞으로 가져온다(Accessory → Regular 직후에는
/// 비활성이다). **메인 스레드에서만.** `false` = 하지 못했다(다른 OS · 메인 스레드가 아님) — Windows · Linux는
/// 창을 숨기면 작업 표시줄에서 사라지므로 따로 할 일이 없다.
pub fn set_dock_visible(visible: bool) -> bool {
    imp::set_dock_visible(visible)
}

/// Dock 아이콘을 눌러 앱을 다시 부를 때(macOS — 보이는 창이 하나도 없을 때의 `applicationShouldHandleReopen`)
/// `on_reopen`을 부른다. 창을 닫으면 숨기는 앱은 Dock 아이콘이 남아 있어도 눌러서 아무 일이 없다 — 호스트가 여기서
/// 창을 되살린다. 콜백은 **메인 스레드**에서 불린다(짧게 — 이벤트 루프에 알리기만 한다).
/// 앱 대리자(winit이 제 것을 등록한다)의 클래스에 그 메서드가 없을 때만 더한다 — 이미 있으면 건드리지 않는다.
/// **메인 스레드 · 이벤트 루프가 돈 뒤**(대리자가 등록된 뒤)에 한 번만 부른다.
/// `false` = 걸지 못했다(다른 OS · 메인 스레드가 아님 · 대리자가 없음 · 이미 그 메서드가 있음 · 두 번째 호출).
pub fn on_dock_reopen<F: Fn() + Send + Sync + 'static>(on_reopen: F) -> bool {
    imp::on_dock_reopen(Box::new(on_reopen))
}

/// [`spawn`]이 `None`일 때 사용자에게 보일 까닭(영어 한 줄 · 호스트가 제 i18n으로 덮어도 된다).
#[must_use]
pub fn failure_hint() -> &'static str {
    imp::FAILURE_HINT
}

type OnEvent = Box<dyn Fn(TrayEvent) + Send + Sync>;

/// 메뉴 명령 번호(1부터 · 0 = "고르지 않음")를 그 항목의 id로 — 고를 수 없는 줄과 구분선은 `None`.
/// OS에는 호스트의 id가 아니라 **줄 번호**를 넘긴다(id 0이나 겹치는 id도 그대로 쓸 수 있게).
#[cfg(any(windows, target_os = "macos", test))]
fn picked(items: &[TrayItem], command: usize) -> Option<u32> {
    match items.get(command.checked_sub(1)?)? {
        TrayItem::Action {
            id, enabled: true, ..
        } => Some(*id),
        _ => None,
    }
}

/// 그림이 약속한 크기인가(`side × side × 4` · 0 아님).
#[cfg(any(windows, target_os = "macos", test))]
fn icon_ok(content: &TrayContent) -> bool {
    let side = content.side as usize;
    side > 0 && side <= 256 && content.rgba.len() == side * side * 4
}

#[cfg(any(windows, test))]
/// RGBA → BGRA(GDI 비트맵 순서).
fn bgra(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for p in rgba.chunks_exact(4) {
        out.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
    }
    out
}

#[cfg(any(target_os = "macos", test))]
/// straight RGBA → 미리 곱한(premultiplied) RGBA. `NSBitmapImageRep`의 기본 형식은 미리 곱한 알파라, 그대로 넣으면
/// 반투명한 가장자리가 밝게 뜬다.
fn premultiplied(rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(rgba.len());
    for p in rgba.chunks_exact(4) {
        let a = u16::from(p[3]);
        // (c × a + 127) / 255 — 반올림 · 결과는 255를 넘지 않는다.
        let mul = |c: u8| u8::try_from((u16::from(c) * a + 127) / 255).unwrap_or(u8::MAX);
        out.extend_from_slice(&[mul(p[0]), mul(p[1]), mul(p[2]), p[3]]);
    }
    out
}

#[cfg(any(windows, test))]
/// 툴팁을 `NOTIFYICONDATAW.szTip`(128칸 · 마지막은 NUL)에 담는다. 대리 쌍의 가운데에서 자르지 않는다.
fn tip_cells(tip: &str) -> [u16; 128] {
    let mut cells = [0u16; 128];
    let mut n = 0;
    for ch in tip.chars() {
        let mut buf = [0u16; 2];
        let units = ch.encode_utf16(&mut buf);
        if n + units.len() > 127 {
            break;
        }
        cells[n..n + units.len()].copy_from_slice(units);
        n += units.len();
    }
    cells
}

#[cfg(windows)]
mod imp {
    use super::{bgra, icon_ok, picked, tip_cells, OnEvent, TrayContent, TrayEvent, TrayItem};
    use core::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::sync::{Mutex, OnceLock};

    pub(super) const FAILURE_HINT: &str = "the tray icon could not be created";

    type Handle = isize;
    type Hwnd = isize;
    type WndProc = Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize>;

    #[repr(C)]
    struct WndClassW {
        style: u32,
        wnd_proc: WndProc,
        cls_extra: i32,
        wnd_extra: i32,
        instance: Handle,
        icon: Handle,
        cursor: Handle,
        background: Handle,
        menu_name: *const u16,
        class_name: *const u16,
    }

    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        pt_x: i32,
        pt_y: i32,
    }

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    /// `NOTIFYICONDATAW`(V4 크기 · 콜백은 옛 방식 — lParam = 마우스 메시지).
    #[repr(C)]
    struct NotifyIconDataW {
        cb_size: u32,
        hwnd: Hwnd,
        uid: u32,
        flags: u32,
        callback_message: u32,
        icon: Handle,
        tip: [u16; 128],
        state: u32,
        state_mask: u32,
        info: [u16; 256],
        version: u32,
        info_title: [u16; 64],
        info_flags: u32,
        guid: [u8; 16],
        balloon_icon: Handle,
    }

    #[repr(C)]
    struct IconInfo {
        f_icon: i32,
        x_hotspot: u32,
        y_hotspot: u32,
        bm_mask: Handle,
        bm_color: Handle,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> Handle;
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(class: *const WndClassW) -> u16;
        fn CreateWindowExW(
            ex: u32,
            class: *const u16,
            name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            w: i32,
            h: i32,
            parent: Hwnd,
            menu: Handle,
            instance: Handle,
            param: *const c_void,
        ) -> Hwnd;
        fn DefWindowProcW(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize;
        fn DestroyWindow(hwnd: Hwnd) -> i32;
        fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn PostMessageW(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> i32;
        fn SendMessageW(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize;
        fn PostQuitMessage(code: i32);
        fn SetTimer(hwnd: Hwnd, id: usize, ms: u32, proc: *const c_void) -> usize;
        fn KillTimer(hwnd: Hwnd, id: usize) -> i32;
        fn SetForegroundWindow(hwnd: Hwnd) -> i32;
        fn RegisterWindowMessageW(name: *const u16) -> u32;
        fn CreatePopupMenu() -> Handle;
        fn AppendMenuW(menu: Handle, flags: u32, id: usize, label: *const u16) -> i32;
        fn TrackPopupMenu(
            menu: Handle,
            flags: u32,
            x: i32,
            y: i32,
            reserved: i32,
            hwnd: Hwnd,
            rect: *const c_void,
        ) -> i32;
        fn DestroyMenu(menu: Handle) -> i32;
        fn GetCursorPos(pt: *mut Point) -> i32;
        fn CreateIconIndirect(info: *const IconInfo) -> Handle;
        fn DestroyIcon(icon: Handle) -> i32;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn Shell_NotifyIconW(message: u32, data: *mut NotifyIconDataW) -> i32;
    }

    #[link(name = "gdi32")]
    extern "system" {
        fn CreateBitmap(
            w: i32,
            h: i32,
            planes: u32,
            bits_per_px: u32,
            bits: *const c_void,
        ) -> Handle;
        fn DeleteObject(obj: Handle) -> i32;
    }

    const WM_DESTROY: u32 = 0x0002;
    const WM_CLOSE: u32 = 0x0010;
    const WM_TIMER: u32 = 0x0113;
    const WM_LBUTTONUP: u32 = 0x0202;
    const WM_RBUTTONUP: u32 = 0x0205;
    const WM_APP_CALLBACK: u32 = 0x8000 + 1; // Shell_NotifyIcon 콜백
    const WM_APP_UPDATE: u32 = 0x8000 + 2; // 호스트가 내용을 바꿨다(내용은 STATE에)
    /// 셸이 등록을 받지 않았을 때 다시 넣어 보는 타이머 — 로그인 직후처럼 explorer가 아직 준비되지 않은 때
    /// `NIM_ADD`가 거절된다(그 뒤 `TaskbarCreated`가 오지 않는 경우가 있다). 1초 간격으로 30번까지.
    const RETRY_TIMER: usize = 1;
    const RETRY_MS: u32 = 1000;
    const RETRY_MAX: u32 = 30;
    const NIM_ADD: u32 = 0;
    const NIM_MODIFY: u32 = 1;
    const NIM_DELETE: u32 = 2;
    const NIF_MESSAGE: u32 = 0x01;
    const NIF_ICON: u32 = 0x02;
    const NIF_TIP: u32 = 0x04;
    const MF_STRING: u32 = 0x0000;
    const MF_GRAYED: u32 = 0x0001;
    const MF_SEPARATOR: u32 = 0x0800;
    const TPM_RIGHTBUTTON: u32 = 0x0002;
    const TPM_RETURNCMD: u32 = 0x0100;

    // 트레이는 프로세스에 하나라 전역이 곧 인스턴스다 — 창 프로시저(정적 fn)와 핸들이 같은 것을 본다.
    static STATE: OnceLock<Mutex<TrayContent>> = OnceLock::new();
    static ON_EVENT: OnceLock<OnEvent> = OnceLock::new();
    static HWND: AtomicIsize = AtomicIsize::new(0);
    static PREV_ICON: AtomicIsize = AtomicIsize::new(0);
    static TASKBAR_CREATED: OnceLock<u32> = OnceLock::new();
    /// 셸이 아이콘 등록을 받아들였다.
    static SHOWN: AtomicBool = AtomicBool::new(false);
    /// 다시 넣어 볼 남은 횟수(0 = 타이머 없음).
    static RETRIES_LEFT: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn emit(ev: TrayEvent) {
        if let Some(cb) = ON_EVENT.get() {
            cb(ev);
        }
    }

    fn content() -> Option<TrayContent> {
        Some(STATE.get()?.lock().ok()?.clone())
    }

    fn blank(hwnd: Hwnd) -> NotifyIconDataW {
        NotifyIconDataW {
            cb_size: u32::try_from(core::mem::size_of::<NotifyIconDataW>()).unwrap_or(0),
            hwnd,
            uid: 1,
            flags: 0,
            callback_message: 0,
            icon: 0,
            tip: [0; 128],
            state: 0,
            state_mask: 0,
            info: [0; 256],
            version: 0,
            info_title: [0; 64],
            info_flags: 0,
            guid: [0; 16],
            balloon_icon: 0,
        }
    }

    fn hicon(c: &TrayContent) -> Handle {
        if !icon_ok(c) {
            return 0;
        }
        let px = bgra(&c.rgba);
        let side = i32::try_from(c.side).unwrap_or(32);
        // SAFETY: 32bpp 색 비트맵(픽셀은 호출 동안 살아 있는 `px`) + 형식상의 마스크로 아이콘을 만든다.
        // `CreateIconIndirect`가 비트맵을 복사하므로 곧바로 지운다.
        unsafe {
            let color = CreateBitmap(side, side, 1, 32, px.as_ptr().cast());
            if color == 0 {
                return 0;
            }
            let mask = CreateBitmap(side, side, 1, 1, core::ptr::null());
            let info = IconInfo {
                f_icon: 1,
                x_hotspot: 0,
                y_hotspot: 0,
                bm_mask: mask,
                bm_color: color,
            };
            let icon = CreateIconIndirect(&info);
            DeleteObject(color);
            if mask != 0 {
                DeleteObject(mask);
            }
            icon
        }
    }

    /// 지금 내용을 알림 영역에 올린다(`NIM_ADD` · `NIM_MODIFY` 공용). 옛 아이콘은 지운다.
    fn apply(hwnd: Hwnd, op: u32) {
        let Some(c) = content() else { return };
        let icon = hicon(&c);
        let mut nid = blank(hwnd);
        nid.flags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
        nid.callback_message = WM_APP_CALLBACK;
        nid.icon = icon;
        nid.tip = tip_cells(&c.tooltip);
        // SAFETY: `nid`는 다 채운 지역 값이고 호출 동안만 쓰인다.
        let ok = unsafe { Shell_NotifyIconW(op, &mut nid) } != 0;
        if ok {
            // 고치기(`NIM_MODIFY`)가 됐다는 것도 아이콘이 올라 있다는 뜻이다 — 셸이 느려 넣기의 답이 시간
            // 안에 오지 않으면 아이콘은 올랐는데 넣기가 실패로 돌아올 수 있다.
            SHOWN.store(true, Ordering::Release);
            stop_retry(hwnd);
        } else if op == NIM_ADD {
            SHOWN.store(false, Ordering::Release);
            if RETRIES_LEFT.load(Ordering::Acquire) == 0 {
                // 처음 거절됐다 — 잠시 뒤 다시 넣어 본다(이미 세는 중이면 그대로 둔다).
                RETRIES_LEFT.store(RETRY_MAX, Ordering::Release);
                // SAFETY: 우리 창의 타이머 · 콜백 없이 `WM_TIMER`로 받는다.
                unsafe {
                    SetTimer(hwnd, RETRY_TIMER, RETRY_MS, core::ptr::null());
                }
            }
        }
        let prev = PREV_ICON.swap(icon, Ordering::AcqRel);
        if prev != 0 {
            // SAFETY: 우리가 만든 `HICON`이고 셸은 제 사본을 쓴다.
            unsafe {
                DestroyIcon(prev);
            }
        }
    }

    fn stop_retry(hwnd: Hwnd) {
        if RETRIES_LEFT.swap(0, Ordering::AcqRel) != 0 {
            // SAFETY: 우리가 건 타이머.
            unsafe {
                KillTimer(hwnd, RETRY_TIMER);
            }
        }
    }

    fn show_menu(hwnd: Hwnd) {
        let Some(c) = content() else { return };
        if c.items.is_empty() {
            return;
        }
        let labels: Vec<Vec<u16>> = c
            .items
            .iter()
            .map(|it| match it {
                TrayItem::Action { label, .. } => wide(label),
                TrayItem::Separator => Vec::new(),
            })
            .collect();
        // SAFETY: 메뉴는 이 함수 안에서 만들고 지운다 · 글은 호출 동안 살아 있는 `labels`.
        // `SetForegroundWindow`를 먼저 부르지 않으면 바깥을 눌러도 메뉴가 닫히지 않는다(MSDN).
        let cmd = unsafe {
            SetForegroundWindow(hwnd);
            let menu = CreatePopupMenu();
            if menu == 0 {
                return;
            }
            for (i, it) in c.items.iter().enumerate() {
                match it {
                    TrayItem::Action { enabled, .. } => {
                        let flags = if *enabled {
                            MF_STRING
                        } else {
                            MF_STRING | MF_GRAYED
                        };
                        AppendMenuW(menu, flags, i + 1, labels[i].as_ptr());
                    }
                    TrayItem::Separator => {
                        AppendMenuW(menu, MF_SEPARATOR, 0, core::ptr::null());
                    }
                }
            }
            let mut pt = Point { x: 0, y: 0 };
            GetCursorPos(&mut pt);
            let cmd = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON,
                pt.x,
                pt.y,
                0,
                hwnd,
                core::ptr::null(),
            );
            DestroyMenu(menu);
            cmd
        };
        if let Some(id) = usize::try_from(cmd).ok().and_then(|n| picked(&c.items, n)) {
            emit(TrayEvent::Item(id));
        }
    }

    unsafe extern "system" fn wndproc(hwnd: Hwnd, msg: u32, w: usize, l: isize) -> isize {
        match msg {
            WM_APP_CALLBACK => {
                // 옛 방식 콜백 — lParam의 아래 32비트 = 마우스 메시지.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                match l as u32 {
                    WM_LBUTTONUP => emit(TrayEvent::Activate),
                    WM_RBUTTONUP => show_menu(hwnd),
                    _ => {}
                }
                0
            }
            WM_APP_UPDATE => {
                // 오르지 못한 아이콘이면 실패할 뿐이다 — 다음 다시 넣기가 새 내용을 쓴다.
                apply(hwnd, NIM_MODIFY);
                0
            }
            WM_TIMER if w == RETRY_TIMER => {
                let left = RETRIES_LEFT.load(Ordering::Acquire);
                if left <= 1 || SHOWN.load(Ordering::Acquire) {
                    // 다 써 봤다(여기서 또 넣어 보면 거절이 세기를 처음부터 다시 건다) — 그만둔다.
                    stop_retry(hwnd);
                } else {
                    RETRIES_LEFT.store(left - 1, Ordering::Release);
                    // 먼저 고쳐 본다 — 되면 이미 올라 있던 것이다(넣기의 답만 늦었다). 안 되면 다시 넣는다.
                    apply(hwnd, NIM_MODIFY);
                    if !SHOWN.load(Ordering::Acquire) {
                        apply(hwnd, NIM_ADD);
                    }
                }
                0
            }
            WM_DESTROY => {
                HWND.store(0, Ordering::Release);
                SHOWN.store(false, Ordering::Release);
                let mut nid = blank(hwnd);
                // SAFETY: 창이 사라질 때 아이콘을 지운다 — `nid`는 다 채운 지역 값.
                unsafe {
                    Shell_NotifyIconW(NIM_DELETE, &mut nid);
                    PostQuitMessage(0);
                }
                let prev = PREV_ICON.swap(0, Ordering::AcqRel);
                if prev != 0 {
                    // SAFETY: 우리가 만든 `HICON`.
                    unsafe {
                        DestroyIcon(prev);
                    }
                }
                0
            }
            // explorer가 다시 떴다 — 아이콘을 다시 올린다.
            m if TASKBAR_CREATED.get() == Some(&m) => {
                apply(hwnd, NIM_ADD);
                0
            }
            // SAFETY: 나머지는 기본 처리(`WM_CLOSE` → `DestroyWindow` 포함).
            _ => unsafe { DefWindowProcW(hwnd, msg, w, l) },
        }
    }

    fn run() {
        let class_name = wide("NexaTrayWindow");
        // SAFETY: 클래스 등록 → 보이지 않는 일반 창 → 메시지 루프. 포인터는 모두 호출 동안 살아 있는 지역 값이다.
        // 창을 만들지 못하면 스레드만 끝난다(앱은 트레이 없이 돈다).
        unsafe {
            let instance = GetModuleHandleW(core::ptr::null());
            let class = WndClassW {
                style: 0,
                wnd_proc: Some(wndproc),
                cls_extra: 0,
                wnd_extra: 0,
                instance,
                icon: 0,
                cursor: 0,
                background: 0,
                menu_name: core::ptr::null(),
                class_name: class_name.as_ptr(),
            };
            if RegisterClassW(&class) == 0 {
                return;
            }
            let _ = TASKBAR_CREATED.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                class_name.as_ptr(),
                0, // WS_OVERLAPPED · 보이지 않는다
                0,
                0,
                0,
                0,
                0,
                0,
                instance,
                core::ptr::null(),
            );
            if hwnd == 0 {
                return;
            }
            HWND.store(hwnd, Ordering::Release);
            apply(hwnd, NIM_ADD);
            let mut msg = Msg {
                hwnd: 0,
                message: 0,
                w_param: 0,
                l_param: 0,
                time: 0,
                pt_x: 0,
                pt_y: 0,
            };
            while GetMessageW(&mut msg, 0, 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            // 루프가 다른 까닭으로 끝났으면(창이 아직 있으면) 치운다.
            let left = HWND.swap(0, Ordering::AcqRel);
            if left != 0 {
                DestroyWindow(left);
            }
        }
    }

    pub(super) fn spawn(content: TrayContent, on_event: OnEvent) -> bool {
        if STATE.set(Mutex::new(content)).is_err() {
            return false; // 이미 떴다(지운 뒤에도 다시 띄우지 않는다)
        }
        let _ = ON_EVENT.set(on_event);
        std::thread::Builder::new()
            .name("nexa-tray".into())
            .spawn(run)
            .is_ok()
    }

    pub(super) fn update(content: TrayContent) {
        let Some(state) = STATE.get() else { return };
        if let Ok(mut g) = state.lock() {
            *g = content;
        }
        let hwnd = HWND.load(Ordering::Acquire);
        if hwnd != 0 {
            // SAFETY: 살아 있는 트레이 창에 "바뀌었다"만 알린다(창이 그새 사라졌으면 실패할 뿐이다).
            unsafe {
                PostMessageW(hwnd, WM_APP_UPDATE, 0, 0);
            }
        }
    }

    pub(super) fn is_shown() -> bool {
        SHOWN.load(Ordering::Acquire)
    }

    pub(super) fn remove() {
        let hwnd = HWND.load(Ordering::Acquire);
        if hwnd != 0 {
            // SAFETY: 트레이 스레드가 창을 닫고 아이콘을 지울 때까지 기다린다(`SendMessageW`는 다른 스레드의 창이면
            // 그 스레드가 처리할 때까지 막는다 · 창이 그새 사라졌으면 곧바로 돌아온다).
            unsafe {
                SendMessageW(hwnd, WM_CLOSE, 0, 0);
            }
        }
    }

    /// Windows의 앱 아이콘은 창 아이콘(호스트가 창을 만들 때)과 exe 리소스의 몫이다.
    pub(super) fn set_app_icon(_rgba: &[u8], _side: u32) -> bool {
        false
    }
    pub(super) fn set_dock_visible(_visible: bool) -> bool {
        false
    }
    pub(super) fn on_dock_reopen(_on_reopen: Box<dyn Fn() + Send + Sync>) -> bool {
        false
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{icon_ok, picked, premultiplied, OnEvent, TrayContent, TrayEvent, TrayItem};
    use core::ffi::{c_char, c_void, CStr};
    use std::cell::RefCell;
    use std::sync::OnceLock;

    pub(super) const FAILURE_HINT: &str =
        "the menu bar icon could not be created (it must be made on the main thread)";

    type Id = *mut c_void;
    type Sel = *const c_void;
    type Imp = unsafe extern "C" fn();

    #[repr(C)]
    struct NsSize {
        w: f64,
        h: f64,
    }

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_msgSend();
        fn objc_allocateClassPair(superclass: Id, name: *const c_char, extra: usize) -> Id;
        fn objc_registerClassPair(cls: Id);
        fn class_addMethod(cls: Id, sel: Sel, imp: Imp, types: *const c_char) -> i8;
        fn object_getClass(obj: Id) -> Id;
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }

    // AppKit을 링크해 클래스(NSStatusBar 등)가 적재되게 한다.
    #[link(name = "AppKit", kind = "framework")]
    extern "C" {}

    /// `NSVariableStatusItemLength`.
    const VARIABLE_LENGTH: f64 = -1.0;
    /// `NSUTF8StringEncoding`.
    const UTF8: usize = 4;
    /// 메뉴 막대 그림의 표시 크기(pt) — 32px 원본이면 레티나에서 2배로 선명하다.
    const ICON_PT: f64 = 18.0;

    struct State {
        item: Id,
        menu: Id,
        target: Id,
        items: Vec<TrayItem>,
    }

    thread_local! {
        // NSStatusItem은 메인 스레드의 것이다 — 상태도 그 스레드에만 둔다.
        static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    }
    static ON_EVENT: OnceLock<OnEvent> = OnceLock::new();

    fn sel(name: &'static CStr) -> Sel {
        // SAFETY: NUL로 끝나는 정적 C 문자열.
        unsafe { sel_registerName(name.as_ptr()) }
    }
    fn class(name: &'static CStr) -> Id {
        // SAFETY: NUL로 끝나는 정적 C 문자열.
        unsafe { objc_getClass(name.as_ptr()) }
    }

    // `objc_msgSend`는 부르는 쪽 서명으로 바꿔 부른다(nexa-sys `layer_present.rs` · `open_files.rs`와 같은 규칙).
    // 받는 쪽이 nil이면 0/nil이 돌아온다(여기서 쓰는 반환형은 모두 정수 · 포인터다).
    unsafe fn send(obj: Id, s: Sel) -> Id {
        let f: unsafe extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s)
    }
    unsafe fn send_void(obj: Id, s: Sel) {
        let f: unsafe extern "C" fn(Id, Sel) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s);
    }
    unsafe fn send_bool(obj: Id, s: Sel) -> bool {
        let f: unsafe extern "C" fn(Id, Sel) -> i8 = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s) != 0
    }
    unsafe fn send_isize(obj: Id, s: Sel) -> isize {
        let f: unsafe extern "C" fn(Id, Sel) -> isize =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s)
    }
    unsafe fn set_id(obj: Id, s: Sel, a: Id) {
        let f: unsafe extern "C" fn(Id, Sel, Id) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, a);
    }
    unsafe fn set_sel(obj: Id, s: Sel, a: Sel) {
        let f: unsafe extern "C" fn(Id, Sel, Sel) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, a);
    }
    unsafe fn set_bool(obj: Id, s: Sel, a: bool) {
        let f: unsafe extern "C" fn(Id, Sel, i8) = std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, i8::from(a));
    }
    unsafe fn set_isize(obj: Id, s: Sel, a: isize) {
        let f: unsafe extern "C" fn(Id, Sel, isize) =
            std::mem::transmute(objc_msgSend as *const ());
        f(obj, s, a);
    }

    /// 자동 해제 풀 — 이벤트 루프가 돌기 전(풀이 없다)에 불려도 AppKit이 내놓는 임시 객체가 새지 않게 한다.
    struct Pool(*mut c_void);
    impl Pool {
        fn new() -> Self {
            // SAFETY: 짝이 되는 `Pop`은 `Drop`에서 같은 스레드로 부른다.
            Self(unsafe { objc_autoreleasePoolPush() })
        }
    }
    impl Drop for Pool {
        fn drop(&mut self) {
            // SAFETY: `new`에서 받은 풀.
            unsafe { objc_autoreleasePoolPop(self.0) }
        }
    }

    /// 우리가 가진(+1) `NSString` — 쓰고 나서 `release`한다.
    unsafe fn ns_string(s: &str) -> Id {
        let f: unsafe extern "C" fn(Id, Sel, *const u8, usize, usize) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        f(
            send(class(c"NSString"), sel(c"alloc")),
            sel(c"initWithBytes:length:encoding:"),
            s.as_ptr(),
            s.len(),
            UTF8,
        )
    }
    unsafe fn release(obj: Id) {
        if !obj.is_null() {
            send_void(obj, sel(c"release"));
        }
    }
    unsafe fn set_string(obj: Id, s: Sel, text: &str) {
        let ns = ns_string(text);
        if !ns.is_null() {
            set_id(obj, s, ns);
            release(ns);
        }
    }

    fn main_thread() -> bool {
        // SAFETY: 인자 없는 클래스 메서드.
        unsafe { send_bool(class(c"NSThread"), sel(c"isMainThread")) }
    }

    fn emit(ev: TrayEvent) {
        if let Some(cb) = ON_EVENT.get() {
            cb(ev);
        }
    }

    /// `- (void)nexaTrayItem:(id)sender` — 고른 줄(태그 = 줄 번호 + 1)을 호스트의 id로 바꿔 알린다.
    unsafe extern "C" fn item_imp(_this: Id, _sel: Sel, sender: Id) {
        if sender.is_null() {
            return;
        }
        let Ok(command) = usize::try_from(send_isize(sender, sel(c"tag"))) else {
            return;
        };
        // 콜백을 부르기 전에 빌림을 놓는다(콜백이 `update`를 부를 수 있다).
        let id = STATE.with(|s| {
            s.try_borrow()
                .ok()
                .and_then(|g| g.as_ref().and_then(|st| picked(&st.items, command)))
        });
        if let Some(id) = id {
            emit(TrayEvent::Item(id));
        }
    }

    /// 메뉴 항목의 대상 클래스(한 번만 등록한다). 실패 = nil.
    unsafe fn target_class() -> Id {
        let name = c"NexaTrayTarget";
        let existing = objc_getClass(name.as_ptr());
        if !existing.is_null() {
            return existing;
        }
        let cls = objc_allocateClassPair(class(c"NSObject"), name.as_ptr(), 0);
        if cls.is_null() {
            return cls;
        }
        let imp: Imp = std::mem::transmute(item_imp as unsafe extern "C" fn(Id, Sel, Id));
        class_addMethod(cls, sel(c"nexaTrayItem:"), imp, c"v@:@".as_ptr());
        objc_registerClassPair(cls);
        cls
    }

    /// RGBA → 우리가 가진(+1) `NSImage`. 실패 = nil.
    unsafe fn image(c: &TrayContent) -> Id {
        if !icon_ok(c) {
            return core::ptr::null_mut();
        }
        image_of(&c.rgba, c.side, ICON_PT, c.template)
    }

    /// `rgba`(길이 = side × side × 4 — 부르는 쪽이 확인) → 한 변 `pt` 포인트의 `NSImage`(+1). 실패 = nil.
    unsafe fn image_of(rgba: &[u8], side: u32, pt: f64, template: bool) -> Id {
        let side = side as isize;
        type Init = unsafe extern "C" fn(
            Id,
            Sel,
            *mut *mut u8,
            isize,
            isize,
            isize,
            isize,
            i8,
            i8,
            Id,
            isize,
            isize,
        ) -> Id;
        let init: Init = std::mem::transmute(objc_msgSend as *const ());
        let space = ns_string("NSDeviceRGBColorSpace");
        let rep = init(
            send(class(c"NSBitmapImageRep"), sel(c"alloc")),
            sel(c"initWithBitmapDataPlanes:pixelsWide:pixelsHigh:bitsPerSample:samplesPerPixel:hasAlpha:isPlanar:colorSpaceName:bytesPerRow:bitsPerPixel:"),
            core::ptr::null_mut(),
            side,
            side,
            8,
            4,
            1,
            0,
            space,
            side * 4,
            32,
        );
        release(space);
        if rep.is_null() {
            return rep;
        }
        let data: unsafe extern "C" fn(Id, Sel) -> *mut u8 =
            std::mem::transmute(objc_msgSend as *const ());
        let px = data(rep, sel(c"bitmapData"));
        if px.is_null() {
            release(rep);
            return core::ptr::null_mut();
        }
        // `icon_ok`가 길이 = side × side × 4를 보장했고, 표현도 같은 크기로 만들었다(미리 곱해도 길이는 같다).
        let pre = premultiplied(rgba);
        core::ptr::copy_nonoverlapping(pre.as_ptr(), px, pre.len());
        let with_size: unsafe extern "C" fn(Id, Sel, NsSize) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        let img = with_size(
            send(class(c"NSImage"), sel(c"alloc")),
            sel(c"initWithSize:"),
            NsSize { w: pt, h: pt },
        );
        if !img.is_null() {
            set_id(img, sel(c"addRepresentation:"), rep);
            set_bool(img, sel(c"setTemplate:"), template);
        }
        release(rep);
        img
    }

    pub(super) fn set_dock_visible(visible: bool) -> bool {
        if !main_thread() {
            return false;
        }
        let _pool = Pool::new();
        // SAFETY: 메인 스레드 · 인자는 정수 하나(`NSApplicationActivationPolicy`: 0 = Regular · 1 = Accessory)와 BOOL.
        unsafe {
            let app = send(class(c"NSApplication"), sel(c"sharedApplication"));
            if app.is_null() {
                return false;
            }
            set_isize(app, sel(c"setActivationPolicy:"), isize::from(!visible));
            if visible {
                set_bool(app, sel(c"activateIgnoringOtherApps:"), true);
            }
        }
        true
    }

    static ON_REOPEN: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();

    /// `- (BOOL)applicationShouldHandleReopen:(NSApplication *)app hasVisibleWindows:(BOOL)visible` —
    /// 보이는 창이 없을 때만 호스트에 알린다. `YES` = 나머지는 AppKit이 하던 대로.
    unsafe extern "C" fn reopen_imp(_this: Id, _sel: Sel, _app: Id, visible: i8) -> i8 {
        if visible == 0 {
            if let Some(cb) = ON_REOPEN.get() {
                cb();
            }
        }
        1
    }

    /// `cls`에 다시 부르기 메서드를 더한다. 이미 있으면(클래스 자신의 것) 더하지 않고 `false`.
    unsafe fn add_reopen(cls: Id) -> bool {
        let imp: Imp =
            std::mem::transmute(reopen_imp as unsafe extern "C" fn(Id, Sel, Id, i8) -> i8);
        // 형식 글: BOOL 반환 · self · _cmd · id · BOOL(arm64의 BOOL = `B` · x86_64 = `c`).
        let types = if cfg!(target_arch = "aarch64") {
            c"B@:@B"
        } else {
            c"c@:@c"
        };
        class_addMethod(
            cls,
            sel(c"applicationShouldHandleReopen:hasVisibleWindows:"),
            imp,
            types.as_ptr(),
        ) != 0
    }

    pub(super) fn on_dock_reopen(on_reopen: Box<dyn Fn() + Send + Sync>) -> bool {
        if !main_thread() {
            return false;
        }
        let _pool = Pool::new();
        // SAFETY: 메인 스레드 · 인자 없는 메시지 둘과 런타임 조회 · 대리자가 nil이면 그만둔다.
        unsafe {
            let app = send(class(c"NSApplication"), sel(c"sharedApplication"));
            let delegate = send(app, sel(c"delegate"));
            if delegate.is_null() {
                return false;
            }
            // 대리자가 이미 답하는 메서드면(제 것이든 물려받은 것이든) 덮지 않는다.
            let f: unsafe extern "C" fn(Id, Sel, Sel) -> i8 =
                std::mem::transmute(objc_msgSend as *const ());
            let has = f(
                delegate,
                sel(c"respondsToSelector:"),
                sel(c"applicationShouldHandleReopen:hasVisibleWindows:"),
            ) != 0;
            if has || ON_REOPEN.get().is_some() {
                return false;
            }
            if !add_reopen(object_getClass(delegate)) {
                return false;
            }
            ON_REOPEN.set(on_reopen).is_ok()
        }
    }

    pub(super) fn set_app_icon(rgba: &[u8], side: u32) -> bool {
        if side == 0 || rgba.len() != (side as usize) * (side as usize) * 4 || !main_thread() {
            return false;
        }
        let _pool = Pool::new();
        // SAFETY: 메인 스레드 · 길이를 위에서 확인 · `NSApp`은 nil이어도 메시지가 무해하다 · 그림은 넘긴 뒤 놓는다
        // (`setApplicationIconImage:`가 제 몫을 잡는다).
        unsafe {
            let app = send(class(c"NSApplication"), sel(c"sharedApplication"));
            let img = image_of(rgba, side, f64::from(side), false);
            if app.is_null() || img.is_null() {
                return false;
            }
            set_id(app, sel(c"setApplicationIconImage:"), img);
            release(img);
        }
        true
    }

    /// 내용을 메뉴 막대에 올린다 — 메뉴는 통째로 다시 깐다(항목 몇 개뿐이다).
    unsafe fn apply(state: &mut State, c: &TrayContent) {
        let button = send(state.item, sel(c"button"));
        if !button.is_null() {
            let img = image(c);
            if !img.is_null() {
                set_id(button, sel(c"setImage:"), img);
                release(img);
            }
            set_string(button, sel(c"setToolTip:"), &c.tooltip);
        }
        send_void(state.menu, sel(c"removeAllItems"));
        for (i, it) in c.items.iter().enumerate() {
            match it {
                TrayItem::Action { label, enabled, .. } => {
                    let mi = send(send(class(c"NSMenuItem"), sel(c"alloc")), sel(c"init"));
                    if mi.is_null() {
                        continue;
                    }
                    set_string(mi, sel(c"setTitle:"), label);
                    set_isize(mi, sel(c"setTag:"), isize::try_from(i + 1).unwrap_or(0));
                    set_bool(mi, sel(c"setEnabled:"), *enabled);
                    if *enabled {
                        set_id(mi, sel(c"setTarget:"), state.target);
                        set_sel(mi, sel(c"setAction:"), sel(c"nexaTrayItem:"));
                    }
                    set_id(state.menu, sel(c"addItem:"), mi);
                    release(mi);
                }
                TrayItem::Separator => {
                    let sep = send(class(c"NSMenuItem"), sel(c"separatorItem"));
                    if !sep.is_null() {
                        set_id(state.menu, sel(c"addItem:"), sep);
                    }
                }
            }
        }
        state.items.clone_from(&c.items);
    }

    pub(super) fn spawn(content: TrayContent, on_event: OnEvent) -> bool {
        if !main_thread() || ON_EVENT.get().is_some() {
            return false;
        }
        let _pool = Pool::new();
        // SAFETY: 메인 스레드 · 셀렉터와 클래스 이름은 정적 C 문자열 · 각 호출의 서명은 AppKit 문서의 것과 같다.
        // nil이 돌아오면 그 자리에서 그만둔다.
        let state = unsafe {
            let target_cls = target_class();
            if target_cls.is_null() {
                return false;
            }
            let target = send(send(target_cls, sel(c"alloc")), sel(c"init"));
            let bar = send(class(c"NSStatusBar"), sel(c"systemStatusBar"));
            if target.is_null() || bar.is_null() {
                release(target);
                return false;
            }
            let with_length: unsafe extern "C" fn(Id, Sel, f64) -> Id =
                std::mem::transmute(objc_msgSend as *const ());
            let item = with_length(bar, sel(c"statusItemWithLength:"), VARIABLE_LENGTH);
            let menu = send(send(class(c"NSMenu"), sel(c"alloc")), sel(c"init"));
            if item.is_null() || menu.is_null() {
                release(menu);
                release(target);
                return false;
            }
            // 막대가 항목을 쥐고 있지만 우리 몫도 하나 잡아 둔다(지울 때 놓는다).
            send(item, sel(c"retain"));
            // 끈 항목이 흐리게 남도록 — 안 끄면 AppKit이 대상 유무로 켜고 끈다.
            set_bool(menu, sel(c"setAutoenablesItems:"), false);
            set_id(item, sel(c"setMenu:"), menu);
            let mut state = State {
                item,
                menu,
                target,
                items: Vec::new(),
            };
            apply(&mut state, &content);
            state
        };
        let _ = ON_EVENT.set(on_event);
        STATE.with(|s| *s.borrow_mut() = Some(state));
        true
    }

    pub(super) fn update(content: TrayContent) {
        if !main_thread() {
            return;
        }
        let _pool = Pool::new();
        STATE.with(|s| {
            if let Ok(mut g) = s.try_borrow_mut() {
                if let Some(state) = g.as_mut() {
                    // SAFETY: 메인 스레드 · `state`의 객체는 `spawn`이 잡아 둔 살아 있는 것이다.
                    unsafe { apply(state, &content) }
                }
            }
        });
    }

    pub(super) fn is_shown() -> bool {
        if !main_thread() {
            return false;
        }
        STATE.with(|s| {
            s.try_borrow().is_ok_and(|g| {
                g.as_ref().is_some_and(|st| {
                    // SAFETY: 메인 스레드 · `spawn`이 잡아 둔 살아 있는 항목에 인자 없는 조회를 보낸다.
                    !unsafe { send(st.item, sel(c"button")) }.is_null()
                })
            })
        })
    }

    pub(super) fn remove() {
        if !main_thread() {
            return;
        }
        let _pool = Pool::new();
        let state = STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut g| g.take()));
        if let Some(state) = state {
            // SAFETY: 메인 스레드 · `spawn`이 잡아 둔 객체를 막대에서 떼고 우리 몫을 놓는다.
            unsafe {
                let bar = send(class(c"NSStatusBar"), sel(c"systemStatusBar"));
                if !bar.is_null() {
                    set_id(bar, sel(c"removeStatusItem:"), state.item);
                }
                release(state.item);
                release(state.menu);
                release(state.target);
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::atomic::{AtomicU32, Ordering};

        static CALLS: AtomicU32 = AtomicU32::new(0);

        /// 시험용 클래스에 메서드를 더하고 OS가 부르듯 메시지를 보낸다(앱 · 창 · 대리자 없이).
        #[test]
        fn reopen_is_added_once_and_tells_the_host_only_when_no_window_is_visible() {
            // SAFETY: 이 시험만 쓰는 새 클래스 · 메시지의 서명은 더한 메서드와 같다.
            unsafe {
                let cls =
                    objc_allocateClassPair(class(c"NSObject"), c"NexaTrayReopenTest".as_ptr(), 0);
                assert!(!cls.is_null());
                objc_registerClassPair(cls);
                assert!(add_reopen(cls), "added to a class that lacks it");
                assert!(!add_reopen(cls), "never replaced once it is there");
                let _ = ON_REOPEN.set(Box::new(|| {
                    CALLS.fetch_add(1, Ordering::SeqCst);
                }));
                let obj = send(cls, sel(c"new"));
                let s = sel(c"applicationShouldHandleReopen:hasVisibleWindows:");
                let call: unsafe extern "C" fn(Id, Sel, Id, i8) -> i8 =
                    std::mem::transmute(objc_msgSend as *const ());
                assert_eq!(call(obj, s, core::ptr::null_mut(), 1), 1);
                assert_eq!(
                    CALLS.load(Ordering::SeqCst),
                    0,
                    "a window is visible: nothing to do"
                );
                assert_eq!(call(obj, s, core::ptr::null_mut(), 0), 1);
                assert_eq!(
                    CALLS.load(Ordering::SeqCst),
                    1,
                    "no window: the host is told"
                );
                release(obj);
            }
            // 메인 스레드가 아니면(시험 스레드) 공개 함수는 걸지 않는다.
            assert!(!on_dock_reopen(Box::new(|| {})));
        }
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod imp {
    use super::{OnEvent, TrayContent};

    pub(super) const FAILURE_HINT: &str =
        "a tray icon is not supported on this system yet (Windows and macOS only)";

    pub(super) fn spawn(_content: TrayContent, _on_event: OnEvent) -> bool {
        false
    }
    pub(super) fn update(_content: TrayContent) {}
    pub(super) fn is_shown() -> bool {
        false
    }
    pub(super) fn remove() {}
    pub(super) fn set_app_icon(_rgba: &[u8], _side: u32) -> bool {
        false
    }
    pub(super) fn set_dock_visible(_visible: bool) -> bool {
        false
    }
    pub(super) fn on_dock_reopen(_on_reopen: Box<dyn Fn() + Send + Sync>) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(id: u32, enabled: bool) -> TrayItem {
        TrayItem::Action {
            id,
            label: format!("item {id}"),
            enabled,
        }
    }

    #[test]
    fn picked_maps_a_menu_line_to_the_hosts_id() {
        let items = [
            action(7, false),
            TrayItem::Separator,
            action(0, true),
            action(7, true),
        ];
        assert_eq!(picked(&items, 0), None, "0 = nothing picked");
        assert_eq!(picked(&items, 1), None, "a disabled line");
        assert_eq!(picked(&items, 2), None, "a separator");
        assert_eq!(picked(&items, 3), Some(0), "id 0 is a normal id");
        assert_eq!(picked(&items, 4), Some(7), "ids may repeat");
        assert_eq!(picked(&items, 5), None, "past the end");
        assert_eq!(picked(&[], 1), None);
    }

    #[test]
    fn icon_must_match_its_declared_size() {
        let ok = TrayContent {
            rgba: vec![0; 2 * 2 * 4],
            side: 2,
            ..TrayContent::default()
        };
        assert!(icon_ok(&ok));
        assert!(!icon_ok(&TrayContent::default()), "no picture");
        assert!(!icon_ok(&TrayContent { side: 3, ..ok }));
        assert!(!icon_ok(&TrayContent {
            rgba: vec![0; 257 * 257 * 4],
            side: 257,
            ..TrayContent::default()
        }));
    }

    #[test]
    fn premultiplied_scales_colour_by_alpha_and_keeps_alpha() {
        assert_eq!(
            premultiplied(&[255, 128, 0, 255, 255, 128, 10, 0, 255, 100, 1, 128]),
            [255, 128, 0, 255, 0, 0, 0, 0, 128, 50, 1, 128]
        );
    }

    #[test]
    fn bgra_swaps_red_and_blue_and_keeps_alpha() {
        assert_eq!(bgra(&[1, 2, 3, 4, 5, 6, 7, 8]), [3, 2, 1, 4, 7, 6, 5, 8]);
    }

    #[test]
    fn tip_is_cut_at_127_units_without_splitting_a_pair() {
        let short = tip_cells("Nexa Link");
        assert_eq!(
            &short[..9],
            &"Nexa Link".encode_utf16().collect::<Vec<_>>()[..]
        );
        assert_eq!(short[9], 0);

        let long = tip_cells(&"가".repeat(200));
        assert!(long[..127].iter().all(|&u| u == '가' as u16));
        assert_eq!(long[127], 0, "the last cell stays NUL");

        // 126칸을 채운 뒤 2칸짜리 글자(대리 쌍)는 들어가지 못한다 — 반쪽만 넣지 않는다.
        let pair = tip_cells(&format!("{}😀", "a".repeat(126)));
        assert_eq!(pair[125], 'a' as u16);
        assert_eq!(pair[126], 0);
    }

    #[cfg(not(any(windows, target_os = "macos")))]
    #[test]
    fn unsupported_systems_say_so() {
        assert!(spawn(TrayContent::default(), |_| {}).is_none());
        assert!(failure_hint().contains("not supported"));
    }
}
