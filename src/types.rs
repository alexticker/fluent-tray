/// Screen-space anchor coordinate in physical pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

impl Point {
    pub const fn new(x: i32, y: i32) -> Self {
        Self { x, y }
    }
}

impl From<(i32, i32)> for Point {
    fn from((x, y): (i32, i32)) -> Self {
        Self { x, y }
    }
}

impl From<[i32; 2]> for Point {
    fn from([x, y]: [i32; 2]) -> Self {
        Self { x, y }
    }
}

/// An RGBA8 bitmap shared by tray icons and menu items.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaIcon {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: std::sync::Arc<[u8]>,
    pub(crate) hash: u64,
}

impl RgbaIcon {
    /// Creates an RGBA8 icon from unpremultiplied `(R, G, B, A)` bytes.
    ///
    /// Returns `None` if `width == 0`, `height == 0`, or `pixels.len() != width * height * 4`.
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Option<Self> {
        if width == 0 || height == 0 {
            return None;
        }
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if pixels.len() != expected {
            return None;
        }
        let hash = fnv1a_64(width, height, &pixels);
        Some(Self {
            width,
            height,
            pixels: pixels.into(),
            hash,
        })
    }
}

fn fnv1a_64(width: u32, height: u32, bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in width
        .to_le_bytes()
        .into_iter()
        .chain(height.to_le_bytes())
        .chain(bytes.iter().copied())
    {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// Screen rectangle in physical pixels, including negative coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// Event from a standalone or tray-owned menu.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MenuEvent<Id = String> {
    /// User activated an action, toggle, radio, or split primary item (menu has already closed).
    Selected(Id),
    /// Keyboard or pointer focus moved to an item (`None` when focus leaves all items or a
    /// submenu header without an ID is hovered).
    Hovered(Option<Id>),
    /// Menu closed without activating an item (click outside, `Esc`, focus loss, or `hide()`).
    Dismissed,
    /// A queued presentation or submenu failed.
    Error(crate::Error),
}
