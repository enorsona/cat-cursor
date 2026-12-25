use wgpu::SurfaceError;
use winit::window::WindowAttributes;

pub(super) fn attributes(attrs: WindowAttributes) -> WindowAttributes {
    #[cfg(target_os = "windows")]
    let attrs = {
        use winit::platform::windows::WindowAttributesExtWindows;
        attrs.with_skip_taskbar(true)
    };
    attrs.with_visible(false).with_active(false)
}

pub(super) fn present_then_show(
    mut present: impl FnMut(bool) -> Result<(), SurfaceError>,
    show: impl FnOnce(),
    restore_styles: impl FnOnce(),
) -> Result<(), SurfaceError> {
    // A hidden HWND may receive no redraw events. Retry one transient failure
    // here, and never expose the desktop-sized window without a valid frame.
    match present(false) {
        Ok(()) => {}
        Err(SurfaceError::Lost | SurfaceError::Outdated) => present(true)?,
        Err(SurfaceError::Timeout) => present(false)?,
        Err(err) => return Err(err),
    }
    show();
    // winit replaces GWL_EXSTYLE while applying its visibility flags.
    restore_styles();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn overlay_starts_hidden_and_inactive() {
        let attrs = attributes(WindowAttributes::default());
        assert!(!attrs.visible);
        assert!(!attrs.active);
    }

    #[test]
    fn first_frame_including_any_retry_precedes_show_and_restyle() {
        for (error, reconfigure) in [
            (None, false),
            (Some(SurfaceError::Timeout), false),
            (Some(SurfaceError::Lost), true),
            (Some(SurfaceError::Outdated), true),
        ] {
            let mut first = error.clone();
            let events = RefCell::new(Vec::new());
            present_then_show(
                |reset| {
                    events
                        .borrow_mut()
                        .push(if reset { "reset" } else { "present" });
                    first.take().map_or(Ok(()), Err)
                },
                || events.borrow_mut().push("show"),
                || events.borrow_mut().push("styles"),
            )
            .unwrap();
            if error.is_some() {
                let retry = if reconfigure { "reset" } else { "present" };
                assert_eq!(events.into_inner(), ["present", retry, "show", "styles"]);
            } else {
                assert_eq!(events.into_inner(), ["present", "show", "styles"]);
            }
        }
    }

    #[test]
    fn failed_first_frame_never_shows_a_blank_window() {
        for (error, attempts) in [(SurfaceError::OutOfMemory, 1), (SurfaceError::Timeout, 2)] {
            let mut count = 0;
            let result = present_then_show(
                |_| {
                    count += 1;
                    Err(error.clone())
                },
                || panic!("window shown without a frame"),
                || panic!("styled a failed window"),
            );
            assert_eq!(result, Err(error));
            assert_eq!(count, attempts);
        }
    }
}
