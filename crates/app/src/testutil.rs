//! Test helpers: a temporary folder removed on drop, GPUI headless-window helpers and the
//! whole app in a headless window.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AnyWindowHandle, App, AppContext, Bounds, Context, Entity, Point, Render, TestAppContext,
    Window, WindowBounds, WindowOptions, px, size,
};

use crate::app::{Startup, VcApp};
use crate::config::Config;
use crate::paths::AppDirs;

/// `temp_dir()/vc-app-test-{pid}-{name}`, created empty and removed on drop.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("vc-app-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Opens a headless 760x600 window under GPUI Kit's `Root` with the view `build` makes.
/// The helpers below drive it through `gpui_kit::test::TestWindowExt`, which the pinned
/// gpui-kit has, and each completes a frame first, so they see the latest state.
pub fn open<V: Render + 'static>(
    cx: &mut TestAppContext,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> (AnyWindowHandle, Entity<V>) {
    cx.update(|cx| {
        let bounds = Bounds {
            origin: Point::default(),
            size: size(px(760.), px(600.)),
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| build(window, cx)))
            .expect("open a test window")
    })
}

/// The whole app in a headless window: settings, models and logs under a new temporary
/// folder, no automatic update check, no single-instance guard and not a first run. Headless
/// windows have no Win32 handle, so there is no tray icon and nothing is shown or hidden.
pub fn test_app(cx: &mut TestAppContext) -> (TempDir, AnyWindowHandle, Entity<VcApp>) {
    app_in_window(cx, false)
}

/// [`test_app`] on a fresh install, which opens Help.
pub fn first_run_app(cx: &mut TestAppContext) -> (TempDir, AnyWindowHandle, Entity<VcApp>) {
    app_in_window(cx, true)
}

fn app_in_window(
    cx: &mut TestAppContext,
    first_run: bool,
) -> (TempDir, AnyWindowHandle, Entity<VcApp>) {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    cx.update(gpui_kit::init);
    let tmp = TempDir::new(&format!("app-{}", NEXT.fetch_add(1, Ordering::Relaxed)));
    let mut config = Config::default();
    config.updates.auto_check = false;
    let startup = Startup {
        dirs: AppDirs::under(tmp.path(), tmp.path()),
        config,
        notes: Vec::new(),
        instance: None,
        first_run,
        launched: Instant::now(),
    };
    let (w, app) = open(cx, move |window, cx| VcApp::new(startup, window, cx));
    (tmp, w, app)
}

/// Clicks the centre of the element with `id`.
pub fn click(cx: &mut TestAppContext, w: AnyWindowHandle, id: &str) {
    in_window(cx, w, |window, cx| window.click(id.to_owned(), cx));
}

/// Moves the pointer over `id`, then lets the tooltip delay pass.
pub fn hover(cx: &mut TestAppContext, w: AnyWindowHandle, id: &str) {
    in_window(cx, w, |window, cx| window.hover(id.to_owned(), cx));
    cx.executor().advance_clock(TOOLTIP_WAIT);
    cx.run_until_parked();
    in_window(cx, w, |window, cx| window.render_frame(cx));
}

/// Presses `keys` ("f1", "ctrl-f1") at the current focus.
pub fn press(cx: &mut TestAppContext, w: AnyWindowHandle, keys: &str) {
    in_window(cx, w, |window, cx| window.press(keys, cx));
}

/// Whether an element with `id` is in the current frame and visible.
pub fn shown(cx: &mut TestAppContext, w: AnyWindowHandle, id: &str) -> bool {
    in_window(cx, w, |window, cx| {
        window.render_frame(cx);
        window.try_find(id.to_owned()).is_some_and(|e| e.visible())
    })
}

/// Longer than GPUI's 500 ms tooltip delay.
const TOOLTIP_WAIT: Duration = Duration::from_millis(600);

fn in_window<R>(
    cx: &mut TestAppContext,
    w: AnyWindowHandle,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> R {
    cx.update_window(w, |_, window, cx| f(window, cx))
        .expect("the test window is open")
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::component::button::Button;
    use gpui_kit::{IntoElement, ParentElement, TestAppContext, div};

    use super::*;

    struct Probe {
        clicked: Rc<Cell<bool>>,
    }

    impl Render for Probe {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let clicked = Rc::clone(&self.clicked);
            div().child(
                Button::new("probe")
                    .label("Probe")
                    .on_click(move |_, _, _| clicked.set(true)),
            )
        }
    }

    #[gpui_kit::test]
    fn headless_window_clicks(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let clicked = Rc::new(Cell::new(false));
        let flag = Rc::clone(&clicked);
        let (w, _) = open(cx, move |_, _| Probe { clicked: flag });
        assert!(shown(cx, w, "probe"));
        assert!(!shown(cx, w, "nope"));
        click(cx, w, "probe");
        assert!(clicked.get(), "the click reached the button");
    }
}
