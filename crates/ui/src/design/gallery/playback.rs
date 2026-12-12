use super::*;

impl Gallery {
    pub(super) fn playback_sample(&self, cx: &mut Context<Self>) -> Div {
        use PlaybackAction::*;
        use Transport::*;
        let change = Self::act(cx, |g, action, _, _| {
            g.transport = match (action, g.transport) {
                (Restart, _) | (Step, Ended(_)) => Ready,
                (Toggle, Playing(n)) => Paused(n),
                (Toggle, Paused(n)) => Playing(n),
                (Toggle, _) => Playing(1),
                (Step, Ready | Playing(1) | Paused(1)) => Paused(2),
                (Step, _) => Ended(3),
            };
        });
        specimen(
            "Playback",
            Some(
                "Viewer controls without a clock. Step twice to see the end of a three-frame GIF.",
            ),
            self.skin(),
            div()
                .relative()
                .p(SPACE_8)
                .debug_selector(|| "playback-sample".into())
                .child(self.playback_anchor.probe())
                .child(playback_controls(
                    self.transport,
                    &self.playback_focus,
                    self.skin(),
                    change,
                )),
        )
    }
}
