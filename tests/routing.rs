//! Red-run routing stays read-only on repositories (REQ-ROUTE-004).

/// The request verbs a source sends, other than GET: reqwest's builder
/// methods and an explicit method.
fn writes(src: &str) -> Vec<&'static str> {
    [
        ".post(",
        ".put(",
        ".patch(",
        ".delete(",
        "Method::",
        ".request(",
    ]
    .into_iter()
    .filter(|v| src.contains(v))
    .collect()
}

// rivet: verifies REQ-ROUTE-004
#[test]
fn the_routing_pass_sends_only_gets_to_github() {
    let src = std::fs::read_to_string("src/routing/run.rs").unwrap();
    assert!(src.contains(".get("), "the pass reads GitHub");
    assert_eq!(writes(&src), Vec::<&str>::new());
    let pure = std::fs::read_to_string("src/routing/mod.rs").unwrap();
    assert!(!pure.contains("reqwest"), "the pure part makes no requests");
    // negative control: a planted write is caught
    assert_eq!(writes("http.post(url)"), vec![".post("]);
    assert_eq!(
        writes("http.request(Method::PATCH, url)"),
        vec!["Method::", ".request("]
    );
}

// rivet: verifies REQ-ROUTE-004
#[test]
fn the_routing_token_asks_for_read_only() {
    let p = warte::ghtoken::routing_permissions();
    assert_eq!(
        p.keys().map(String::as_str).collect::<Vec<_>>(),
        ["actions", "checks", "pull_requests"]
    );
    assert!(p.values().all(|v| v == "read"));
    // a grant above read is refused
    let mut more = p.clone();
    more.insert("contents".into(), "write".into());
    assert!(warte::ghtoken::grants_more(&p, &more));
    assert!(!warte::ghtoken::grants_more(&p, &p));
}
