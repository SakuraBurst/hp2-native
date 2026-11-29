//! The supported CUE sheet form: one `FILE "<name>" BINARY`, one `TRACK 01 MODE2/2352`, one
//! `INDEX 01 00:00:00`.
//!
//! The grammar repeats `parse_cue` of the accepted task-001 reader `tools/inspect_psx_disc.py`
//! (source [spx-files] "CDROM Disk Images CUE/BIN/CDT (Cdrwin)"): the sheet must be ASCII;
//! lines end at CR LF, LF or CR; spaces and tabs before a directive are ignored and empty lines
//! are skipped; every other line must match one of these directives exactly:
//!
//! - `FILE "<one or more non-quote bytes>" BINARY`
//! - `TRACK <2 digits> <one or more non-whitespace bytes>`
//! - `INDEX <2 digits> <mm>:<ss>:<ff>` with two digits each, `ss < 60`, `ff < 75`.

use crate::error::CueError;

/// What the reader takes from a valid sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CueSheet {
    /// The `FILE` name: a plain file name next to the CUE sheet.
    pub(crate) bin_name: String,
}

const SECONDS_PER_MINUTE: u32 = 60;
const SECTORS_PER_SECOND: u32 = 75;

struct Track {
    line: usize,
    number: [u8; 2],
    kind: Vec<u8>,
    indexes: Vec<Index>,
}

struct Index {
    line: usize,
    number: [u8; 2],
    bin_sector: u32,
}

/// Parses and validates a CUE sheet; see the [module documentation](self).
pub(crate) fn parse(bytes: &[u8]) -> Result<CueSheet, CueError> {
    if let Some(offset) = bytes.iter().position(|byte| !byte.is_ascii()) {
        return Err(CueError::NotAscii { offset });
    }
    let mut files: Vec<(usize, &[u8])> = Vec::new();
    let mut tracks: Vec<Track> = Vec::new();
    for (line, content) in (1..).zip(Lines { rest: bytes }) {
        let body = trim_start_blanks(content);
        if body.is_empty() {
            continue;
        }
        if let Some(name) = match_file(body) {
            files.push((line, name));
        } else if let Some((number, kind)) = match_track(body) {
            if files.is_empty() {
                return Err(CueError::TrackBeforeFile { line });
            }
            tracks.push(Track {
                line,
                number,
                kind: kind.to_vec(),
                indexes: Vec::new(),
            });
        } else if let Some((number, msf)) = match_index(body) {
            let Some(track) = tracks.last_mut() else {
                return Err(CueError::IndexBeforeTrack { line });
            };
            let bin_sector = msf_sector(msf).ok_or(CueError::InvalidMsf { line })?;
            track.indexes.push(Index {
                line,
                number,
                bin_sector,
            });
        } else {
            return Err(CueError::UnsupportedLine { line });
        }
    }

    let [(file_line, name)] = files.as_slice() else {
        return Err(CueError::FileCount { found: files.len() });
    };
    let plain = !name.contains(&b'/')
        && !name.contains(&b'\\')
        && !name.contains(&0)
        && *name != b"."
        && *name != b"..";
    if !plain {
        return Err(CueError::FileName { line: *file_line });
    }
    let [track] = tracks.as_slice() else {
        return Err(CueError::TrackCount {
            found: tracks.len(),
        });
    };
    if track.number != *b"01" || track.kind != b"MODE2/2352" {
        return Err(CueError::UnsupportedTrack { line: track.line });
    }
    let [index] = track.indexes.as_slice() else {
        return Err(CueError::IndexCount {
            found: track.indexes.len(),
        });
    };
    if index.number != *b"01" || index.bin_sector != 0 {
        return Err(CueError::UnsupportedIndex { line: index.line });
    }
    // The sheet is ASCII, so every byte is a char of its own.
    let bin_name = name.iter().copied().map(char::from).collect();
    Ok(CueSheet { bin_name })
}

/// Lines without their terminators: CR LF, LF or CR. A terminator at the very end does not start
/// another line.
struct Lines<'a> {
    rest: &'a [u8],
}

impl<'a> Iterator for Lines<'a> {
    type Item = &'a [u8];

    fn next(&mut self) -> Option<&'a [u8]> {
        if self.rest.is_empty() {
            return None;
        }
        let end = self
            .rest
            .iter()
            .position(|&byte| byte == b'\r' || byte == b'\n')
            .unwrap_or(self.rest.len());
        let (line, tail) = self.rest.split_at(end);
        self.rest = tail
            .strip_prefix(b"\r\n")
            .or_else(|| tail.split_first().map(|(_, after)| after))
            .unwrap_or(tail);
        Some(line)
    }
}

fn trim_start_blanks(line: &[u8]) -> &[u8] {
    let start = line
        .iter()
        .position(|&byte| byte != b' ' && byte != b'\t')
        .unwrap_or(line.len());
    line.get(start..).unwrap_or_default()
}

/// The ASCII bytes the accepted Python reader's `\s` treats as whitespace.
fn is_python_whitespace(byte: u8) -> bool {
    matches!(
        byte,
        b'\t' | b'\n' | 0x0B | 0x0C | b'\r' | 0x1C..=0x1F | b' '
    )
}

/// `FILE "([^"]+)" (BINARY)` as a full match; returns the name.
fn match_file(body: &[u8]) -> Option<&[u8]> {
    let rest = body.strip_prefix(b"FILE \"")?;
    let quote = rest.iter().position(|&byte| byte == b'"')?;
    let (name, tail) = rest.split_at(quote);
    (!name.is_empty() && tail == b"\" BINARY").then_some(name)
}

/// `TRACK ([0-9]{2}) (\S+)` as a full match; returns the number digits and the type.
fn match_track(body: &[u8]) -> Option<([u8; 2], &[u8])> {
    let rest = body.strip_prefix(b"TRACK ")?;
    let (number, rest) = two_digits(rest)?;
    let kind = rest.strip_prefix(b" ")?;
    let valid = !kind.is_empty() && !kind.iter().any(|&byte| is_python_whitespace(byte));
    valid.then_some((number, kind))
}

/// `INDEX ([0-9]{2}) ([0-9]{2}):([0-9]{2}):([0-9]{2})` as a full match; returns the number digits
/// and the minute/second/frame digit pairs.
fn match_index(body: &[u8]) -> Option<([u8; 2], [[u8; 2]; 3])> {
    let rest = body.strip_prefix(b"INDEX ")?;
    let (number, rest) = two_digits(rest)?;
    let rest = rest.strip_prefix(b" ")?;
    let (minute, rest) = two_digits(rest)?;
    let rest = rest.strip_prefix(b":")?;
    let (second, rest) = two_digits(rest)?;
    let rest = rest.strip_prefix(b":")?;
    let (frame, rest) = two_digits(rest)?;
    rest.is_empty().then_some((number, [minute, second, frame]))
}

fn two_digits(bytes: &[u8]) -> Option<([u8; 2], &[u8])> {
    let (digits, rest) = bytes.split_first_chunk::<2>()?;
    digits
        .iter()
        .all(u8::is_ascii_digit)
        .then_some((*digits, rest))
}

fn digits_value(digits: [u8; 2]) -> u32 {
    let [tens, ones] = digits.map(|digit| u32::from(digit.saturating_sub(b'0')));
    // Both values are below 10, so this is at most 99.
    tens.saturating_mul(10).saturating_add(ones)
}

/// The BIN sector `(mm * 60 + ss) * 75 + ff`, or `None` when `ss >= 60` or `ff >= 75`.
fn msf_sector([minute, second, frame]: [[u8; 2]; 3]) -> Option<u32> {
    let (minute, second, frame) = (
        digits_value(minute),
        digits_value(second),
        digits_value(frame),
    );
    if second >= SECONDS_PER_MINUTE || frame >= SECTORS_PER_SECOND {
        return None;
    }
    minute
        .checked_mul(SECONDS_PER_MINUTE)?
        .checked_add(second)?
        .checked_mul(SECTORS_PER_SECOND)?
        .checked_add(frame)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::{Lines, parse};
    use crate::error::CueError;

    fn lines(bytes: &[u8]) -> Vec<&[u8]> {
        Lines { rest: bytes }.collect()
    }

    #[test]
    fn crlf_quoted_file_with_spaces() {
        let cue=super::parse(b"FILE \"Harry Potter (USA).bin\" BINARY\r\n  TRACK 01 MODE2/2352\r\n    INDEX 01 00:00:00\r\n").unwrap();
        assert_eq!(cue.bin_name, "Harry Potter (USA).bin");
    }

    #[test]
    fn lines_keep_crlf_lf_and_cr_apart() {
        assert_eq!(lines(b""), Vec::<&[u8]>::new());
        assert_eq!(lines(b"a\r\nb\nc\rd"), [b"a", b"b", b"c", b"d"]);
        assert_eq!(lines(b"a\r\n"), [b"a"]);
        assert_eq!(lines(b"a\r\r\nb"), [&b"a"[..], b"", b"b"]);
        assert_eq!(lines(b"\n\n"), [b"", b""]);
    }

    #[test]
    fn accepted_sheet_parses() {
        let sheet =
            b"FILE \"GAME (USA).BIN\" BINARY\r\n  TRACK 01 MODE2/2352\r\n    INDEX 01 00:00:00\r\n";
        let name = parse(sheet).map(|sheet| sheet.bin_name);
        assert_eq!(name, Ok("GAME (USA).BIN".to_owned()));
    }

    #[test]
    fn whitespace_inside_track_type_is_a_syntax_error() {
        let sheet = b"FILE \"A.BIN\" BINARY\nTRACK 01 MODE2/2352\x1c\nINDEX 01 00:00:00\n";
        assert_eq!(parse(sheet), Err(CueError::UnsupportedLine { line: 2 }));
    }
}
