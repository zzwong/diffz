//! One Git process per group of lens reads, or per independently scheduled image.
//! Ask for metadata first so an oversized object never enters the pipe.
use super::*;
use diffz_core::revisions::MAX_FILES_PER_LENS;
use std::io::{BufRead, BufReader, Write};

const INVALID: &str = "Git returned an invalid batch response.";

fn header(reader: &mut impl BufRead) -> Result<String> {
    // A full SHA-256 ID, object type and decimal size fit comfortably.
    let mut line = String::new();
    reader.take(128).read_line(&mut line)?;
    if !line.ends_with('\n') {
        return Err(INVALID.into());
    }
    Ok(line)
}

fn read_one(
    input: &mut impl Write,
    output: &mut impl BufRead,
    oid: &str,
    cap: u64,
) -> Result<BlobRead> {
    writeln!(input, "info {oid}")?;
    let info = header(output)?;
    let mut fields = info.split_ascii_whitespace();
    if fields.next() != Some(oid) {
        return Err(INVALID.into());
    }
    match fields.next() {
        Some("blob") => {}
        Some("missing" | "tree" | "commit" | "tag") => {
            return Ok(BlobRead::Unavailable(NO_OBJECT.into()));
        }
        _ => return Err(INVALID.into()),
    }
    let size = fields
        .next()
        .and_then(|n| n.parse::<u64>().ok())
        .ok_or(INVALID)?;
    if fields.next().is_some() {
        return Err(INVALID.into());
    }
    if size > cap {
        return Ok(BlobRead::TooLarge { bytes: size });
    }
    writeln!(input, "contents {oid}")?;
    if header(output)? != info {
        return Err(INVALID.into());
    }
    let mut bytes = vec![0; usize::try_from(size).map_err(|_| INVALID)?];
    output.read_exact(&mut bytes)?;
    let mut end = [0];
    output.read_exact(&mut end)?;
    if end != *b"\n" {
        return Err(INVALID.into());
    }
    Ok(BlobRead::Bytes(bytes))
}

impl LocalGit {
    // Only object_of's validated full IDs ever enter the line protocol.
    pub(super) fn objects(
        &self,
        root: &Path,
        ids: Vec<String>,
        cap: u64,
        cancel: &Cancellation,
    ) -> Result<Vec<BlobRead>> {
        let mut request = self.request(root)?;
        request
            .args
            .extend(["cat-file".into(), "--batch-command".into()]);
        let limit = request.stdout_limit as u64;
        let token = cancel.clone();
        let batch = ids.clone();
        let (status, reply) =
            Runner::exchange(request, cancel.clone(), move |mut input, output| {
                let mut output = BufReader::new(output);
                let mut reads = Vec::with_capacity(batch.len());
                for oid in batch {
                    if token.cancelled() {
                        return Err("process cancelled".into());
                    }
                    reads.push(read_one(&mut input, &mut output, &oid, cap.min(limit))?);
                }
                drop(input);
                if !output.fill_buf()?.is_empty() {
                    return Err(INVALID.into());
                }
                Ok(reads)
            })?;
        match status.code() {
            Some(0) => reply,
            // Git versions without --batch-command exit with a usage error.
            Some(129) => Ok(ids
                .into_iter()
                .map(|oid| {
                    self.legacy_blob(root, oid, cap, cancel.clone())
                        .unwrap_or_else(|e| BlobRead::Unavailable(e.to_string()))
                })
                .collect()),
            _ => Err("Git could not read the requested objects.".into()),
        }
    }

    pub(crate) fn read_files(
        &self,
        repo: &LocalRepository,
        pending: &[(&FileChange, Side)],
        cancel: &Cancellation,
    ) -> Vec<FileRead> {
        if let Err(e) = self.refuse_inside(&repo.root) {
            return vec![FileRead::Unavailable(e.to_string()); pending.len()];
        }
        let mut results = Vec::with_capacity(pending.len());
        for chunk in pending.chunks(2 * MAX_FILES_PER_LENS) {
            let mut ids = Vec::new();
            let mut slots = Vec::new();
            for &(file, side) in chunk {
                if cancel.cancelled() {
                    return Vec::new();
                }
                match self.object_of(repo, file, side, cancel.clone()) {
                    Ok(oid) if side == Side::Right && repo.capture == LocalCapture::WorkingTree => {
                        results.push(
                            read_worktree(&repo.root, side_path(file, side), &oid)
                                .unwrap_or_else(|e| FileRead::Unavailable(e.to_string())),
                        );
                    }
                    Ok(oid) => {
                        ids.push(oid);
                        slots.push(results.len());
                        results.push(FileRead::Absent);
                    }
                    Err(e) => results.push(FileRead::Unavailable(e.to_string())),
                }
            }
            if ids.is_empty() {
                continue;
            }
            match self.objects(&repo.root, ids, MAX_FILE_BYTES as u64, cancel) {
                Ok(blobs) => {
                    for (slot, blob) in slots.into_iter().zip(blobs) {
                        results[slot] = match blob {
                            BlobRead::Bytes(bytes) => FileRead::from_bytes(bytes),
                            BlobRead::TooLarge { .. } => FileRead::TooLarge,
                            BlobRead::Unavailable(reason) => FileRead::Unavailable(reason),
                            BlobRead::Missing => FileRead::Absent,
                            BlobRead::Cancelled => return Vec::new(),
                        };
                    }
                }
                Err(e) => {
                    for slot in slots {
                        results[slot] = FileRead::Unavailable(e.to_string());
                    }
                }
            }
        }
        results
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_and_missing_objects_do_not_read_contents_or_shift_the_next_reply() {
        let mut commands = Vec::new();
        let mut replies = &b"a blob 5\nb missing\nc blob 3\nc blob 3\nx\0\n\n"[..];
        let mut read = |oid| read_one(&mut commands, &mut replies, oid, 3).unwrap();
        assert_eq!(read("a"), BlobRead::TooLarge { bytes: 5 });
        assert!(matches!(read("b"), BlobRead::Unavailable(_)));
        assert_eq!(read("c"), BlobRead::Bytes(b"x\0\n".to_vec()));
        assert_eq!(commands, b"info a\ninfo b\ninfo c\ncontents c\n");
        assert!(replies.is_empty());
    }

    #[test]
    fn rejects_mismatched_headers_truncated_data_and_missing_delimiters() {
        for reply in [
            "wrong blob 1\n",
            "a blob 1\nwrong blob 1\nx\n",
            "a blob 1\na blob 2\nxx\n",
            "a blob 2\na blob 2\nx",
            "a blob 1\na blob 1\nx!",
            "a blob 18446744073709551616\n",
            &"a".repeat(129),
        ] {
            assert!(read_one(&mut Vec::new(), &mut reply.as_bytes(), "a", 8).is_err());
        }
    }

    #[cfg(unix)]
    #[test]
    fn one_process_serves_multiple_objects_and_checks_its_exit() {
        let temp = tempfile::tempdir().unwrap();
        let program = temp.path().join("git");
        let log = temp.path().join("git.calls");
        let ids = vec!["a".repeat(40), "b".repeat(64)];
        for status in [0, 1] {
            crate::fake_cli::write_executable(
                &program,
                &format!(
                    r#"#!/bin/sh
echo start >> "$0.calls"
while read -r op oid; do
    echo "$oid blob 1"
    if [ "$op" = contents ]; then printf '%.1s\n' "$oid"; fi
done
exit {status}
"#
                ),
            );
            let git = LocalGit::new(program.clone());
            let result = git.objects(temp.path(), ids.clone(), 1, &Cancellation::default());
            if status == 0 {
                assert_eq!(
                    result.unwrap(),
                    vec![BlobRead::Bytes(vec![b'a']), BlobRead::Bytes(vec![b'b'])]
                );
            } else {
                assert!(result.is_err());
            }
        }
        assert_eq!(std::fs::read_to_string(log).unwrap(), "start\nstart\n");
    }
    #[cfg(unix)]
    #[test]
    fn older_git_falls_back_to_separate_size_and_contents_commands() {
        let temp = tempfile::tempdir().unwrap();
        let program = temp.path().join("git");
        crate::fake_cli::write_executable(
            &program,
            r#"#!/bin/sh
case " $* " in
    *" --batch-command "*) exit 129 ;;
    *" -s "*) echo 3 ;;
    *" blob "*) printf abc ;;
    *) exit 1 ;;
esac
"#,
        );
        let git = LocalGit::new(program);
        for (cap, expected) in [
            (2, BlobRead::TooLarge { bytes: 3 }),
            (3, BlobRead::Bytes(b"abc".to_vec())),
        ] {
            let result = git.objects(
                temp.path(),
                vec!["a".repeat(40)],
                cap,
                &Cancellation::default(),
            );
            assert_eq!(result.unwrap(), vec![expected]);
        }
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_and_deadlines_interrupt_a_partial_reply() {
        let temp = tempfile::tempdir().unwrap();
        let program = temp.path().join("git");
        crate::fake_cli::write_executable(&program, "#!/bin/sh\nprintf a\nexec sleep 10\n");
        for cancel_read in [true, false] {
            let mut request = ProcessRequest::new(program.clone());
            request.deadline = if cancel_read {
                Duration::from_secs(3)
            } else {
                Duration::from_millis(100)
            };
            let cancel = Cancellation::default();
            let token = cancel.clone();
            let result = Runner::exchange(request, cancel, move |_input, mut output| {
                let mut byte = [0];
                output.read_exact(&mut byte)?;
                if cancel_read {
                    token.cancel();
                }
                output.read_exact(&mut byte)?;
                Ok(())
            });
            let message = result.unwrap_err().to_string();
            assert!(
                message.contains(if cancel_read { "cancelled" } else { "deadline" }),
                "{message}"
            );
        }
    }
}
