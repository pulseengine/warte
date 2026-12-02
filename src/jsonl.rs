//! Appending one record to a JSON-lines file. Every record goes out in a
//! single write of the whole line with its newline, on a file opened for
//! append, so concurrent writers never interleave inside a line. A
//! `writeln!` with a format argument writes the record and the newline
//! separately, and concurrent token mints split records across lines that
//! way (REQ-JSONL-001).

use std::io::Write;
use std::path::Path;

/// Append `record` and a newline to `path`, creating it; one `write_all` call.
pub fn append_line(path: &Path, record: &str) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    append_to(&mut f, record)
}

/// Append `record` and a newline to an open append-mode file in one write.
pub fn append_to(f: &mut std::fs::File, record: &str) -> std::io::Result<()> {
    let mut buf = String::with_capacity(record.len() + 1);
    buf.push_str(record);
    buf.push('\n');
    f.write_all(buf.as_bytes())
}
