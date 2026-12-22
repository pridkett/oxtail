use std::io::{self, BufRead};

/// Decode one raw line: drop the line ending and replace invalid UTF-8
/// instead of failing, since logs often contain stray bytes.
pub fn decode_line(raw: &[u8]) -> String {
    let raw = raw.strip_suffix(b"\n").unwrap_or(raw);
    let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
    String::from_utf8_lossy(raw).into_owned()
}

/// Call `on_line` for every line until EOF, or until it returns false.
pub fn for_each_line(
    mut reader: impl BufRead,
    mut on_line: impl FnMut(String) -> bool,
) -> io::Result<()> {
    let mut raw = Vec::new();
    while reader.read_until(b'\n', &mut raw)? > 0 {
        if !on_line(decode_line(&raw)) {
            break;
        }
        raw.clear();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_going_past_invalid_utf8() {
        let mut lines = Vec::new();
        for_each_line(&b"one\r\nb\xffd\nlast"[..], |l| {
            lines.push(l);
            true
        })
        .unwrap();
        assert_eq!(lines, ["one", "b\u{fffd}d", "last"]);
    }
}
