use crate::RgbaIcon;

/// Fill rule for custom [`SvgIcon`] geometries.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SvgFillRule {
    /// SVG `nonzero` (`D2D1_FILL_MODE_WINDING`, default).
    #[default]
    Winding,
    /// SVG `evenodd` (`D2D1_FILL_MODE_ALTERNATE`), needed for hollow / cutout icons.
    EvenOdd,
}

/// Custom SVG path icon rendered cleanly via Direct2D.
#[derive(Clone, Debug, PartialEq)]
pub struct SvgIcon {
    pub(crate) data: String,
    pub(crate) viewbox: Option<f32>,
    pub(crate) fill_rule: SvgFillRule,
    pub(crate) stroke_width: Option<f32>,
}

impl SvgIcon {
    /// Creates a filled SVG path icon auto-fitted into the `16×16` DIP icon slot.
    pub fn fill(data: impl Into<String>) -> Self {
        Self {
            data: data.into(),
            viewbox: None,
            fill_rule: SvgFillRule::Winding,
            stroke_width: None,
        }
    }

    /// Creates a stroked (outline) SVG path icon with rounded caps and joins.
    ///
    /// `stroke_width` is specified in the path's own coordinate space (e.g. `1.5` or `2.0` for a
    /// `24×24` Lucide / Heroicons icon).
    pub fn stroke(data: impl Into<String>, stroke_width: f32) -> Self {
        Self {
            data: data.into(),
            viewbox: None,
            fill_rule: SvgFillRule::Winding,
            stroke_width: Some(stroke_width.max(0.1)),
        }
    }

    /// Scales strictly from a square `viewbox × viewbox` coordinate space into `16×16` DIP.
    pub fn viewbox(mut self, viewbox: f32) -> Self {
        self.viewbox = Some(viewbox.max(1.0));
        self
    }

    /// Sets the fill rule (`Winding` or `EvenOdd`).
    pub fn fill_rule(mut self, rule: SvgFillRule) -> Self {
        self.fill_rule = rule;
        self
    }

    /// Convenience for `.fill_rule(SvgFillRule::EvenOdd)`.
    pub fn even_odd(self) -> Self {
        self.fill_rule(SvgFillRule::EvenOdd)
    }
}

/// Leading icon source passed to `.icon(...)`.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuIcon {
    /// Windows `Segoe Fluent Icons` font glyph (e.g. `'\u{E713}'` or `"\u{E713}"`).
    Glyph(String),
    /// Custom Direct2D-rendered SVG path icon (filled, even-odd, or stroked).
    Svg(SvgIcon),
    /// Full-color RGBA8 bitmap icon scaled smoothly into `16×16` DIP.
    Rgba(RgbaIcon),
}

impl From<&str> for MenuIcon {
    fn from(glyph: &str) -> Self {
        Self::Glyph(glyph.to_owned())
    }
}

impl From<String> for MenuIcon {
    fn from(glyph: String) -> Self {
        Self::Glyph(glyph)
    }
}

impl From<char> for MenuIcon {
    fn from(glyph: char) -> Self {
        Self::Glyph(glyph.to_string())
    }
}

impl From<SvgIcon> for MenuIcon {
    fn from(svg: SvgIcon) -> Self {
        Self::Svg(svg)
    }
}

impl From<RgbaIcon> for MenuIcon {
    fn from(rgba: RgbaIcon) -> Self {
        Self::Rgba(rgba)
    }
}
