//! Colours and type: the AutoNode / AkulavBox tokens (light and dark, following the system) with the shared
//! accent `#2d6fe8` and the blue → indigo brand gradient for primary actions. Lumen's own touch is a warm
//! "glow" colour for the thinking / reasoning parts of a reply.

use gpui::{rgb, rgba, Rgba, WindowAppearance};

#[derive(Clone, Copy)]
pub struct Theme {
    pub dark: bool,
    pub bg: Rgba,
    pub sidebar: Rgba,
    pub surface: Rgba,
    pub surface2: Rgba,
    pub surface3: Rgba,
    pub line: Rgba,
    pub line2: Rgba,
    pub text: Rgba,
    pub text2: Rgba,
    pub text3: Rgba,
    pub accent: Rgba,
    pub accent_soft: Rgba,
    pub brand_a: Rgba,
    pub brand_b: Rgba,
    pub glow: Rgba,
    pub good: Rgba,
    pub warn: Rgba,
    pub bad: Rgba,
    pub user_bubble: Rgba,
    pub code_bg: Rgba,
}

impl Theme {
    pub fn for_appearance(a: WindowAppearance) -> Theme {
        if matches!(a, WindowAppearance::Dark | WindowAppearance::VibrantDark) {
            Theme {
                dark: true,
                bg: rgb(0x0a0c11),
                sidebar: rgb(0x0e1117),
                surface: rgb(0x13161d),
                surface2: rgb(0x1b1f28),
                surface3: rgb(0x262b36),
                line: rgba(0xffffff14),
                line2: rgba(0xffffff26),
                text: rgb(0xf2f4f8),
                text2: rgb(0xc3c8d3),
                text3: rgb(0x868d9c),
                accent: rgb(0x5b9dff),
                accent_soft: rgba(0x5b9dff26),
                brand_a: rgb(0x3a8dff),
                brand_b: rgb(0x5e5ce6),
                glow: rgb(0xf5b94a),
                good: rgb(0x30d158),
                warn: rgb(0xffb340),
                bad: rgb(0xff6961),
                user_bubble: rgb(0x1c2740),
                code_bg: rgb(0x0f1218),
            }
        } else {
            Theme {
                dark: false,
                bg: rgb(0xf4f6fa),
                sidebar: rgb(0xeceff5),
                surface: rgb(0xffffff),
                surface2: rgb(0xf0f2f7),
                surface3: rgb(0xe5e8ef),
                line: rgba(0x141e3c14),
                line2: rgba(0x141e3c26),
                text: rgb(0x141821),
                text2: rgb(0x4b5261),
                text3: rgb(0x6b7282),
                accent: rgb(0x2d6fe8),
                accent_soft: rgba(0x2d6fe81f),
                brand_a: rgb(0x3a8dff),
                brand_b: rgb(0x5e5ce6),
                glow: rgb(0xb06d00),
                good: rgb(0x1f9d3e),
                warn: rgb(0xb25e00),
                bad: rgb(0xd70015),
                user_bubble: rgb(0xe3ecfd),
                code_bg: rgb(0xf3f5f9),
            }
        }
    }
}

/// Bundled Inter on Linux/macOS; on Windows the system's Segoe UI Variable.
pub const FONT: &str = if cfg!(windows) { "Segoe UI Variable Text" } else { "Inter" };
pub const MONO: &str = if cfg!(windows) {
    "Cascadia Mono"
} else if cfg!(target_os = "macos") {
    "Menlo"
} else {
    "DejaVu Sans Mono"
};

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(c: Rgba) -> f32 {
        let f = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b)
    }

    fn contrast(a: Rgba, b: Rgba) -> f32 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// Body text stays readable (WCAG AA 4.5:1) on every surface, the muted text and accents ≥ 3:1.
    #[test]
    fn palette_contrast() {
        for a in [WindowAppearance::Light, WindowAppearance::Dark] {
            let t = Theme::for_appearance(a);
            for bg in [t.bg, t.surface, t.surface2, t.sidebar, t.user_bubble, t.code_bg] {
                assert!(contrast(t.text, bg) >= 4.5, "text");
                assert!(contrast(t.text2, bg) >= 4.5, "text2");
                assert!(contrast(t.text3, bg) >= 3.0, "text3");
            }
            for c in [t.accent, t.good, t.warn, t.bad, t.glow] {
                assert!(contrast(c, t.surface) >= 3.0, "status colour");
            }
        }
    }
}
