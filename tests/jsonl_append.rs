//! Concurrent appends to a JSON-lines file never split a record
//! (REQ-JSONL-001): 16 threads each append 400 records of about 1 KiB,
//! opening the file per record as the token audit does per mint.

use std::collections::HashSet;

// rivet: verifies REQ-JSONL-001
#[test]
fn concurrent_appends_keep_every_record_on_its_own_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("audit.jsonl");
    let threads = 16;
    let per = 400;
    let pad = "x".repeat(1000);
    std::thread::scope(|s| {
        for t in 0..threads {
            let (path, pad) = (&path, &pad);
            s.spawn(move || {
                for i in 0..per {
                    let rec = serde_json::json!({"agent": format!("agent{t}"), "i": i, "pad": pad});
                    warte::jsonl::append_line(path, &rec.to_string()).unwrap();
                }
            });
        }
    });
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.ends_with('\n'));
    let mut seen = HashSet::new();
    let mut bad = 0;
    for line in text.lines() {
        match serde_json::from_str::<serde_json::Value>(line) {
            Ok(v) => {
                assert!(
                    seen.insert((v["agent"].to_string(), v["i"].as_i64())),
                    "duplicate {line:.60}"
                );
            }
            Err(_) => bad += 1,
        }
    }
    assert_eq!(bad, 0, "{bad} lines are not one whole record");
    assert_eq!(seen.len(), threads * per);
}
