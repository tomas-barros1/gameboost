//! Ícone na bandeja do sistema (System Tray) usando Win32 nativo.
use std::mem::size_of;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::UI::Shell::{
    ShellExecuteW, Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
    NIM_MODIFY, NOTIFYICONDATAW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW,
    DestroyIcon, DestroyMenu, DispatchMessageW, GetCursorPos, GetMessageW, LoadIconW, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, TrackPopupMenu,
    TranslateMessage, HICON, IDI_APPLICATION, LR_DEFAULTCOLOR, MF_GRAYED, MF_SEPARATOR, MF_STRING,
    MSG, SW_SHOWNORMAL, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RIGHTBUTTON, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_COMMAND, WM_DESTROY, WM_ENDSESSION, WM_LBUTTONDBLCLK, WM_NULL,
    WM_QUERYENDSESSION, WM_RBUTTONUP, WM_USER, WNDCLASSW,
};

const ICON_PNG: &[u8] = include_bytes!("../assets/gameboost.png");

const WM_TRAY: u32 = WM_USER + 1;
const WM_STATUS: u32 = WM_USER + 2;

const ID_TOGGLE_PAUSE: usize = 1001;
const ID_OPEN_CONFIG: usize = 1002;
const ID_OPEN_LOG: usize = 1003;
const ID_EXIT: usize = 1004;

static TASKBAR_CREATED: AtomicU32 = AtomicU32::new(0);
static SHARED: OnceLock<TrayState> = OnceLock::new();

pub struct TrayState {
    hwnd: AtomicIsize,
    hicon: AtomicIsize,
    status: Mutex<String>,
    paused: AtomicBool,
    quit: AtomicBool,
    worker_done: AtomicBool,
    wake_lock: Mutex<()>,
    wake: Condvar,
    on_open_config: fn(),
    on_open_log: fn(),
}

impl TrayState {
    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    pub fn should_quit(&self) -> bool {
        self.quit.load(Ordering::Acquire)
    }

    /// Aguarda `dur` ou acorda imediatamente se `quit` for ativado ou `paused` mudar em relação a `seen_paused`.
    pub fn wait(&self, dur: Duration, seen_paused: bool) {
        let g = self.wake_lock.lock().unwrap_or_else(|e| e.into_inner());
        let _ = self.wake.wait_timeout_while(g, dur, |_| {
            !self.should_quit() && self.is_paused() == seen_paused
        });
    }

    pub fn set_status(&self, text: impl Into<String>) {
        let text = text.into();
        {
            let mut s = self.status.lock().unwrap_or_else(|e| e.into_inner());
            if *s == text {
                return;
            }
            *s = text;
        }
        let raw = self.hwnd.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                let _ = PostMessageW(HWND(raw as *mut _), WM_STATUS, WPARAM(0), LPARAM(0));
            }
        }
    }

    /// Chamado pelo worker quando terminou de restaurar tudo e vai encerrar.
    pub fn mark_worker_done(&self) {
        self.worker_done.store(true, Ordering::Release);
    }

    /// Bloqueia até o worker terminar ou o timeout vencer. Retorna `true` se terminou a tempo.
    pub fn wait_worker_done(&self, timeout: Duration) -> bool {
        let deadline = std::time::Instant::now() + timeout;
        while !self.worker_done.load(Ordering::Acquire) {
            if std::time::Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        true
    }

    fn signal_wake(&self) {
        let _g = self.wake_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.wake.notify_all();
    }

    fn request_quit(&self) {
        self.quit.store(true, Ordering::Release);
        self.signal_wake();
    }
}

pub fn init(on_open_config: fn(), on_open_log: fn()) -> &'static TrayState {
    SHARED.get_or_init(|| TrayState {
        hwnd: AtomicIsize::new(0),
        hicon: AtomicIsize::new(0),
        status: Mutex::new("GameBoost — Ocioso".into()),
        paused: AtomicBool::new(false),
        quit: AtomicBool::new(false),
        worker_done: AtomicBool::new(false),
        wake_lock: Mutex::new(()),
        wake: Condvar::new(),
        on_open_config,
        on_open_log,
    })
}

pub fn open_path(path: &Path) {
    let wide: Vec<u16> = path
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(Some(0))
        .collect();
    unsafe {
        ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            None,
            None,
            SW_SHOWNORMAL,
        );
    }
}

fn to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn fill_tip(buf: &mut [u16; 128], text: &str) {
    buf.fill(0);
    for (dst, ch) in buf.iter_mut().take(127).zip(text.encode_utf16()) {
        *dst = ch;
    }
}

unsafe fn load_app_icon() -> (HICON, bool) {
    if let Ok(h) = CreateIconFromResourceEx(ICON_PNG, true, 0x0003_0000, 32, 32, LR_DEFAULTCOLOR) {
        return (h, true);
    }
    (LoadIconW(None, IDI_APPLICATION).unwrap_or_default(), false)
}

unsafe fn notify_icon(hwnd: HWND, msg: windows::Win32::UI::Shell::NOTIFY_ICON_MESSAGE, tip: &str) {
    let raw_icon = SHARED
        .get()
        .map(|s| s.hicon.load(Ordering::Acquire))
        .unwrap_or(0);
    let icon = if raw_icon != 0 {
        HICON(raw_icon as *mut _)
    } else {
        LoadIconW(None, IDI_APPLICATION).unwrap_or_default()
    };
    let mut nid = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
        uCallbackMessage: WM_TRAY,
        hIcon: icon,
        ..Default::default()
    };
    fill_tip(&mut nid.szTip, tip);
    let _ = Shell_NotifyIconW(msg, &nid);
}

unsafe fn show_menu(hwnd: HWND) {
    let Some(st) = SHARED.get() else { return };
    let Ok(menu) = CreatePopupMenu() else { return };

    let status_text = st.status.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let status_w = to_wide_null(&status_text);
    let _ = AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, PCWSTR(status_w.as_ptr()));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);

    let pause_label = if st.is_paused() {
        w!("Retomar")
    } else {
        w!("Pausar")
    };
    let _ = AppendMenuW(menu, MF_STRING, ID_TOGGLE_PAUSE, pause_label);
    let _ = AppendMenuW(menu, MF_STRING, ID_OPEN_CONFIG, w!("Abrir config.toml"));
    let _ = AppendMenuW(menu, MF_STRING, ID_OPEN_LOG, w!("Abrir log"));
    let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
    let _ = AppendMenuW(menu, MF_STRING, ID_EXIT, w!("Sair"));

    let mut pt = POINT::default();
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    let _ = TrackPopupMenu(
        menu,
        TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON,
        pt.x,
        pt.y,
        0,
        hwnd,
        None,
    );
    let _ = PostMessageW(hwnd, WM_NULL, WPARAM(0), LPARAM(0));
    let _ = DestroyMenu(menu);
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let tb = TASKBAR_CREATED.load(Ordering::Relaxed);
    if tb != 0 && msg == tb {
        if let Some(st) = SHARED.get() {
            let tip = st.status.lock().unwrap_or_else(|e| e.into_inner()).clone();
            notify_icon(hwnd, NIM_ADD, &tip);
        }
        return LRESULT(0);
    }

    match msg {
        WM_TRAY => {
            let event = (lparam.0 as u32) & 0xFFFF;
            if event == WM_RBUTTONUP || event == WM_LBUTTONDBLCLK {
                show_menu(hwnd);
            }
            LRESULT(0)
        }
        WM_STATUS => {
            if let Some(st) = SHARED.get() {
                let tip = st.status.lock().unwrap_or_else(|e| e.into_inner()).clone();
                notify_icon(hwnd, NIM_MODIFY, &tip);
            }
            LRESULT(0)
        }
        WM_COMMAND => {
            if let Some(st) = SHARED.get() {
                match wparam.0 & 0xFFFF {
                    ID_TOGGLE_PAUSE => {
                        let next = !st.is_paused();
                        st.paused.store(next, Ordering::Release);
                        st.signal_wake();
                    }
                    ID_OPEN_CONFIG => (st.on_open_config)(),
                    ID_OPEN_LOG => (st.on_open_log)(),
                    ID_EXIT => {
                        st.request_quit();
                        PostQuitMessage(0);
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_QUERYENDSESSION => LRESULT(1),
        WM_ENDSESSION => {
            if wparam.0 != 0 {
                if let Some(st) = SHARED.get() {
                    st.request_quit();
                    // logoff/desligamento: o Windows pode matar o processo logo após este retorno,
                    // então espera o worker restaurar plano de energia, prioridades e Wi-Fi.
                    let _ = st.wait_worker_done(Duration::from_secs(3));
                }
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Some(st) = SHARED.get() {
                st.request_quit();
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

/// Executa o loop de mensagens da bandeja na thread principal até o usuário sair.
pub fn run(state: &'static TrayState) {
    unsafe {
        TASKBAR_CREATED.store(
            RegisterWindowMessageW(w!("TaskbarCreated")),
            Ordering::Relaxed,
        );

        let cls_name = w!("GameBoostTrayClass");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            lpszClassName: cls_name,
            ..Default::default()
        };
        RegisterClassW(&wc);

        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            cls_name,
            w!("GameBoost"),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        ) else {
            state.request_quit();
            return;
        };

        let (icon, custom_icon) = load_app_icon();
        state.hicon.store(icon.0 as isize, Ordering::Release);
        state.hwnd.store(hwnd.0 as isize, Ordering::Release);
        let tip = state
            .status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        notify_icon(hwnd, NIM_ADD, &tip);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        state.request_quit();
        notify_icon(hwnd, NIM_DELETE, "");
        state.hwnd.store(0, Ordering::Release);
        state.hicon.store(0, Ordering::Release);
        if custom_icon {
            let _ = DestroyIcon(icon);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn dummy() {}

    fn new_test_state() -> TrayState {
        TrayState {
            hwnd: AtomicIsize::new(0),
            hicon: AtomicIsize::new(0),
            status: Mutex::new(String::new()),
            paused: AtomicBool::new(false),
            quit: AtomicBool::new(false),
            worker_done: AtomicBool::new(false),
            wake_lock: Mutex::new(()),
            wake: Condvar::new(),
            on_open_config: dummy,
            on_open_log: dummy,
        }
    }

    #[test]
    fn wait_returns_immediately_if_already_signaled() {
        let st = new_test_state();
        st.paused.store(true, Ordering::Release);
        let t0 = Instant::now();
        st.wait(Duration::from_secs(5), false);
        assert!(t0.elapsed() < Duration::from_millis(200));

        st.request_quit();
        let t1 = Instant::now();
        st.wait(Duration::from_secs(5), true);
        assert!(t1.elapsed() < Duration::from_millis(200));
    }

    #[test]
    fn wait_worker_done_times_out_then_succeeds_when_marked() {
        let st = new_test_state();
        let t0 = Instant::now();
        assert!(!st.wait_worker_done(Duration::from_millis(100)));
        assert!(t0.elapsed() >= Duration::from_millis(100));

        st.mark_worker_done();
        let t1 = Instant::now();
        assert!(st.wait_worker_done(Duration::from_secs(5)));
        assert!(t1.elapsed() < Duration::from_millis(200));
    }
}
