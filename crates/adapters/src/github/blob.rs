//! Raw contents at a frozen PR revision. Never use links from the files response.
use super::{GithubReader, PrAddress, decode_http, encode_path};
use crate::process::Runner;
use diffz_core::{
    domain::{RemoteTarget, Side},
    media::Budget,
    patch::FileChange,
    provider::Cancellation,
    revisions::{self, BlobRead},
};

fn endpoint(target: &RemoteTarget, file: &FileChange, side: Side) -> Option<String> {
    if !revisions::github_image(target, file) {
        return None;
    }
    let address = PrAddress::from_target(target);
    let url = format!(
        "https://{}/{}/{}/pull/{}",
        address.host, address.owner, address.repo, address.number
    );
    if PrAddress::parse(&url).ok()? != address || address.host.starts_with('-') {
        return None;
    }
    let (path, revision) = match side {
        Side::Left => (file.old_path.as_ref()?, &target.comparison_base),
        Side::Right => (file.new_path.as_ref()?, &target.head),
    };
    // Fork commits are addressed by SHA in the PR repository too. Do not fall back
    // to a branch or the fork if the repository can no longer resolve the commit.
    Some(format!(
        "repos/{}/{}/contents/{}?ref={revision}",
        address.owner,
        address.repo,
        encode_path(path.utf8().ok()?)
    ))
}

// A login page or API error is not a file, even behind a successful HTTP status.
fn error_document(headers: &str) -> bool {
    headers
        .lines()
        .filter_map(|line| line.split_once(':'))
        .any(|(name, value)| {
            if !name.eq_ignore_ascii_case("content-type") {
                return false;
            }
            let mime = value.split(';').next().unwrap_or_default().trim();
            mime.eq_ignore_ascii_case("text/html") || mime.eq_ignore_ascii_case("application/json")
        })
}

impl GithubReader {
    pub(super) fn image_blob(
        &self,
        target: &RemoteTarget,
        file: &FileChange,
        side: Side,
        cap: u64,
        cancel: Cancellation,
    ) -> BlobRead {
        let Some(endpoint) = endpoint(target, file, side) else {
            return BlobRead::Unavailable("Cannot verify this image in the pull request.".into());
        };
        let failed = || BlobRead::Unavailable("GitHub could not return the image.".into());
        let Ok(mut request) = self.api_command(
            &target.repository.host,
            &endpoint,
            "GET",
            "Accept: application/vnd.github.raw+json",
        ) else {
            return failed();
        };
        // --include puts the HTTP headers in the same pipe. Refuse a complete body
        // over the cap too, but never infer the size of a terminated response.
        let cap = cap.min(Budget::default().source_bytes);
        request.stdout_limit = cap as usize + 64 * 1024;
        let output = match Runner::run_capped(request, cancel.clone()) {
            _ if cancel.cancelled() => return BlobRead::Cancelled,
            Ok(None) => {
                return BlobRead::Unavailable(
                    "The GitHub response is too large to preview.".into(),
                );
            }
            Err(_) => return failed(),
            Ok(Some(output)) => output,
        };
        // gh diagnostics can contain response data. Only use the status, never stderr.
        let Ok(response) = decode_http(&output.stdout) else {
            return failed();
        };
        match response.status {
            401 | 403 => BlobRead::Unavailable("GitHub denied access to this image.".into()),
            404 => {
                BlobRead::Unavailable("GitHub could not find this image at this revision.".into())
            }
            413 => BlobRead::Unavailable("GitHub reports that this file is too large.".into()),
            200 if output.status.success() && !error_document(&response.headers) => {
                let bytes = response.body.len() as u64;
                if bytes > cap {
                    BlobRead::TooLarge { bytes }
                } else {
                    BlobRead::Bytes(response.body)
                }
            }
            _ => failed(),
        }
    }
}
