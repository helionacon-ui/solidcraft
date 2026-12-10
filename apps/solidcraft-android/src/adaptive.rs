//! Fitting the desktop launcher to a phone or a tablet, held either way.
//!
//! The launcher's pages were drawn for a window at least 720 × 500 points. Android measures
//! screens in density-independent pixels (dp), and egui's point is one dp at zoom 1. So:
//!
//! | Device (portrait)            | Screen dp   | Form factor | Zoom | Width the UI lays out in |
//! |------------------------------|-------------|-------------|------|--------------------------|
//! | Galaxy A54 (6.4", 1080×2340) | ≈ 412 × 892 | Phone       | 0.85 | ≈ 485 points             |
//! | Galaxy Tab S9 FE (10.9")     | ≈ 800 ×1280 | Tablet      | 1.0  | ≈ 800 points             |
//!
//! A tablet is laid out as the desktop is, panels side by side. A phone zooms out a little (text
//! stays at least 11 dp), and the launcher's own narrow-window paths take over: tables scroll
//! sideways, dialogs stack their fields. Touch targets are never smaller than Android's 48 dp
//! guideline on a phone, 44 on a tablet where a pen or a finger is used.
//!
//! The functions here are pure, so they are tested on the desktop.

/// Android's own split between phone and tablet layouts: the shorter side, in dp.
pub const TABLET_MIN_SHORT_SIDE_DP: f32 = 600.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormFactor {
    Phone,
    Tablet,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub form: FormFactor,
    /// egui zoom on top of the screen's own density.
    pub zoom: f32,
    /// Smallest height of anything that can be tapped, in points.
    pub touch_target: f32,
    /// Whether the launcher's Compact density is ever allowed (never on a phone: rows too small to tap).
    pub allow_compact: bool,
}

/// The form factor for a screen `width_dp` × `height_dp` (either orientation).
pub fn form_factor(width_dp: f32, height_dp: f32) -> FormFactor {
    if width_dp.min(height_dp) >= TABLET_MIN_SHORT_SIDE_DP { FormFactor::Tablet } else { FormFactor::Phone }
}

/// How the launcher is laid out on a screen of `width_dp` × `height_dp`.
pub fn layout(width_dp: f32, height_dp: f32) -> Layout {
    match form_factor(width_dp, height_dp) {
        FormFactor::Tablet => Layout { form: FormFactor::Tablet, zoom: 1.0, touch_target: 44.0, allow_compact: true },
        FormFactor::Phone => {
            // Portrait phones get a little more room; a phone on its side is wide enough already.
            let zoom = if width_dp < height_dp { 0.85 } else { 1.0 };
            // A point is `zoom` dp, so 48 dp is 48 / zoom points.
            Layout { form: FormFactor::Phone, zoom, touch_target: 48.0 / zoom, allow_compact: false }
        }
    }
}

/// The part of the screen that system bars and the camera cut-out leave free, as insets in
/// points from each edge: `(left, top, right, bottom)`. `content` is Android's content rect in
/// pixels, `screen` the window size in pixels, `pixels_per_point` egui's.
pub fn insets(content: [i32; 4], screen: [f32; 2], pixels_per_point: f32) -> [f32; 4] {
    let ppp = pixels_per_point.max(0.1);
    let [left, top, right, bottom] = content.map(|v| v.max(0) as f32);
    // A content rect of all zeros means Android hasn't said yet: no insets.
    if right <= left || bottom <= top {
        return [0.0; 4];
    }
    [left / ppp, top / ppp, (screen[0] - right).max(0.0) / ppp, (screen[1] - bottom).max(0.0) / ppp]
}

/// Makes egui's style touch-friendly: bigger tap targets, scrolling by dragging anywhere, no
/// hover-only affordances, thicker scroll bars that stay visible.
pub fn touch_style(style: &mut egui::Style, layout: &Layout) {
    let spacing = &mut style.spacing;
    spacing.interact_size.y = spacing.interact_size.y.max(layout.touch_target);
    spacing.icon_width = spacing.icon_width.max(layout.touch_target * 0.45);
    spacing.icon_width_inner = spacing.icon_width_inner.max(layout.touch_target * 0.3);
    spacing.combo_height = spacing.combo_height.max(layout.touch_target * 6.0);
    spacing.scroll.bar_width = spacing.scroll.bar_width.max(8.0);
    spacing.scroll.floating = false;
    style.interaction.tooltip_delay = 0.6;
    style.interaction.selectable_labels = false;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_a54_is_a_phone_and_the_tab_s9_fe_a_tablet_either_way_up() {
        for (w, h) in [(412.0, 892.0), (892.0, 412.0)] {
            assert_eq!(form_factor(w, h), FormFactor::Phone);
        }
        for (w, h) in [(800.0, 1280.0), (1280.0, 800.0)] {
            assert_eq!(form_factor(w, h), FormFactor::Tablet);
        }
    }

    #[test]
    fn text_on_a_portrait_phone_stays_readable_and_targets_tappable() {
        let a54 = layout(412.0, 892.0);
        assert!(a54.zoom >= 0.85, "13-point text stays at least 11 dp");
        assert!((a54.touch_target * a54.zoom - 48.0).abs() < 0.01, "48 dp on the glass");
        assert!(!a54.allow_compact);
        // ≈ 485 points to lay out in: more than the 412 dp the phone has, less than desktop's 720.
        let width = 412.0 / a54.zoom;
        assert!((470.0..520.0).contains(&width), "{width}");
    }

    #[test]
    fn the_tablet_lays_out_like_the_desktop() {
        let tab = layout(800.0, 1280.0);
        assert_eq!(tab.zoom, 1.0);
        assert!(tab.allow_compact);
    }

    #[test]
    fn insets_follow_the_system_bars() {
        // A54 portrait: 1080 × 2340 px at 2.625 px per point, status bar 63 px, gesture bar 42 px.
        let i = insets([0, 63, 1080, 2340 - 42], [1080.0, 2340.0], 2.625);
        assert_eq!(i[0], 0.0);
        assert!((i[1] - 24.0).abs() < 0.01);
        assert!((i[3] - 16.0).abs() < 0.01);
        assert_eq!(insets([0, 0, 0, 0], [1080.0, 2340.0], 2.625), [0.0; 4]);
    }

    #[test]
    fn touch_style_only_grows_targets() {
        let mut style = egui::Style::default();
        let before = style.spacing.interact_size.y;
        touch_style(&mut style, &layout(412.0, 892.0));
        assert!(style.spacing.interact_size.y >= before);
        assert!(style.spacing.interact_size.y >= 48.0);
    }
}
