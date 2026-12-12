//! Compute directly from the two retained, straight BGRA textures. The only new
//! pixel buffer becomes the result texture, including its replicated border.
use super::*;
use crate::design::TEXTURE_BORDER;
use diffz_core::provider::Cancellation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Operation {
    Blend(u8),
    Difference,
}

pub(super) struct Output {
    pub image: Arc<RenderImage>,
    pub changed: u64,
}

/// Interpolate premultiplied colour and coverage, then return straight colour
/// for GPUI. Painting one translucent layer over another would leak the bottom.
fn blend(a: &[u8; 4], b: &[u8; 4], percent: u8) -> [u8; 4] {
    let t = u32::from(percent);
    let left = u32::from(a[3]) * (100 - t);
    let right = u32::from(b[3]) * t;
    let sum = left + right;
    if sum == 0 {
        return [0; 4];
    }
    let channel =
        |i: usize| ((u32::from(a[i]) * left + u32::from(b[i]) * right + sum / 2) / sum) as u8;
    [channel(0), channel(1), channel(2), ((sum + 50) / 100) as u8]
}

pub(super) fn derive(
    a: &RenderImage,
    b: &RenderImage,
    op: Operation,
    cancel: &Cancellation,
) -> Option<Output> {
    if cancel.cancelled() || a.size(0) != b.size(0) {
        return None;
    }
    let dims = a.size(0);
    let (width, height) = (dims.width.0 as usize, dims.height.0 as usize);
    let (a, b) = (a.as_bytes(0)?, b.as_bytes(0)?);
    let mut pixels = Vec::with_capacity(a.len());
    let mut changed = 0;
    let border = TEXTURE_BORDER as usize;
    let columns = border..width - border;
    let rows = border..height - border;
    for (y, (a, b)) in a
        .chunks_exact(4 * width)
        .zip(b.chunks_exact(4 * width))
        .enumerate()
    {
        if cancel.cancelled() {
            return None;
        }
        let (left, right) = (a.as_chunks::<4>().0, b.as_chunks::<4>().0);
        for (x, (a, b)) in left.iter().zip(right).enumerate() {
            let pixel = match op {
                Operation::Blend(t) => blend(a, b, t),
                Operation::Difference if a == b => [0, 0, 0, 255],
                Operation::Difference => {
                    if columns.contains(&x) && rows.contains(&y) {
                        changed += 1;
                    }
                    [255; 4]
                }
            };
            pixels.extend_from_slice(&pixel);
        }
    }
    let buffer = image::RgbaImage::from_raw(width as u32, height as u32, pixels)?;
    Some(Output {
        image: Arc::new(RenderImage::new([image::Frame::new(buffer)])),
        changed,
    })
}

pub(super) fn summary(changed: u64, total: u64) -> String {
    let digits = changed.to_string();
    let mut count = String::new();
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            count.push(',');
        }
        count.push(digit);
    }
    let tenths = (changed * 1000 + total / 2) / total;
    let percent = match tenths {
        0 if changed > 0 => "<0.1".into(),
        1000 if changed < total => ">99.9".into(),
        n if n % 10 == 0 => (n / 10).to_string(),
        n => format!("{}.{}", n / 10, n % 10),
    };
    format!("{count} px changed ({percent}%)")
}

#[cfg(test)]
mod tests {
    use super::*;
    fn test_texture(data: &[u8]) -> Arc<RenderImage> {
        crate::design::texture(&media::Decoded {
            facts: ImageFacts {
                format: ImageFormat::Png,
                width: 2,
                height: 2,
            },
            preview: media::PreviewSize {
                width: 2,
                height: 2,
            },
            animated: false,
            rgba: data.to_vec(),
        })
        .unwrap()
    }
    #[test]
    fn alpha_and_invisible_colour_count_but_padding_does_not() {
        let a = test_texture(&[0; 16]);
        let mut bytes = [0; 16];
        bytes[3] = 1;
        let cancel = Cancellation::default();
        let diff = |b: &RenderImage| derive(&a, b, Operation::Difference, &cancel).unwrap();
        assert_eq!(diff(&a).changed, 0);
        assert_eq!(diff(&test_texture(&bytes)).changed, 1);
        bytes[12] = 127;
        let out = diff(&test_texture(&bytes));
        assert_eq!(out.changed, 2);
        let mask: Vec<_> = out
            .image
            .as_bytes(0)
            .unwrap()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[0])
            .collect();
        assert_eq!(
            mask,
            [
                255, 255, 0, 0, 255, 255, 0, 0, 0, 0, 255, 255, 0, 0, 255, 255
            ]
        );
        cancel.cancel();
        assert!(derive(&a, &a, Operation::Difference, &cancel).is_none());
    }
    #[test]
    fn transparent_endpoints_and_coverage() {
        let a = [255, 0, 0, 0];
        let b = [0, 0, 255, 255];
        assert_eq!(blend(&a, &b, 0), [0; 4]);
        assert_eq!(blend(&a, &b, 100), b);
        assert_eq!(blend(&a, &b, 50), [0, 0, 255, 128]);
        assert_eq!(blend(&b, &a, 100), [0; 4]);
        assert_eq!(blend(&[255, 0, 0, 85], &b, 50), [64, 0, 191, 170]);
    }
    #[test]
    fn counts_do_not_round_partial_changes_to_none_or_all() {
        assert_eq!(summary(1204, 301000), "1,204 px changed (0.4%)");
        assert_eq!(summary(0, 123), "0 px changed (0%)");
        assert_eq!(summary(16000000, 16000000), "16,000,000 px changed (100%)");
        assert_eq!(summary(1, 16000000), "1 px changed (<0.1%)");
        assert_eq!(
            summary(15999999, 16000000),
            "15,999,999 px changed (>99.9%)"
        );
    }
}
