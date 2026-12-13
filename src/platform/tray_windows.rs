use super::{TrayCallbacks, TrayController};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{
    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, GetCursorPos,
    GetMessageW, LoadIconW, LoadImageW, PostMessageW, PostQuitMessage, RegisterClassExW,
    SetForegroundWindow, TrackPopupMenu, TranslateMessage, DispatchMessageW, IDI_APPLICATION,
    IMAGE_ICON, LR_LOADFROMFILE, MF_SEPARATOR, MF_STRING, MSG, TPM_BOTTOMALIGN, TPM_RIGHTBUTTON,
    WM_APP, WM_COMMAND, WM_DESTROY, WM_LBUTTONDBLCLK, WM_RBUTTONUP, WNDCLASSEXW,
};

const WM_TRAY_ICON: u32 = WM_APP + 1;
const CMD_OPEN: usize = 1001;
const CMD_CHAT: usize = 1002;
const CMD_START: usize = 1003;
const CMD_RESTART: usize = 1004;
const CMD_STOP: usize = 1005;
const CMD_EXIT: usize = 1006;

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn copy_utf16(dst: &mut [u16], s: &str) {
    let mut wide: Vec<u16> = OsStr::new(s).encode_wide().collect();
    let max_len = dst.len().saturating_sub(1);
    if wide.len() > max_len {
        wide.truncate(max_len);
    }
    dst.fill(0);
    dst[..wide.len()].copy_from_slice(&wide);
}

struct TrayInner {
    hwnd: Mutex<isize>,
    stopped: AtomicBool,
}

impl TrayController for TrayInner {
    fn update_tooltip(&self, text: &str) {
        if self.stopped.load(Ordering::Relaxed) {
            return;
        }
        let hwnd = *self.hwnd.lock().unwrap_or_else(|e| e.into_inner()) as HWND;
        if hwnd.is_null() {
            return;
        }
        let mut nid: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_TIP;
        copy_utf16(&mut nid.szTip, text);
        unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    fn stop(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        let hwnd = *self.hwnd.lock().unwrap_or_else(|e| e.into_inner()) as HWND;
        if !hwnd.is_null() {
            unsafe {
                PostMessageW(hwnd, WM_DESTROY, 0, 0);
            }
        }
    }
}

static TRAY_CB: Mutex<Option<TrayCallbacks>> = Mutex::new(None);

fn fire_cb(which: impl FnOnce(&TrayCallbacks) -> Option<&super::Callback>) {
    let guard = TRAY_CB.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(ref cbs) = *guard {
        if let Some(cb) = which(cbs) {
            let cloned = Arc::clone(cb);
            drop(guard);
            std::thread::spawn(move || cloned());
        }
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    u_msg: u32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    match u_msg {
        WM_TRAY_ICON => {
            let ev = (l_param as u32) & 0xFFFF;
            if ev == WM_LBUTTONDBLCLK {
                fire_cb(|c| c.on_open_window.as_ref());
                return 0;
            }
            if ev == WM_RBUTTONUP {
                show_menu(hwnd);
                return 0;
            }
        }
        WM_COMMAND => {
            let id = w_param & 0xFFFF;
            match id {
                CMD_OPEN => fire_cb(|c| c.on_open_window.as_ref()),
                CMD_CHAT => fire_cb(|c| c.on_open_chat.as_ref()),
                CMD_START => fire_cb(|c| c.on_start.as_ref()),
                CMD_RESTART => fire_cb(|c| c.on_restart.as_ref()),
                CMD_STOP => fire_cb(|c| c.on_stop.as_ref()),
                CMD_EXIT => fire_cb(|c| c.on_exit.as_ref()),
                _ => {}
            }
            return 0;
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, u_msg, w_param, l_param)
}

unsafe fn show_menu(hwnd: HWND) {
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return;
    }
    let add_item = |id: usize, label: &str| {
        let wl = to_wide(label);
        AppendMenuW(menu, MF_STRING, id, wl.as_ptr());
    };
    let add_sep = || {
        AppendMenuW(menu, MF_SEPARATOR, 0, ptr::null());
    };
    add_item(CMD_OPEN, "Open ForgeLlama Studio");
    add_item(CMD_CHAT, "Open Web Chat");
    add_sep();
    add_item(CMD_START, "Launch Server");
    add_item(CMD_RESTART, "Restart Server");
    add_item(CMD_STOP, "Stop Server");
    add_sep();
    add_item(CMD_EXIT, "Exit ForgeLlama Studio");

    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    SetForegroundWindow(hwnd);
    TrackPopupMenu(
        menu,
        TPM_RIGHTBUTTON | TPM_BOTTOMALIGN,
        pt.x,
        pt.y,
        0,
        hwnd,
        ptr::null(),
    );
    PostMessageW(hwnd, 0, 0, 0);
    DestroyMenu(menu);
}

pub fn start_tray(icon_path: &str, cb: TrayCallbacks) -> Box<dyn TrayController> {
    *TRAY_CB.lock().unwrap_or_else(|e| e.into_inner()) = Some(cb);
    let inner = Arc::new(TrayInner {
        hwnd: Mutex::new(0),
        stopped: AtomicBool::new(false),
    });
    let inner_bg = Arc::clone(&inner);
    let icon_owned = icon_path.to_string();
    let (tx, rx) = mpsc::channel::<()>();

    std::thread::spawn(move || unsafe {
        let h_inst = GetModuleHandleW(ptr::null());
        let cls_name = to_wide("ForgeLlamaStudioTrayClass");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: 0,
            lpfnWndProc: Some(tray_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: h_inst,
            hIcon: ptr::null_mut(),
            hCursor: ptr::null_mut(),
            hbrBackground: ptr::null_mut(),
            lpszMenuName: ptr::null(),
            lpszClassName: cls_name.as_ptr(),
            hIconSm: ptr::null_mut(),
        };
        RegisterClassExW(&wc);

        let win_title = to_wide("ForgeLlama Studio");
        let hwnd = CreateWindowExW(
            0,
            cls_name.as_ptr(),
            win_title.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            ptr::null_mut(),
            ptr::null_mut(),
            h_inst,
            ptr::null(),
        );

        let mut h_icon = LoadImageW(h_inst, 1 as *const u16, IMAGE_ICON, 32, 32, 0);
        if h_icon.is_null() && !icon_owned.is_empty() {
            let wip = to_wide(&icon_owned);
            h_icon = LoadImageW(
                ptr::null_mut(),
                wip.as_ptr(),
                IMAGE_ICON,
                32,
                32,
                LR_LOADFROMFILE,
            );
        }
        if h_icon.is_null() {
            h_icon = LoadIconW(ptr::null_mut(), IDI_APPLICATION);
        }

        *inner_bg.hwnd.lock().unwrap_or_else(|e| e.into_inner()) = hwnd as isize;
        if !hwnd.is_null() {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = 1;
            nid.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            nid.uCallbackMessage = WM_TRAY_ICON;
            nid.hIcon = h_icon;
            copy_utf16(&mut nid.szTip, "ForgeLlama Studio");
            Shell_NotifyIconW(NIM_ADD, &nid);
        }
        let _ = tx.send(());

        let mut m: MSG = std::mem::zeroed();
        while GetMessageW(&mut m, ptr::null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }

        if !hwnd.is_null() {
            let mut nid: NOTIFYICONDATAW = std::mem::zeroed();
            nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hwnd;
            nid.uID = 1;
            Shell_NotifyIconW(NIM_DELETE, &nid);
        }
    });

    let _ = rx.recv_timeout(std::time::Duration::from_secs(2));
    Box::new(TrayHandle(inner))
}

struct TrayHandle(Arc<TrayInner>);

impl TrayController for TrayHandle {
    fn update_tooltip(&self, text: &str) {
        self.0.update_tooltip(text);
    }
    fn stop(&self) {
        self.0.stop();
    }
}
