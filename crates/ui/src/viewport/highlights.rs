//! Keep a prediction compact through selection. Only the cells being painted
//! need native byte offsets. The grammar still sees each entire hunk side.
use super::{Decorations, Side, Span};
use diffz_core::syntax::Token;
use std::sync::Arc;

pub(crate) const TOKEN_LIMIT: usize = 128 * 1024;
pub(crate) const PREVIEW_LIMIT: usize = 32 * 1024;

pub(crate) enum Highlights {
    Full(Decorations),
    Packed(Packed),
}

struct Line {
    number: u32,
    side: Side,
    start: u16,
    end: u16,
}

struct ShortSpan {
    start: u16,
    end: u16,
    token: Token,
}

pub(crate) struct Packed {
    lines: Box<[Line]>,
    spans: Box<[ShortSpan]>,
}

impl Packed {
    fn line(&self, side: Side, number: u32) -> &[ShortSpan] {
        let Ok(i) = self
            .lines
            .binary_search_by_key(&(side as u8, number), |l| (l.side as u8, l.number))
        else {
            return &[];
        };
        let line = &self.lines[i];
        &self.spans[usize::from(line.start)..usize::from(line.end)]
    }
}

impl Highlights {
    pub(crate) fn for_prediction(self: &Arc<Self>, limit: usize) -> Option<Arc<Self>> {
        match &**self {
            Self::Full(data) => Self::pack(data, limit),
            Self::Packed(data) => (size_of_val(&*data.lines) + size_of_val(&*data.spans) <= limit)
                .then(|| self.clone()),
        }
    }

    pub(crate) fn pack(data: &Decorations, limit: usize) -> Option<Arc<Self>> {
        let count = data.values().map(Vec::len).sum::<usize>();
        let bytes = data.len() * size_of::<Line>() + count * size_of::<ShortSpan>();
        if data.is_empty() || bytes > limit.min(TOKEN_LIMIT) {
            return None;
        }
        let mut lines = Vec::with_capacity(data.len());
        let mut spans = Vec::with_capacity(count);
        for (&(side, number), row) in data {
            let start = spans.len().try_into().ok()?;
            for span in row {
                spans.push(ShortSpan {
                    start: span.bytes.start.try_into().ok()?,
                    end: span.bytes.end.try_into().ok()?,
                    token: span.token,
                });
            }
            lines.push(Line {
                number,
                side,
                start,
                end: spans.len().try_into().ok()?,
            });
        }
        lines.sort_unstable_by_key(|l| (l.side as u8, l.number));
        Some(Arc::new(Self::Packed(Packed {
            lines: lines.into_boxed_slice(),
            spans: spans.into_boxed_slice(),
        })))
    }

    pub(crate) fn line(&self, side: Side, number: u32) -> impl Iterator<Item = Span> + '_ {
        let (full, packed): (&[Span], &[ShortSpan]) = match self {
            Self::Full(data) => (data.get(&(side, number)).map_or(&[], Vec::as_slice), &[]),
            Self::Packed(data) => (&[], data.line(side, number)),
        };
        full.iter().cloned().chain(packed.iter().map(|s| Span {
            bytes: usize::from(s.start)..usize::from(s.end),
            token: s.token,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_lines_preserve_both_sides_order_and_full_line_numbers() {
        let data: Decorations = [
            (
                (Side::Right, 9),
                vec![
                    Span {
                        bytes: 4..6,
                        token: Token::Keyword,
                    },
                    Span {
                        bytes: 9..13,
                        token: Token::String,
                    },
                ],
            ),
            (
                (Side::Left, 9),
                vec![Span {
                    bytes: 0..5,
                    token: Token::Comment,
                }],
            ),
            (
                (Side::Left, u32::MAX),
                vec![Span {
                    bytes: 1..65535,
                    token: Token::Function,
                }],
            ),
        ]
        .into();
        let packed = Highlights::pack(&data, TOKEN_LIMIT).unwrap();
        let full = Highlights::Full(data.clone());
        for (&(side, n), expected) in &data {
            assert!(packed.line(side, n).eq(expected.iter().cloned()));
            assert!(full.line(side, n).eq(packed.line(side, n)));
        }
        assert!(packed.line(Side::Right, u32::MAX).next().is_none());
        assert!(Arc::ptr_eq(
            &packed,
            &packed.for_prediction(TOKEN_LIMIT).unwrap()
        ));
    }

    #[test]
    fn prediction_counts_headers_and_spans_and_never_truncates_offsets() {
        let limit = (TOKEN_LIMIT - size_of::<Line>()) / size_of::<ShortSpan>();
        let data = |n, end| {
            [(
                (Side::Right, 1),
                vec![
                    Span {
                        bytes: 0..end,
                        token: Token::Number
                    };
                    n
                ],
            )]
            .into()
        };
        let large = Highlights::pack(&data(limit, 1), TOKEN_LIMIT).unwrap();
        assert!(large.for_prediction(TOKEN_LIMIT - PREVIEW_LIMIT).is_none());
        assert!(Highlights::pack(&data(limit, 1), PREVIEW_LIMIT).is_none());
        assert!(Highlights::pack(&data(limit + 1, 1), TOKEN_LIMIT).is_none());
        assert!(Highlights::pack(&data(1, 65536), TOKEN_LIMIT).is_none());
        assert!(Highlights::pack(&Decorations::new(), TOKEN_LIMIT).is_none());
    }
}
