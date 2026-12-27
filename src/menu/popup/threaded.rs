//! Dedicated STA thread, command queue and blocking popup replies.

use super::*;

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::JoinHandle,
};

const WM_THREADED_CMD: u32 = WM_APP + 55;

thread_local! {
    /// Command handler installed on the dedicated `ThreadedMenu` STA thread so `WM_THREADED_CMD`
    /// is always processed inside `threaded_host_proc` even if a nested modal loop runs.
    static THREADED_CMD_HANDLER: RefCell<Option<Box<dyn FnMut()>>> = const { RefCell::new(None) };
}

enum ThreadedCmd<Id> {
    Show {
        pos: Option<Point>,
        items: Vec<MenuItem<Id>>,
        opts: ShowOptions,
    },
    Popup {
        pos: Option<Point>,
        items: Vec<MenuItem<Id>>,
        opts: ShowOptions,
        reply: mpsc::Sender<Option<Id>>,
    },
    Hide,
    Shutdown,
}

/// Thread-safe (`Send + Sync`) Fluent-style context menu backed by a dedicated lightweight Win32 STA
/// message-pump thread.
///
/// Ideal for `tokio`, `tray-icon`, `global-hotkey`, or CLI/service applications that do not run
/// their own Win32 `GetMessageW` loop. Shuts down and joins its thread cleanly on [`Drop`].
pub struct ThreadedMenu<Id = String> {
    host_hwnd: isize,
    alive: Arc<AtomicBool>,
    queue: Arc<Mutex<Vec<ThreadedCmd<Id>>>>,
    thread: Option<JoinHandle<()>>,
}

struct ThreadExitGuard<Id> {
    alive: Arc<AtomicBool>,
    queue: Arc<Mutex<Vec<ThreadedCmd<Id>>>>,
    pending_reply: Rc<RefCell<Option<mpsc::Sender<Option<Id>>>>>,
    host: HWND,
}

impl<Id> Drop for ThreadExitGuard<Id> {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        THREADED_CMD_HANDLER.with(|slot| *slot.borrow_mut() = None);
        if let Some(reply) = self.pending_reply.borrow_mut().take() {
            let _ = reply.send(None);
        }
        if let Ok(mut q) = self.queue.lock() {
            for cmd in q.drain(..) {
                if let ThreadedCmd::Popup { reply, .. } = cmd {
                    let _ = reply.send(None);
                }
            }
        }
        let _ = unsafe { DestroyWindow(self.host) };
    }
}

impl<Id: Clone + Send + 'static> ThreadedMenu<Id> {
    /// Spawns a dedicated STA UI thread hosting a [`ContextMenu`] and delivers selected IDs to
    /// `on_select`.
    pub fn spawn(on_select: impl Fn(Id) + Send + 'static) -> Result<Self> {
        Self::spawn_with_events(move |ev| {
            if let MenuEvent::Selected(id) = ev {
                on_select(id);
            }
        })
    }

    /// Spawns a dedicated STA UI thread hosting a [`ContextMenu`] and delivers all [`MenuEvent`]s
    /// (`Selected`, `Hovered`, `Dismissed`) to `on_event`.
    pub fn spawn_with_events(on_event: impl Fn(MenuEvent<Id>) + Send + 'static) -> Result<Self> {
        let queue: Arc<Mutex<Vec<ThreadedCmd<Id>>>> = Arc::new(Mutex::new(Vec::new()));
        let alive = Arc::new(AtomicBool::new(true));
        let queue_bg = Arc::clone(&queue);
        let alive_bg = Arc::clone(&alive);
        let (tx, rx) = mpsc::channel::<Result<isize>>();

        let handle = std::thread::Builder::new()
            .name("fluent-tray-ui".into())
            .spawn(move || {
                let _ = unsafe {
                    SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2)
                };

                let pending_reply: Rc<RefCell<Option<mpsc::Sender<Option<Id>>>>> =
                    Rc::new(RefCell::new(None));
                let reply_cb = Rc::clone(&pending_reply);

                let res: Result<(HWND, ContextMenu<Id>)> = (|| {
                    ensure_com_sta()?;
                    let host = create_threaded_host_window()?;
                    let menu = ContextMenu::<Id>::builder()
                        .owner_hwnd(host.0 as isize)
                        .on_event(move |ev| {
                            match &ev {
                                MenuEvent::Selected(id) => {
                                    if let Some(reply) = reply_cb.borrow_mut().take() {
                                        let _ = reply.send(Some(id.clone()));
                                    }
                                }
                                MenuEvent::Dismissed => {
                                    if let Some(reply) = reply_cb.borrow_mut().take() {
                                        let _ = reply.send(None);
                                    }
                                }
                                _ => {}
                            }
                            on_event(ev);
                        })
                        .build()?;
                    Ok((host, menu))
                })();

                let (host, menu) = match res {
                    Ok(pair) => {
                        let _ = tx.send(Ok(pair.0.0 as isize));
                        pair
                    }
                    Err(err) => {
                        alive_bg.store(false, Ordering::Release);
                        let _ = tx.send(Err(err));
                        return;
                    }
                };

                let _exit_guard = ThreadExitGuard {
                    alive: Arc::clone(&alive_bg),
                    queue: Arc::clone(&queue_bg),
                    pending_reply: Rc::clone(&pending_reply),
                    host,
                };

                let handler_queue = Arc::clone(&queue_bg);
                let handler_reply = Rc::clone(&pending_reply);
                THREADED_CMD_HANDLER.with(|slot| {
                    *slot.borrow_mut() = Some(Box::new(move || {
                        let cmds: Vec<ThreadedCmd<Id>> = handler_queue
                            .lock()
                            .map(|mut q| std::mem::take(&mut *q))
                            .unwrap_or_default();
                        for cmd in cmds {
                            match cmd {
                                ThreadedCmd::Show { pos, items, opts } => {
                                    if let Some(old) = handler_reply.borrow_mut().take() {
                                        let _ = old.send(None);
                                    }
                                    if let Some(p) = pos {
                                        menu.show(p, &items, opts);
                                    } else {
                                        menu.show_at_cursor(&items, opts);
                                    }
                                }
                                ThreadedCmd::Popup {
                                    pos,
                                    items,
                                    opts,
                                    reply,
                                } => {
                                    if let Some(old) = handler_reply.borrow_mut().replace(reply) {
                                        let _ = old.send(None);
                                    }
                                    let resolved = pos.or_else(cursor_position);
                                    if items.is_empty() || resolved.is_none() {
                                        if let Some(r) = handler_reply.borrow_mut().take() {
                                            let _ = r.send(None);
                                        }
                                    } else if let Some(p) = resolved {
                                        menu.show(p, &items, opts);
                                        if !menu.is_visible()
                                            && let Some(r) = handler_reply.borrow_mut().take()
                                        {
                                            let _ = r.send(None);
                                        }
                                    }
                                }
                                ThreadedCmd::Hide => menu.hide(),
                                ThreadedCmd::Shutdown => {
                                    menu.hide();
                                    if let Some(old) = handler_reply.borrow_mut().take() {
                                        let _ = old.send(None);
                                    }
                                    unsafe { PostQuitMessage(0) };
                                }
                            }
                        }
                    }));
                });

                let mut msg = MSG::default();
                while unsafe { GetMessageW(&mut msg, None, 0, 0).0 } > 0 {
                    unsafe {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            })
            .map_err(|e| {
                Error::custom(ErrorKind::Other, format!("failed to spawn UI thread: {e}"))
            })?;

        match rx.recv() {
            Ok(Ok(host_hwnd)) => Ok(Self {
                host_hwnd,
                alive,
                queue,
                thread: Some(handle),
            }),
            Ok(Err(err)) => {
                let _ = handle.join();
                Err(err)
            }
            Err(_) => {
                let _ = handle.join();
                Err(Error::custom(
                    ErrorKind::Other,
                    "fluent-tray UI thread terminated during startup",
                ))
            }
        }
    }

    /// Shows `items` anchored at `pos` (`(x, y)` or [`Point`]) from any thread.
    pub fn show(&self, pos: impl Into<Point>, items: &[MenuItem<Id>], opts: ShowOptions) {
        let _ = self.enqueue(ThreadedCmd::Show {
            pos: Some(pos.into()),
            items: items.to_vec(),
            opts,
        });
    }

    /// Shows `items` at the current cursor position from any thread.
    pub fn show_at_cursor(&self, items: &[MenuItem<Id>], opts: ShowOptions) {
        let _ = self.enqueue(ThreadedCmd::Show {
            pos: None,
            items: items.to_vec(),
            opts,
        });
    }

    /// Shows `items` and blocks the calling thread until the user selects an item or dismisses
    /// the menu, returning `Option<Id>`. Returns `None` from a callback on this menu.
    pub fn popup(
        &self,
        pos: impl Into<Point>,
        items: &[MenuItem<Id>],
        opts: ShowOptions,
    ) -> Option<Id> {
        if items.is_empty() || self.on_ui_thread() {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        if !self.enqueue(ThreadedCmd::Popup {
            pos: Some(pos.into()),
            items: items.to_vec(),
            opts,
            reply: tx,
        }) {
            return None;
        }
        rx.recv().ok().flatten()
    }

    /// Blocking popup at the cursor. Returns `None` on this menu UI thread.
    pub fn popup_at_cursor(&self, items: &[MenuItem<Id>], opts: ShowOptions) -> Option<Id> {
        if items.is_empty() || self.on_ui_thread() {
            return None;
        }
        let (tx, rx) = mpsc::channel();
        if !self.enqueue(ThreadedCmd::Popup {
            pos: None,
            items: items.to_vec(),
            opts,
            reply: tx,
        }) {
            return None;
        }
        rx.recv().ok().flatten()
    }

    /// Hides the menu (and any open submenus) from any thread.
    pub fn hide(&self) {
        let _ = self.enqueue(ThreadedCmd::Hide);
    }

    fn on_ui_thread(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|t| t.thread().id() == std::thread::current().id())
    }

    fn enqueue(&self, cmd: ThreadedCmd<Id>) -> bool {
        if !self.alive.load(Ordering::Acquire) {
            return false;
        }
        if let Ok(mut q) = self.queue.lock() {
            if !self.alive.load(Ordering::Acquire) {
                return false;
            }
            q.push(cmd);
        } else {
            return false;
        }
        let posted = unsafe {
            PostMessageW(
                Some(HWND(self.host_hwnd as *mut _)),
                WM_THREADED_CMD,
                WPARAM(0),
                LPARAM(0),
            )
        }
        .is_ok();
        if !posted {
            if let Ok(mut q) = self.queue.lock() {
                q.clear();
            }
            return false;
        }
        true
    }
}

impl<Id> Drop for ThreadedMenu<Id> {
    fn drop(&mut self) {
        if self.alive.load(Ordering::Acquire) {
            if let Ok(mut q) = self.queue.lock() {
                q.push(ThreadedCmd::Shutdown);
            }
            let _ = unsafe {
                PostMessageW(
                    Some(HWND(self.host_hwnd as *mut _)),
                    WM_THREADED_CMD,
                    WPARAM(0),
                    LPARAM(0),
                )
            };
        }
        if let Some(handle) = self.thread.take()
            && handle.thread().id() != std::thread::current().id()
        {
            let _ = handle.join();
        }
    }
}

unsafe extern "system" fn threaded_host_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    if msg == WM_THREADED_CMD {
        let handler = THREADED_CMD_HANDLER.with(|slot| slot.borrow_mut().take());
        if let Some(mut f) = handler {
            f();
            THREADED_CMD_HANDLER.with(|slot| {
                if slot.borrow().is_none() {
                    *slot.borrow_mut() = Some(f);
                }
            });
        }
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn create_threaded_host_window() -> Result<HWND> {
    let instance: HINSTANCE = unsafe { GetModuleHandleW(None) }
        .map_err(|e| Error::from_win(ErrorKind::WindowCreation, e))?
        .into();
    let class = w!("FluentTray.ThreadedHost");
    let wc = WNDCLASSEXW {
        cbSize: size_of::<WNDCLASSEXW>() as u32,
        lpfnWndProc: Some(threaded_host_proc),
        hInstance: instance,
        lpszClassName: class,
        ..Default::default()
    };
    unsafe { RegisterClassExW(&wc) };
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("FluentTrayHost"),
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
    }
    .map_err(|e| Error::from_win(ErrorKind::WindowCreation, e))
}
