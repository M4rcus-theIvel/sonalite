use std::cell::RefCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::settings::{is_en, tr};

use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, BOOL, ERROR_ALREADY_EXISTS, HANDLE, HWND, LPARAM, LRESULT, POINT,
    WPARAM,
};
use windows_sys::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, BITMAPINFO, BITMAPINFOHEADER,
    BI_RGB, DIB_RGB_COLORS,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, GetSaveFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT,
    OFN_PATHMUSTEXIST, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP,
};
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, AppendMenuW, CallNextHookEx, CreateIconIndirect, CreatePopupMenu,
    CreateWindowExW, DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW,
    EnumWindows, FindWindowW, GetCursorPos, GetMessageW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, MessageBoxW, PostMessageW, PostQuitMessage, RegisterClassW,
    SetForegroundWindow, SetWindowsHookExW, ShowWindow, TrackPopupMenu, TranslateMessage,
    UnhookWindowsHookEx, HHOOK, HICON, ICONINFO, KBDLLHOOKSTRUCT, MB_ICONERROR, MB_OK, MF_STRING,
    MSG, SW_RESTORE, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, WH_KEYBOARD_LL, WM_APP,
    WM_CLOSE, WM_COMMAND, WM_DESTROY, WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDBLCLK, WM_LBUTTONUP,
    WM_NULL, WM_RBUTTONUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW, WS_POPUP,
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

pub fn open_json_dialog() -> Option<PathBuf> {
    let filter_str = if is_en() {
        "Playlist JSON (*.json)\0*.json\0All Files (*.*)\0*.*\0\0"
    } else {
        "Playlist JSON (*.json)\0*.json\0Tất cả tệp (*.*)\0*.*\0\0"
    };
    let filter: Vec<u16> = filter_str.encode_utf16().collect();
    let def_ext = to_wide("json");
    let title = to_wide(tr("Nhập Playlist JSON", "Import Playlist JSON"));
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
    if code >= 0 && lparam != 0 {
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

pub fn focus_app_window(expected_title: &str) {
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
        if !search.found.is_null() {
            if IsIconic(search.found) != 0 {
                ShowWindow(search.found, SW_RESTORE);
            }
            SetForegroundWindow(search.found);
        }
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
}
