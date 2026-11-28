//! The github_logins contract (REQ-AUTH-004, warte#242): the docs, the two
//! Zitadel reference actions and their published SHA-256 sums agree, and the
//! scripts never touch the identity provider's tokens.

use sha2::{Digest, Sha256};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/deploy/zitadel");
const DOC: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/docs/topics/github-logins.md");
const SCRIPTS: [&str; 2] = ["warteGithubLoginStore", "warteGithubLogins"];

fn script(name: &str) -> String {
    std::fs::read_to_string(format!("{DIR}/{name}.js")).unwrap()
}

/// The script without its comments, so a rule cannot be met by prose.
fn code(src: &str) -> String {
    let mut out = String::new();
    let mut rest = src;
    while let Some(i) = rest.find("/*") {
        out.push_str(&rest[..i]);
        rest = &rest[i + rest[i..]
            .find("*/")
            .map(|j| j + 2)
            .unwrap_or(rest.len() - i)..];
    }
    out.push_str(rest);
    out.lines()
        .map(|l| l.split("//").next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

// rivet: verifies REQ-AUTH-004
#[test]
fn the_published_sums_are_the_files_and_every_script_is_listed() {
    let doc = std::fs::read_to_string(DOC).unwrap();
    let mut files: Vec<String> = std::fs::read_dir(DIR)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    let mut expected: Vec<String> = SCRIPTS.iter().map(|s| format!("{s}.js")).collect();
    expected.sort();
    assert_eq!(
        files, expected,
        "deploy/zitadel holds exactly the documented scripts"
    );
    for s in SCRIPTS {
        let sum = hex::encode(Sha256::digest(script(s).as_bytes()));
        let row = doc
            .lines()
            .find(|l| l.contains(&format!("`{s}.js`")))
            .unwrap_or_else(|| panic!("{s}.js has no row in the docs"));
        assert!(
            row.contains(&sum),
            "{s}.js changed: its SHA-256 is now {sum}; update the docs"
        );
    }
}

// rivet: verifies REQ-AUTH-004
#[test]
fn each_action_is_named_like_its_file_and_keeps_to_the_contract() {
    for s in SCRIPTS {
        let c = code(&script(s));
        assert!(
            c.contains(&format!("function {s}(ctx, api)")),
            "{s}: Zitadel calls the function named like the action"
        );
        assert!(
            c.contains("\"github_login:\""),
            "{s}: the metadata key prefix"
        );
        for token in [
            "accessToken",
            "refreshToken",
            "idToken",
            "claimsJSON",
            "getClaim(",
        ] {
            assert!(
                !c.contains(token),
                "{s} reads {token}: the provider's tokens are never used"
            );
        }
    }
    let store = code(&script("warteGithubLoginStore"));
    assert!(
        store.contains("appendMetadataRaw("),
        "the login is stored raw, as the deployer writes it"
    );
    assert!(
        store.contains("html_url"),
        "the host comes from the profile URL"
    );
    let claim = code(&script("warteGithubLogins"));
    assert!(claim.contains("setClaim(\"github_logins\""));
    assert!(
        claim.contains("getMetadata()") && !claim.contains("providerInfo"),
        "the claim reads metadata only"
    );
    assert!(
        claim.contains("String(e.value)"),
        "a login of digits only is still a string"
    );
}

// rivet: verifies REQ-AUTH-004
#[test]
fn the_docs_state_the_claim_the_keys_and_manual_linking() {
    let doc = std::fs::read_to_string(DOC).unwrap();
    for must in [
        "\"github_logins\"",
        "`github_login:<host>`",
        "Never** a GitHub access token",
        "\"isCreationAllowed\": false",
        "AUTO_LINKING_OPTION_UNSPECIFIED",
        "sign-in and roles keep working when\nGitHub is down",
    ] {
        assert!(doc.contains(must), "the docs must say {must:?}");
    }
}
