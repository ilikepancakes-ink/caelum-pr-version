#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CanvasTextMetrics {
    pub(crate) advance: f32,
    pub(crate) left: f32,
    pub(crate) right: f32,
    pub(crate) ascent: f32,
    pub(crate) descent: f32,
}

/// How far color pictures reach above and below the baseline, in ems, with
/// room to spare. Noto's reach 0.92 up and 0.27 down.
const COLOR_ASCENT: f32 = 1.1;
const COLOR_DESCENT: f32 = 0.4;

/// Widens the ink extents of a color glyph to where such pictures are drawn.
/// Firefox on Android places those of fonts with an `sbix` table, such as
/// Noto's 3D emoji, half an em too high, which would cut off the lower half.
pub(crate) fn with_color_ink(metrics: CanvasTextMetrics, font_size: f32) -> CanvasTextMetrics {
    CanvasTextMetrics {
        advance: metrics.advance,
        left: metrics.left.min(0.),
        right: metrics.right.max(metrics.advance),
        ascent: metrics.ascent.max(font_size * COLOR_ASCENT),
        descent: metrics.descent.max(font_size * COLOR_DESCENT),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_ink_covers_what_is_drawn_when_the_browser_misplaces_it() {
        // Firefox 162 on Android, a 37 px emoji of Noto's 3D font, which it
        // draws from 33 px above the baseline to 10 px below.
        let reported = CanvasTextMetrics {
            advance: 46.0,
            left: 0.0,
            right: 43.3,
            ascent: 52.3,
            descent: -9.0,
        };
        let ink = with_color_ink(reported, 37.);
        assert!(ink.ascent >= 33. && ink.descent >= 10.);
        assert!(ink.left <= 0. && ink.right >= 43.3);
        assert_eq!(ink.advance, reported.advance);
    }

    #[test]
    fn color_ink_keeps_larger_extents() {
        let reported = CanvasTextMetrics {
            advance: 10.,
            left: -3.,
            right: 14.,
            ascent: 20.,
            descent: 9.,
        };
        assert_eq!(with_color_ink(reported, 10.), reported);
    }
}
