//! Opening external review links and reporting when no desktop handler accepted one.
use super::Workbench;
#[cfg(any(target_os = "linux", target_os = "freebsd", test))]
use gpui_kit::ClipboardItem;
use gpui_kit::prelude::*;

/// Test-only switch for the platform outcome. Missing means handled.
#[cfg(test)]
pub(crate) struct LinkOpenProbe(pub std::cell::Cell<bool>);

#[cfg(test)]
impl Default for LinkOpenProbe {
    fn default() -> Self {
        Self(std::cell::Cell::new(true))
    }
}

#[cfg(test)]
impl gpui_kit::Global for LinkOpenProbe {}

#[cfg(any(target_os = "linux", target_os = "freebsd", test))]
pub(super) fn unopened_link_message(url: &str) -> String {
    format!(
        "Could not open {url} in a browser. Copied the link to the clipboard so you can open it manually."
    )
}

impl Workbench {
    /// Opens an external review link. Linux reports whether a desktop handler
    /// accepted it; when none did, copy the link and say so in the status line.
    pub(crate) fn open_external_url(&mut self, url: &str, cx: &mut Context<Self>) {
        let url = url.to_owned();
        #[cfg(all(any(target_os = "linux", target_os = "freebsd"), not(test)))]
        {
            let handled = gpui_platform_linux::open_url_with_result(cx, &url);
            cx.spawn(async move |this, cx| {
                if !handled.await {
                    let _ = this.update(cx, |app, cx| app.link_open_failed(&url, cx));
                }
            })
            .detach();
        }
        #[cfg(test)]
        {
            if let Some(opened) = cx.try_global::<crate::media::OpenedReviews>() {
                opened.0.borrow_mut().push(url.clone());
            }
            let handled = cx
                .try_global::<LinkOpenProbe>()
                .is_none_or(|probe| probe.0.get());
            if !handled {
                cx.spawn(async move |this, cx| {
                    let _ = this.update(cx, |app, cx| app.link_open_failed(&url, cx));
                })
                .detach();
            }
        }
        #[cfg(not(any(target_os = "linux", target_os = "freebsd", test)))]
        {
            cx.open_url(&url);
        }
    }

    #[cfg(any(target_os = "linux", target_os = "freebsd", test))]
    fn link_open_failed(&mut self, url: &str, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(url.to_owned()));
        self.status = unopened_link_message(url);
        cx.notify();
    }
}
