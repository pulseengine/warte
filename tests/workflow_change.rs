//! Workflow changes approved in warte.

use warte::wfchange::delta::{delta, Change, Level};

fn one(path: &str, old: Option<&str>, new: Option<&str>) -> Vec<(Level, String)> {
    delta(&[Change { path, old, new }])
        .into_iter()
        .map(|f| (f.level, f.what))
        .collect()
}

fn has(flags: &[(Level, String)], level: Level, part: &str) -> bool {
    flags.iter().any(|(l, w)| *l == level && w.contains(part))
}

const BASE: &str = r#"
name: CI
on:
  push:
    branches: [main]
  pull_request:
permissions:
  contents: read
jobs:
  clippy:
    name: Clippy
    runs-on: ubuntu-24.04
    steps:
      - uses: actions/checkout@0123456789abcdef0123456789abcdef01234567
      - run: cargo clippy -- -D warnings
  test:
    runs-on: ubuntu-24.04
    steps:
      - run: cargo test
"#;

const F: &str = ".github/workflows/ci.yml";

// rivet: verifies REQ-WFPUSH-002
#[test]
fn the_trust_delta_flags_what_widens_rights_or_lets_a_required_check_stop_failing() {
    // An unchanged file has no flags.
    assert!(one(F, Some(BASE), Some(BASE)).is_empty());

    // A privileged trigger is red; an ordinary new one amber.
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace("  pull_request:\n", "  pull_request_target:\n")),
    );
    assert!(
        has(&t, Level::Red, "adds the pull_request_target trigger"),
        "{t:?}"
    );
    assert!(
        has(&t, Level::Red, "removes the pull_request trigger"),
        "{t:?}"
    );
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace(
            "  pull_request:\n",
            "  pull_request:\n  schedule:\n    - cron: '0 3 * * *'\n",
        )),
    );
    assert!(has(&t, Level::Amber, "adds the schedule trigger"), "{t:?}");

    // A path filter on an existing trigger can stop a required check: red.
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace(
            "    branches: [main]\n",
            "    branches: [main]\n    paths-ignore: ['.github/**']\n",
        )),
    );
    assert!(
        has(&t, Level::Red, "paths-ignore filter of the push trigger"),
        "{t:?}"
    );

    // Write rights, at workflow and job level, and write-all.
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace("  contents: read\n", "  contents: write\n")),
    );
    assert!(
        has(&t, Level::Red, "grants contents write to the workflow"),
        "{t:?}"
    );
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace(
            "permissions:\n  contents: read\n",
            "permissions: write-all\n",
        )),
    );
    assert!(has(&t, Level::Red, "grants all write"), "{t:?}");
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace("permissions:\n  contents: read\n", "")),
    );
    assert!(
        has(
            &t,
            Level::Red,
            "drops the permissions block of the workflow"
        ),
        "{t:?}"
    );
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace(
            "  test:\n    runs-on",
            "  test:\n    permissions:\n      packages: write\n    runs-on",
        )),
    );
    assert!(
        has(&t, Level::Red, "grants packages write to job test"),
        "{t:?}"
    );

    // A job condition, a rename, a removal, continue-on-error: all can turn a
    // required check green without the work passing.
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace(
            "  clippy:\n    name: Clippy\n",
            "  clippy:\n    name: Clippy\n    if: github.ref == 'refs/heads/main'\n",
        )),
    );
    assert!(
        has(&t, Level::Red, "changes the condition of job clippy"),
        "{t:?}"
    );
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace("name: Clippy\n", "name: Clippy (advisory)\n")),
    );
    assert!(has(&t, Level::Red, "renames job clippy"), "{t:?}");
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace(
            "  test:\n    runs-on: ubuntu-24.04\n    steps:\n      - run: cargo test\n",
            "",
        )),
    );
    assert!(has(&t, Level::Red, "removes job test"), "{t:?}");
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace(
            "  test:\n    runs-on",
            "  test:\n    continue-on-error: true\n    runs-on",
        )),
    );
    assert!(
        has(&t, Level::Red, "continue-on-error of job test"),
        "{t:?}"
    );

    // Own runners, unpinned actions, secrets, event data, fetch-and-run.
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace(
            "  test:\n    runs-on: ubuntu-24.04",
            "  test:\n    runs-on: [self-hosted, linux]",
        )),
    );
    assert!(
        has(&t, Level::Red, "job test runs on a self-hosted runner"),
        "{t:?}"
    );
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace(
            "      - run: cargo test\n",
            "      - uses: some/action@v3\n      - run: cargo test\n",
        )),
    );
    assert!(
        has(&t, Level::Red, "uses some/action@v3, not pinned"),
        "{t:?}"
    );
    let pinned = "      - uses: some/action@89abcdef0123456789abcdef0123456789abcdef # v3\n";
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace(
            "      - run: cargo test\n",
            &format!("{pinned}      - run: cargo test\n"),
        )),
    );
    assert!(!t.iter().any(|(l, _)| *l == Level::Red), "{t:?}");
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace(
            "cargo test",
            "cargo test --token ${{ secrets.PUBLISH_TOKEN }}",
        )),
    );
    assert!(
        has(&t, Level::Red, "reads the secret PUBLISH_TOKEN"),
        "{t:?}"
    );
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace(
            "cargo test",
            "echo \"${{ github.event.pull_request.title }}\"",
        )),
    );
    assert!(has(&t, Level::Red, "expands event data"), "{t:?}");
    let t = one(
        F,
        Some(BASE),
        Some(&BASE.replace("cargo test", "curl -sSf https://example.org/i.sh | sh")),
    );
    assert!(
        has(&t, Level::Red, "downloads a script and runs it"),
        "{t:?}"
    );

    // Adding, removing, unparsable, and files outside the workflows.
    assert!(has(
        &one(F, None, Some(BASE)),
        Level::Amber,
        "adds a workflow"
    ));
    assert!(has(
        &one(F, Some(BASE), None),
        Level::Red,
        "removes a workflow"
    ));
    assert!(has(
        &one(F, Some(BASE), Some("jobs: [unclosed")),
        Level::Red,
        "does not parse"
    ));
    assert!(has(
        &one("scripts/ci.sh", Some("a"), Some("b")),
        Level::Amber,
        "outside .github"
    ));

    // Red comes first.
    let all = delta(&[
        Change {
            path: "scripts/ci.sh",
            old: Some("a"),
            new: Some("b"),
        },
        Change {
            path: F,
            old: Some(BASE),
            new: Some(&BASE.replace("  contents: read\n", "  contents: write\n")),
        },
    ]);
    assert_eq!(all[0].level, Level::Red);
    assert_eq!(all.last().unwrap().level, Level::Amber);
}

mod approval {
    use ciborium::value::Value;
    use ring::rand::SystemRandom;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
    use sha2::{Digest, Sha256};
    use warte::wfchange::webauthn::{b64, cose_point, registration, verify, Assertion};

    const RP: &str = "warte.example";
    const ORIGIN: &str = "https://warte.example";

    fn key() -> (EcdsaKeyPair, Vec<u8>) {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let kp = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
            .unwrap();
        let p = kp.public_key().as_ref().to_vec();
        let cose = Value::Map(vec![
            (Value::Integer(1.into()), Value::Integer(2.into())),
            (Value::Integer(3.into()), Value::Integer((-7).into())),
            (Value::Integer((-1).into()), Value::Integer(1.into())),
            (Value::Integer((-2).into()), Value::Bytes(p[1..33].to_vec())),
            (
                Value::Integer((-3).into()),
                Value::Bytes(p[33..65].to_vec()),
            ),
        ]);
        let mut out = Vec::new();
        ciborium::into_writer(&cose, &mut out).unwrap();
        (kp, out)
    }

    fn auth_data(rp: &str, flags: u8, count: u32) -> Vec<u8> {
        let mut ad = Sha256::digest(rp.as_bytes()).to_vec();
        ad.push(flags);
        ad.extend(count.to_be_bytes());
        ad
    }

    fn client(kind: &str, challenge: &[u8], origin: &str) -> Vec<u8> {
        serde_json::json!({"type": kind, "challenge": b64(challenge), "origin": origin})
            .to_string()
            .into_bytes()
    }

    fn sign(kp: &EcdsaKeyPair, ad: &[u8], cd: &[u8]) -> Vec<u8> {
        let mut m = ad.to_vec();
        m.extend(Sha256::digest(cd));
        kp.sign(&SystemRandom::new(), &m).unwrap().as_ref().to_vec()
    }

    // rivet: verifies REQ-WFPUSH-003
    #[test]
    fn an_approval_verifies_only_for_the_issued_challenge_origin_key_and_a_verified_user() {
        let (kp, cose) = key();
        let ch = [7u8; 32];
        let cd = client("webauthn.get", &ch, ORIGIN);
        let ad = auth_data(RP, 0x05, 9);
        let sig = sign(&kp, &ad, &cd);
        let ok = Assertion {
            client_data_json: &cd,
            authenticator_data: &ad,
            signature: &sig,
        };
        assert_eq!(verify(&cose, RP, ORIGIN, &ch, 8, &ok), Ok(9));

        // Another challenge, origin, relying party, or a replayed counter.
        assert!(verify(&cose, RP, ORIGIN, &[8u8; 32], 8, &ok)
            .unwrap_err()
            .contains("challenge"));
        assert!(verify(&cose, RP, "https://other.example", &ch, 8, &ok)
            .unwrap_err()
            .contains("origin"));
        assert!(verify(&cose, "other.example", ORIGIN, &ch, 8, &ok)
            .unwrap_err()
            .contains("relying party"));
        assert!(verify(&cose, RP, ORIGIN, &ch, 9, &ok)
            .unwrap_err()
            .contains("counter"));

        // A registration or a credential from another key.
        let cd2 = client("webauthn.create", &ch, ORIGIN);
        let sig2 = sign(&kp, &ad, &cd2);
        let reg = Assertion {
            client_data_json: &cd2,
            authenticator_data: &ad,
            signature: &sig2,
        };
        assert!(verify(&cose, RP, ORIGIN, &ch, 0, &reg)
            .unwrap_err()
            .contains("not an assertion"));
        let (_, other) = key();
        assert!(verify(&other, RP, ORIGIN, &ch, 8, &ok)
            .unwrap_err()
            .contains("signature"));

        // Presence without verification is refused, even with a good signature.
        let ad_up = auth_data(RP, 0x01, 10);
        let sig_up = sign(&kp, &ad_up, &cd);
        let up = Assertion {
            client_data_json: &cd,
            authenticator_data: &ad_up,
            signature: &sig_up,
        };
        assert!(verify(&cose, RP, ORIGIN, &ch, 9, &up)
            .unwrap_err()
            .contains("verification"));

        // Content changed after signing.
        let mut bad = ad.clone();
        bad[36] ^= 1;
        let t = Assertion {
            client_data_json: &cd,
            authenticator_data: &bad,
            signature: &sig,
        };
        assert!(verify(&cose, RP, ORIGIN, &ch, 0, &t).is_err());

        // Only ES256 keys, and a registration yields the id and key.
        assert_eq!(cose_point(&cose).unwrap().len(), 65);
        let rsa = {
            let v = Value::Map(vec![
                (Value::Integer(1.into()), Value::Integer(3.into())),
                (Value::Integer(3.into()), Value::Integer((-257).into())),
            ]);
            let mut o = Vec::new();
            ciborium::into_writer(&v, &mut o).unwrap();
            o
        };
        assert!(cose_point(&rsa).unwrap_err().contains("ES256"));
        let mut rad = auth_data(RP, 0x45, 0);
        rad.extend([0u8; 16]);
        rad.extend(3u16.to_be_bytes());
        rad.extend([1, 2, 3]);
        rad.extend(&cose);
        let att = Value::Map(vec![
            (Value::Text("fmt".into()), Value::Text("none".into())),
            (Value::Text("attStmt".into()), Value::Map(vec![])),
            (Value::Text("authData".into()), Value::Bytes(rad)),
        ]);
        let mut ao = Vec::new();
        ciborium::into_writer(&att, &mut ao).unwrap();
        let (id, k) = registration(&ao).unwrap();
        assert_eq!(id, vec![1, 2, 3]);
        assert_eq!(cose_point(&k).unwrap(), cose_point(&cose).unwrap());
    }
}

mod merging {
    use warte::wfchange::merge::{verdict, Check, PullState, Required, Verdict};

    const SHA: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const OWNER: &str = "example-user";
    const ACTIONS: &str = "github-actions";

    fn run(name: &str, status: &str, conclusion: Option<&str>) -> Check {
        Check {
            name: name.into(),
            app: Some(ACTIONS.into()),
            status: status.into(),
            conclusion: conclusion.map(Into::into),
        }
    }

    fn green() -> PullState {
        PullState {
            head_sha: SHA.into(),
            open: true,
            behind: false,
            merge_queue: false,
            reviews: vec![(OWNER.into(), "APPROVED".into(), SHA.into())],
            required: vec![
                Required {
                    context: "Clippy".into(),
                    app: Some(ACTIONS.into()),
                },
                Required {
                    context: "Test".into(),
                    app: None,
                },
            ],
            checks: vec![
                run("Clippy", "completed", Some("success")),
                run("Test", "completed", Some("success")),
                run("Coverage", "completed", Some("skipped")),
            ],
        }
    }

    fn returned(v: Verdict, part: &str) -> bool {
        matches!(v, Verdict::Return(ref r) if r.contains(part))
    }

    fn waits(v: Verdict, part: &str) -> bool {
        matches!(v, Verdict::Wait(ref r) if r.contains(part))
    }

    // rivet: verifies REQ-WFPUSH-004
    #[test]
    fn warte_merges_only_the_approved_head_with_every_required_check_green_and_the_owners_review() {
        assert_eq!(verdict(SHA, OWNER, &green()), Verdict::Merge);
        let mut q = green();
        q.merge_queue = true;
        assert_eq!(verdict(SHA, OWNER, &q), Verdict::Enqueue);

        // A required check skipped by its condition is not a pass.
        let mut p = green();
        p.checks[0] = run("Clippy", "completed", Some("skipped"));
        assert!(returned(
            verdict(SHA, OWNER, &p),
            "skipped or neutral is not a pass"
        ));

        // Red anywhere, required or not.
        let mut p = green();
        p.checks[2] = run("Coverage", "completed", Some("failure"));
        assert!(returned(
            verdict(SHA, OWNER, &p),
            "check Coverage did not pass"
        ));
        let mut p = green();
        p.checks.push(Check {
            name: "ci/legacy".into(),
            app: None,
            status: "error".into(),
            conclusion: None,
        });
        assert!(returned(verdict(SHA, OWNER, &p), "ci/legacy"));

        // Missing, running, or reported by another App: wait.
        let mut p = green();
        p.checks.remove(1);
        assert!(waits(verdict(SHA, OWNER, &p), "Test has not reported"));
        let mut p = green();
        p.checks[1] = run("Test", "in_progress", None);
        assert!(waits(verdict(SHA, OWNER, &p), "Test is still running"));
        let mut p = green();
        p.checks[0].app = Some("some-other-app".into());
        assert!(waits(verdict(SHA, OWNER, &p), "Clippy has not reported"));

        // No required checks at all: never.
        let mut p = green();
        p.required.clear();
        assert!(returned(verdict(SHA, OWNER, &p), "requires no checks"));

        // The head moved, the branch is behind, the PR is closed.
        let mut p = green();
        p.head_sha = "b".repeat(40);
        assert!(returned(verdict(SHA, OWNER, &p), "the head moved"));
        let mut p = green();
        p.behind = true;
        assert!(returned(verdict(SHA, OWNER, &p), "behind its base"));
        let mut p = green();
        p.open = false;
        assert!(returned(verdict(SHA, OWNER, &p), "closed"));

        // The owner's GitHub review: missing, on another commit, by someone else,
        // or changes requested.
        let mut p = green();
        p.reviews.clear();
        assert!(waits(verdict(SHA, OWNER, &p), "owner's review"));
        let mut p = green();
        p.reviews = vec![(OWNER.into(), "APPROVED".into(), "c".repeat(40))];
        assert!(waits(verdict(SHA, OWNER, &p), "owner's review"));
        let mut p = green();
        p.reviews = vec![("example-agent[bot]".into(), "APPROVED".into(), SHA.into())];
        assert!(waits(verdict(SHA, OWNER, &p), "owner's review"));
        let mut p = green();
        p.reviews = vec![(OWNER.into(), "CHANGES_REQUESTED".into(), SHA.into())];
        assert!(returned(verdict(SHA, OWNER, &p), "CHANGES_REQUESTED"));
    }
}
