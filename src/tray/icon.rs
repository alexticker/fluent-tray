use super::{failure, win_error};
use crate::{Result, RgbaIcon};
use windows::Win32::{
    Foundation::{HINSTANCE, HWND},
    Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CreateBitmap, CreateDIBSection, DIB_RGB_COLORS,
        DeleteObject,
    },
    System::{
        LibraryLoader::GetModuleHandleW,
        Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW},
    },
    UI::{
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        WindowsAndMessaging::*,
    },
};
use windows_core::{PCWSTR, w};

/// Source of a notification area icon. Resource IDs refer to the application executable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum TrayIcon {
    /// Windows' shared application icon, useful for a first run.
    #[default]
    Application,
    /// A group icon resource in the executable.
    Resource(u16),
    /// Choose a resource using the Windows taskbar color scheme.
    AdaptiveResource { light: u16, dark: u16 },
    /// An unpremultiplied RGBA image, copied into an owned Win32 icon.
    Rgba(RgbaIcon),
}

impl TrayIcon {
    /// Create an icon from row-major RGBA8 pixels, starting at the top left.
    pub fn from_rgba(pixels: Vec<u8>, width: u32, height: u32) -> Result<Self> {
        RgbaIcon::new(width, height, pixels)
            .map(Self::Rgba)
            .ok_or_else(|| failure("Invalid RGBA image dimensions or byte count"))
    }

    pub(super) fn load(&self, hwnd: HWND) -> Result<Icon> {
        let id = match self {
            Self::Application => {
                return unsafe { LoadIconW(None, IDI_APPLICATION) }
                    .map(|handle| Icon {
                        handle,
                        owned: false,
                    })
                    .map_err(win_error);
            }
            Self::Rgba(image) => return bitmap_icon(image),
            Self::Resource(id) => *id,
            Self::AdaptiveResource { light, dark } => {
                if taskbar_light() {
                    *light
                } else {
                    *dark
                }
            }
        };
        if id == 0 {
            return Err(failure("Icon resource ID must be nonzero"));
        }
        unsafe {
            let instance: HINSTANCE = GetModuleHandleW(None).map_err(win_error)?.into();
            let side = GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForWindow(hwnd).max(96)).max(16);
            let res = PCWSTR(usize::from(id) as *const u16);
            let h = LoadImageW(Some(instance), res, IMAGE_ICON, side, side, LR_DEFAULTCOLOR)
                .map_err(win_error)?;
            Ok(Icon {
                handle: HICON(h.0),
                owned: true,
            })
        }
    }
}

fn taskbar_light() -> bool {
    let (mut data, mut size) = (0u32, size_of::<u32>() as u32);
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            None,
            Some((&raw mut data).cast()),
            Some(&mut size),
        )
    }
    .is_ok()
        && data != 0
}

pub(super) struct Icon {
    pub handle: HICON,
    owned: bool,
}

impl Drop for Icon {
    fn drop(&mut self) {
        if self.owned {
            unsafe {
                let _ = DestroyIcon(self.handle);
            }
        }
    }
}

fn premultiply([r, g, b, a]: [u8; 4]) -> [u8; 4] {
    let scale = |v: u8| ((v as u16 * a as u16 + 127) / 255) as u8;
    [scale(b), scale(g), scale(r), a]
}

fn bitmap_icon(image: &RgbaIcon) -> Result<Icon> {
    if image.width > 4096 || image.height > 4096 {
        return Err(failure("Tray icon exceeds 4096 pixels per side"));
    }
    let (width, height) = (image.width as i32, image.height as i32);
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    // A top-down 32-bit DIB has exactly width * 4 bytes per row, with no padding.
    // RgbaIcon validates the length. CreateIconIndirect copies both bitmaps.
    unsafe {
        let mut bits = std::ptr::null_mut();
        let color =
            CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0).map_err(win_error)?;
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<[u8; 4]>(), image.pixels.len() / 4);
        for (out, px) in pixels.iter_mut().zip(image.pixels.as_chunks::<4>().0) {
            *out = premultiply(*px);
        }
        let mask = CreateBitmap(width, height, 1, 1, None);
        let result = if mask.is_invalid() {
            Err(failure("Could not create icon mask"))
        } else {
            let result = CreateIconIndirect(&ICONINFO {
                fIcon: true.into(),
                hbmMask: mask,
                hbmColor: color,
                ..Default::default()
            })
            .map_err(win_error);
            let _ = DeleteObject(mask.into());
            result
        };
        let _ = DeleteObject(color.into());
        result.map(|handle| Icon {
            handle,
            owned: true,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rgba_conversion_and_icon_lifetime() {
        assert_eq!(premultiply([255, 128, 0, 128]), [0, 64, 128, 128]);
        assert!(TrayIcon::from_rgba(vec![], 1, 1).is_err());
        let icon = TrayIcon::from_rgba([80, 120, 200, 255].repeat(256), 16, 16).unwrap();
        assert!(!icon.load(HWND::default()).unwrap().handle.is_invalid());
    }
}
