use gpui_kit::{AnyWindowHandle, App, Entity, Render, TestAppContext, Window, WindowOptions};
use std::future::Future as _;

/// Opens a Kit window through GPUI 0.3.0's task-returning `open_window` in tests.
pub(crate) fn open_window<V: Render + 'static>(
    cx: &mut TestAppContext,
    options: WindowOptions,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> (AnyWindowHandle, Entity<V>) {
    let opening = cx.update(|cx| gpui_kit::open_window(options, cx, build));
    cx.run_until_parked();
    let mut task = std::pin::pin!(opening);
    match task
        .as_mut()
        .poll(&mut std::task::Context::from_waker(std::task::Waker::noop()))
    {
        std::task::Poll::Ready(Ok(opened)) => opened,
        std::task::Poll::Ready(Err(error)) => panic!("could not create native window: {error}"),
        std::task::Poll::Pending => panic!("window creation did not complete"),
    }
}
