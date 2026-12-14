use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::settings::{is_en, tr};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, BOOL, ERROR_ALREADY_EXISTS, HANDLE, HGLOBAL, HWND, LPARAM, LRESULT,
    POINT, RECT, WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS,
};
use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, CallNextHookEx, CreateIconIndirect, CreatePopupMenu,
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW,
    EnumWindows, FindWindowW, GetCursorPos, GetMessageW, GetWindowLongW, GetWindowRect,
    GetWindowTextW, GetWindowThreadProcessId, IsIconic, MessageBoxW, PostMessageW, PostQuitMessage,
    RegisterClassW, SendMessageW, SetForegroundWindow, SetWindowLongW, SetWindowPos,
    SetWindowsHookExW, ShowWindow, SystemParametersInfoW, TrackPopupMenu, TranslateMessage,
    UnhookWindowsHookEx, GWL_STYLE, HHOOK, HICON, HTCAPTION, HWND_NOTOPMOST, HWND_TOPMOST,
    ICONINFO, KBDLLHOOKSTRUCT, MB_ICONERROR, MB_OK, MF_CHECKED, MF_SEPARATOR, MF_STRING,
    MF_UNCHECKED, MSG, SPI_GETWORKAREA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
    SWP_NOZORDER, SW_RESTORE, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTALIGN,
    TPM_RIGHTBUTTON, WH_KEYBOARD_LL, WM_APP, WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_KEYDOWN,
    WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONUP, WM_NCLBUTTONDOWN, WM_NULL, WM_RBUTTONUP,
    WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW, WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP,
    WS_SYSMENU, WS_THICKFRAME,
};

const TRAY_UID: u32 = 1;
const ID_TRAY_SHOW: usize = 201;
const ID_TRAY_PLAY_PAUSE: usize = 202;
const ID_TRAY_QUIT: usize = 203;

const SINGLE_INSTANCE_MUTEX: &str = r"Local\SonaLite_SingleInstance_Mutex";
const HELPER_CLASS_NAME: &str = "SonaLiteTrayHelper";
const HELPER_WINDOW_TITLE: &str = "SonaLiteTray";
const HELPER_WINDOW_TITLE_SMOKE: &str = "SonaLiteTraySmoke";

const WM_APP_TRAY: u32 = WM_APP + 1;
const WM_APP_MEDIA_PLAY_PAUSE: u32 = WM_APP + 10;
const WM_APP_MEDIA_NEXT: u32 = WM_APP + 11;
const WM_APP_MEDIA_PREV: u32 = WM_APP + 12;
const WM_APP_MEDIA_STOP: u32 = WM_APP + 13;
const WM_APP_SHOW: u32 = WM_APP + 14;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    Show,
    TogglePause,
    Next,
    Prev,
    Stop,
    Quit,
}

static HELPER_HWND: AtomicIsize = AtomicIsize::new(0);
static HAS_QUEUE: AtomicBool = AtomicBool::new(false);
static SMTC_ACTIVE: AtomicBool = AtomicBool::new(false);

pub fn set_smtc_active(active: bool) {
    SMTC_ACTIVE.store(active, Ordering::Relaxed);
}

#[cfg(test)]
pub fn is_smtc_active() -> bool {
    SMTC_ACTIVE.load(Ordering::Relaxed)
}

struct HelperState {
    cb: Arc<dyn Fn(TrayAction) + Send + Sync>,
    icon: HICON,
    hook: HHOOK,
}

thread_local! {
    static HELPER: RefCell<Option<HelperState>> = const { RefCell::new(None) };
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

pub fn show_fatal_error(msg: &str) {
    let title = to_wide("SonaLite");
    let body = to_wide(msg);
    unsafe {
        MessageBoxW(std::ptr::null_mut(), body.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
    }
}

fn open_file_dialog(filter_str: &str, def_ext: &str, title: &str) -> Option<PathBuf> {
    let filter: Vec<u16> = filter_str.encode_utf16().collect();
    let def_ext = to_wide(def_ext);
    let title = to_wide(title);
    let mut file_buf = [0u16; 1024];

    unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = std::ptr::null_mut();
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.lpstrDefExt = def_ext.as_ptr();
        ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;

        if GetOpenFileNameW(&mut ofn) != 0 {
            let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
            return Some(PathBuf::from(String::from_utf16_lossy(&file_buf[..end])));
        }
    }
    None
}

pub fn open_json_dialog() -> Option<PathBuf> {
    let filter_str = if is_en() {
        "Playlist JSON (*.json)\0*.json\0All Files (*.*)\0*.*\0\0"
    } else {
        "Playlist JSON (*.json)\0*.json\0Tất cả tệp (*.*)\0*.*\0\0"
    };
    open_file_dialog(
        filter_str,
        "json",
        tr("Nhập Playlist JSON", "Import Playlist JSON"),
    )
}

pub fn open_cookies_dialog() -> Option<PathBuf> {
    let filter_str = if is_en() {
        "Cookies TXT (*.txt)\0*.txt\0All Files (*.*)\0*.*\0\0"
    } else {
        "Cookies TXT (*.txt)\0*.txt\0Tất cả tệp (*.*)\0*.*\0\0"
    };
    open_file_dialog(
        filter_str,
        "txt",
        tr("Chọn file cookies.txt", "Select cookies.txt"),
    )
}

pub fn save_json_dialog() -> Option<PathBuf> {
    let filter_str = if is_en() {
        "Playlist JSON (*.json)\0*.json\0All Files (*.*)\0*.*\0\0"
    } else {
        "Playlist JSON (*.json)\0*.json\0Tất cả tệp (*.*)\0*.*\0\0"
    };
    let filter: Vec<u16> = filter_str.encode_utf16().collect();
    let def_ext = to_wide("json");
    let title = to_wide(tr("Xuất Playlist JSON", "Export Playlist JSON"));
    let mut file_buf = [0u16; 1024];
    let default_name = to_wide("playlist.json");
    file_buf[..default_name.len()].copy_from_slice(&default_name);

    unsafe {
        let mut ofn: OPENFILENAMEW = std::mem::zeroed();
        ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
        ofn.hwndOwner = std::ptr::null_mut();
        ofn.lpstrFilter = filter.as_ptr();
        ofn.lpstrFile = file_buf.as_mut_ptr();
        ofn.nMaxFile = file_buf.len() as u32;
        ofn.lpstrTitle = title.as_ptr();
        ofn.lpstrDefExt = def_ext.as_ptr();
        ofn.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;

        if GetSaveFileNameW(&mut ofn) != 0 {
            let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
            return Some(PathBuf::from(String::from_utf16_lossy(&file_buf[..end])));
        }
    }
    None
}

const TRAY_ICON_BGRA: &[u8] = include_bytes!("../assets/icon_32.bgra");

unsafe fn create_tray_icon() -> HICON {
    let size = 32i32;
    let expected_bytes = (size * size * 4) as usize;
    assert_eq!(TRAY_ICON_BGRA.len(), expected_bytes);

    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = size;
    bmi.bmiHeader.biHeight = -size; // top-down BGRA
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let mut bits: *mut c_void = std::ptr::null_mut();
    let hdc = CreateCompatibleDC(std::ptr::null_mut());
    let hbm_color = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
    if !bits.is_null() {
        let dst = std::slice::from_raw_parts_mut(bits as *mut u8, expected_bytes);
        dst.copy_from_slice(TRAY_ICON_BGRA);
    }

    let mut mask_bits: *mut c_void = std::ptr::null_mut();
    let hbm_mask = CreateDIBSection(hdc, &bmi, DIB_RGB_COLORS, &mut mask_bits, std::ptr::null_mut(), 0);
    if !mask_bits.is_null() {
        let m = std::slice::from_raw_parts_mut(mask_bits as *mut u32, (size * size) as usize);
        m.fill(0);
    }

    let ii = ICONINFO {
        fIcon: 1,
        xHotspot: 0,
        yHotspot: 0,
        hbmMask: hbm_mask,
        hbmColor: hbm_color,
    };
    let icon = CreateIconIndirect(&ii);
    if !hbm_color.is_null() {
        DeleteObject(hbm_color as _);
    }
    if !hbm_mask.is_null() {
        DeleteObject(hbm_mask as _);
    }
    DeleteDC(hdc);
    icon
}

unsafe extern "system" fn ll_keyboard_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if !SMTC_ACTIVE.load(Ordering::Relaxed) && code >= 0 && lparam != 0 {
        let msg = wparam as u32;
        let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;

        if is_down || is_up {
            let kb = &*(lparam as *const KBDLLHOOKSTRUCT);
            let mapped = match kb.vkCode as u16 {
                VK_MEDIA_PLAY_PAUSE => Some(WM_APP_MEDIA_PLAY_PAUSE),
                VK_MEDIA_NEXT_TRACK => Some(WM_APP_MEDIA_NEXT),
                VK_MEDIA_PREV_TRACK => Some(WM_APP_MEDIA_PREV),
                VK_MEDIA_STOP => Some(WM_APP_MEDIA_STOP),
                _ => None,
            };

            if let Some(app_msg) = mapped {
                if HAS_QUEUE.load(Ordering::Relaxed) {
                    if is_down {
                        let hwnd = HELPER_HWND.load(Ordering::Relaxed) as HWND;
                        if !hwnd.is_null() {
                            PostMessageW(hwnd, app_msg, 0, 0);
                        }
                    }
                    return 1;
                }
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

unsafe fn emit_action(action: TrayAction) {
    let cb = HELPER.with(|h| h.borrow().as_ref().map(|s| Arc::clone(&s.cb)));
    if let Some(cb) = cb {
        cb(action);
    }
}

unsafe fn show_popup(hwnd: HWND) {
    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    let menu = CreatePopupMenu();
    AppendMenuW(menu, MF_STRING, ID_TRAY_SHOW, to_wide(tr("Hiện", "Show")).as_ptr());
    AppendMenuW(
        menu,
        MF_STRING,
        ID_TRAY_PLAY_PAUSE,
        to_wide(tr("Phát / Tạm dừng", "Play / Pause")).as_ptr(),
    );
    AppendMenuW(menu, MF_STRING, ID_TRAY_QUIT, to_wide(tr("Thoát", "Quit")).as_ptr());
    SetForegroundWindow(hwnd);
    TrackPopupMenu(
        menu,
        TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
        pt.x,
        pt.y,
        0,
        hwnd,
        std::ptr::null(),
    );
    PostMessageW(hwnd, WM_NULL, 0, 0);
    DestroyMenu(menu);
}

unsafe extern "system" fn helper_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_TRAY => {
            let evt = (lparam & 0xFFFF) as u32;
            if evt == WM_LBUTTONUP || evt == WM_LBUTTONDBLCLK {
                emit_action(TrayAction::Show);
            } else if evt == WM_RBUTTONUP {
                show_popup(hwnd);
            }
            0
        }
        WM_COMMAND => {
            match (wparam & 0xFFFF) as usize {
                ID_TRAY_SHOW => emit_action(TrayAction::Show),
                ID_TRAY_PLAY_PAUSE => emit_action(TrayAction::TogglePause),
                ID_TRAY_QUIT => emit_action(TrayAction::Quit),
                _ => {}
            }
            0
        }
        WM_APP_MEDIA_PLAY_PAUSE => {
            emit_action(TrayAction::TogglePause);
            0
        }
        WM_APP_MEDIA_NEXT => {
            emit_action(TrayAction::Next);
            0
        }
        WM_APP_MEDIA_PREV => {
            emit_action(TrayAction::Prev);
            0
        }
        WM_APP_MEDIA_STOP => {
            emit_action(TrayAction::Stop);
            0
        }
        WM_APP_SHOW => {
            emit_action(TrayAction::Show);
            0
        }
        WM_CLOSE => {
            DestroyWindow(hwnd);
            0
        }
        WM_DESTROY => {
            HELPER_HWND.store(0, Ordering::SeqCst);
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_UID;
            Shell_NotifyIconW(NIM_DELETE, &nid);

            HELPER.with(|h| {
                if let Some(state) = h.borrow_mut().take() {
                    if !state.hook.is_null() {
                        UnhookWindowsHookEx(state.hook);
                    }
                    if !state.icon.is_null() {
                        DestroyIcon(state.icon);
                    }
                }
            });
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

pub struct TrayHandle {
    hwnd: isize,
    thread: Mutex<Option<JoinHandle<()>>>,
    closed: AtomicBool,
}

impl TrayHandle {
    pub fn spawn<F>(smoke_test: bool, cb: F) -> Result<Self, String>
    where
        F: Fn(TrayAction) + Send + Sync + 'static,
    {
        let cb: Arc<dyn Fn(TrayAction) + Send + Sync> = Arc::new(cb);
        let (tx, rx) = mpsc::sync_channel::<Result<isize, String>>(1);

        let handle = thread::spawn(move || unsafe {
            let hinst = GetModuleHandleW(std::ptr::null());
            let cls_name = to_wide(HELPER_CLASS_NAME);
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(helper_wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: hinst,
                hIcon: std::ptr::null_mut(),
                hCursor: std::ptr::null_mut(),
                hbrBackground: std::ptr::null_mut(),
                lpszMenuName: std::ptr::null(),
                lpszClassName: cls_name.as_ptr(),
            };
            RegisterClassW(&wc);

            let title = to_wide(if smoke_test {
                HELPER_WINDOW_TITLE_SMOKE
            } else {
                HELPER_WINDOW_TITLE
            });
            let hwnd = CreateWindowExW(
                0,
                cls_name.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                hinst,
                std::ptr::null(),
            );
            if hwnd.is_null() {
                let _ = tx.send(Err(tr(
                    "Không tạo được helper window cho System Tray.",
                    "Failed to create System Tray helper window.",
                )
                .to_string()));
                return;
            }

            let icon = create_tray_icon();
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = TRAY_UID;
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            nid.uCallbackMessage = WM_APP_TRAY;
            nid.hIcon = icon;
            let tip = to_wide("SonaLite");
            let n = tip.len().min(nid.szTip.len());
            nid.szTip[..n].copy_from_slice(&tip[..n]);
            Shell_NotifyIconW(NIM_ADD, &nid);

            HELPER_HWND.store(hwnd as isize, Ordering::SeqCst);
            let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(ll_keyboard_proc), hinst, 0);

            HELPER.with(|h| {
                *h.borrow_mut() = Some(HelperState { cb, icon, hook });
            });

            let _ = tx.send(Ok(hwnd as isize));

            let mut msg: MSG = std::mem::zeroed();
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        });

        let hwnd = rx.recv().map_err(|_| {
            tr(
                "Tray helper thread thoát bất ngờ.",
                "Tray helper thread exited unexpectedly.",
            )
            .to_string()
        })??;

        Ok(Self {
            hwnd,
            thread: Mutex::new(Some(handle)),
            closed: AtomicBool::new(false),
        })
    }

    pub fn set_has_queue(&self, has_queue: bool) {
        HAS_QUEUE.store(has_queue, Ordering::Relaxed);
    }

    pub fn shutdown(&self) {
        if self.closed.swap(true, Ordering::SeqCst) {
            return;
        }
        HAS_QUEUE.store(false, Ordering::Relaxed);
        unsafe {
            PostMessageW(self.hwnd as HWND, WM_CLOSE, 0, 0);
        }
        if let Ok(mut guard) = self.thread.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
    }
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}

pub fn acquire_single_instance(name: &str) -> Option<SingleInstanceGuard> {
    let wide = to_wide(name);
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
    let err = unsafe { GetLastError() };
    drop(wide);
    if handle.is_null() {
        return Some(SingleInstanceGuard { handle });
    }
    if err == ERROR_ALREADY_EXISTS {
        unsafe {
            CloseHandle(handle);
        }
        return None;
    }
    Some(SingleInstanceGuard { handle })
}

pub fn acquire_default_single_instance() -> Option<SingleInstanceGuard> {
    acquire_single_instance(SINGLE_INSTANCE_MUTEX)
}

pub fn notify_existing_instance() {
    let cls = to_wide(HELPER_CLASS_NAME);
    let title = to_wide(HELPER_WINDOW_TITLE);
    for attempt in 0..10 {
        let hwnd = unsafe { FindWindowW(cls.as_ptr(), title.as_ptr()) };
        if !hwnd.is_null() {
            let mut pid = 0u32;
            unsafe {
                GetWindowThreadProcessId(hwnd, &mut pid);
                if pid != 0 {
                    AllowSetForegroundWindow(pid);
                }
                PostMessageW(hwnd, WM_APP_SHOW, 0, 0);
            }
            return;
        }
        if attempt + 1 < 10 {
            thread::sleep(Duration::from_millis(50));
        }
    }
}

struct EnumWindowSearch<'a> {
    pid: u32,
    helper_hwnd: isize,
    expected_title: &'a str,
    found: HWND,
}

unsafe extern "system" fn enum_app_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = &mut *(lparam as *mut EnumWindowSearch<'_>);
    if hwnd as isize == state.helper_hwnd {
        return 1;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid != state.pid {
        return 1;
    }
    let mut buf = [0u16; 128];
    let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
    if len > 0 && String::from_utf16_lossy(&buf[..len as usize]) == state.expected_title {
        state.found = hwnd;
        return 0;
    }
    1
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WindowRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

pub fn find_app_hwnd(expected_title: &str) -> isize {
    let mut search = EnumWindowSearch {
        pid: std::process::id(),
        helper_hwnd: HELPER_HWND.load(Ordering::Relaxed),
        expected_title,
        found: std::ptr::null_mut(),
    };
    unsafe {
        EnumWindows(
            Some(enum_app_window_proc),
            (&mut search as *mut EnumWindowSearch<'_>) as LPARAM,
        );
    }
    search.found as isize
}

pub fn get_window_rect(hwnd: isize) -> Option<WindowRect> {
    if hwnd == 0 {
        return None;
    }
    let mut rect: RECT = unsafe { std::mem::zeroed() };
    let ok = unsafe { GetWindowRect(hwnd as HWND, &mut rect) };
    if ok == 0 {
        return None;
    }
    let w = rect.right - rect.left;
    let h = rect.bottom - rect.top;
    if w <= 0 || h <= 0 {
        return None;
    }
    Some(WindowRect {
        x: rect.left,
        y: rect.top,
        w,
        h,
    })
}

pub fn set_window_topmost_and_rect(hwnd: isize, topmost: bool, rect: Option<WindowRect>) {
    if hwnd == 0 {
        return;
    }
    let insert_after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
    unsafe {
        if let Some(r) = rect {
            SetWindowPos(
                hwnd as HWND,
                insert_after,
                r.x,
                r.y,
                r.w,
                r.h,
                SWP_NOACTIVATE,
            );
        } else {
            SetWindowPos(
                hwnd as HWND,
                insert_after,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MiniMenuAction {
    Expand,
    ToggleOnTop,
    HideToTray,
    Quit,
}

const MINI_CHROME_MASK: i32 =
    (WS_CAPTION | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX | WS_SYSMENU) as i32;

pub fn set_window_frameless(hwnd: isize, frameless: bool, saved_style: &mut Option<i32>) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        let cur = GetWindowLongW(hwnd as HWND, GWL_STYLE);
        let target_style = if frameless {
            if saved_style.is_none() {
                *saved_style = Some(cur);
            }
            cur & !MINI_CHROME_MASK
        } else {
            let Some(saved) = saved_style.take() else {
                return;
            };
            (cur & !MINI_CHROME_MASK) | (saved & MINI_CHROME_MASK)
        };
        SetWindowLongW(hwnd as HWND, GWL_STYLE, target_style);
        SetWindowPos(
            hwnd as HWND,
            std::ptr::null_mut(),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

pub fn mini_bottom_right_rect_in_work_area(
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    phys_w: i32,
    phys_h: i32,
    margin: i32,
) -> Option<WindowRect> {
    if phys_w <= 0 || phys_h <= 0 || right <= left || bottom <= top {
        return None;
    }
    let m = margin.max(0);
    Some(WindowRect {
        x: (right - phys_w - m).max(left),
        y: (bottom - phys_h - m).max(top),
        w: phys_w,
        h: phys_h,
    })
}

pub fn compute_mini_bottom_right_rect(phys_w: i32, phys_h: i32, margin: i32) -> Option<WindowRect> {
    let mut work: RECT = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            (&mut work as *mut RECT) as *mut c_void,
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    mini_bottom_right_rect_in_work_area(
        work.left,
        work.top,
        work.right,
        work.bottom,
        phys_w,
        phys_h,
        margin,
    )
}

pub fn start_window_drag(hwnd: isize) {
    if hwnd == 0 {
        return;
    }
    unsafe {
        ReleaseCapture();
        SendMessageW(hwnd as HWND, WM_NCLBUTTONDOWN, HTCAPTION as WPARAM, 0);
        PostMessageW(hwnd as HWND, WM_LBUTTONUP, 0, 0);
    }
}

pub fn show_mini_popup_menu(hwnd: isize, always_on_top: bool) -> Option<MiniMenuAction> {
    if hwnd == 0 {
        return None;
    }
    unsafe {
        let menu = CreatePopupMenu();
        if menu.is_null() {
            return None;
        }
        const ID_MINI_EXPAND: usize = 1;
        const ID_MINI_ONTOP: usize = 2;
        const ID_MINI_HIDE: usize = 3;
        const ID_MINI_QUIT: usize = 4;

        AppendMenuW(
            menu,
            MF_STRING,
            ID_MINI_EXPAND,
            to_wide(tr("Mở rộng (Ctrl+M)", "Expand (Ctrl+M)")).as_ptr(),
        );
        let ontop_flags = MF_STRING | if always_on_top { MF_CHECKED } else { MF_UNCHECKED };
        AppendMenuW(
            menu,
            ontop_flags,
            ID_MINI_ONTOP,
            to_wide(tr("Ghim luôn nổi", "Always on Top")).as_ptr(),
        );
        AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(
            menu,
            MF_STRING,
            ID_MINI_HIDE,
            to_wide(tr("Ẩn xuống Tray", "Hide to Tray")).as_ptr(),
        );
        AppendMenuW(
            menu,
            MF_STRING,
            ID_MINI_QUIT,
            to_wide(tr("Thoát", "Quit")).as_ptr(),
        );

        let (anchor_x, anchor_y) = if let Some(r) = get_window_rect(hwnd) {
            (r.x + r.w, r.y)
        } else {
            let mut pt: POINT = std::mem::zeroed();
            GetCursorPos(&mut pt);
            (pt.x, pt.y)
        };

        SetForegroundWindow(hwnd as HWND);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
            anchor_x,
            anchor_y,
            0,
            hwnd as HWND,
            std::ptr::null(),
        );
        PostMessageW(hwnd as HWND, WM_NULL, 0, 0);
        DestroyMenu(menu);

        match cmd as usize {
            ID_MINI_EXPAND => Some(MiniMenuAction::Expand),
            ID_MINI_ONTOP => Some(MiniMenuAction::ToggleOnTop),
            ID_MINI_HIDE => Some(MiniMenuAction::HideToTray),
            ID_MINI_QUIT => Some(MiniMenuAction::Quit),
            _ => None,
        }
    }
}

pub fn focus_app_window(expected_title: &str) {
    let hwnd = find_app_hwnd(expected_title) as HWND;
    if !hwnd.is_null() {
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
        }
    }
}

/// Reads UTF-16 text from the Windows clipboard safely (bounded at 4096 code units).
pub fn read_clipboard_text() -> Option<String> {
    const CF_UNICODETEXT: u32 = 13;
    const MAX_CLIPBOARD_U16: usize = 4096;

    struct ClipboardGuard;
    impl Drop for ClipboardGuard {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }

    struct GlobalLockGuard(HGLOBAL);
    impl Drop for GlobalLockGuard {
        fn drop(&mut self) {
            unsafe {
                GlobalUnlock(self.0);
            }
        }
    }

    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let _clip_guard = ClipboardGuard;

        let handle = GetClipboardData(CF_UNICODETEXT) as HGLOBAL;
        if handle.is_null() {
            return None;
        }
        let byte_size = GlobalSize(handle);
        let max_units = (byte_size / 2).min(MAX_CLIPBOARD_U16);
        if max_units == 0 {
            return None;
        }

        let ptr = GlobalLock(handle) as *const u16;
        if ptr.is_null() {
            return None;
        }
        let _lock_guard = GlobalLockGuard(handle);

        let slice = std::slice::from_raw_parts(ptr, max_units);
        let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        Some(String::from_utf16_lossy(&slice[..len]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_single_instance_mutex_blocks_second_and_releases_on_drop() {
        let name = format!(r"Local\SonaLite_Test_{}", std::process::id());
        let first = acquire_single_instance(&name);
        assert!(first.is_some());
        assert!(acquire_single_instance(&name).is_none());
        drop(first);
        assert!(acquire_single_instance(&name).is_some());
    }

    #[test]
    fn test_smtc_active_flag_and_zero_hwnd_rect() {
        let prev = is_smtc_active();
        set_smtc_active(true);
        assert!(is_smtc_active());
        set_smtc_active(false);
        assert!(!is_smtc_active());
        set_smtc_active(prev);
        assert_eq!(get_window_rect(0), None);
    }

    #[test]
    fn test_mini_bottom_right_rect_in_work_area() {
        assert_eq!(
            mini_bottom_right_rect_in_work_area(0, 0, 1920, 1032, 360, 74, 12),
            Some(WindowRect {
                x: 1548,
                y: 946,
                w: 360,
                h: 74,
            })
        );
        // Tiny screen clamps cleanly to work area top-left
        assert_eq!(
            mini_bottom_right_rect_in_work_area(10, 20, 200, 100, 360, 74, 12),
            Some(WindowRect {
                x: 10,
                y: 20,
                w: 360,
                h: 74,
            })
        );
        assert_eq!(mini_bottom_right_rect_in_work_area(0, 0, 1920, 1032, 0, 74, 12), None);
    }
}
