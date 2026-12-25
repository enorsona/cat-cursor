//! AppKit uses global points with the origin at the lower left of the
//! primary display. Input and drawing use top-left coordinates. Only the
//! Metal surface dimensions are expressed in physical pixels.
use objc2_app_kit::NSScreen;
use objc2_foundation::{MainThreadMarker, NSRect};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Display {
    pub frame: NSRect,
    top: f32,
    pub scale: f32,
}

impl Display {
    fn new(frame: NSRect, primary_height: f64, scale: f32) -> Self {
        Self {
            frame,
            top: (primary_height - frame.max().y) as f32,
            scale,
        }
    }

    /// Half-open bounds give each point along a shared edge a single owner.
    fn local(self, x: f32, y: f32) -> Option<(f32, f32)> {
        let x = x - self.frame.origin.x as f32;
        let y = y - self.top;
        ((0.0..self.frame.size.width as f32).contains(&x)
            && (0.0..self.frame.size.height as f32).contains(&y))
        .then_some((x, y))
    }

    pub fn pixel_size(self) -> (u32, u32) {
        let size = self.frame.size;
        (
            (size.width * f64::from(self.scale)).round() as u32,
            (size.height * f64::from(self.scale)).round() as u32,
        )
    }

    fn safe_area(self, visible: NSRect) -> (f32, f32, f32, f32) {
        (
            (visible.origin.x - self.frame.origin.x) as f32,
            (self.frame.max().y - visible.max().y) as f32,
            visible.size.width as f32,
            visible.size.height as f32,
        )
    }
}

pub(super) struct Hit {
    pub display: Display,
    pub local: (f32, f32),
    pub safe_area: (f32, f32, f32, f32),
}

/// Read the live arrangement so docking, changing resolutions and moving
/// the menu bar do not require re-launching the app.
pub(super) fn at(x: f32, y: f32) -> Option<Hit> {
    let screens = NSScreen::screens(MainThreadMarker::new()?);
    let height = screens.firstObject()?.frame().size.height;
    screens.iter().find_map(|screen| {
        let display = Display::new(screen.frame(), height, screen.backingScaleFactor() as f32);
        Some(Hit {
            display,
            local: display.local(x, y)?,
            safe_area: display.safe_area(screen.visibleFrame()),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_foundation::{NSPoint, NSRect, NSSize};

    fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
        NSRect::new(NSPoint::new(x, y), NSSize::new(w, h))
    }

    #[test]
    fn left_monitor_has_negative_global_but_positive_local_coordinates() {
        let left = Display::new(rect(-1920., 0., 1920., 1080.), 1080., 2.);
        let right = Display::new(rect(0., 0., 1920., 1080.), 1080., 2.);
        assert_eq!(left.local(-1020., 440.), Some((900., 440.)));
        assert_eq!(right.local(-1020., 440.), None);
        assert_eq!(left.local(-0.25, 0.), Some((1919.75, 0.)));
        assert_eq!(left.local(0., 0.), None);
        assert_eq!(right.local(0., 0.), Some((0., 0.)));
    }

    #[test]
    fn screens_above_and_below_use_points_regardless_of_backing_scale() {
        let upper = Display::new(rect(-300., 1080., 1440., 900.), 1080., 1.);
        let lower = Display::new(rect(300., -1200., 1920., 1200.), 1080., 2.);
        assert_eq!(upper.local(200., -750.), Some((500., 150.)));
        assert_eq!(upper.local(0., 0.), None);
        assert_eq!(lower.local(400., 1080.), Some((100., 0.)));
        assert_eq!(lower.local(400., 2279.5), Some((100., 1199.5)));
        assert_eq!(lower.local(400., 2280.), None);
        assert_eq!(upper.pixel_size(), (1440, 900));
        assert_eq!(lower.pixel_size(), (3840, 2400));
    }

    #[test]
    fn menu_and_dock_reservations_are_local_to_the_current_display() {
        let left = Display::new(rect(-1600., -100., 1600., 1200.), 1080., 2.);
        assert_eq!(
            left.safe_area(rect(-1536., -50., 1536., 1126.)),
            (64., 24., 1536., 1126.)
        );
        assert_eq!(left.safe_area(left.frame), (0., 0., 1600., 1200.));
    }
}
