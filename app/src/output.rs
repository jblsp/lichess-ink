//! The platform supplies the panel capability independently of screen geometry.
//! Unknown panels default to monochrome. Dev tools may emulate either panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Panel {
    #[default]
    Monochrome,
    Color,
}

impl Panel {
    pub const fn supports_color(self) -> bool {
        cfg!(feature = "color") && matches!(self, Self::Color)
    }

    #[cfg(feature = "color")]
    pub fn color_output(self) -> Option<ColorOutput> {
        self.supports_color().then_some(ColorOutput(()))
    }
}

/// Obtained from the active panel. Keep color assets and drawing here so
/// monochrome binaries can omit them and grayscale surfaces stay portable.
#[cfg(feature = "color")]
#[derive(Clone, Copy)]
pub struct ColorOutput(());

#[cfg(feature = "color")]
impl ColorOutput {
    // Chessground brown theme: rgba(155, 199, 0, 0.41).
    pub fn last_move(self, background: u8) -> [u8; 3] {
        [155u16, 199, 0].map(|v| ((v * 41 + u16::from(background) * 59 + 50) / 100) as u8)
    }

    // Chessground uses the same rgba(20, 85, 30, 0.5) for selection
    // and quiet move dots. Blend once per square, before the check glow.
    pub fn selection(self, background: u8) -> [u8; 3] {
        [20u16, 85, 30].map(|v| (v + u16::from(background)).div_ceil(2) as u8)
    }

    // Chessground brown theme, composited over the actual square shade.
    pub fn move_marker(self, background: u8, capture: bool) -> [u8; 3] {
        if !capture {
            return self.selection(background);
        }
        [20u16, 85, 0].map(|v| ((v * 3 + u16::from(background) * 7 + 5) / 10) as u8)
    }

    // Signed-in Lichess reachability fill. Its luminance matches the
    // grayscale 128 fallback used on monochrome panels.
    pub fn online(self) -> [u8; 3] {
        [52, 168, 83]
    }

    // Lichess `$c-good` green (#629924) for the enabled engine switch.
    pub fn analysis_switch(self) -> [u8; 3] {
        [98, 153, 36]
    }

    // Lichess primary blue (#3692e7) for the go-deeper glyph.
    pub fn analysis_glyph(self) -> [u8; 3] {
        [54, 146, 231]
    }
}

#[test]
fn color_requires_both_a_capable_panel_and_a_color_build() {
    assert!(!Panel::default().supports_color());
    assert!(!Panel::Monochrome.supports_color());
    assert_eq!(Panel::Color.supports_color(), cfg!(feature = "color"));
    #[cfg(feature = "color")]
    {
        assert!(Panel::Monochrome.color_output().is_none());
        assert!(Panel::Color.color_output().is_some());
    }
}
