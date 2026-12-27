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
        anchor: MenuAnchor,
        items: Vec<MenuItem<Id>>,
        reply: Option<Reply<Id>>,
    },
    Style(MenuStyle),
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
    host: HWND,
}

impl<Id> Drop for ThreadExitGuard<Id> {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        THREADED_CMD_HANDLER.with(|slot| *slot.borrow_mut() = None);
        // Dropping queued senders wakes callers with a closed channel.
        if let Ok(mut q) = self.queue.lock() {
            let queued = std::mem::take(&mut *q);
            drop(q);
            drop(queued);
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
    /// including queued display errors to `on_event`.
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

                let on_event = Rc::new(on_event);
                let callback = on_event.clone();
                let res: Result<(HWND, ContextMenu<Id>)> = (|| {
                    ensure_com_sta()?;
                    let host = create_threaded_host_window()?;
                    let menu = ContextMenu::<Id>::builder()
                        .owner_hwnd(host.0 as isize)
                        .on_event(move |ev| callback(ev))
                        .build()?;
                    Ok((host, menu))
                })();

                let (host, mut menu) = match res {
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
                    host,
                };

                let handler_queue = Arc::clone(&queue_bg);
                THREADED_CMD_HANDLER.with(|slot| {
                    *slot.borrow_mut() = Some(Box::new(move || {
                        let cmds: Vec<ThreadedCmd<Id>> = handler_queue
                            .lock()
                            .map(|mut q| std::mem::take(&mut *q))
                            .unwrap_or_default();
                        for cmd in cmds {
                            match cmd {
                                ThreadedCmd::Show {
                                    anchor,
                                    items,
                                    reply,
                                } => {
                                    let notify = reply.is_none();
                                    if let Err(error) = menu.present(&items, anchor, reply)
                                        && notify
                                    {
                                        on_event(MenuEvent::Error(error));
                                    }
                                }
                                ThreadedCmd::Style(style) => menu.set_style(style),
                                ThreadedCmd::Hide => menu.hide(),
                                ThreadedCmd::Shutdown => {
                                    menu.hide();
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

    /// Queue a presentation. Later display failures go to the event callback.
    pub fn show(&self, items: &[MenuItem<Id>], anchor: impl Into<MenuAnchor>) -> Result<()> {
        self.submit(items, anchor.into(), None)
    }

    fn submit(
        &self,
        items: &[MenuItem<Id>],
        anchor: MenuAnchor,
        reply: Option<Reply<Id>>,
    ) -> Result<()> {
        validate_items(items)?;
        self.enqueue(ThreadedCmd::Show {
            anchor,
            items: items.to_vec(),
            reply,
        })
    }

    /// Wait for selection or dismissal. Calling from this menu's UI thread returns an error.
    pub fn show_blocking(
        &self,
        items: &[MenuItem<Id>],
        anchor: impl Into<MenuAnchor>,
    ) -> Result<Option<Id>> {
        if self.on_ui_thread() {
            return Err(Error::custom(
                ErrorKind::InvalidInput,
                "Cannot block the menu's own UI thread",
            ));
        }
        let (tx, mut rx) = channel::channel();
        self.submit(items, anchor.into(), Some(tx))?;
        rx.recv_blocking().ok_or_else(unavailable)?
    }

    /// Await the selection without blocking the executor. A replacement resolves to `Ok(None)`.
    /// Dropping the future stops waiting but does not dismiss the menu.
    pub async fn show_async(
        &self,
        items: &[MenuItem<Id>],
        anchor: impl Into<MenuAnchor>,
    ) -> Result<Option<Id>> {
        let (tx, mut rx) = channel::channel();
        self.submit(items, anchor.into(), Some(tx))?;
        rx.recv().await.ok_or_else(unavailable)?
    }

    /// Queue an appearance change for subsequent presentations.
    pub fn set_style(&self, style: MenuStyle) -> Result<()> {
        self.enqueue(ThreadedCmd::Style(style))
    }

    /// Queue dismissal of the menu and its submenus.
    pub fn hide(&self) -> Result<()> {
        self.enqueue(ThreadedCmd::Hide)
    }

    fn on_ui_thread(&self) -> bool {
        self.thread
            .as_ref()
            .is_some_and(|t| t.thread().id() == std::thread::current().id())
    }

    fn enqueue(&self, cmd: ThreadedCmd<Id>) -> Result<()> {
        let mut q = self.queue.lock().map_err(|_| unavailable())?;
        if !self.alive.load(Ordering::Acquire) {
            return Err(unavailable());
        }
        // Hold the lock through posting so only this command can fail.
        unsafe {
            PostMessageW(
                Some(HWND(self.host_hwnd as *mut _)),
                WM_THREADED_CMD,
                WPARAM(0),
                LPARAM(0),
            )
        }
        .map_err(|e| Error::from_win(ErrorKind::MenuUnavailable, e))?;
        q.push(cmd);
        Ok(())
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
