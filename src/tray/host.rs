use super::{
    Tray, TrayBuilder, TrayEvent, TrayReceiver, events, failure,
    shell::{CALLBACK, Shell},
    win_error,
};
use crate::Result;
#[cfg(feature = "menu")]
use crate::{ContextMenu, Menu, ShowOptions, Theme};
use std::{
    rc::Rc,
    sync::{OnceLock, mpsc},
    thread,
};
use windows::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, WPARAM},
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
        Shell::{NIN_POPUPOPEN, NIN_SELECT},
        WindowsAndMessaging::*,
    },
};
use windows_core::w;

const WAKE: u32 = WM_APP + 11;
const REFRESH: u32 = WM_APP + 12;
const RESTORE: u32 = WM_APP + 13;
const RETRY: usize = 1;
const KEY_SELECT: u32 = NIN_SELECT | 1;
static TASKBAR: OnceLock<u32> = OnceLock::new();

pub(super) type Job<Id> = Box<dyn FnOnce(&mut Host<Id>) + Send>;

pub(super) struct Host<Id> {
    #[cfg(feature = "menu")]
    popup: Option<ContextMenu<Id>>,
    #[cfg(feature = "menu")]
    pub items: Menu<Id>,
    #[cfg(feature = "menu")]
    pub theme: Theme,
    #[cfg(feature = "menu")]
    primary_menu: bool,
    pub shell: Shell,
    events: Rc<events::Sender<Id>>,
}

pub(super) fn wake(hwnd: isize) {
    // A full queue already contains work. The loop checks commands before each message.
    unsafe {
        let _ = PostMessageW(Some(HWND(hwnd as *mut _)), WAKE, WPARAM(0), LPARAM(0));
    }
}

pub(super) fn start<Id: Clone + Send + 'static>(
    cfg: TrayBuilder<Id>,
) -> Result<(Tray<Id>, TrayReceiver<Id>)> {
    let (events, receiver) = events::channel();
    let (commands, rx) = mpsc::channel();
    let (ready, wait) = mpsc::channel();
    let worker = thread::Builder::new()
        .name("fluent-tray-owner".into())
        .spawn(move || {
            unsafe {
                let _ = SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            }
            let init = || -> Result<_> {
                let window = Window::new()?;
                let shell = Shell::new(window.0, cfg.icon, &cfg.tooltip, cfg.visible)?;
                let host = Host {
                    shell,
                    events: Rc::new(events),
                    #[cfg(feature = "menu")]
                    popup: None,
                    #[cfg(feature = "menu")]
                    items: cfg.menu,
                    #[cfg(feature = "menu")]
                    theme: cfg.theme,
                    #[cfg(feature = "menu")]
                    primary_menu: cfg.primary_menu,
                };
                Ok((window, host))
            };
            match init() {
                Ok((window, mut host)) => {
                    if ready.send(Ok(window.0.0 as isize)).is_ok() {
                        host.run(window.0, rx);
                    }
                    drop(host);
                    drop(window);
                }
                Err(err) => {
                    let _ = ready.send(Err(err));
                }
            }
        })
        .map_err(|e| failure(&e.to_string()))?;
    match wait
        .recv()
        .unwrap_or_else(|_| Err(failure("Tray thread failed during startup")))
    {
        Ok(hwnd) => Ok((
            Tray {
                hwnd,
                commands: Some(commands),
                worker: Some(worker),
            },
            receiver,
        )),
        Err(e) => {
            let _ = worker.join();
            Err(e)
        }
    }
}

struct Window(HWND);
impl Window {
    fn new() -> Result<Self> {
        // A hidden top-level window receives TaskbarCreated broadcasts, unlike HWND_MESSAGE.
        unsafe {
            let instance = GetModuleHandleW(None).map_err(win_error)?.into();
            let name = w!("FluentTray.Owner.0.1");
            if *TASKBAR.get_or_init(|| RegisterWindowMessageW(w!("TaskbarCreated"))) == 0 {
                return Err(failure("Could not register TaskbarCreated"));
            }
            static CLASS: OnceLock<Result<()>> = OnceLock::new();
            CLASS
                .get_or_init(|| {
                    let class = WNDCLASSEXW {
                        cbSize: size_of::<WNDCLASSEXW>() as u32,
                        lpfnWndProc: Some(wnd_proc),
                        hInstance: instance,
                        lpszClassName: name,
                        ..Default::default()
                    };
                    if RegisterClassExW(&class) == 0 {
                        Err(win_error(windows_core::Error::from_thread()))
                    } else {
                        Ok(())
                    }
                })
                .clone()?;
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                name,
                w!(""),
                WS_POPUP,
                0,
                0,
                0,
                0,
                None,
                None,
                Some(instance),
                None,
            )
            .map(Self)
            .map_err(win_error)
        }
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.0);
        }
    }
}

// Defer sent messages to the owner loop. Shell calls can dispatch nested messages,
// so the window procedure must never borrow the mutable host.
unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let next = match msg {
        CALLBACK => CALLBACK,
        WM_CLOSE => {
            unsafe {
                PostQuitMessage(0);
            }
            return LRESULT(0);
        }
        WM_SETTINGCHANGE | WM_DPICHANGED | WM_THEMECHANGED | WM_DISPLAYCHANGE => REFRESH,
        m if Some(&m) == TASKBAR.get() => RESTORE,
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    };
    unsafe {
        let _ = PostMessageW(Some(hwnd), next, wp, lp);
    }
    LRESULT(0)
}

impl<Id: Clone + Send + 'static> Host<Id> {
    fn run(&mut self, hwnd: HWND, rx: mpsc::Receiver<Job<Id>>) {
        let mut msg = MSG::default();
        let mut retrying = false;
        loop {
            match rx.try_recv() {
                Ok(job) => {
                    job(self);
                    continue;
                }
                Err(mpsc::TryRecvError::Disconnected) => break,
                Err(mpsc::TryRecvError::Empty) => {}
            }
            if unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 <= 0 {
                break;
            }
            if msg.hwnd == hwnd {
                match msg.message {
                    WAKE => continue,
                    CALLBACK => {
                        if self.shell.visible {
                            self.activate(hwnd, msg.wParam, msg.lParam.0 as u32 & 0xffff);
                        }
                        continue;
                    }
                    RESTORE | REFRESH | WM_TIMER => {
                        if msg.message == WM_TIMER && (!retrying || msg.wParam.0 != RETRY) {
                            continue;
                        }
                        match self.shell.refresh(msg.message == RESTORE) {
                            Ok(()) if retrying => {
                                unsafe {
                                    let _ = KillTimer(Some(hwnd), RETRY);
                                }
                                retrying = false;
                            }
                            Err(e) if !retrying => {
                                self.events.send(TrayEvent::Error(e));
                                retrying = unsafe { SetTimer(Some(hwnd), RETRY, 1500, None) } != 0;
                            }
                            _ => {}
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            unsafe {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    fn activate(&mut self, _hwnd: HWND, wp: WPARAM, code: u32) {
        if !matches!(
            code,
            NIN_SELECT | KEY_SELECT | WM_CONTEXTMENU | WM_MBUTTONUP | NIN_POPUPOPEN
        ) {
            return;
        }
        let anchor = self.shell.anchor(wp);
        match code {
            NIN_POPUPOPEN => self.events.send(TrayEvent::Hover(anchor)),
            WM_MBUTTONUP => self.events.send(TrayEvent::MiddleClick(anchor)),
            _ => {
                let primary = code != WM_CONTEXTMENU;
                self.events.send(if primary {
                    TrayEvent::Click(anchor)
                } else {
                    TrayEvent::ContextMenu(anchor)
                });
                #[cfg(feature = "menu")]
                {
                    self.hide_menu();
                    if (!primary || self.primary_menu)
                        && !self.items.is_empty()
                        && let Err(e) = self.show_menu(_hwnd, anchor)
                    {
                        self.events.send(TrayEvent::Error(e));
                    }
                }
            }
        }
    }

    #[cfg(feature = "menu")]
    pub fn hide_menu(&self) {
        if let Some(menu) = &self.popup {
            menu.hide();
        }
    }

    #[cfg(feature = "menu")]
    fn show_menu(&mut self, hwnd: HWND, anchor: super::TrayAnchor) -> Result<()> {
        if self.popup.is_none() {
            let events = self.events.clone();
            self.popup = Some(
                ContextMenu::builder()
                    .owner_hwnd(hwnd.0 as isize)
                    .on_select(move |id| events.send(TrayEvent::MenuAction(id)))
                    .build()?,
            );
        }
        let opts = if anchor.from_overflow {
            ShowOptions::overflow_tray()
        } else {
            ShowOptions::taskbar()
        };
        if let Some(menu) = &self.popup {
            menu.show(anchor.position, &self.items, opts.theme(self.theme));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TrayIcon;
    use std::time::{Duration, Instant};
    #[test]
    fn hidden_owners_are_independent_and_close_cleanly() {
        fn send_sync<T: Send + Sync>() {}
        send_sync::<Tray>();
        let (a, mut events) = Tray::builder().visible(false).build().unwrap();
        let (b, mut other) = Tray::builder().visible(false).build().unwrap();
        assert_ne!(a.hwnd, b.hwnd);
        assert!(a.set_icon(TrayIcon::Resource(0)).is_err());
        a.set_tooltip("Background").unwrap();
        assert!(a.icon_rect().unwrap().is_none());
        drop(a);
        assert!(events.recv_blocking().is_none());
        b.set_tooltip("Still here").unwrap();
        drop(b);
        assert!(other.recv_blocking().is_none());
        assert!(Tray::builder().icon(TrayIcon::Resource(0)).build().is_err());
    }

    #[test]
    #[ignore = "requires an interactive Explorer session"]
    fn explorer_lifecycle_and_callbacks() {
        let (tray, mut events) = Tray::builder().tooltip("fluent-tray test").build().unwrap();
        let hwnd = HWND(tray.hwnd as *mut _);
        tray.set_icon(TrayIcon::from_rgba([30, 150, 210, 255].repeat(256), 16, 16).unwrap())
            .unwrap();
        tray.set_tooltip("Updated").unwrap();
        tray.set_visible(false).unwrap();
        assert_eq!(tray.icon_rect().unwrap(), None);
        tray.set_visible(true).unwrap();
        unsafe {
            SendMessageW(
                hwnd,
                *TASKBAR.get().unwrap(),
                Some(WPARAM(0)),
                Some(LPARAM(0)),
            );
            SendMessageW(
                hwnd,
                CALLBACK,
                Some(WPARAM(0x0010_0010)),
                Some(LPARAM(KEY_SELECT as isize)),
            );
            PostMessageW(
                Some(hwnd),
                CALLBACK,
                WPARAM(0x0010_0010),
                LPARAM(WM_MBUTTONUP as isize),
            )
            .unwrap();
        }
        let end = Instant::now() + Duration::from_secs(4);
        let (mut left, mut mid) = (false, false);
        while Instant::now() < end && !(left && mid) {
            match events.try_recv() {
                Some(TrayEvent::Click(a)) => {
                    left = true;
                    assert_eq!(a.position, crate::Point::new(16, 16));
                }
                Some(TrayEvent::MiddleClick(_)) => mid = true,
                Some(TrayEvent::Error(e)) => panic!("{e}"),
                _ => thread::sleep(Duration::from_millis(10)),
            }
        }
        assert!(left && mid);
        #[cfg(feature = "menu")]
        {
            let items = Menu::new().with(crate::MenuItem::action("exit", "Exit"));
            tray.set_menu(items).unwrap();
            let raw = tray.hwnd;
            tray.update(move |host| {
                let anchor = host.shell.anchor(WPARAM(0x0010_0010));
                host.show_menu(HWND(raw as *mut _), anchor)?;
                assert!(host.popup.as_ref().unwrap().is_visible());
                host.popup.as_ref().unwrap().activate_first_for_test();
                Ok(())
            })
            .unwrap();
        }
        #[cfg(feature = "menu")]
        assert_eq!(
            events.try_recv(),
            Some(TrayEvent::MenuAction("exit".to_owned()))
        );
        drop(tray);
        assert!(!unsafe { IsWindow(Some(hwnd)) }.as_bool());
    }
}
