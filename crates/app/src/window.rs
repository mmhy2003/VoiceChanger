//! Win32 glue for the main window: waking the app's tick task from other threads, hiding and
//! showing the window for the tray, its icon, and noticing that Windows is ending the session.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ENDSESSION_CLOSEAPP, GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, IsIconic,
    LR_DEFAULTCOLOR, LoadImageW, SM_CXICON, SM_CXSMICON, SM_CYICON, SM_CYSMICON, SW_HIDE,
    SW_RESTORE, SW_SHOW, SW_SHOWMINIMIZED, SendMessageW, SetForegroundWindow, ShowWindow,
    WM_ENDSESSION, WM_NCDESTROY, WM_QUERYENDSESSION, WM_SETICON,
};

/// Identifies the end-session subclass on the window ("VC").
const SUBCLASS_ID: usize = 0x5643;
/// The icon resource `build.rs` embeds.
const ICON_RESOURCE: usize = 1;

/// The Win32 handle of `window`, as an integer so it can cross threads.
pub fn hwnd_of(window: &impl HasWindowHandle) -> Option<isize> {
    match window.window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
        _ => None,
    }
}

/// Wakes the app's tick task, from any thread, also while the window is hidden.
#[derive(Clone)]
pub struct Waker(UnboundedSender<()>);

/// The tick task's end of the [`Waker`]s.
pub struct WakeRx(UnboundedReceiver<()>);

/// A new channel: wakers for the tray, hotkey, second launch and updater, and the receiver the
/// tick task awaits.
pub fn waker() -> (Waker, WakeRx) {
    let (tx, rx) = unbounded();
    (Waker(tx), WakeRx(rx))
}

impl Waker {
    /// Runs a tick soon. Does nothing once the tick task has ended.
    pub fn wake(&self) {
        let _ = self.0.unbounded_send(());
    }
}

impl WakeRx {
    /// Waits for a wake; `false` once every [`Waker`] is dropped.
    pub async fn next(&mut self) -> bool {
        self.0.next().await.is_some()
    }

    /// Takes the wakes already sent, so a burst runs one tick.
    pub fn drain(&mut self) {
        while self.0.try_recv().is_ok() {}
    }

    /// Every [`Waker`] is dropped and no wake is left to take.
    #[cfg(test)]
    pub fn is_closed(&mut self) -> bool {
        self.0.try_recv().is_err_and(|e| e.is_closed())
    }
}

/// How the window is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Show {
    /// Restored if minimised, and brought to the front.
    Normal,
    /// On the taskbar only.
    Minimised,
}

/// Shows the window.
pub fn show(hwnd: isize, how: Show) {
    let hwnd = hwnd as HWND;
    // SAFETY: these take any handle value, also one whose window is gone.
    unsafe {
        match how {
            Show::Normal => {
                ShowWindow(hwnd, SW_SHOW);
                if IsIconic(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                SetForegroundWindow(hwnd);
            }
            Show::Minimised => {
                ShowWindow(hwnd, SW_SHOWMINIMIZED);
            }
        }
    }
}

/// Hides the window; only the tray icon brings it back.
pub fn hide(hwnd: isize) {
    // SAFETY: takes any handle value, also one whose window is gone.
    unsafe { ShowWindow(hwnd as HWND, SW_HIDE) };
}

/// Whether the window is shown (also when minimised).
#[cfg(test)]
pub fn is_visible(hwnd: isize) -> bool {
    // SAFETY: takes any handle value, also one whose window is gone.
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible(hwnd as HWND) != 0 }
}

/// Gives the window the app icon from the exe's resources, in the title bar and on the taskbar.
pub fn set_icon(hwnd: isize) {
    for (which, w, h) in [
        (ICON_BIG, SM_CXICON, SM_CYICON),
        (ICON_SMALL, SM_CXSMICON, SM_CYSMICON),
    ] {
        // SAFETY: a null module name is this exe; the resource id is a MAKEINTRESOURCE value.
        // A missing icon gives a null handle, which is not sent.
        unsafe {
            let icon = LoadImageW(
                GetModuleHandleW(std::ptr::null()),
                ICON_RESOURCE as *const u16,
                IMAGE_ICON,
                GetSystemMetrics(w),
                GetSystemMetrics(h),
                LR_DEFAULTCOLOR,
            );
            if icon.is_null() {
                tracing::warn!("the window icon is missing from the exe");
                return;
            }
            SendMessageW(hwnd as HWND, WM_SETICON, which as WPARAM, icon as LPARAM);
        }
    }
}

/// Whether a window message means Windows wants the app to end: the session is ending, or
/// Restart Manager (an installer) asks the app to close.
fn ends_session(msg: u32, wparam: WPARAM, lparam: LPARAM) -> bool {
    match msg {
        WM_ENDSESSION => wparam != 0,
        WM_QUERYENDSESSION => (lparam as u32) & ENDSESSION_CLOSEAPP != 0,
        _ => false,
    }
}

/// Shared with the window subclass: set when Windows asks the app to end.
struct EndSession {
    requested: AtomicBool,
    waker: Waker,
}

unsafe extern "system" fn end_session_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    let watch = data as *const EndSession;
    if ends_session(msg, wparam, lparam) {
        // SAFETY: `data` is the reference `watch_end_session` gave the subclass; it is only
        // released on WM_NCDESTROY below.
        let watch = unsafe { &*watch };
        watch.requested.store(true, Ordering::Relaxed);
        watch.waker.wake();
    }
    if msg == WM_NCDESTROY {
        // SAFETY: the window is going away: remove the subclass and release its reference.
        unsafe {
            RemoveWindowSubclass(hwnd, Some(end_session_proc), SUBCLASS_ID);
            drop(Arc::from_raw(watch));
        }
    }
    // SAFETY: passes the unchanged message to the next handler.
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Subclasses the window. Call on the thread that owns it.
fn watch_end_session(hwnd: isize, waker: Waker) -> Option<Arc<EndSession>> {
    let watch = Arc::new(EndSession {
        requested: AtomicBool::new(false),
        waker,
    });
    let data = Arc::into_raw(Arc::clone(&watch));
    // SAFETY: `data` stays valid until `end_session_proc` releases it on WM_NCDESTROY.
    let installed = unsafe {
        SetWindowSubclass(
            hwnd as HWND,
            Some(end_session_proc),
            SUBCLASS_ID,
            data as usize,
        )
    };
    if installed == 0 {
        // SAFETY: the subclass was not installed, so the reference made above is still ours.
        drop(unsafe { Arc::from_raw(data) });
        tracing::warn!("cannot watch for the end of the Windows session");
        return None;
    }
    Some(watch)
}

/// The main window's handle and its end-session watch.
pub struct MainWindow {
    hwnd: Option<isize>,
    end_session: Option<Arc<EndSession>>,
}

impl MainWindow {
    /// Call on the UI thread, which owns the window. Without a handle nothing is watched.
    pub fn new(hwnd: Option<isize>, waker: Waker) -> Self {
        let end_session = hwnd.and_then(|hwnd| watch_end_session(hwnd, waker));
        Self { hwnd, end_session }
    }

    pub fn hwnd(&self) -> Option<isize> {
        self.hwnd
    }

    /// Whether Windows asked the app to end since the last call.
    pub fn take_end_session(&self) -> bool {
        self.end_session
            .as_ref()
            .is_some_and(|watch| watch.requested.swap(false, Ordering::Relaxed))
    }

    /// Whether the window may be hidden: only with a handle to show it again.
    pub fn can_hide(&self) -> bool {
        self.hwnd.is_some()
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::ptr::{null, null_mut};
    use std::time::Duration;

    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WM_PAINT, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
        WS_VISIBLE,
    };

    use super::*;

    /// A 1x1 top-level window of the system "STATIC" class, owned by the test's thread.
    struct TestWindow(HWND);

    impl TestWindow {
        fn new(visible: bool) -> Self {
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let style = if visible {
                WS_POPUP | WS_VISIBLE
            } else {
                WS_POPUP
            };
            // SAFETY: the class name is NUL-terminated and outlives the call; the other
            // arguments are null or plain numbers.
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    class.as_ptr(),
                    null(),
                    style,
                    0,
                    0,
                    1,
                    1,
                    null_mut(),
                    null_mut(),
                    null_mut(),
                    null(),
                )
            };
            assert!(
                !hwnd.is_null(),
                "CreateWindowExW: {}",
                io::Error::last_os_error()
            );
            Self(hwnd)
        }

        fn id(&self) -> Option<isize> {
            Some(self.0 as isize)
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            // SAFETY: the window belongs to this thread.
            unsafe { DestroyWindow(self.0) };
        }
    }

    #[test]
    fn waker_wakes_a_waiting_task_from_another_thread() {
        let (waker, mut rx) = waker();
        let sender = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(10));
            waker.wake();
            waker
        });
        assert!(futures::executor::block_on(rx.next()), "the wake arrived");
        let waker = sender.join().expect("the sender thread");
        waker.wake();
        waker.wake();
        rx.drain();
        drop(waker);
        assert!(
            !futures::executor::block_on(rx.next()),
            "drain took both wakes"
        );
    }

    #[test]
    fn wake_rx_ends_when_wakers_drop() {
        let (waker, mut rx) = waker();
        let other = waker.clone();
        drop(waker);
        other.wake();
        assert!(futures::executor::block_on(rx.next()));
        drop(other);
        assert!(!futures::executor::block_on(rx.next()));
        // A wake after the task ended is ignored.
        let (waker, rx) = super::waker();
        drop(rx);
        waker.wake();
    }

    #[test]
    fn hide_and_show_toggle_visibility() {
        let window = TestWindow::new(false);
        let hwnd = window.id().expect("a handle");
        assert!(!is_visible(hwnd));
        show(hwnd, Show::Normal);
        assert!(is_visible(hwnd));
        hide(hwnd);
        assert!(!is_visible(hwnd));
        show(hwnd, Show::Minimised);
        assert!(is_visible(hwnd), "a minimised window is on the taskbar");
        show(hwnd, Show::Normal);
        // SAFETY: takes any handle value.
        assert_eq!(unsafe { IsIconic(hwnd as HWND) }, 0, "Normal restores it");
        hide(hwnd);
        assert!(!is_visible(hwnd));
    }

    #[test]
    fn ends_session_cases() {
        assert!(ends_session(WM_ENDSESSION, 1, 0));
        assert!(
            !ends_session(WM_ENDSESSION, 0, 0),
            "the shutdown was cancelled"
        );
        assert!(ends_session(
            WM_QUERYENDSESSION,
            0,
            ENDSESSION_CLOSEAPP as LPARAM
        ));
        assert!(
            !ends_session(WM_QUERYENDSESSION, 0, 0),
            "an ordinary shutdown query"
        );
        assert!(!ends_session(WM_PAINT, 1, ENDSESSION_CLOSEAPP as LPARAM));
    }

    #[test]
    fn end_session_watch_sets_its_flag() {
        let window = TestWindow::new(false);
        let (waker, mut rx) = waker();
        let main = MainWindow::new(window.id(), waker);
        let send = |msg: u32, wparam: WPARAM, lparam: LPARAM| {
            // SAFETY: the window belongs to this thread.
            unsafe { SendMessageW(window.0, msg, wparam, lparam) };
        };
        assert!(!main.take_end_session());
        send(WM_QUERYENDSESSION, 0, 0);
        assert!(!main.take_end_session(), "an ordinary shutdown query");
        send(WM_QUERYENDSESSION, 0, ENDSESSION_CLOSEAPP as LPARAM);
        assert!(main.take_end_session());
        assert!(!main.take_end_session(), "the flag is taken once");
        assert!(futures::executor::block_on(rx.next()), "the app was woken");
        send(WM_ENDSESSION, 1, 0);
        assert!(main.take_end_session());
    }

    #[test]
    fn can_hide_only_with_a_handle() {
        let without = MainWindow::new(None, waker().0);
        assert!(
            !without.can_hide(),
            "no handle, so nothing could bring it back"
        );
        assert_eq!(without.hwnd(), None);
        let window = TestWindow::new(false);
        let main = MainWindow::new(window.id(), waker().0);
        assert!(main.can_hide());
        assert_eq!(main.hwnd(), window.id());
    }

    /// Fails if GPUI stops running timers and foreground tasks while its window is hidden
    /// with `ShowWindow`, which is how the app sits in the tray.
    /// GPUI starts one platform per process here: keep this the only test that makes a real
    /// `gpui_kit::application()`.
    #[test]
    fn hidden_gpui_window_runs_timers_and_tasks() {
        use std::cell::Cell;
        use std::rc::Rc;

        use gpui_kit::{AppContext, IntoElement, Render, WindowOptions, div};

        const ROUNDS: u32 = 3;

        struct Blank;

        impl Render for Blank {
            fn render(
                &mut self,
                _: &mut gpui_kit::Window,
                _: &mut gpui_kit::Context<Self>,
            ) -> impl IntoElement {
                div()
            }
        }

        #[derive(Default)]
        struct Seen {
            hwnd: Cell<Option<isize>>,
            hidden_while_running: Cell<bool>,
            timers: Cell<u32>,
            messages: Cell<u32>,
            visible_again: Cell<bool>,
        }

        let seen = Rc::new(Seen::default());
        let probe = Rc::clone(&seen);
        gpui_kit::application().run(move |cx| {
            gpui_kit::init(cx);
            let (window, _) =
                gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| Blank))
                    .expect("a GPUI window");
            let hwnd = window
                .update(cx, |_, window, _| hwnd_of(window))
                .expect("the window is open");
            probe.hwnd.set(hwnd);
            let Some(hwnd) = hwnd else {
                cx.quit();
                return;
            };
            hide(hwnd);

            let seen = Rc::clone(&probe);
            let timers = cx.spawn(async move |cx| {
                for _ in 0..ROUNDS {
                    cx.background_executor()
                        .timer(Duration::from_millis(20))
                        .await;
                    seen.timers.set(seen.timers.get() + 1);
                }
            });
            let (tx, mut rx) = super::waker();
            let seen = Rc::clone(&probe);
            let messages = cx.spawn(async move |_| {
                while seen.messages.get() < ROUNDS && rx.next().await {
                    seen.messages.set(seen.messages.get() + 1);
                }
            });
            std::thread::spawn(move || {
                for _ in 0..ROUNDS {
                    std::thread::sleep(Duration::from_millis(5));
                    tx.wake();
                }
            });

            let seen = Rc::clone(&probe);
            cx.spawn(async move |cx| {
                timers.await;
                messages.await;
                seen.hidden_while_running.set(!is_visible(hwnd));
                // SAFETY: the window belongs to this thread.
                unsafe { ShowWindow(hwnd as HWND, SW_SHOW) };
                seen.visible_again.set(is_visible(hwnd));
                cx.update(|cx| cx.quit());
            })
            .detach();
            // A stuck task fails the asserts below instead of hanging the test run.
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(Duration::from_secs(10))
                    .await;
                cx.update(|cx| cx.quit());
            })
            .detach();
        });

        assert!(seen.hwnd.get().is_some(), "GPUI gave no Win32 handle");
        assert_eq!(seen.timers.get(), ROUNDS, "timers ran while hidden");
        assert_eq!(
            seen.messages.get(),
            ROUNDS,
            "the channel woke a task while hidden"
        );
        assert!(seen.hidden_while_running.get(), "the window stayed hidden");
        assert!(seen.visible_again.get(), "SW_SHOW showed the window again");
    }
}
