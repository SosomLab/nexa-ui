//! OS 셸 아이콘·종류 이름(docs/20 §2 `kind` — **OS 차이는 여기에만**).
//!
//! 사용자 09-15: 파일 대화상자에 "OS에서 지정된 폴더 이미지"를 탐색기처럼 보이게. 세 OS 동일 화면이 원칙(D-6)이지만
//! 사용자가 OS 아이콘을 명시해 **있으면 OS 것 · 없으면 자체 그림**으로 한다 — 호출자(nexa-dlg)가 `None`이면 자체 마스크로 폴백.
//!
//! - Windows: `SHGetFileInfoW`(shell32 인박스) — 확장자 기반은 `SHGFI_USEFILEATTRIBUTES`로 **디스크를 건드리지 않는다**(빠름 · 확장자마다 1회 캐시는 호출자) ·
//!   실제 경로 기반은 특수 폴더(다운로드·문서 …)의 고유 아이콘. HICON → 32bpp DIB(알파 있으면 그대로 · 없으면 마스크).
//! - macOS(`NSWorkspace iconForFile`)·Linux(테마 아이콘)는 후속 — 지금은 `None`(자체 그림).

/// RGBA 픽셀 아이콘(외부 타입 의존 0 — 호출자가 자기 이미지 타입으로 바꾼다).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaIcon {
    /// 폭.
    pub w: u32,
    /// 높이.
    pub h: u32,
    /// `w*h*4` RGBA.
    pub rgba: Vec<u8>,
}

/// OS 아이콘 서비스 켜기/끄기(설정 `file.os_icons` · 끄면 조회가 즉시 `None` = 호스트가 코드 도형으로 · 09-17 실행 속도 향상).
static OS_ICONS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

pub fn set_os_icons(on: bool) {
    OS_ICONS.store(on, std::sync::atomic::Ordering::Relaxed);
}

#[must_use]
pub fn os_icons_enabled() -> bool {
    OS_ICONS.load(std::sync::atomic::Ordering::Relaxed)
}

/// 경로 아이콘에 **링크 화살표 오버레이**를 얹을지(기본 꺼짐 = 종전과 같음 · nexa-dir3 GAP-008 — 탐색기처럼 `.lnk` · 심볼릭 링크 ·
/// 정션에 화살표). Windows `SHGFI_LINKOVERLAY` — 셸이 링크라고 판단한 항목에만 얹는다(일반 파일·폴더는 그대로). 다른 OS는 영향 없음.
/// 아이콘 캐시([`IconService`])는 결과를 보관하므로 **첫 조회 전에**(앱 시작 때) 정한다.
static LINK_OVERLAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_link_overlay(on: bool) {
    LINK_OVERLAY.store(on, std::sync::atomic::Ordering::Relaxed);
}

#[must_use]
pub fn link_overlay_enabled() -> bool {
    LINK_OVERLAY.load(std::sync::atomic::Ordering::Relaxed)
}

/// 확장자(점 없음 · 소문자) 또는 폴더의 **종류별** 아이콘(디스크 접근 없음).
#[must_use]
pub fn icon_for_kind(ext: &str, is_dir: bool, large: bool) -> Option<RgbaIcon> {
    if !os_icons_enabled() {
        return None;
    }
    imp::icon_for_kind(ext, is_dir, large)
}

/// 실제 경로의 아이콘(특수 폴더·드라이브 — 셸이 경로를 본다 · 느릴 수 있어 사이드바 같은 소수 항목에만).
#[must_use]
pub fn icon_for_path(path: &std::path::Path, large: bool) -> Option<RgbaIcon> {
    if !os_icons_enabled() {
        return None;
    }
    imp::icon_for_path(path, large, link_overlay_enabled())
}

/// OS가 붙이는 종류 이름(예: "파일 폴더" · "Microsoft Word 문서") — 확장자 기반 · 없으면 `None`.
#[must_use]
pub fn kind_name(ext: &str, is_dir: bool) -> Option<String> {
    imp::kind_name(ext, is_dir)
}

// ───────────────────────── 아이콘 서비스(비동기 · 캐시 · 상한) ─────────────────────────
//
// ★ 실측(09-15 Windows 11): `icon_for_kind` ≈ 12ms/확장자 · `kind_name` ≈ 2ms · `icon_for_path`(홈) ≈ 17ms — UI 스레드에서 동기로
// 부르면 폴더 하나 여는 데 수백 ms가 샌다. 그래서 **조회는 워커 스레드**(COM STA · 요청 채널) · 호출자는 즉시 캐시 값 또는
// `Pending`을 받고 자체 그림으로 그리다가 `version()`이 바뀌면 다시 그린다. 캐시는 프로세스 수명(대화상자를 다시 열어도 0ms) ·
// **상한 512개**(16×16×4 ≈ 1KB → ≤ 0.5MB · 오래된 것부터 버림) · 실패도 기억(재조회 0).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};

/// 조회 키.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum IconKey {
    /// 종류(폴더 또는 확장자 · 디스크 접근 없음).
    Kind {
        /// 점 없는 소문자 확장자(폴더면 빈 문자열).
        ext: String,
        /// 폴더인가.
        is_dir: bool,
    },
    /// 실제 경로(특수 폴더·드라이브 고유 아이콘 · 셸이 경로를 본다).
    Path(PathBuf),
    /// 실제 경로 — **링크 화살표 없이**(151차 · [`set_link_overlay`]가 켜져 있어도). 앱 실행 별칭(WindowsApps의 `wt.exe` 등 =
    /// 재분석 지점)처럼 셸이 링크로 보는 실행 파일의 아이콘을 런처 · 툴바에 그릴 때 — 화살표가 붙으면 아이콘이 지저분하다.
    PathPlain(PathBuf),
}

/// 조회 결과 — 캐시에 있으면 즉시, 없으면 워커에 맡기고 `Pending`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lookup<T> {
    /// 결과(`None` = 이 OS/종류에 아이콘 없음 → 호출자 자체 그림).
    Ready(Option<T>),
    /// 조회 중 — 지금은 자체 그림으로 · `version()`이 바뀌면 다시 묻는다.
    Pending,
}

enum Req {
    Icon(IconKey, bool),
    Name(String, bool),
}

#[derive(Default)]
struct Inner {
    icons: HashMap<(IconKey, bool), Option<Arc<RgbaIcon>>>,
    order: VecDeque<(IconKey, bool)>,
    names: HashMap<(String, bool), Option<String>>,
    pending_icons: HashSet<(IconKey, bool)>,
    pending_names: HashSet<(String, bool)>,
}

/// 프로세스 전역 아이콘 서비스([`IconService::global`]).
pub struct IconService {
    inner: Mutex<Inner>,
    version: AtomicU64,
    tx: Mutex<Option<Sender<Req>>>,
}

impl std::fmt::Debug for IconService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IconService")
            .field("version", &self.version.load(Ordering::Relaxed))
            .finish_non_exhaustive()
    }
}

/// 캐시 상한 기본값(아이콘 수).
pub const ICON_CACHE_MAX: usize = 512;
/// 현재 상한(전역 · 호스트가 설정 `file.icon_cache`로 [`set_icon_cache_max`] · nexa-sql docs/39 §3-6 T-90d).
static ICON_CACHE_LIMIT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(ICON_CACHE_MAX);

/// OS 아이콘 캐시 상한을 바꾼다(0은 1로) — 전역 서비스가 이미 넘쳐 있으면 오래된 것부터 즉시 버린다.
pub fn set_icon_cache_max(n: usize) {
    ICON_CACHE_LIMIT.store(n.max(1), Ordering::Relaxed);
    if let Some(svc) = GLOBAL.get() {
        let mut g = svc.lock();
        trim(&mut g);
    }
}

/// 현재 아이콘 캐시 상한.
#[must_use]
pub fn icon_cache_max() -> usize {
    ICON_CACHE_LIMIT.load(Ordering::Relaxed)
}

/// LRU 순서(`order`)에서 상한을 넘는 만큼 앞(오래된 것)에서 버린다.
fn trim(g: &mut Inner) {
    let max = icon_cache_max();
    while g.order.len() > max {
        if let Some(old) = g.order.pop_front() {
            g.icons.remove(&old);
        }
    }
}

static GLOBAL: OnceLock<IconService> = OnceLock::new();

impl IconService {
    /// 전역 인스턴스(워커는 첫 요청 때 만든다).
    pub fn global() -> &'static IconService {
        GLOBAL.get_or_init(|| IconService {
            inner: Mutex::new(Inner::default()),
            version: AtomicU64::new(0),
            tx: Mutex::new(None),
        })
    }

    /// 결과가 하나라도 도착할 때마다 1씩 오른다 — 호출자는 마지막에 본 값과 비교해 다시 묻는다.
    #[must_use]
    pub fn version(&self) -> u64 {
        self.version.load(Ordering::Acquire)
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn send(&self, req: Req) {
        let mut tx = self
            .tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if tx.is_none() {
            let (s, r) = mpsc::channel::<Req>();
            let spawned = std::thread::Builder::new()
                .name("nexa-fs-icons".into())
                .spawn(move || {
                    // ★ COM 아파트먼트는 이 스레드의 수명과 같다 — 진입에서 CoInitializeEx · 빠져나갈 때 CoUninitialize.
                    //   (09-15 누수 점검: 초기화만 하고 스레드가 끝나면 STA 아파트먼트(셸 아이콘 캐시·핸들·GDI)가
                    //   워커 수명마다 하나씩 남는다 → 대화상자 열고 닫을 때마다 핸들 +N.)
                    let _com = imp::ComApartment::enter();
                    // ★ 유휴 30초면 스레드를 거둔다(사용자 09-15 "사용 후 회수") — tx를 None으로 되돌려 다음 요청이 새로 만든다.
                    //   종료 결정과 tx 해제는 같은 잠금 아래에서 · 그 사이 도착한 요청은 처리하고 계속 산다(유실 0).
                    //   `release_worker()`가 tx를 떨어뜨리면 Disconnected로 즉시 빠져나간다.
                    loop {
                        let req = match r.recv_timeout(std::time::Duration::from_secs(30)) {
                            Ok(req) => req,
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                let svc = IconService::global();
                                let mut tx = svc
                                    .tx
                                    .lock()
                                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                                match r.try_recv() {
                                    Ok(req) => {
                                        drop(tx);
                                        req
                                    }
                                    Err(_) => {
                                        *tx = None;
                                        return;
                                    }
                                }
                            }
                            Err(mpsc::RecvTimeoutError::Disconnected) => return,
                        };
                        let svc = IconService::global();
                        match req {
                            Req::Icon(key, large) => {
                                let got = match &key {
                                    IconKey::Kind { ext, is_dir } => {
                                        imp::icon_for_kind(ext, *is_dir, large)
                                    }
                                    IconKey::Path(p) => {
                                        imp::icon_for_path(p, large, link_overlay_enabled())
                                    }
                                    IconKey::PathPlain(p) => imp::icon_for_path(p, large, false),
                                };
                                svc.store_icon(key, large, got.map(Arc::new));
                            }
                            Req::Name(ext, is_dir) => {
                                let got = imp::kind_name(&ext, is_dir);
                                svc.store_name(ext, is_dir, got);
                            }
                        }
                    }
                });
            if spawned.is_ok() {
                *tx = Some(s);
            }
        }
        if let Some(s) = tx.as_ref() {
            let _ = s.send(req);
        }
    }

    fn store_icon(&self, key: IconKey, large: bool, v: Option<Arc<RgbaIcon>>) {
        let mut g = self.lock();
        g.pending_icons.remove(&(key.clone(), large));
        g.order.push_back((key.clone(), large));
        g.icons.insert((key, large), v);
        trim(&mut g);
        drop(g);
        self.version.fetch_add(1, Ordering::AcqRel);
    }

    fn store_name(&self, ext: String, is_dir: bool, v: Option<String>) {
        let mut g = self.lock();
        g.pending_names.remove(&(ext.clone(), is_dir));
        g.names.insert((ext, is_dir), v);
        drop(g);
        self.version.fetch_add(1, Ordering::AcqRel);
    }

    /// 아이콘 조회 — 캐시 적중이면 즉시 · 아니면 워커에 맡기고 `Pending`(이 OS에 셸 아이콘이 없으면 즉시 `Ready(None)`).
    pub fn icon(&self, key: &IconKey, large: bool) -> Lookup<Arc<RgbaIcon>> {
        if !imp::SUPPORTED {
            return Lookup::Ready(None);
        }
        let mut g = self.lock();
        if let Some(v) = g.icons.get(&(key.clone(), large)) {
            return Lookup::Ready(v.clone());
        }
        if g.pending_icons.insert((key.clone(), large)) {
            drop(g);
            self.send(Req::Icon(key.clone(), large));
        }
        Lookup::Pending
    }

    /// OS 종류 이름 조회(같은 규칙).
    pub fn kind_name(&self, ext: &str, is_dir: bool) -> Lookup<String> {
        if !imp::SUPPORTED {
            return Lookup::Ready(None);
        }
        let mut g = self.lock();
        let k = (ext.to_string(), is_dir);
        if let Some(v) = g.names.get(&k) {
            return Lookup::Ready(v.clone());
        }
        if g.pending_names.insert(k.clone()) {
            drop(g);
            self.send(Req::Name(k.0, k.1));
        }
        Lookup::Pending
    }

    /// 워커 스레드를 지금 거둔다(대화상자가 닫힐 때 — 사용자 09-15 "사용 후 회수"). 캐시는 남는다(다음 열기 즉시 적중) ·
    /// 처리 중이던 요청 하나는 끝까지 저장되고 큐에 남은 요청은 버려진다(호출자가 이미 사라졌다) · 다음 요청이 새 워커를 만든다.
    pub fn release_worker(&self) {
        let mut tx = self
            .tx
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *tx = None;
        let mut g = self.lock();
        g.pending_icons.clear();
        g.pending_names.clear();
    }

    /// 캐시 비우기(진단·계측 — 앱은 상한([`icon_cache_max`] · 기본 512)으로 그대로 둔다).
    pub fn clear(&self) {
        let mut g = self.lock();
        g.icons.clear();
        g.order.clear();
        g.names.clear();
    }

    /// 캐시된 아이콘 수(진단).
    #[must_use]
    pub fn cached(&self) -> usize {
        self.lock().icons.len()
    }

    /// 아직 도착하지 않은 요청 수(호스트가 폴링 타이머를 유지할 근거).
    #[must_use]
    pub fn pending(&self) -> usize {
        let g = self.lock();
        g.pending_icons.len() + g.pending_names.len()
    }
}

/// `shell:` 별칭(탐색기 규약 · `shell:startup` `shell:common startup` `shell:downloads` `shell:::{GUID}` …) → 실제 폴더.
/// 접두가 아니면 `None`(호출자는 일반 경로로) · 해석 실패도 `None`.
/// Windows = `SHParseDisplayName`(KnownFolders 레지스트리 전부 · 향후 추가분 자동) · macOS/Linux = 공통 이름 표(홈·바탕 화면·문서·다운로드·시작프로그램·앱데이터).
#[must_use]
pub fn resolve_alias(input: &str) -> Option<std::path::PathBuf> {
    let t = input.trim();
    // ★ 바이트 6이 문자 경계가 아닐 수 있다(`새 쿼리.sql` = 한글 3바이트) — `t[..6]`은 그때 패닉했다(12-22 Windows 저장 중 종료).
    //   `get`은 경계가 아니면 `None` = 접두가 아님.
    let name = match t.get(..6) {
        Some(p) if p.eq_ignore_ascii_case("shell:") => t[6..].trim(),
        _ => return None,
    };
    if let Some(p) = imp::shell_alias(name) {
        return Some(p);
    }
    portable_alias(name)
}

/// Windows 알려진 폴더(`Desktop` · `Personal` · `Downloads` …)의 실제 경로 — 옮긴 폴더(다른 드라이브 · OneDrive)를 따른다.
/// 다른 OS는 `None`(호출자 = [`crate::known_dir`]가 OS별 방식으로).
#[must_use]
pub fn known_folder(name: &str) -> Option<std::path::PathBuf> {
    imp::shell_alias(name)
}

/// OS 공통 별칭 표(Windows에서도 셸이 모르는 이름의 폴백).
fn portable_alias(name: &str) -> Option<std::path::PathBuf> {
    let home = crate::home_dir()?;
    let n = name.to_ascii_lowercase();
    let sub = |s: &str| Some(home.join(s));
    match n.as_str() {
        "home" | "profile" | "userprofile" => Some(home),
        // 현지화 · 옮긴 폴더를 따른다(Linux `~/다운로드` 등 · [`crate::known_dir`]) — 없으면 종전처럼 `홈/<영문 이름>`.
        "desktop" => crate::known_dir(crate::PlaceKind::Desktop).or_else(|| sub("Desktop")),
        "personal" | "documents" | "my documents" => {
            crate::known_dir(crate::PlaceKind::Documents).or_else(|| sub("Documents"))
        }
        "downloads" => crate::known_dir(crate::PlaceKind::Downloads).or_else(|| sub("Downloads")),
        "startup" => {
            if cfg!(target_os = "macos") {
                sub("Library/LaunchAgents")
            } else if cfg!(unix) {
                sub(".config/autostart")
            } else {
                None
            }
        }
        "common startup" => {
            if cfg!(target_os = "macos") {
                Some(std::path::PathBuf::from("/Library/LaunchAgents"))
            } else if cfg!(unix) {
                Some(std::path::PathBuf::from("/etc/xdg/autostart"))
            } else {
                None
            }
        }
        "appdata" | "local appdata" => {
            if cfg!(target_os = "macos") {
                sub("Library/Application Support")
            } else if cfg!(unix) {
                sub(".config")
            } else {
                None
            }
        }
        _ => None,
    }
}

#[cfg(windows)]
mod imp {
    use super::RgbaIcon;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    type Handle = *mut c_void;

    #[repr(C)]
    struct ShFileInfoW {
        h_icon: Handle,
        i_icon: i32,
        dw_attributes: u32,
        sz_display_name: [u16; 260],
        sz_type_name: [u16; 80],
    }

    #[repr(C)]
    struct IconInfo {
        f_icon: i32,
        x_hotspot: u32,
        y_hotspot: u32,
        hbm_mask: Handle,
        hbm_color: Handle,
    }

    #[repr(C)]
    struct Bitmap {
        bm_type: i32,
        bm_width: i32,
        bm_height: i32,
        bm_width_bytes: i32,
        bm_planes: u16,
        bm_bits_pixel: u16,
        bm_bits: *mut c_void,
    }

    #[repr(C)]
    struct BitmapInfoHeader {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels: i32,
        bi_y_pels: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        header: BitmapInfoHeader,
        colors: [u32; 3],
    }

    pub(super) const SUPPORTED: bool = true;

    const SHGFI_ICON: u32 = 0x100;
    const SHGFI_TYPENAME: u32 = 0x400;
    const SHGFI_SMALLICON: u32 = 0x1;
    const SHGFI_USEFILEATTRIBUTES: u32 = 0x10;
    const SHGFI_LINKOVERLAY: u32 = 0x8000;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    const FILE_ATTRIBUTE_NORMAL: u32 = 0x80;

    #[link(name = "shell32")]
    extern "system" {
        fn SHGetFileInfoW(
            path: *const u16,
            attrs: u32,
            info: *mut ShFileInfoW,
            cb: u32,
            flags: u32,
        ) -> usize;
    }
    #[link(name = "user32")]
    extern "system" {
        fn GetIconInfo(icon: Handle, out: *mut IconInfo) -> i32;
        fn DestroyIcon(icon: Handle) -> i32;
        fn GetDC(hwnd: Handle) -> Handle;
        fn ReleaseDC(hwnd: Handle, hdc: Handle) -> i32;
    }
    #[link(name = "gdi32")]
    extern "system" {
        fn GetObjectW(h: Handle, cb: i32, out: *mut c_void) -> i32;
        fn GetDIBits(
            hdc: Handle,
            hbm: Handle,
            start: u32,
            lines: u32,
            bits: *mut c_void,
            info: *mut BitmapInfo,
            usage: u32,
        ) -> i32;
        fn DeleteObject(h: Handle) -> i32;
    }
    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
        fn CoUninitialize();
        fn CoTaskMemFree(p: *mut c_void);
    }

    /// 스레드 수명과 묶인 COM 아파트먼트(STA) — `enter()`에서 초기화 · Drop에서 해제(초기화가 성공했을 때만 짝을 맞춘다).
    /// 워커 스레드 전용 · 다른 스레드(UI·테스트)는 `ensure_com`(스레드 로컬 1회)으로 충분하다.
    pub(super) struct ComApartment {
        owned: bool,
    }

    impl ComApartment {
        pub(super) fn enter() -> Self {
            // SAFETY: 인자 없음 · S_OK(0)/S_FALSE(1) = 우리가 참조를 하나 쥔다 · 음수(모드 충돌 등) = 남의 아파트먼트 · 해제 안 함.
            let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), 2) };
            let owned = hr >= 0;
            COM_READY.with(|c| c.set(true));
            Self { owned }
        }
    }

    impl Drop for ComApartment {
        fn drop(&mut self) {
            if self.owned {
                // SAFETY: enter()의 성공한 CoInitializeEx와 1:1.
                unsafe { CoUninitialize() };
            }
            COM_READY.with(|c| c.set(false));
        }
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHParseDisplayName(
            name: *const u16,
            bind_ctx: *mut c_void,
            pidl: *mut *mut c_void,
            attr_in: u32,
            attr_out: *mut u32,
        ) -> i32;
        fn SHGetPathFromIDListEx(pidl: *mut c_void, out: *mut u16, cch: u32, opts: u32) -> i32;
    }

    /// `shell:` 이름 → 경로(셸 정식 해석기 · 가상 폴더는 FS 경로가 없어 `None`).
    pub(super) fn shell_alias(name: &str) -> Option<std::path::PathBuf> {
        ensure_com();
        let full = format!("shell:{name}");
        let w = wide(std::ffi::OsStr::new(&full));
        // SAFETY: 널 종단 문자열 · pidl은 성공 시 CoTaskMemFree로 해제 · 버퍼 길이 전달.
        unsafe {
            let mut pidl: *mut c_void = std::ptr::null_mut();
            let mut attr: u32 = 0;
            if SHParseDisplayName(w.as_ptr(), std::ptr::null_mut(), &mut pidl, 0, &mut attr) < 0
                || pidl.is_null()
            {
                return None;
            }
            let mut buf = [0u16; 1024];
            let ok = SHGetPathFromIDListEx(pidl, buf.as_mut_ptr(), buf.len() as u32, 0);
            CoTaskMemFree(pidl);
            if ok == 0 {
                return None;
            }
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Some(std::path::PathBuf::from(String::from_utf16_lossy(
                &buf[..end],
            )))
        }
    }

    thread_local! {
        /// COM 초기화는 **스레드마다**(STA) — 전역 Once면 첫 스레드만 초기화되어 다른 스레드의 `SHParseDisplayName`이 실패한다.
        static COM_READY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn ensure_com() {
        COM_READY.with(|c| {
            if !c.get() {
                // SAFETY: 인자 없음 · 실패해도(이미 다른 모드로 초기화) 조회는 동작한다.
                unsafe {
                    let _ = CoInitializeEx(std::ptr::null_mut(), 2);
                }
                c.set(true);
            }
        });
    }

    /// HBITMAP(32bpp로 변환) → BGRA 상하 정방향 바이트.
    unsafe fn dib(hdc: Handle, hbm: Handle) -> Option<(i32, i32, Vec<u8>)> {
        let mut bm: Bitmap = std::mem::zeroed();
        if GetObjectW(
            hbm,
            std::mem::size_of::<Bitmap>() as i32,
            (&mut bm as *mut Bitmap).cast(),
        ) == 0
        {
            return None;
        }
        let (w, h) = (bm.bm_width, bm.bm_height);
        if w <= 0 || h <= 0 || w > 512 || h > 512 {
            return None;
        }
        let mut info = BitmapInfo {
            header: BitmapInfoHeader {
                bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                bi_width: w,
                bi_height: -h, // 음수 = top-down
                bi_planes: 1,
                bi_bit_count: 32,
                bi_compression: 0,
                bi_size_image: 0,
                bi_x_pels: 0,
                bi_y_pels: 0,
                bi_clr_used: 0,
                bi_clr_important: 0,
            },
            colors: [0; 3],
        };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let n = GetDIBits(hdc, hbm, 0, h as u32, buf.as_mut_ptr().cast(), &mut info, 0);
        (n > 0).then_some((w, h, buf))
    }

    /// HICON → RGBA(알파 채널이 전부 0이면 마스크 비트맵으로 알파를 만든다).
    fn icon_to_rgba(hicon: Handle) -> Option<RgbaIcon> {
        // SAFETY: 셸이 준 유효한 HICON · 모든 GDI 객체는 여기서 해제한다.
        unsafe {
            let mut ii: IconInfo = std::mem::zeroed();
            if GetIconInfo(hicon, &mut ii) == 0 {
                return None;
            }
            let hdc = GetDC(std::ptr::null_mut());
            let color = dib(hdc, ii.hbm_color);
            let mask = dib(hdc, ii.hbm_mask);
            ReleaseDC(std::ptr::null_mut(), hdc);
            if !ii.hbm_color.is_null() {
                DeleteObject(ii.hbm_color);
            }
            if !ii.hbm_mask.is_null() {
                DeleteObject(ii.hbm_mask);
            }
            let (w, h, bgra) = color?;
            let mut rgba = Vec::with_capacity(bgra.len());
            let any_alpha = bgra.chunks(4).any(|p| p[3] != 0);
            for (i, p) in bgra.chunks(4).enumerate() {
                let a = if any_alpha {
                    p[3]
                } else {
                    // 마스크: 흰(≠0) = 투명.
                    match &mask {
                        Some((mw, mh, mb)) if *mw == w && *mh == h => {
                            if mb[i * 4] == 0 {
                                255
                            } else {
                                0
                            }
                        }
                        _ => 255,
                    }
                };
                rgba.extend_from_slice(&[p[2], p[1], p[0], a]);
            }
            Some(RgbaIcon {
                w: w as u32,
                h: h as u32,
                rgba,
            })
        }
    }

    fn query(path: &[u16], attrs: u32, flags: u32) -> Option<ShFileInfoW> {
        ensure_com();
        // SAFETY: 널 종단 경로 · 구조체 크기 전달 · 반환 0 = 실패.
        unsafe {
            let mut info: ShFileInfoW = std::mem::zeroed();
            let ok = SHGetFileInfoW(
                path.as_ptr(),
                attrs,
                &mut info,
                std::mem::size_of::<ShFileInfoW>() as u32,
                flags,
            );
            (ok != 0).then_some(info)
        }
    }

    fn take_icon(info: ShFileInfoW) -> Option<RgbaIcon> {
        if info.h_icon.is_null() {
            return None;
        }
        let out = icon_to_rgba(info.h_icon);
        // SAFETY: SHGFI_ICON으로 받은 아이콘은 호출자가 파괴한다.
        unsafe {
            DestroyIcon(info.h_icon);
        }
        out
    }

    pub(super) fn icon_for_kind(ext: &str, is_dir: bool, large: bool) -> Option<RgbaIcon> {
        let name = if is_dir {
            "folder".to_string()
        } else if ext.is_empty() {
            "file".to_string()
        } else {
            format!("file.{ext}")
        };
        let attrs = if is_dir {
            FILE_ATTRIBUTE_DIRECTORY
        } else {
            FILE_ATTRIBUTE_NORMAL
        };
        let flags = SHGFI_ICON | SHGFI_USEFILEATTRIBUTES | if large { 0 } else { SHGFI_SMALLICON };
        let w = wide(std::ffi::OsStr::new(&name));
        query(&w, attrs, flags).and_then(take_icon)
    }

    pub(super) fn icon_for_path(path: &Path, large: bool, overlay: bool) -> Option<RgbaIcon> {
        let flags = SHGFI_ICON
            | if large { 0 } else { SHGFI_SMALLICON }
            | if overlay { SHGFI_LINKOVERLAY } else { 0 };
        let w = wide(path.as_os_str());
        query(&w, 0, flags).and_then(take_icon)
    }

    pub(super) fn kind_name(ext: &str, is_dir: bool) -> Option<String> {
        let name = if is_dir {
            "folder".to_string()
        } else if ext.is_empty() {
            "file".to_string()
        } else {
            format!("file.{ext}")
        };
        let attrs = if is_dir {
            FILE_ATTRIBUTE_DIRECTORY
        } else {
            FILE_ATTRIBUTE_NORMAL
        };
        let w = wide(std::ffi::OsStr::new(&name));
        let info = query(&w, attrs, SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES)?;
        let end = info
            .sz_type_name
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(info.sz_type_name.len());
        let s = String::from_utf16_lossy(&info.sz_type_name[..end]);
        (!s.trim().is_empty()).then_some(s)
    }
}

/// macOS — NSWorkspace 아이콘(10-31 · nexa-dir3 T-114 ①): 종류 = `iconForContentType:`(UTType · 확장자/폴더/일반 데이터) ·
/// 경로 = `iconForFile:` · 종류 이름 = UTType `localizedDescription`(동적 UTI = 없음 → 호출자가 자체 이름). NSImage는
/// `NSBitmapImageRep`(32bpp RGBA · 승산 알파)에 `drawInRect:`로 그려 픽셀을 꺼내고 비승산으로 되돌린다(`lockFocus` 안 씀 ·
/// 워커 스레드에서 안전). 호출마다 autorelease 풀을 감싼다(워커 스레드에는 풀이 없다 — 안 감싸면 누수).
/// objc 런타임 수동 extern(외부 crate 0 — 이 크레이트의 의존 0 규칙 · nexa-sys `open_files.rs` 선례) · 작은 아이콘 16 px · 큰 아이콘 32 px
/// (Windows SHGFI_SMALLICON/LARGEICON과 같은 눈금 · Retina는 호출자가 큰 쪽을 고른다). 링크 오버레이는 macOS가 별칭에 스스로 붙인다.
#[cfg(target_os = "macos")]
mod imp {
    use super::RgbaIcon;
    use std::ffi::{c_char, c_void, CStr, CString};
    use std::path::Path;

    pub(super) const SUPPORTED: bool = true;

    type Id = *mut c_void;
    type Sel = *const c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSRect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    }

    #[link(name = "objc")]
    extern "C" {
        fn objc_getClass(name: *const c_char) -> Id;
        fn sel_registerName(name: *const c_char) -> Sel;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }
    // 클래스가 로드되도록 프레임워크를 링크한다(심벌은 안 쓴다). UniformTypeIdentifiers = macOS 11+.
    #[link(name = "AppKit", kind = "framework")]
    extern "C" {}
    #[link(name = "UniformTypeIdentifiers", kind = "framework")]
    extern "C" {}

    /// `NSCompositingOperationSourceOver`.
    const SOURCE_OVER: usize = 2;
    const SMALL_PX: usize = 16;
    const LARGE_PX: usize = 32;

    /// 스레드별 autorelease 풀(워커 한 번의 조회 = 풀 하나).
    struct Pool(*mut c_void);
    impl Pool {
        fn new() -> Self {
            // SAFETY: push/pop 짝(Drop).
            Self(unsafe { objc_autoreleasePoolPush() })
        }
    }
    impl Drop for Pool {
        fn drop(&mut self) {
            // SAFETY: new()에서 받은 풀.
            unsafe { objc_autoreleasePoolPop(self.0) }
        }
    }

    /// COM 자리(Windows와 같은 모양 · macOS는 할 일 없음).
    pub(super) struct ComApartment;
    impl ComApartment {
        pub(super) fn enter() -> Self {
            Self
        }
    }

    unsafe fn sel(s: &CStr) -> Sel {
        sel_registerName(s.as_ptr())
    }
    unsafe fn cls(s: &CStr) -> Id {
        objc_getClass(s.as_ptr())
    }
    unsafe fn send0(o: Id, s: &CStr) -> Id {
        let f: unsafe extern "C" fn(Id, Sel) -> Id = std::mem::transmute(objc_msgSend as *const ());
        f(o, sel(s))
    }
    unsafe fn send1(o: Id, s: &CStr, a: Id) -> Id {
        let f: unsafe extern "C" fn(Id, Sel, Id) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        f(o, sel(s), a)
    }
    /// `[NSString stringWithUTF8String:]`(autorelease · NUL이 들어 있으면 널).
    unsafe fn nsstring(s: &str) -> Id {
        let Ok(c) = CString::new(s) else {
            return std::ptr::null_mut();
        };
        let f: unsafe extern "C" fn(Id, Sel, *const c_char) -> Id =
            std::mem::transmute(objc_msgSend as *const ());
        f(cls(c"NSString"), sel(c"stringWithUTF8String:"), c.as_ptr())
    }
    unsafe fn utf8(o: Id) -> Option<String> {
        if o.is_null() {
            return None;
        }
        let f: unsafe extern "C" fn(Id, Sel) -> *const c_char =
            std::mem::transmute(objc_msgSend as *const ());
        let p = f(o, sel(c"UTF8String"));
        (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
    }

    /// NSImage → RGBA(비승산 알파 · 위 행부터 · `px`×`px`). 실패 = None.
    unsafe fn render(img: Id, px: usize) -> Option<RgbaIcon> {
        if img.is_null() {
            return None;
        }
        let rep = send0(cls(c"NSBitmapImageRep"), c"alloc");
        if rep.is_null() {
            return None;
        }
        #[allow(clippy::type_complexity)]
        let init: unsafe extern "C" fn(
            Id,
            Sel,
            *mut *mut u8,
            isize,
            isize,
            isize,
            isize,
            bool,
            bool,
            Id,
            usize,
            isize,
            isize,
        ) -> Id = std::mem::transmute(objc_msgSend as *const ());
        let rep = init(
            rep,
            sel(c"initWithBitmapDataPlanes:pixelsWide:pixelsHigh:bitsPerSample:samplesPerPixel:hasAlpha:isPlanar:colorSpaceName:bitmapFormat:bytesPerRow:bitsPerPixel:"),
            std::ptr::null_mut(),
            px as isize,
            px as isize,
            8,
            4,
            true,
            false,
            nsstring("NSDeviceRGBColorSpace"),
            0,
            (px * 4) as isize,
            32,
        );
        if rep.is_null() {
            return None;
        }
        let gc = cls(c"NSGraphicsContext");
        let ctx = send1(gc, c"graphicsContextWithBitmapImageRep:", rep);
        let mut out = None;
        if !ctx.is_null() {
            send0(gc, c"saveGraphicsState");
            send1(gc, c"setCurrentContext:", ctx);
            // 반환 BOOL(signed char)은 u8로 받는다 — Rust `bool`로 받으면 0/1 밖 값이 UB라 분기가 흔들렸다(10-31 시험에서 재현).
            let draw: unsafe extern "C" fn(Id, Sel, NSRect, NSRect, usize, f64, bool, Id) -> u8 =
                std::mem::transmute(objc_msgSend as *const ());
            let full = NSRect {
                x: 0.0,
                y: 0.0,
                w: px as f64,
                h: px as f64,
            };
            let zero = NSRect {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            };
            let ok = draw(
                img,
                sel(c"drawInRect:fromRect:operation:fraction:respectFlipped:hints:"),
                full,
                zero,
                SOURCE_OVER,
                1.0,
                true,
                std::ptr::null_mut(),
            ) != 0;
            send0(gc, c"restoreGraphicsState");
            let data: unsafe extern "C" fn(Id, Sel) -> *mut u8 =
                std::mem::transmute(objc_msgSend as *const ());
            let p = data(rep, sel(c"bitmapData"));
            if ok && !p.is_null() {
                let mut rgba = std::slice::from_raw_parts(p, px * px * 4).to_vec();
                // 승산 알파 → 비승산(반올림).
                for q in rgba.chunks_exact_mut(4) {
                    let a = u32::from(q[3]);
                    if a != 0 && a != 255 {
                        for c in &mut q[..3] {
                            *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
                        }
                    }
                }
                out = Some(RgbaIcon {
                    w: px as u32,
                    h: px as u32,
                    rgba,
                });
            }
        }
        send0(rep, c"release");
        out
    }

    /// 확장자/폴더 → UTType(autorelease · 모르는 확장자는 동적 UTI · 널 = 클래스 없음(10.15 이하)).
    unsafe fn uttype(ext: &str, is_dir: bool) -> Id {
        let ut = cls(c"UTType");
        if ut.is_null() {
            return std::ptr::null_mut();
        }
        if is_dir {
            send1(ut, c"typeWithIdentifier:", nsstring("public.folder"))
        } else if ext.is_empty() || ext.contains('\0') {
            // NUL이 든 글은 NSString이 못 된다(널) — 널을 넘기면 Objective-C 예외로 프로세스가 중단된다 → 일반 데이터로.
            send1(ut, c"typeWithIdentifier:", nsstring("public.data"))
        } else {
            send1(ut, c"typeWithFilenameExtension:", nsstring(ext))
        }
    }

    fn px(large: bool) -> usize {
        if large {
            LARGE_PX
        } else {
            SMALL_PX
        }
    }

    pub(super) fn shell_alias(_name: &str) -> Option<std::path::PathBuf> {
        None
    }

    pub(super) fn icon_for_kind(ext: &str, is_dir: bool, large: bool) -> Option<RgbaIcon> {
        let _pool = Pool::new();
        // SAFETY: 모든 객체는 autorelease(풀이 해제) 또는 render 안에서 release · 널은 단계마다 검사.
        unsafe {
            let t = uttype(ext, is_dir);
            if t.is_null() {
                return None;
            }
            let ws = send0(cls(c"NSWorkspace"), c"sharedWorkspace");
            render(send1(ws, c"iconForContentType:", t), px(large))
        }
    }

    pub(super) fn icon_for_path(path: &Path, large: bool, _overlay: bool) -> Option<RgbaIcon> {
        let _pool = Pool::new();
        // SAFETY: 위와 같음 · 경로는 UTF-8 손실 변환(NSString은 NUL 불가 → 널이면 None).
        unsafe {
            let s = nsstring(&path.to_string_lossy());
            if s.is_null() {
                return None;
            }
            let ws = send0(cls(c"NSWorkspace"), c"sharedWorkspace");
            render(send1(ws, c"iconForFile:", s), px(large))
        }
    }

    pub(super) fn kind_name(ext: &str, is_dir: bool) -> Option<String> {
        let _pool = Pool::new();
        // SAFETY: 위와 같음.
        unsafe {
            let t = uttype(ext, is_dir);
            if t.is_null() {
                return None;
            }
            utf8(send0(t, c"localizedDescription")).filter(|s| !s.trim().is_empty())
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod mac_tests {
    use super::*;
    use std::path::Path;

    fn opaque(i: &RgbaIcon) -> usize {
        i.rgba.chunks_exact(4).filter(|p| p[3] > 0).count()
    }

    /// 종류 아이콘(txt 16 · 큰 32 · 폴더) · 경로 아이콘(/bin/ls · 없는 경로도 일반 아이콘) · 크기와 불투명 픽셀 · 종류 이름.
    #[test]
    fn workspace_icons_and_kind_names() {
        let small = icon_for_kind("txt", false, false).expect("txt 16");
        assert_eq!((small.w, small.h, small.rgba.len()), (16, 16, 16 * 16 * 4));
        assert!(opaque(&small) > 50, "{}", opaque(&small));
        let large = icon_for_kind("txt", false, true).expect("txt 32");
        assert_eq!((large.w, large.h), (32, 32));
        assert!(opaque(&large) > 200);
        let folder = icon_for_kind("", true, false).expect("folder");
        assert_ne!(folder.rgba, small.rgba, "폴더와 문서 아이콘은 다르다");
        assert!(icon_for_path(Path::new("/bin/ls"), false).is_some());
        assert!(icon_for_path(Path::new("/nonexistent/zz"), false).is_some());
        assert!(kind_name("", true).is_some_and(|s| !s.is_empty()));
        assert!(kind_name("png", false).is_some_and(|s| !s.is_empty()));
        // 동적 UTI(등록 안 된 확장자)의 이름은 없다 → 호출자 폴백.
        assert_eq!(kind_name("zzqq-unknown", false), None);
    }

    /// 반복 조회가 새지 않는다(autorelease 풀) — 500회 뒤 상주 메모리 증가 < 8 MB.
    #[test]
    fn repeated_lookups_do_not_leak() {
        fn rss() -> u64 {
            let out = std::process::Command::new("ps")
                .args(["-o", "rss=", "-p", &std::process::id().to_string()])
                .output()
                .ok();
            out.and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse().ok())
                .unwrap_or(0)
        }
        for _ in 0..50 {
            let _ = icon_for_kind("txt", false, true);
        }
        let before = rss();
        for i in 0..500 {
            let _ = icon_for_kind(if i % 2 == 0 { "txt" } else { "rs" }, false, i % 3 == 0);
            let _ = kind_name("png", false);
        }
        let after = rss();
        assert!(
            after.saturating_sub(before) < 8 * 1024,
            "RSS {before} → {after} kB"
        );
    }
}

#[cfg(not(any(windows, target_os = "macos")))]
mod imp {
    use super::RgbaIcon;
    use std::path::Path;
    pub(super) const SUPPORTED: bool = false;
    pub(super) struct ComApartment;
    impl ComApartment {
        pub(super) fn enter() -> Self {
            Self
        }
    }
    pub(super) fn shell_alias(_name: &str) -> Option<std::path::PathBuf> {
        None
    }
    pub(super) fn icon_for_kind(_ext: &str, _is_dir: bool, _large: bool) -> Option<RgbaIcon> {
        None
    }
    pub(super) fn icon_for_path(_path: &Path, _large: bool, _overlay: bool) -> Option<RgbaIcon> {
        None
    }
    pub(super) fn kind_name(_ext: &str, _is_dir: bool) -> Option<String> {
        None
    }
}

#[cfg(all(test, windows))]
mod resource_tests {
    use super::*;

    #[link(name = "user32")]
    extern "system" {
        fn GetGuiResources(process: *mut std::ffi::c_void, flags: u32) -> u32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut std::ffi::c_void;
        fn GetProcessHandleCount(process: *mut std::ffi::c_void, count: *mut u32) -> i32;
    }

    fn counts() -> (u32, u32) {
        // SAFETY: 현재 프로세스 의사 핸들 · 출력 포인터 유효.
        unsafe {
            let p = GetCurrentProcess();
            let gdi = GetGuiResources(p, 0);
            let mut h = 0u32;
            GetProcessHandleCount(p, &mut h);
            (gdi, h)
        }
    }

    fn settle(svc: &IconService) {
        let t = std::time::Instant::now();
        while svc.pending() > 0 && t.elapsed() < std::time::Duration::from_secs(20) {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// 대화상자 열기·닫기 한 번 = 워커 한 수명. 5주기 뒤 GDI 객체·핸들 수가 첫 주기(일회성 셸 초기화) 이후 평평해야 한다.
    /// 09-15 실측(수정 전): 주기마다 핸들·GDI가 선형 증가(CoUninitialize 없음) → 수정 뒤 0.
    #[test]
    #[ignore = "자원 계측 — cargo test -p nexa-fs resource -- --ignored --nocapture"]
    fn worker_cycles_do_not_leak_handles_or_gdi() {
        let svc = IconService::global();
        let exts = [
            "sql", "txt", "docx", "pptx", "zip", "jpg", "png", "pdf", "xlsx", "md", "json", "csv",
            "exe", "dll", "log", "ini", "xml", "html", "rs", "toml",
        ];
        let home = std::path::PathBuf::from(std::env::var("USERPROFILE").unwrap_or_default());
        let mut trail = Vec::new();
        let c0 = counts();
        eprintln!("before: gdi={} handles={}", c0.0, c0.1);
        for cycle in 0..5 {
            svc.clear();
            for e in exts {
                let _ = svc.icon(
                    &IconKey::Kind {
                        ext: e.into(),
                        is_dir: false,
                    },
                    false,
                );
                let _ = svc.kind_name(e, false);
            }
            let _ = svc.icon(
                &IconKey::Kind {
                    ext: String::new(),
                    is_dir: true,
                },
                false,
            );
            let _ = svc.icon(&IconKey::Path(home.clone()), false);
            let _ = svc.icon(&IconKey::Path(home.join("Desktop")), true);
            settle(svc);
            assert!(svc.cached() >= exts.len(), "워커가 실제로 돌았다");
            svc.release_worker();
            std::thread::sleep(std::time::Duration::from_millis(300)); // 워커 종료(CoUninitialize) 대기
            let c = counts();
            eprintln!("cycle {cycle}: gdi={} handles={}", c.0, c.1);
            trail.push(c);
        }
        // 첫 주기는 셸/COM 일회성 초기화를 포함 → 2번째 이후로 판정.
        let base = trail[1];
        let last = trail[4];
        assert!(
            last.0 <= base.0 + 2,
            "GDI 객체가 주기마다 늘어난다: {:?}",
            trail
        );
        assert!(
            last.1 <= base.1 + 8,
            "핸들이 주기마다 늘어난다: {:?}",
            trail
        );
    }
}

/// OS 파일 관리자를 열고 **그 파일을 선택**한다(nexa-sql 탭 메뉴 "파일 위치 열기" · 09-17).
/// Windows = `explorer.exe /select,<path>` · macOS = `open -R <path>` · Linux = 폴더를 `xdg-open`(선택은 파일 관리자마다 달라 생략).
/// 프로세스는 분리 실행(기다리지 않음) — 실패는 `Err`(호스트가 상태줄에).
pub fn reveal_in_file_manager(path: &std::path::Path) -> std::io::Result<()> {
    use std::process::Command;
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        // ★ 탐색기의 `/select,`는 `\\?\` 접두(정규화 경로)나 `/` 구분자가 섞이면 선택을 무시하고 기본 폴더(문서)를 연다
        //   (nexa-sql 09-28 "파일 위치 열기가 파일을 선택하지 않는다") → 탐색기가 아는 모양으로 고치고 따옴표로 감싼다(공백 경로).
        //   `arg`는 인자 전체를 따옴표로 감싸 `/select,`까지 경로로 읽혀서 `raw_arg`로 그대로 넘긴다.
        let arg = format!("/select,\"{}\"", explorer_path(path));
        Command::new("explorer.exe")
            .raw_arg(arg)
            .spawn()
            .map(|_| ())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg("-R").arg(path).spawn().map(|_| ())
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        let dir = path.parent().unwrap_or(path);
        Command::new("xdg-open").arg(dir).spawn().map(|_| ())
    }
}

/// 탐색기에 넘길 경로 — `\\?\UNC\` → `\\` · `\\?\` 접두 제거 · `/` → `\`(순수 함수 · 3-OS 시험).
#[must_use]
pub fn explorer_path(path: &std::path::Path) -> String {
    let s = path.to_string_lossy().replace('/', "\\");
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        s
    }
}

#[cfg(test)]
mod explorer_path_tests {
    use super::explorer_path;
    use std::path::Path;

    #[test]
    fn alias_prefix_check_survives_multibyte_names() {
        // 바이트 6이 글자 중간인 이름(한글 3바이트 · 이모지 4바이트) — 패닉 없이 "별칭 아님".
        for name in [
            "새 쿼리.sql",
            "1월 보고서.sql",
            "my쿼리.sql",
            "a테스트.sql",
            "보고서",
            "ab😀cd.sql",
            "쿼리",
        ] {
            assert_eq!(super::resolve_alias(name), None, "{name}");
        }
        // 접두는 그대로 알아본다(대소문자 무시 · 앞뒤 공백).
        assert!(super::resolve_alias(" Shell:Downloads ").is_some());
        assert_eq!(super::resolve_alias("shell:없는이름"), None);
    }

    #[test]
    fn strips_verbatim_prefix_and_normalizes_slashes() {
        assert_eq!(explorer_path(Path::new(r"\\?\D:\a\b.txt")), r"D:\a\b.txt");
        assert_eq!(
            explorer_path(Path::new(r"\\?\UNC\srv\share\x.sql")),
            r"\\srv\share\x.sql"
        );
        assert_eq!(explorer_path(Path::new("D:/p/q/r.toml")), r"D:\p\q\r.toml");
        assert_eq!(explorer_path(Path::new(r"C:\x y\z.sql")), r"C:\x y\z.sql");
    }
}

#[cfg(test)]
mod service_tests {
    use super::*;

    #[test]
    fn service_never_blocks_and_settles() {
        let svc = IconService::global();
        let key = IconKey::Kind {
            ext: "txt".into(),
            is_dir: false,
        };
        let t = std::time::Instant::now();
        let first = svc.icon(&key, false);
        // 한도 50 ms(종전 5 ms): 병렬 시험이 같은 전역 서비스 잠금을 잡거나 CPU 100 %이면 5 ms를 넘겨 흔들렸다(dir3 T-142 ·
        // 10-04 1회 실패). 막는 셸 조회(SHGetFileInfo 등)는 수십~수백 ms라 50 ms로도 "워커에 맡김"을 가려낸다.
        assert!(
            t.elapsed().as_millis() < 50,
            "첫 조회는 즉시 돌아온다(워커에 맡김)"
        );
        match first {
            Lookup::Ready(None) => {} // 이 OS는 셸 아이콘 없음
            Lookup::Ready(Some(_)) | Lookup::Pending => {
                let v0 = svc.version();
                let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
                while matches!(svc.icon(&key, false), Lookup::Pending) {
                    assert!(
                        std::time::Instant::now() < deadline,
                        "5초 안에 도착해야 한다"
                    );
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                assert!(svc.version() >= v0);
                assert!(matches!(svc.icon(&key, false), Lookup::Ready(_)));
            }
        }
    }

    /// T-90d(nexa-sql docs/39 §3-6): 아이콘 캐시 상한 — 넘치면 오래된 것부터 · 상한을 줄이면 즉시 잘린다 · 끝나면 기본값 복원.
    #[test]
    fn icon_cache_max_is_enforced() {
        let svc = IconService::global();
        set_icon_cache_max(3);
        assert_eq!(icon_cache_max(), 3);
        for i in 0..6 {
            svc.store_icon(
                IconKey::Kind {
                    ext: format!("cap-test-{i}"),
                    is_dir: false,
                },
                false,
                None,
            );
        }
        assert!(svc.cached() <= 3, "상한 3: {}", svc.cached());
        set_icon_cache_max(1);
        assert!(svc.cached() <= 1, "줄이면 즉시 잘린다: {}", svc.cached());
        set_icon_cache_max(0);
        assert_eq!(icon_cache_max(), 1, "0은 1로");
        set_icon_cache_max(ICON_CACHE_MAX);
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    #[ignore = "수동 계측 — cargo test -p nexa-fs -- --ignored --nocapture"]
    fn measure_lookup_cost() {
        let exts = [
            "sql", "txt", "docx", "pptx", "zip", "jpg", "png", "pdf", "xlsx", "md", "json", "csv",
        ];
        let t = std::time::Instant::now();
        for e in exts {
            let _ = icon_for_kind(e, false, false);
        }
        let per = t.elapsed() / exts.len() as u32;
        let t2 = std::time::Instant::now();
        for e in exts {
            let _ = kind_name(e, false);
        }
        let per2 = t2.elapsed() / exts.len() as u32;
        let t3 = std::time::Instant::now();
        let _ = icon_for_path(
            Path::new(&std::env::var("USERPROFILE").unwrap_or_default()),
            false,
        );
        println!(
            "icon_for_kind ≈ {per:?}/ext · kind_name ≈ {per2:?}/ext · icon_for_path(home) = {:?}",
            t3.elapsed()
        );
    }

    #[test]
    fn shell_aliases_resolve_like_explorer() {
        let st = resolve_alias("shell:startup").expect("startup");
        assert!(st.to_string_lossy().to_lowercase().ends_with("startup"));
        let common = resolve_alias("shell:common startup").expect("common startup");
        assert!(common
            .to_string_lossy()
            .to_lowercase()
            .contains("programdata"));
        assert!(resolve_alias("Shell:Downloads").is_some());
        assert!(resolve_alias("shell:no-such-folder-xyz").is_none());
        assert!(resolve_alias("C:\\Windows").is_none(), "접두가 아니면 None");
    }

    /// 셸 아이콘 조회는 CI windows 러너에서 드물게 `None`(셸 COM/아이콘 캐시 흔들림 · nexa-ui 175 · 176 1회차 연속 실패 →
    /// 재실행 통과 · 10-07) — 잠깐 쉬고 몇 번 다시 묻는다(실제 PC에서는 첫 번에 온다).
    #[test]
    fn folder_icon_and_kind_come_from_shell() {
        let mut got = None;
        for _ in 0..5 {
            got = icon_for_kind("", true, false);
            if got.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        let ic = got.expect("폴더 아이콘(5회 재시도)");
        assert!(ic.w >= 16 && ic.h >= 16);
        assert_eq!(ic.rgba.len(), (ic.w * ic.h * 4) as usize);
        assert!(
            ic.rgba.chunks(4).any(|p| p[3] > 0),
            "불투명 픽셀이 있어야 한다"
        );
        assert!(kind_name("", true).is_some());
        assert!(kind_name("txt", false).is_some());
    }
}
