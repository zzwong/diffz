use diffz_core::{
    media::{self, Budget, ImageFormat},
    review_details::description::Failure,
};

pub(super) enum Reply {
    Redirect(String),
    Body(Vec<u8>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Image,
    Video,
}

#[cfg(test)]
pub(super) fn parse(headers: &[u8], body: Vec<u8>) -> Result<Reply, Failure> {
    parse_for(Kind::Image, headers, body)
}

// Accept a single HTTP/1.1 header section. No interim blocks, folded lines,
// conflicting framing, partial content, trailers or transformed representations.
pub(super) fn parse_for(kind: Kind, headers: &[u8], body: Vec<u8>) -> Result<Reply, Failure> {
    use Failure::Invalid;
    let head = std::str::from_utf8(headers)
        .ok()
        .and_then(|s| s.strip_suffix("\r\n\r\n"))
        .ok_or(Invalid)?;
    let mut lines = head.split("\r\n");
    let status = lines
        .next()
        .filter(|s| s.bytes().all(|b| b.is_ascii_graphic() || b == b' '))
        .and_then(|s| s.strip_prefix("HTTP/1.1 "))
        .and_then(|s| s.split_once(' '))
        .ok_or(Invalid)?
        .0;
    let (mut mime, mut location, mut length) = (None, None, None);
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(Invalid)?;
        if name.is_empty()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || !value
                .bytes()
                .all(|b| b.is_ascii_graphic() || matches!(b, b' ' | b'\t'))
        {
            return Err(Invalid);
        }
        let value = value.trim_ascii();
        match name.to_ascii_lowercase().as_str() {
            "content-type" if mime.replace(value).is_some() => return Err(Invalid),
            "location" if location.replace(value).is_some() => return Err(Failure::Redirect),
            "content-length" if length.replace(value).is_some() => return Err(Invalid),
            "content-encoding" | "transfer-encoding" | "content-range" | "trailer" => {
                return Err(Invalid);
            }
            _ => (),
        }
    }
    if length.is_some_and(|l| l != body.len().to_string()) {
        return Err(Invalid);
    }
    match status {
        "401" | "403" => Err(Failure::Permission),
        "301" | "302" | "303" | "307" | "308" => {
            let url = location.ok_or(Failure::Redirect)?;
            Ok(Reply::Redirect(url.into()))
        }
        "200" if location.is_none() && length.is_some() => {
            if kind == Kind::Video {
                if !mime.is_some_and(|v| v.eq_ignore_ascii_case("video/mp4"))
                    || body.capacity() > media::video::INPUT_LIMIT
                {
                    return Err(Invalid);
                }
                // Only the decoder can validate the complete MP4 layout.
                return Ok(Reply::Body(body));
            }
            let facts = media::facts(&body).map_err(|_| Invalid)?;
            let expected = match facts.format {
                ImageFormat::Png => "image/png",
                ImageFormat::Jpeg => "image/jpeg",
                ImageFormat::Gif | ImageFormat::WebP => return Err(Invalid),
            };
            let budget = Budget::default();
            if !mime.is_some_and(|v| v.eq_ignore_ascii_case(expected))
                || facts.width > budget.side
                || facts.height > budget.side
                || facts.pixels() > budget.pixels
            {
                return Err(Invalid);
            }
            Ok(Reply::Body(body))
        }
        _ => Err(Failure::Unavailable),
    }
}
