use super::*;

impl Gallery {
    pub(super) fn video_specimen(&self, cx: &mut Context<Self>) -> Div {
        let skin = self.skin();
        let press = Self::act(cx, |g, (), _, _| g.video_pressed = true);
        let action = description_video(
            0,
            "sunset.mp4",
            (&self.video_focus, Shown::Live),
            &self.scroll,
            skin,
            self.video_press.clone(),
            move |_, w, cx| {
                press((), w, cx);
            },
        );
        specimen(
            "Description video",
            Some(if self.video_pressed {
                "Action received. No browser opened."
            } else {
                "Opens the pull request. Try the action here without opening a browser."
            }),
            skin,
            pane(skin, LABEL_WIDTH * 2., action.test_support())
                .relative()
                .child(self.video_anchor.probe()),
        )
    }

    pub(super) fn poster_specimen(&self, picture: &Picture, cx: &mut Context<Self>) -> Div {
        use diffz_core::review_details::description::VideoRoute;
        let skin = self.skin();
        let samples = self
            .posters
            .iter()
            .enumerate()
            .map(|(index, (actions, anchor))| {
                let mat = match index {
                    0 if !self.poster_loaded => PosterMat::Load(VideoRoute {
                        host: "github.com",
                        redirects: &[
                            "user-images.githubusercontent.com",
                            "private-user-images.githubusercontent.com",
                        ],
                    }),
                    2 => PosterMat::Failed("This video format or timing isn’t supported.".into()),
                    _ => PosterMat::Ready {
                        image: picture.image.clone(),
                        preview: picture.preview,
                        presentation: Default::default(),
                        duration: (index == 1).then_some(4250),
                    },
                };
                let press = Self::act(cx, move |g, action, w, cx| {
                    match action {
                        PosterAction::Load => g.poster_loaded = true,
                        PosterAction::Open => g.poster_opened = true,
                        PosterAction::View => {
                            g.viewer_return = Some(g.posters[index].0.view.clone());
                            g.viewer = Some((Pair::Video, MediaSide::After));
                            g.video_time = 0;
                            g.video_playing = false;
                            g.viewer_focus.focus(w, cx);
                            return;
                        }
                    }
                    g.posters[index].0.open.focus(w, cx);
                });
                let card = PosterCard {
                    offset: index + 1,
                    number: index + 1,
                    name: "sunset.mp4",
                    actions,
                    mat,
                };
                pane(
                    skin,
                    MEDIA_STACK_BELOW / 2.,
                    card.draw(
                        &self.scroll,
                        skin,
                        |_, _, _| {},
                        move |action, _, w, c| press(action, w, c),
                    ),
                )
                .relative()
                .child(anchor.probe())
            });
        specimen(
            "Video previews",
            Some(if self.poster_opened {
                "Action received. No browser opened."
            } else {
                "Open the second video to try the controls on a still. The clock stays stopped."
            }),
            skin,
            div().flex().flex_wrap().gap(SPACE_12).children(samples),
        )
    }

    pub(super) fn description_specimen(&self, picture: &Picture, cx: &mut Context<Self>) -> Div {
        let skin = self.skin();
        let ready = || ImageMat::Ready(picture.description_preview());
        let external = if self.description_loaded {
            ready()
        } else {
            ImageMat::Load(self.scroll.clone(), self.load_press.clone())
        };
        let samples = [
            ImageMat::Pending,
            ready(),
            ImageMat::Failed("Image redirect blocked.".into()),
            ImageMat::Pending,
            external,
            ImageMat::Failed("This image source is blocked.".into()),
        ];
        let row = div()
            .flex()
            .flex_wrap()
            .gap(SPACE_12)
            .relative()
            .child(self.description_anchor.probe());
        let mut row = row;
        for (index, mat) in samples.into_iter().enumerate() {
            let focus = match index {
                1 => Some(&self.description_focus[0]),
                4 => Some(&self.description_focus[1]),
                _ => None,
            };
            let load = matches!(mat, ImageMat::Load(..));
            let dimensions =
                (index < 3 || matches!(mat, ImageMat::Ready(..))).then_some((320, 200));
            let block = DescriptionImage {
                index,
                name: if index == 4 {
                    "1. Before · Canvas"
                } else {
                    "Canvas"
                },
                identity: (index == 4).then_some("1. Before"),
                dimensions,
                host: (index == 4).then_some("images.example.org"),
                mat,
                focus,
                shown: Shown::Live,
                on: Ground::Raised,
            };
            let open = Self::act(cx, move |g, _: (), window, cx| {
                let handle = &g.description_focus[usize::from(index == 4)];
                if load {
                    g.description_loaded = true;
                    handle.focus(window, cx);
                } else {
                    g.viewer_return = Some(handle.clone());
                    let pair = if index == 4 {
                        Pair::Evidence
                    } else {
                        Pair::Description
                    };
                    g.viewer = Some((pair, MediaSide::Before));
                    g.viewer_focus.focus(window, cx);
                }
            });
            row = row.child(
                div()
                    .w(LABEL_WIDTH)
                    .child(block.draw(skin, move |_, w, c| open((), w, c))),
            );
        }
        specimen(
            "Description",
            Some(
                "A declared size holds its space. Load uses a bundled image. Open it to compare Before and After. Esc returns here.",
            ),
            skin,
            row,
        )
    }
}
