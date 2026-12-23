//! The file in a web form (`multipart/form-data`): the field `file`, and no other

use crate::transport::rest::server::file_routes::FileRefusal;
use core::ops::Range;

const FIELD: &str = "file";
/// The longest boundary a form may name
const LONGEST_BOUNDARY: usize = 200;

/// Cuts `body` down to the content of the field `file`, the first one if there are more. `content_type` names the boundary
pub(crate) fn keep_the_file(content_type: &str, body: &mut Vec<u8>) -> Result<(), FileRefusal> {
    let file = find_file(content_type, body)?;
    body.truncate(file.end);
    body.drain(..file.start);
    Ok(())
}

fn find_file(content_type: &str, body: &[u8]) -> Result<Range<usize>, FileRefusal> {
    let boundary = content_type
        .split(';')
        .filter_map(|parameter| parameter.trim().split_once('='))
        .find(|(name, _)| name.eq_ignore_ascii_case("boundary"))
        .map(|(_, value)| value.trim_matches('"'))
        .filter(|value| !value.is_empty() && value.len() <= LONGEST_BOUNDARY)
        .ok_or(FileRefusal::FormBroken)?;
    // Between two parts. The first one may stand at the very start, without the line end
    let delimiter = ["\r\n--", boundary].concat().into_bytes();
    let mut at = if body.starts_with(&delimiter[2..]) {
        delimiter.len() - 2
    } else {
        find(body, 0, &delimiter).ok_or(FileRefusal::FormBroken)? + delimiter.len()
    };
    let mut file = None;
    while !body[at..].starts_with(b"--") {
        // The headers end with an empty line, and there may be none
        let headers_end = find(body, at, b"\r\n\r\n").ok_or(FileRefusal::FormBroken)?;
        let start = headers_end + 4;
        let end = find(body, start, &delimiter).ok_or(FileRefusal::FormBroken)?;
        if !is_the_file(&body[at..headers_end]) {
            return Err(FileRefusal::FormNotSupported);
        }
        file.get_or_insert(start..end);
        at = end + delimiter.len();
    }
    file.ok_or(FileRefusal::FormNotSupported)
}

/// Whether these headers of a part name the field `file`
fn is_the_file(headers: &[u8]) -> bool {
    String::from_utf8_lossy(headers).split("\r\n").any(|line| {
        line.split_once(':').is_some_and(|(header, value)| {
            header.trim().eq_ignore_ascii_case("content-disposition")
                && value
                    .split(';')
                    .filter_map(|parameter| parameter.trim().split_once('='))
                    .any(|(name, value)| name == "name" && value.trim_matches('"') == FIELD)
        })
    })
}

fn find(body: &[u8], from: usize, wanted: &[u8]) -> Option<usize> {
    body.get(from..)?
        .windows(wanted.len())
        .position(|window| window == wanted)
        .map(|at| from + at)
}
