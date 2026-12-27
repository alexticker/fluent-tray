use super::{Rect, TrayAnchor, TrayIcon, failure, icon::Icon};
use crate::{Point, Result};
use windows::Win32::{
    Foundation::{HWND, POINT, RECT, WPARAM},
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint},
    UI::{
        HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
        Shell::*,
        WindowsAndMessaging::*,
    },
};
const UID: u32 = 1;
pub(super) const CALLBACK: u32 = WM_APP + 10;

pub(super) struct Shell {
    hwnd: HWND,
    source: TrayIcon,
    handle: Icon,
    tip: [u16; 128],
    pub visible: bool,
}

fn tooltip(s: &str) -> [u16; 128] {
    let mut tip = [0; 128];
    let mut pos = 0;
    for c in s.chars() {
        if c == '\0' || pos + c.len_utf16() >= tip.len() {
            break;
        }
        c.encode_utf16(&mut tip[pos..]);
        pos += c.len_utf16();
    }
    tip
}

impl Shell {
    pub fn new(hwnd: HWND, source: TrayIcon, text: &str, visible: bool) -> Result<Self> {
        let handle = source.load(hwnd)?;
        let mut shell = Self {
            hwnd,
            source,
            handle,
            tip: tooltip(text),
            visible: false,
        };
        shell.set_visible(visible)?;
        Ok(shell)
    }

    fn data(&self) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: UID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
            uCallbackMessage: CALLBACK,
            hIcon: self.handle.handle,
            szTip: self.tip,
            ..Default::default()
        }
    }

    fn apply(&self, add: bool) -> Result<()> {
        let mut data = self.data();
        unsafe {
            if !add && Shell_NotifyIconW(NIM_MODIFY, &data).as_bool() {
                return Ok(());
            }
            if !Shell_NotifyIconW(NIM_ADD, &data).as_bool()
                && !Shell_NotifyIconW(NIM_MODIFY, &data).as_bool()
            {
                return Err(failure("Explorer rejected the notification icon"));
            }
            data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
            if !Shell_NotifyIconW(NIM_SETVERSION, &data).as_bool() {
                let _ = Shell_NotifyIconW(NIM_DELETE, &data);
                return Err(failure("Explorer rejected notification icon version 4"));
            }
        }
        Ok(())
    }

    pub fn set_visible(&mut self, visible: bool) -> Result<()> {
        if self.visible == visible {
            return Ok(());
        }
        if visible {
            self.apply(true)?;
        } else if !unsafe { Shell_NotifyIconW(NIM_DELETE, &self.data()) }.as_bool() {
            return Err(failure("Explorer could not remove the icon"));
        }
        self.visible = visible;
        Ok(())
    }

    pub fn set_icon(&mut self, source: TrayIcon) -> Result<()> {
        let replacement = source.load(self.hwnd)?;
        let old = std::mem::replace(&mut self.handle, replacement);
        if self.visible
            && let Err(e) = self.apply(false)
        {
            self.handle = old;
            return Err(e);
        }
        self.source = source;
        Ok(())
    }

    pub fn set_tooltip(&mut self, text: String) -> Result<()> {
        let old = std::mem::replace(&mut self.tip, tooltip(&text));
        if self.visible
            && let Err(e) = self.apply(false)
        {
            self.tip = old;
            return Err(e);
        }
        Ok(())
    }

    pub fn refresh(&mut self, restart: bool) -> Result<()> {
        if matches!(
            self.source,
            TrayIcon::Resource(_) | TrayIcon::AdaptiveResource { .. }
        ) {
            self.handle = self.source.load(self.hwnd)?;
        }
        if self.visible {
            self.apply(restart)?;
        }
        Ok(())
    }

    pub fn rect(&self) -> Option<Rect> {
        if !self.visible {
            return None;
        }
        let id = NOTIFYICONIDENTIFIER {
            cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
            hWnd: self.hwnd,
            uID: UID,
            ..Default::default()
        };
        unsafe { Shell_NotifyIconGetRect(&id) }.ok().map(rect)
    }

    pub fn anchor(&self, wp: WPARAM) -> TrayAnchor {
        let icon_rect = self.rect();
        let mut p = position(wp);
        if matches!((p.x, p.y), (-1, -1) | (0, 0)) {
            if let Some(rc) = icon_rect {
                p.x = rc.left.midpoint(rc.right);
                p.y = rc.top.midpoint(rc.bottom);
            } else {
                unsafe {
                    let _ = GetCursorPos(&mut p);
                }
            }
        }
        let mon = unsafe { MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST) };
        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let ok = unsafe { GetMonitorInfoW(mon, &mut mi) }.as_bool();
        let work_area = ok.then(|| rect(mi.rcWork));
        let mut dpi = 96;
        let mut y = 96;
        if unsafe { GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi, &mut y) }.is_err() {
            dpi = 96;
        }
        let window = unsafe { WindowFromPoint(p) };
        let from_overflow = is_overflow_window(window)
            || (!is_taskbar_window(window)
                && (is_overflow_window(unsafe { GetForegroundWindow() })
                    || icon_rect.zip(work_area).is_some_and(|(r, w)| {
                        r.bottom < w.bottom - 4
                            && r.top > w.top + 4
                            && r.left > w.left + 4
                            && r.right < w.right - 4
                    })));
        TrayAnchor {
            position: Point::new(p.x, p.y),
            icon_rect,
            monitor: ok.then(|| rect(mi.rcMonitor)),
            work_area,
            dpi,
            from_overflow,
        }
    }
}
impl Drop for Shell {
    fn drop(&mut self) {
        let _ = self.set_visible(false);
    }
}

fn rect(r: RECT) -> Rect {
    Rect {
        left: r.left,
        top: r.top,
        right: r.right,
        bottom: r.bottom,
    }
}
fn position(wp: WPARAM) -> POINT {
    POINT {
        x: wp.0 as i16 as i32,
        y: (wp.0 >> 16) as i16 as i32,
    }
}

fn root_class_name(hwnd: HWND) -> Option<String> {
    if hwnd.0.is_null() {
        return None;
    }
    let root = unsafe {
        let r = GetAncestor(hwnd, GA_ROOT);
        if r.0.is_null() { hwnd } else { r }
    };
    let mut buf = [0u16; 128];
    let n = unsafe { GetClassNameW(root, &mut buf) };
    if n <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..n as usize]))
}

fn is_overflow_window(hwnd: HWND) -> bool {
    matches!(
        root_class_name(hwnd).as_deref(),
        Some("TopLevelWindowForOverflowXamlIsland" | "NotifyIconOverflowWindow")
    )
}

fn is_taskbar_window(hwnd: HWND) -> bool {
    matches!(
        root_class_name(hwnd).as_deref(),
        Some("Shell_TrayWnd" | "Shell_SecondaryTrayWnd")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tip_preserves_character_boundaries() {
        assert_eq!(tooltip(&("a".repeat(126) + "🦀"))[126], 0);
        assert_eq!(tooltip(&"a".repeat(200))[127], 0);
        assert_eq!(tooltip("A\0B")[2], 0);
    }
    #[test]
    fn anchors_support_negative_monitor_coordinates() {
        let p = position(WPARAM(0xfffe_ffff));
        assert_eq!((p.x, p.y), (-1, -2));
    }
}
