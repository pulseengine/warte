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
            merged: false,
            merged_by: None,
            base_changed: false,
            conflicts: false,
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
        // merged already: recorded, but only for the approved commit and base
        p.merged = true;
        assert_eq!(verdict(SHA, OWNER, &p), Verdict::Merged);
        p.base_changed = true;
        assert!(returned(verdict(SHA, OWNER, &p), "not as approved"));
        p.base_changed = false;
        p.head_sha = "f".repeat(40);
        assert!(returned(verdict(SHA, OWNER, &p), "not as approved"));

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

mod bundles {
    use std::path::Path;
    use std::process::Command;
    use warte::wfchange::git::{delta_of, Base, Scratch};

    fn git(dir: &Path, args: &[&str]) -> String {
        let o = Command::new("git")
            .current_dir(dir)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("HOME", dir)
            .env("GIT_AUTHOR_NAME", "example-agent")
            .env("GIT_AUTHOR_EMAIL", "agent@example.org")
            .env("GIT_COMMITTER_NAME", "example-agent")
            .env("GIT_COMMITTER_EMAIL", "agent@example.org")
            .args(args)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    fn keygen(dir: &Path, name: &str) -> (String, String) {
        let k = dir.join(name);
        let o = Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-C", name, "-f"])
            .arg(&k)
            .output()
            .unwrap();
        assert!(o.status.success());
        let public = std::fs::read_to_string(k.with_extension("pub")).unwrap();
        (k.display().to_string(), public.trim().to_string())
    }

    const CI: &str = "on: [push]\njobs:\n  test:\n    runs-on: ubuntu-24.04\n    steps:\n      - run: cargo test\n";

    // rivet: verifies REQ-WFPUSH-001
    #[test]
    fn warte_reads_a_bundle_only_as_one_signed_commit_on_the_base_and_computes_the_delta_itself() {
        let t = tempfile::tempdir().unwrap();
        let src = t.path().join("src");
        std::fs::create_dir_all(src.join(".github/workflows")).unwrap();
        git(&src, &["init", "-q", "-b", "main"]);
        std::fs::write(src.join(".github/workflows/ci.yml"), CI).unwrap();
        git(&src, &["add", "-A"]);
        git(&src, &["commit", "-q", "-m", "base"]);
        let base = git(&src, &["rev-parse", "HEAD"]);
        let (key, public) = keygen(t.path(), "agent");
        let (other, _) = keygen(t.path(), "other");
        let signers = t.path().join("allowed_signers");
        std::fs::write(&signers, format!("agent@example.org {public}\n")).unwrap();

        let commit = |msg: &str, sign_with: Option<&str>, body: &str| -> Vec<u8> {
            git(&src, &["checkout", "-q", "-B", "wf", &base]);
            std::fs::write(src.join(".github/workflows/ci.yml"), body).unwrap();
            git(&src, &["add", "-A"]);
            match sign_with {
                Some(k) => {
                    let sk = format!("user.signingkey={k}");
                    git(
                        &src,
                        &[
                            "-c",
                            "gpg.format=ssh",
                            "-c",
                            &sk,
                            "commit",
                            "-q",
                            "-S",
                            "-m",
                            msg,
                        ],
                    );
                }
                None => {
                    git(&src, &["commit", "-q", "-m", msg]);
                }
            }
            let b = t.path().join(format!("{msg}.bundle"));
            git(
                &src,
                &[
                    "bundle",
                    "create",
                    "-q",
                    b.to_str().unwrap(),
                    &format!("{base}..wf"),
                ],
            );
            std::fs::read(b).unwrap()
        };
        let scratch = |n: &str| Scratch::new(&t.path().join(format!("scratch-{n}"))).unwrap();
        let widened = CI.replace("on: [push]", "on: [push]\npermissions: write-all");

        // A signed commit: analysed, with warte's own delta.
        let ok = commit("ok", Some(&key), &widened);
        let a = scratch("ok")
            .analyse(Base::LocalForTests(&src), &base, &ok, &signers)
            .unwrap();
        assert_eq!(a.head_sha, git(&src, &["rev-parse", "wf"]));
        assert_eq!(a.files.len(), 1);
        assert!(a.workflow_lines >= 1);
        assert!(a.diff.contains("write-all"));
        assert!(delta_of(&a)
            .iter()
            .any(|f| f.what.contains("grants all write")));

        // A moved file is listed under its old and its new path.
        git(&src, &["checkout", "-q", "-B", "wf", &base]);
        std::fs::create_dir_all(src.join("docs")).unwrap();
        git(&src, &["mv", ".github/workflows/ci.yml", "docs/ci.yml"]);
        std::fs::write(src.join(".github/workflows/pr\u{fc}fung.yml"), CI).unwrap();
        git(&src, &["add", "-A"]);
        let sk = format!("user.signingkey={key}");
        git(
            &src,
            &[
                "-c",
                "gpg.format=ssh",
                "-c",
                &sk,
                "commit",
                "-q",
                "-S",
                "-m",
                "move",
            ],
        );
        let b = t.path().join("move.bundle");
        let range = format!("{base}..wf");
        git(
            &src,
            &["bundle", "create", "-q", b.to_str().unwrap(), &range],
        );
        let a = scratch("m")
            .analyse(
                Base::LocalForTests(&src),
                &base,
                &std::fs::read(&b).unwrap(),
                &signers,
            )
            .unwrap();
        let listed: Vec<(&str, bool, bool)> = a
            .files
            .iter()
            .map(|(p, old, new)| (p.as_str(), old.is_some(), new.is_some()))
            .collect();
        assert_eq!(
            listed,
            [
                (".github/workflows/ci.yml", true, false),
                (".github/workflows/pr\u{fc}fung.yml", false, true),
                ("docs/ci.yml", false, true)
            ]
        );
        assert_eq!(a.workflow_lines, 2 * CI.lines().count());

        // A file that cannot be read is flagged red.
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            git(&src, &["checkout", "-q", "-B", "wf", &base]);
            let blob = |body: &str| {
                std::fs::write(t.path().join("blob"), body).unwrap();
                let f = t.path().join("blob");
                git(&src, &["hash-object", "-w", f.to_str().unwrap()])
            };
            for (body, name) in [
                (widened.as_str(), &b".github/workflows/x\xff.yml"[..]),
                (CI, ".github/workflows/x\u{fffd}.yml".as_bytes()),
            ] {
                let mut entry = format!("100644,{},", blob(body)).into_bytes();
                entry.extend_from_slice(name);
                let o = Command::new("git")
                    .current_dir(&src)
                    .args(["update-index", "--add", "--cacheinfo"])
                    .arg(std::ffi::OsStr::from_bytes(&entry))
                    .output()
                    .unwrap();
                assert!(o.status.success(), "{o:?}");
            }
            git(
                &src,
                &[
                    "-c",
                    "gpg.format=ssh",
                    "-c",
                    &sk,
                    "commit",
                    "-q",
                    "-S",
                    "-m",
                    "name",
                ],
            );
            let b = t.path().join("name.bundle");
            git(
                &src,
                &["bundle", "create", "-q", b.to_str().unwrap(), &range],
            );
            let a = scratch("n")
                .analyse(
                    Base::LocalForTests(&src),
                    &base,
                    &std::fs::read(&b).unwrap(),
                    &signers,
                )
                .unwrap();
            assert_eq!(a.files.len(), 2);
            let red = delta_of(&a)
                .into_iter()
                .filter(|f| f.what.contains("cannot be read"))
                .count();
            assert_eq!(red, 1, "{:?}", delta_of(&a));
            git(&src, &["reset", "-q", "--hard", &base]);
        }

        // Unsigned, or signed by a key not in the list.
        let unsigned = commit("unsigned", None, &widened);
        let e = scratch("u")
            .analyse(Base::LocalForTests(&src), &base, &unsigned, &signers)
            .unwrap_err();
        assert!(e.contains("not signed by an allowed signer"), "{e}");
        let stranger = commit("stranger", Some(&other), &widened);
        let e = scratch("s")
            .analyse(Base::LocalForTests(&src), &base, &stranger, &signers)
            .unwrap_err();
        assert!(e.contains("not signed by an allowed signer"), "{e}");

        // Two commits, or a bundle on another base.
        git(&src, &["checkout", "-q", "-B", "wf", &base]);
        std::fs::write(src.join("a"), "1").unwrap();
        git(&src, &["add", "-A"]);
        git(&src, &["commit", "-q", "-m", "one"]);
        std::fs::write(src.join("a"), "2").unwrap();
        git(&src, &["add", "-A"]);
        let sk = format!("user.signingkey={key}");
        git(
            &src,
            &[
                "-c",
                "gpg.format=ssh",
                "-c",
                &sk,
                "commit",
                "-q",
                "-S",
                "-m",
                "two",
            ],
        );
        let b = t.path().join("two.bundle");
        git(
            &src,
            &[
                "bundle",
                "create",
                "-q",
                b.to_str().unwrap(),
                &format!("{base}..wf"),
            ],
        );
        let e = scratch("2")
            .analyse(
                Base::LocalForTests(&src),
                &base,
                &std::fs::read(&b).unwrap(),
                &signers,
            )
            .unwrap_err();
        assert!(e.contains("one commit on top of the base"), "{e}");
        let first = git(&src, &["rev-parse", "wf~1"]);
        let e = scratch("b")
            .analyse(Base::LocalForTests(&src), &first, &ok, &signers)
            .unwrap_err();
        assert!(
            e.contains("does not apply") || e.contains("one commit"),
            "{e}"
        );

        // Not a bundle, a short base, an http base.
        assert!(scratch("x")
            .analyse(Base::LocalForTests(&src), &base, b"junk", &signers)
            .is_err());
        assert!(scratch("y")
            .analyse(Base::LocalForTests(&src), "abc", &ok, &signers)
            .is_err());
        assert!(scratch("z")
            .analyse(
                Base::Https("http://example.org/r.git"),
                &base,
                &ok,
                &signers
            )
            .is_err());
    }
}

mod flow {
    use axum::{
        extract::{Path, State},
        http::{HeaderMap, StatusCode},
        response::{IntoResponse, Response},
        routing::{delete, get, post},
        Json, Router,
    };
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine as _;
    use ciborium::value::Value as Cbor;
    use ring::rand::SystemRandom;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
    use serde_json::{json, Value};
    use sha2::{Digest, Sha256};
    use std::sync::{Arc, Mutex};
    use warte::wfchange::routes::{approve_inner, Approve};
    use warte::wfchange::store::{self, chain, NewItem};
    use warte::wfchange::webauthn::b64;

    const PK8: &[u8] = include_bytes!("fixtures/oidc-test-rsa.pk8");
    const BASE: &str = "1111111111111111111111111111111111111111";
    const HEAD: &str = "2222222222222222222222222222222222222222";
    const RP: &str = "warte.example";
    const ORIGIN: &str = "https://warte.example";

    #[derive(Default)]
    struct Gh {
        asked: Vec<Value>,
        revoked: Vec<String>,
        minted: u32,
        /// Every other read: path and page -> the answer; anything else is 500.
        pages: std::collections::HashMap<String, Value>,
        /// The token each of those reads carried.
        carried: Vec<Option<String>>,
        /// Each merge warte asked for: a merge call, or the queue's.
        merges: Vec<String>,
        /// What a read answers once a merge was asked for.
        after_merge: Option<(String, Value)>,
        /// GitHub refuses those reads when they carry a token.
        refuse_token: bool,
    }

    #[derive(Clone)]
    struct Mock(Arc<Mutex<Gh>>);

    async fn access_tokens(State(m): State<Mock>, Json(body): Json<Value>) -> Response {
        let mut g = m.0.lock().unwrap();
        g.minted += 1;
        g.asked.push(body.clone());
        (
            StatusCode::CREATED,
            Json(
                json!({"token": format!("ghs_wf{}", g.minted), "expires_at": "2099-01-01T00:00:00Z", "permissions": body["permissions"]}),
            ),
        )
            .into_response()
    }

    async fn revoke(State(m): State<Mock>, h: HeaderMap) -> Response {
        let t = h["authorization"]
            .to_str()
            .unwrap()
            .trim_start_matches("Bearer ")
            .to_string();
        m.0.lock().unwrap().revoked.push(t);
        StatusCode::NO_CONTENT.into_response()
    }

    async fn repo(Path((_o, n)): Path<(String, String)>) -> Response {
        Json(json!({"private": n == "secret", "default_branch": "main"})).into_response()
    }

    async fn other(State(m): State<Mock>, h: HeaderMap, uri: axum::http::Uri) -> Response {
        let mut g = m.0.lock().unwrap();
        let token = h
            .get("authorization")
            .map(|v| v.to_str().unwrap().to_string());
        g.carried.push(token.clone());
        if uri.path().ends_with("/merge") || uri.path() == "/graphql" {
            g.merges.push(uri.path().to_string());
            if let Some((k, v)) = g.after_merge.take() {
                g.pages.insert(k, v);
            }
        }
        if g.refuse_token && token.is_some() {
            return StatusCode::FORBIDDEN.into_response();
        }
        let page = uri
            .query()
            .unwrap_or("")
            .split('&')
            .find_map(|q| q.strip_prefix("page="))
            .unwrap_or("1");
        let key = format!("{} {page}", uri.path());
        match g.pages.get(&key) {
            // {"answers": 409}: GitHub says no with that status
            Some(v) if v["answers"].is_u64() => {
                StatusCode::from_u16(v["answers"].as_u64().unwrap() as u16)
                    .unwrap()
                    .into_response()
            }
            Some(v) => Json(numbered(v.clone(), &g.pages, uri.path(), page)).into_response(),
            None => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
        }
    }

    /// As GitHub answers a keyed list: an id on each entry and the total over
    /// all pages, unless the test set them.
    fn numbered(
        mut v: Value,
        all: &std::collections::HashMap<String, Value>,
        path: &str,
        page: &str,
    ) -> Value {
        for k in ["check_runs", "statuses"] {
            if !v[k].is_array() {
                continue;
            }
            let total: usize = (1..=10)
                .filter_map(|p| all.get(&format!("{path} {p}"))?[k].as_array())
                .map(Vec::len)
                .sum();
            for (i, e) in v[k].as_array_mut().unwrap().iter_mut().enumerate() {
                if e["id"].is_null() {
                    e["id"] = json!(page.parse::<usize>().unwrap() * 1000 + i);
                }
            }
            if v["total_count"].is_null() {
                v["total_count"] = json!(total);
            }
        }
        v
    }

    /// The events a test lists for the repository; none unless it does.
    async fn events(State(m): State<Mock>, uri: axum::http::Uri) -> Response {
        let key = format!("{} 1", uri.path());
        let listed = m.0.lock().unwrap().pages.get(&key).cloned();
        Json(listed.unwrap_or_else(|| json!([]))).into_response()
    }

    async fn head_ref() -> Response {
        Json(json!({"object": {"sha": BASE}})).into_response()
    }

    struct T {
        base: String,
        dir: tempfile::TempDir,
        config: warte::Config,
        gh: Arc<Mutex<Gh>>,
        svc: Arc<warte::wfchange::service::Service>,
        key: EcdsaKeyPair,
        cred: String,
    }

    fn approver() -> (EcdsaKeyPair, String, String) {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let kp = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
            .unwrap();
        let p = kp.public_key().as_ref().to_vec();
        let cose = Cbor::Map(vec![
            (Cbor::Integer(1.into()), Cbor::Integer(2.into())),
            (Cbor::Integer(3.into()), Cbor::Integer((-7).into())),
            (Cbor::Integer((-1).into()), Cbor::Integer(1.into())),
            (Cbor::Integer((-2).into()), Cbor::Bytes(p[1..33].to_vec())),
            (Cbor::Integer((-3).into()), Cbor::Bytes(p[33..65].to_vec())),
        ]);
        let mut out = Vec::new();
        ciborium::into_writer(&cose, &mut out).unwrap();
        (kp, b64(b"phone-1"), b64(&out))
    }

    async fn start() -> T {
        let gh = Arc::new(Mutex::new(Gh::default()));
        let mock = Router::new()
            .route(
                "/app/installations/{inst}/access_tokens",
                post(access_tokens),
            )
            .route("/installation/token", delete(revoke))
            .route("/repos/{o}/{n}", get(repo))
            .route("/repos/{o}/{n}/git/ref/heads/main", get(head_ref))
            .route("/repos/{o}/{n}/events", get(events))
            .fallback(other)
            .with_state(Mock(gh.clone()));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let api = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        tokio::spawn(async move { axum::serve(l, mock).await.unwrap() });
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("push-app.pem");
        let pem = format!(
            "-----BEGIN PRIVATE KEY-----\n{}\n-----END PRIVATE KEY-----\n",
            STANDARD.encode(PK8)
        );
        let broker_key = dir.path().join("broker-app.pem");
        for k in [&key, &broker_key] {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(k, &pem).unwrap();
            std::fs::set_permissions(k, std::fs::Permissions::from_mode(0o600)).unwrap();
        }
        let signers = dir.path().join("allowed_signers");
        std::fs::write(&signers, "").unwrap();
        let (kp, cred, public) = approver();
        let w: warte::wfchange::config::WorkflowPushConfig = toml::from_str(&format!(
            "app_id = 99\napp_slug = \"example-push\"\nkey_path = {key:?}\napi_base = {api:?}\nowner_login = \"example-user\"\nhelper_agent = \"push-helper\"\nrp_id = \"{RP}\"\norigin = \"{ORIGIN}\"\nallowed_signers = {signers:?}\n[[workflow_push.installation]]\naccount = \"example-org\"\ninstallation_id = 5\n[[workflow_push.approver]]\nid = \"{cred}\"\npublic_key = \"{public}\"\nlabel = \"phone passkey\"\n",
            key = key.display().to_string(),
            signers = signers.display().to_string(),
        )
        .replace("[[workflow_push.", "[["))
        .unwrap();
        w.check().unwrap();
        let config = warte::Config {
            db_path: dir.path().join("state.db"),
            ca_cert_path: dir.path().join("ca.pem"),
            ca_key_path: dir.path().join("ca-key.pem"),
            workflow_push: Some(w),
            github_app: Some(
                toml::from_str(&format!(
                    "app_id = 98\ninstallation_id = 4\naccount = \"example-org\"\nkey_path = {:?}\napi_base = {api:?}\n",
                    broker_key.display().to_string()
                ))
                .unwrap(),
            ),
            ..Default::default()
        };
        let db = warte::db::Database::connect(&config.db_path).await.unwrap();
        for id in ["agent-1", "push-helper"] {
            sqlx::query(
                "INSERT OR IGNORE INTO agents (id, name, identity_type, public_key, access_rights, \
                 health_status, instance_id, created_at, updated_at) \
                 VALUES (?, ?, 'token', x'6b', '[]', 'unknown', 'test', 'now', 'now')",
            )
            .bind(format!("row-{id}"))
            .bind(id)
            .execute(db.pool())
            .await
            .unwrap();
        }
        warte::ghtoken::Store::new(db.pool().clone())
            .set_repos(
                "agent-1",
                &["example-org/tool".into(), "example-org/secret".into()],
                &["example-org".into()],
            )
            .await
            .unwrap();
        let state = warte::server::build_state(config.clone(), db).unwrap();
        let svc = state.workflow_push.clone().expect("service built");
        let app = warte::server::build_router(state);
        // the timer's first pass comes at once and must not meet the test's own
        let ended = || svc.passes.load(std::sync::atomic::Ordering::Relaxed);
        for _ in 0..1000 {
            if ended() > 0 {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(ended(), 1, "the first pass has ended");
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        T {
            base,
            dir,
            config,
            gh,
            svc,
            key: kp,
            cred,
        }
    }

    fn tok(t: &T, agent: &str, rights: &[&str]) -> String {
        let extra: Vec<String> = rights.iter().map(|s| s.to_string()).collect();
        warte::auth::mint_agent_token_with(&t.config, agent, 1, &extra).unwrap()
    }

    async fn send(t: &T, path: &str, bearer: &str, body: reqwest::Body) -> reqwest::Response {
        warte::tls::client()
            .post(format!("{}{path}", t.base))
            .bearer_auth(bearer)
            .body(body)
            .send()
            .await
            .unwrap()
    }

    fn assertion(t: &T, challenge: &[u8], count: u32) -> (String, String, String) {
        let cd = json!({"type": "webauthn.get", "challenge": b64(challenge), "origin": ORIGIN})
            .to_string();
        let mut ad = Sha256::digest(RP.as_bytes()).to_vec();
        ad.push(0x05);
        ad.extend(count.to_be_bytes());
        let mut m = ad.clone();
        m.extend(Sha256::digest(cd.as_bytes()));
        let sig = t.key.sign(&SystemRandom::new(), &m).unwrap();
        (b64(cd.as_bytes()), b64(&ad), b64(sig.as_ref()))
    }

    // rivet: verifies REQ-WFPUSH-001
    // rivet: verifies REQ-WFPUSH-003
    #[tokio::test]
    async fn a_change_moves_only_by_owner_approval_one_helper_claim_and_a_report_that_extends_the_log(
    ) {
        let t = start().await;
        let agent = tok(&t, "agent-1", &["github:token"]);

        // Submit: refused before any git work for these.
        let sub = |repo: &str, base: &str| {
            format!("/api/agents/agent-1/workflow-changes?repo={repo}&base={base}")
        };
        let r = send(&t, &sub("example-org/other", BASE), &agent, "x".into()).await;
        assert_eq!(r.status().as_u16(), 403, "an unassigned repository");
        let r = send(&t, &sub("example-org/secret", BASE), &agent, "x".into()).await;
        assert_eq!(r.status().as_u16(), 403, "a private repository");
        assert!(r.text().await.unwrap().contains("private"));
        let r = send(&t, &sub("example-org/tool", HEAD), &agent, "x".into()).await;
        assert_eq!(r.status().as_u16(), 409, "a stale base");
        let r = send(
            &t,
            &sub("example-org/tool", BASE),
            &agent,
            vec![0u8; 3 * 1024 * 1024].into(),
        )
        .await;
        assert!(
            [413, 400].contains(&r.status().as_u16()),
            "over the size limit"
        );

        // An analysed change, as submit stores it.
        let bundle = b"the bundle bytes".to_vec();
        let id = t
            .svc
            .store
            .insert(
                &NewItem {
                    agent: "agent-1",
                    repo: "example-org/tool",
                    base_branch: "main",
                    base_sha: BASE,
                    head_sha: HEAD,
                    bundle: &bundle,
                    paths: "[\".github/workflows/ci.yml\"]",
                    delta: "[]",
                    diff: "diff",
                },
                warte::hub::now(),
            )
            .await
            .unwrap();

        // Nothing to claim before approval; only the helper may claim.
        let helper = tok(&t, "push-helper", &["push:claim"]);
        let other = tok(&t, "agent-1", &["push:claim"]);
        let claim = "/api/agents/push-helper/workflow-push/claim";
        assert_eq!(
            send(&t, claim, &helper, "".into()).await.status().as_u16(),
            204
        );
        let r = send(
            &t,
            "/api/agents/agent-1/workflow-push/claim",
            &other,
            "".into(),
        )
        .await;
        assert_eq!(r.status().as_u16(), 403, "an agent that is not the helper");
        assert_eq!(
            send(&t, claim, &agent, "".into()).await.status().as_u16(),
            403,
            "no push:claim right"
        );

        // Approval: bound to the challenge, the head and a configured credential.
        let now = warte::hub::now();
        let it = t.svc.store.get(id).await.unwrap();
        let ch = t.svc.store.challenge(&it, now).await.unwrap();
        let (cd, ad, sig) = assertion(&t, &ch, 1);
        let mk = |head: &str, cred: &str| Approve {
            item: id,
            head: head.into(),
            credential_id: cred.into(),
            client_data_json: cd.clone(),
            authenticator_data: ad.clone(),
            signature: sig.clone(),
        };
        let e = approve_inner(&t.svc, &mk(&HEAD[..12], &b64(b"other")), now)
            .await
            .unwrap_err();
        assert!(
            e.1.contains("not a configured approval credential"),
            "{e:?}"
        );
        let e = approve_inner(&t.svc, &mk("3333333333333", &t.cred), now)
            .await
            .unwrap_err();
        assert!(e.1.contains("other content"), "{e:?}");
        // that attempt used the challenge up
        let e = approve_inner(&t.svc, &mk(&HEAD[..12], &t.cred), now)
            .await
            .unwrap_err();
        assert!(e.1.contains("unknown, used or expired"), "{e:?}");
        let ch = t.svc.store.challenge(&it, now).await.unwrap();
        let (cd, ad, sig) = assertion(&t, &ch, 2);
        let good = Approve {
            item: id,
            head: HEAD[..12].into(),
            credential_id: t.cred.clone(),
            client_data_json: cd,
            authenticator_data: ad,
            signature: sig,
        };
        assert_eq!(
            approve_inner(&t.svc, &good, now).await.unwrap(),
            "phone passkey"
        );
        assert_eq!(t.svc.store.get(id).await.unwrap().state, store::APPROVED);

        // The helper claims once and gets a one-repository token of exactly
        // contents, workflows and pull requests write.
        let r = send(&t, claim, &helper, "".into()).await;
        assert_eq!(r.status().as_u16(), 200);
        let c: Value = r.json().await.unwrap();
        assert_eq!(c["sha"], HEAD);
        assert_eq!(c["branch"], format!("agent-wf/{id}"));
        let token = c["token"].as_str().unwrap().to_string();
        let asked = t.gh.lock().unwrap().asked.last().cloned().unwrap();
        assert_eq!(asked["repositories"], json!(["tool"]));
        assert_eq!(
            asked["permissions"],
            json!({"contents": "write", "pull_requests": "write", "workflows": "write"})
        );
        assert_eq!(
            send(&t, claim, &helper, "".into()).await.status().as_u16(),
            204,
            "claimed once"
        );

        // The bundle, only while the claim is live.
        let r = send(
            &t,
            "/api/agents/push-helper/workflow-push/bundle",
            &helper,
            json!({"item": id}).to_string().into(),
        )
        .await;
        assert_eq!(r.bytes().await.unwrap().to_vec(), bundle);

        // A report whose log does not extend the anchor is refused and alarms.
        let anchor = c["log_anchor"].as_str().unwrap().to_string();
        let report = |log: Value, sha: &str| {
            json!({"item": id, "ok": true, "pushed_sha": sha, "revoked": true, "log": log})
                .to_string()
        };
        let bad = json!([{"record": "pushed", "hash": chain("f".repeat(64).as_str(), "pushed")}]);
        let r = send(
            &t,
            "/api/agents/push-helper/workflow-push/report",
            &helper,
            report(bad, HEAD).into(),
        )
        .await;
        assert_eq!(r.status().as_u16(), 409);
        let alarms: Vec<(String,)> =
            sqlx::query_as("SELECT rule FROM security_findings WHERE host = 'warte'")
                .fetch_all(
                    &sqlx::SqlitePool::connect(&format!(
                        "sqlite://{}",
                        t.dir.path().join("state.db").display()
                    ))
                    .await
                    .unwrap(),
                )
                .await
                .unwrap();
        assert!(
            alarms.iter().any(|(r,)| r.contains("does not extend")),
            "{alarms:?}"
        );
        // warte revoked its own copy of the token when the report came in.
        assert!(t.gh.lock().unwrap().revoked.contains(&token));
        assert_eq!(t.svc.live_count(), 0);
        assert_eq!(
            t.svc.store.get(id).await.unwrap().state,
            store::APPROVED,
            "not pushed on a bad log"
        );
        // A report that extends the anchor moves the change to pushed.
        let h1 = chain(&anchor, "claimed");
        let good = json!([
            {"record": "claimed", "hash": h1},
            {"record": "pushed", "hash": chain(&h1, "pushed")}
        ]);
        let r = send(
            &t,
            "/api/agents/push-helper/workflow-push/report",
            &helper,
            report(good, HEAD).into(),
        )
        .await;
        assert_eq!(r.status().as_u16(), 204);
        assert_eq!(t.svc.store.get(id).await.unwrap().state, store::PUSHED);
        assert_eq!(t.svc.store.log_head().await.unwrap(), chain(&h1, "pushed"));
    }

    // rivet: verifies REQ-WFPUSH-007
    #[tokio::test]
    async fn required_checks_count_from_rulesets_and_classic_protection_and_unread_is_not_none() {
        use warte::wfchange::merge::{verdict, Verdict};
        let t = start().await;
        let now = warte::hub::now();
        let new = NewItem {
            agent: "agent-1",
            repo: "example-org/tool",
            base_branch: "main",
            base_sha: BASE,
            head_sha: HEAD,
            bundle: b"bundle",
            paths: "[]",
            delta: "[]",
            diff: "",
        };
        let id = t.svc.store.insert(&new, now).await.unwrap();
        t.svc.store.set_pr(id, 7).await;
        let it = t.svc.store.get(id).await.unwrap();

        const R: &str = "/repos/example-org/tool";
        let pull = format!("{R}/pulls/7 1");
        let reviews = format!("{R}/pulls/7/reviews 1");
        let rules = format!("{R}/rules/branches/main 1");
        let branch = format!("{R}/branches/main 1");
        let runs = |page: u32| format!("{R}/commits/{HEAD}/check-runs {page}");
        let statuses = format!("{R}/commits/{HEAD}/status 1");
        let run = |name: &str, how: &str| json!({"name": name, "app": {"id": 15368}, "status": "completed", "conclusion": how});
        let ruleset = |name: &str| {
            json!([{"type": "required_status_checks", "parameters":
                {"required_status_checks": [{"context": name, "integration_id": 15368}]}}])
        };
        let classic = |names: &[&str]| {
            json!({"protected": true, "protection": {"required_status_checks": {"contexts": names,
                "checks": names.iter().map(|n| json!({"context": n, "app_id": 15368})).collect::<Vec<_>>()}}})
        };
        let put = |k: &str, v: Value| {
            t.gh.lock().unwrap().pages.insert(k.to_string(), v);
        };
        let judge = || async {
            let (p, _) = t.svc.pull_state(&it).await?;
            Ok::<_, String>(verdict(HEAD, "example-user", &p))
        };
        let waits = |v: &Result<Verdict, String>, part: &str| matches!(v, Ok(Verdict::Wait(w)) if w.contains(part));

        put(
            &pull,
            json!({"state": "open", "head": {"sha": HEAD}, "node_id": "n", "mergeable_state": "clean", "base": {"ref": "main", "repo": {"private": false}}}),
        );
        put(
            &reviews,
            json!([{"user": {"login": "example-user"}, "state": "APPROVED", "commit_id": HEAD}]),
        );
        put(&runs(1), json!({"check_runs": [run("Test", "success")]}));
        put(&statuses, json!({"statuses": []}));

        // classic protection only
        put(&rules, json!([]));
        put(&branch, classic(&["Test"]));
        assert_eq!(judge().await, Ok(Verdict::Merge), "classic");
        put(&branch, classic(&["Test", "Proofs"]));
        assert!(waits(&judge().await, "Proofs has not reported"), "classic");
        // a ruleset only
        put(&rules, ruleset("Test"));
        put(&branch, classic(&[]));
        assert_eq!(judge().await, Ok(Verdict::Merge), "ruleset");
        // both: each side counts
        put(&branch, classic(&["Proofs"]));
        assert!(waits(&judge().await, "Proofs has not reported"), "both");
        put(&rules, ruleset("Lint"));
        put(&branch, classic(&["Test"]));
        assert!(waits(&judge().await, "Lint has not reported"), "both");
        // neither: read, and nothing is required
        put(&rules, json!([]));
        put(&branch, classic(&[]));
        assert!(
            matches!(judge().await, Ok(Verdict::Return(w)) if w.contains("requires no checks"))
        );
        // one of the two could not be read: unknown, never "none required"
        for lost in [&rules, &branch] {
            put(&rules, ruleset("Test"));
            put(&branch, classic(&["Test"]));
            t.gh.lock().unwrap().pages.remove(lost);
            let v = judge().await;
            assert!(v.is_err(), "{lost}: {v:?}");
        }
        put(&rules, ruleset("Test"));
        put(&branch, json!({"protected": true}));
        assert!(judge().await.is_err(), "an answer without the protection");
        put(&branch, classic(&["Test"]));
        // a failure beyond the first hundred check runs is seen
        let mut first = vec![run("Test", "success")];
        first.extend((1..100).map(|i| run(&format!("job {i}"), "success")));
        put(&runs(1), json!({ "check_runs": first }));
        assert!(judge().await.is_err(), "the second page could not be read");
        put(&runs(2), json!({"check_runs": [run("Late", "failure")]}));
        assert!(matches!(judge().await, Ok(Verdict::Return(w)) if w.contains("Late did not pass")));

        // one pass, seven reads: each carries the same token of the broker
        // App with metadata read only, so GitHub's limit for reads without a
        // token does not apply
        t.gh.lock().unwrap().carried.clear();
        judge().await.unwrap();
        {
            let g = t.gh.lock().unwrap();
            assert_eq!(g.carried, vec![Some("Bearer ghs_wf1".to_string()); 7]);
            assert_eq!(g.asked, [json!({"permissions": {"metadata": "read"}})]);
        }
        // refused with the token: read without it, as before
        t.gh.lock().unwrap().refuse_token = true;
        t.gh.lock().unwrap().carried.clear();
        assert!(matches!(judge().await, Ok(Verdict::Return(w)) if w.contains("Late did not pass")));
        let carried = t.gh.lock().unwrap().carried.clone();
        assert!(carried.iter().any(Option::is_none), "{carried:?}");
    }

    const TOOL: &str = "/repos/example-org/tool";

    fn put(t: &T, path: &str, page: u32, v: Value) {
        let key = format!("{TOOL}{path} {page}");
        t.gh.lock().unwrap().pages.insert(key, v);
    }

    fn check(name: &str, how: &str) -> Value {
        json!({"name": name, "app": {"id": 15368}, "status": "completed", "conclusion": how})
    }

    fn required(app: i64) -> Value {
        json!([{"type": "required_status_checks", "parameters":
            {"required_status_checks": [{"context": "Test", "integration_id": app}]}}])
    }

    fn approval(state: &str) -> Value {
        json!({"user": {"login": "example-user"}, "state": state, "commit_id": HEAD})
    }

    /// A pushed change whose pull request may merge.
    async fn mergeable(t: &T) -> store::Item {
        let new = NewItem {
            agent: "agent-1",
            repo: "example-org/tool",
            base_branch: "main",
            base_sha: BASE,
            head_sha: HEAD,
            bundle: b"bundle",
            paths: "[]",
            delta: "[]",
            diff: "",
        };
        let id = t.svc.store.insert(&new, warte::hub::now()).await.unwrap();
        t.svc.store.set_pr(id, 7).await;
        let pr = json!({"state": "open", "head": {"sha": HEAD}, "node_id": "n",
            "mergeable_state": "clean", "base": {"ref": "main", "repo": {"private": false}}});
        put(t, "/pulls/7", 1, pr);
        put(t, "/pulls/7/reviews", 1, json!([approval("APPROVED")]));
        put(t, "/rules/branches/main", 1, required(15368));
        let none = json!({"contexts": [], "checks": []});
        let branch = json!({"protected": true, "protection": {"required_status_checks": none}});
        put(t, "/branches/main", 1, branch);
        let runs = json!({"check_runs": [check("Test", "success")]});
        put(t, &format!("/commits/{HEAD}/check-runs"), 1, runs);
        put(
            t,
            &format!("/commits/{HEAD}/status"),
            1,
            json!({"statuses": []}),
        );
        t.svc.store.get(id).await.unwrap()
    }

    async fn verdict_of(
        svc: &warte::wfchange::service::Service,
        it: &store::Item,
    ) -> Result<warte::wfchange::merge::Verdict, String> {
        let (p, _) = svc.pull_state(it).await?;
        Ok(warte::wfchange::merge::verdict(HEAD, "example-user", &p))
    }

    // rivet: verifies REQ-WFPUSH-007
    #[tokio::test]
    async fn the_read_token_never_goes_to_another_server_and_no_token_still_reads() {
        use warte::wfchange::merge::Verdict;
        let t = start().await;
        let it = mergeable(&t).await;
        // the same stand-in under another name counts as another server
        let mut other = t.config.github_app.clone().unwrap();
        other.api_base = other.api_base.replace("127.0.0.1", "localhost");
        for reader in [Some(other), None] {
            let svc = warte::wfchange::service::Service::new(
                t.svc.cfg.clone(),
                t.svc.store.clone(),
                t.dir.path().join("other"),
                reader,
            );
            t.gh.lock().unwrap().carried.clear();
            assert_eq!(verdict_of(&svc, &it).await, Ok(Verdict::Merge));
            let g = t.gh.lock().unwrap();
            assert_eq!(g.carried, vec![None; 6]);
            assert!(g.asked.is_empty(), "{:?}", g.asked);
        }
    }

    // rivet: verifies REQ-WFPUSH-007
    #[tokio::test]
    async fn a_list_that_changed_while_it_was_read_is_not_judged() {
        use warte::wfchange::merge::Verdict;
        let t = start().await;
        let it = mergeable(&t).await;
        let path = format!("/commits/{HEAD}/check-runs");
        let mut first = vec![check("Test", "success")];
        first.extend((1..100).map(|i| check(&format!("job {i}"), "success")));
        put(
            &t,
            &path,
            1,
            json!({"check_runs": first, "total_count": 101}),
        );
        // page 2 repeats an entry of page 1: one run moved and was not seen
        let mut again = check("job 99", "success");
        again["id"] = json!(1099);
        put(
            &t,
            &path,
            2,
            json!({"check_runs": [again], "total_count": 101}),
        );
        let v = verdict_of(&t.svc, &it).await;
        assert!(v.is_err(), "{v:?}");
        let last = json!({"check_runs": [check("job 100", "success")], "total_count": 101});
        put(&t, &path, 2, last);
        assert_eq!(verdict_of(&t.svc, &it).await, Ok(Verdict::Merge));
    }

    // rivet: verifies REQ-WFPUSH-007
    #[tokio::test]
    async fn a_repository_that_is_not_public_any_more_is_not_judged() {
        let t = start().await;
        let it = mergeable(&t).await;
        for base in [
            json!({"ref": "main", "repo": {"private": true}}),
            json!({"ref": "main", "repo": {}}),
        ] {
            let pr = json!({"state": "open", "head": {"sha": HEAD}, "node_id": "n",
                "mergeable_state": "clean", "base": base});
            put(&t, "/pulls/7", 1, pr);
            let v = verdict_of(&t.svc, &it).await;
            assert!(v.is_err(), "{v:?}");
        }
    }

    // rivet: verifies REQ-WFPUSH-007
    #[tokio::test]
    async fn the_app_and_every_page_count_and_an_unread_answer_leaves_the_change_open() {
        use warte::wfchange::merge::Verdict;
        let t = start().await;
        let it = mergeable(&t).await;
        assert_eq!(verdict_of(&t.svc, &it).await, Ok(Verdict::Merge));
        // required from another App, by the ruleset or by classic protection
        put(&t, "/rules/branches/main", 1, required(42));
        let v = verdict_of(&t.svc, &it).await;
        assert!(matches!(v, Ok(Verdict::Wait(_))), "{v:?}");
        put(&t, "/rules/branches/main", 1, json!([]));
        let classic = |app: i64| {
            json!({"protected": true, "protection": {"required_status_checks":
                {"contexts": ["Test"], "checks": [{"context": "Test", "app_id": app}]}}})
        };
        put(&t, "/branches/main", 1, classic(42));
        let v = verdict_of(&t.svc, &it).await;
        assert!(matches!(v, Ok(Verdict::Wait(_))), "{v:?}");
        put(&t, "/branches/main", 1, classic(15368));
        // the owner's newest review is on the second page
        let mut reviews = vec![approval("APPROVED")];
        reviews.extend((1..100).map(|_| approval("COMMENTED")));
        put(&t, "/pulls/7/reviews", 1, json!(reviews));
        put(
            &t,
            "/pulls/7/reviews",
            2,
            json!([approval("CHANGES_REQUESTED")]),
        );
        let v = verdict_of(&t.svc, &it).await;
        assert!(matches!(v, Ok(Verdict::Return(_))), "{v:?}");
        put(&t, "/pulls/7/reviews", 2, json!([]));
        // so is a failed commit status
        let path = format!("/commits/{HEAD}/status");
        let ok: Vec<Value> = (0..100)
            .map(|i| json!({"context": format!("s{i}"), "state": "success"}))
            .collect();
        put(&t, &path, 1, json!({ "statuses": ok }));
        let red = json!({"statuses": [{"context": "late", "state": "failure"}]});
        put(&t, &path, 2, red);
        let v = verdict_of(&t.svc, &it).await;
        assert!(
            matches!(&v, Ok(Verdict::Return(w)) if w.contains("late")),
            "{v:?}"
        );
        // more than ten full pages is an error, not a shorter list
        for page in 1..=10 {
            put(
                &t,
                "/rules/branches/main",
                page,
                json!(vec![json!({"type": "deletion"}); 100]),
            );
        }
        let v = verdict_of(&t.svc, &it).await;
        assert!(v.is_err(), "{v:?}");
        // the pass leaves an unread change where it is, and returns a red one
        let s = &t.svc.store;
        assert!(
            s.transition(it.id, store::SUBMITTED, store::PUSHED, None)
                .await
        );
        t.svc.sweep(warte::hub::now()).await;
        assert_eq!(s.get(it.id).await.unwrap().state, store::PUSHED);
        put(&t, "/rules/branches/main", 1, json!([]));
        t.svc.sweep(warte::hub::now()).await;
        assert_eq!(s.get(it.id).await.unwrap().state, store::RETURNED);
        assert_eq!(did(&t), (0, 0), "no merge was tried in either pass");
    }

    // rivet: verifies REQ-WFPUSH-008
    #[tokio::test]
    async fn a_changed_base_or_a_conflict_goes_back_and_an_unnamed_base_is_not_judged() {
        use warte::wfchange::merge::Verdict;
        let t = start().await;
        let it = mergeable(&t).await;
        let pull = |state: &str, base: Value| {
            json!({"state": "open", "head": {"sha": HEAD}, "node_id": "n",
                "mergeable_state": state, "base": base})
        };
        let public = json!({"private": false});
        let base = |name: &str| json!({"ref": name, "repo": public});
        // the checks read are those of main; another base has its own
        put(&t, "/pulls/7", 1, pull("clean", base("other")));
        let v = verdict_of(&t.svc, &it).await;
        assert!(
            matches!(&v, Ok(Verdict::Return(w)) if w.contains("base branch changed")),
            "{v:?}"
        );
        put(&t, "/pulls/7", 1, pull("dirty", base("main")));
        let v = verdict_of(&t.svc, &it).await;
        assert!(
            matches!(&v, Ok(Verdict::Return(w)) if w.contains("conflicts")),
            "{v:?}"
        );
        put(&t, "/pulls/7", 1, pull("clean", json!({ "repo": public })));
        let v = verdict_of(&t.svc, &it).await;
        assert!(v.is_err(), "{v:?}");
    }

    /// (tokens made for a merge, merges asked for): what a case really did, so
    /// that a limit in between cannot make it pass without trying. The token
    /// for reading cannot write and is not counted.
    fn did(t: &T) -> (usize, usize) {
        let g = t.gh.lock().unwrap();
        let writes = |b: &&Value| b["permissions"]["contents"] == "write";
        (g.asked.iter().filter(writes).count(), g.merges.len())
    }

    // rivet: verifies REQ-WFPUSH-008
    #[tokio::test]
    async fn a_base_changed_after_the_checks_were_read_is_not_merged() {
        use warte::wfchange::merge::Verdict;
        let t = start().await;
        let it = mergeable(&t).await;
        let now = warte::hub::now();
        // the checks were read while the base was main
        assert!(matches!(verdict_of(&t.svc, &it).await, Ok(Verdict::Merge)));
        let page = format!("{TOOL}/pulls/7 1");
        let mut pr = t.gh.lock().unwrap().pages[&page].clone();
        pr["base"]["ref"] = json!("other");
        put(&t, "/pulls/7", 1, pr.clone());
        // two minutes apart, as the sweeps are: one second allows one merge
        assert_eq!(did(&t), (0, 0));
        let tries = [(Verdict::Merge, now), (Verdict::Enqueue, now + 120)];
        for (n, (how, at)) in (1..).zip(tries) {
            let r = t.svc.merge(&it, &how, "n", at).await;
            assert_eq!(did(&t), (n, 0), "tried, and stopped before the merge");
            assert!(
                matches!(&r, Err(e) if e.contains("base branch changed")),
                "{r:?}"
            );
        }
        // and a pull request that cannot be read is not merged either
        t.gh.lock().unwrap().pages.remove(&page);
        let r = t.svc.merge(&it, &Verdict::Merge, "n", now + 240).await;
        assert!(r.is_err(), "{r:?}");
        assert_eq!(did(&t), (3, 0), "tried, and stopped before the merge");
        // a merge that was stopped was never asked for
        assert!(!t.svc.store.asked_merge(it.id).await);
        // the same call with the approved base does ask for the merge
        pr["base"]["ref"] = json!("main");
        put(&t, "/pulls/7", 1, pr);
        let _ = t.svc.merge(&it, &Verdict::Merge, "n", now + 360).await;
        assert_eq!(did(&t), (4, 1));
        assert!(t.svc.store.asked_merge(it.id).await);
        assert_eq!(t.svc.live_count(), 0, "no token is left");
    }

    async fn alarms(t: &T) -> Vec<String> {
        let url = format!("sqlite://{}", t.dir.path().join("state.db").display());
        let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
        sqlx::query_scalar("SELECT rule FROM security_findings WHERE host = 'warte'")
            .fetch_all(&pool)
            .await
            .unwrap()
    }

    // rivet: verifies REQ-WFPUSH-008
    #[tokio::test]
    async fn a_merge_counts_once_github_says_so_and_a_base_changed_meanwhile_raises_an_alarm() {
        use warte::wfchange::merge::Verdict;
        let t = start().await;
        let it = mergeable(&t).await;
        let now = warte::hub::now();
        put(&t, "/pulls/7/merge", 1, json!({"merged": true}));
        let r = t.svc.merge(&it, &Verdict::Merge, "n", now).await;
        assert_eq!((r, did(&t)), (Ok(true), (1, 1)));
        assert_eq!(alarms(&t).await, Vec::<String>::new());
        // the base changes between the last look and the merge
        let page = format!("{TOOL}/pulls/7 1");
        let mut pr = t.gh.lock().unwrap().pages[&page].clone();
        pr["base"]["ref"] = json!("other");
        t.gh.lock().unwrap().after_merge = Some((page, pr));
        let s = &t.svc.store;
        let to = store::PUSHED;
        assert!(s.transition(it.id, store::SUBMITTED, to, None).await);
        t.svc.sweep(now + 120).await;
        assert_eq!(did(&t), (2, 2));
        let raised = alarms(&t).await;
        assert_eq!(raised, ["a merged change's base branch is not confirmed"]);
        assert_eq!(s.get(it.id).await.unwrap().state, store::RETURNED);
    }

    // rivet: verifies REQ-WFPUSH-008
    #[tokio::test]
    async fn a_merge_whose_answer_was_lost_is_recorded_and_is_no_alarm() {
        let t = start().await;
        let it = mergeable(&t).await;
        let s = &t.svc.store;
        let to = store::PUSHED;
        assert!(s.transition(it.id, store::SUBMITTED, to, None).await);
        // GitHub merges, but warte gets no usable answer
        let page = format!("{TOOL}/pulls/7 1");
        let mut pr = t.gh.lock().unwrap().pages[&page].clone();
        pr["state"] = json!("closed");
        pr["merged"] = json!(true);
        pr["merged_by"] = json!({"login": "example-push[bot]"});
        pr["merge_commit_sha"] = json!("3".repeat(40));
        t.gh.lock().unwrap().after_merge = Some((page, pr));
        let now = warte::hub::now() + 120;
        t.svc.sweep(now).await;
        assert_eq!(did(&t), (1, 1));
        assert_eq!(s.get(it.id).await.unwrap().state, store::PUSHED);
        // the App's push to main is now listed too
        let at = chrono::DateTime::from_timestamp(now, 0).unwrap();
        let push = |head: &str| {
            json!([{"id": "1", "type": "PushEvent", "created_at": at.to_rfc3339(),
            "actor": {"login": "example-push[bot]"},
            "payload": {"ref": "refs/heads/main", "head": head.repeat(40), "before": BASE}}])
        };
        put(&t, "/events", 1, push("3"));
        // GitHub's squash: one commit on the old base, beside the approved one
        let squash = "3".repeat(40);
        let commit = format!("/commits/{squash}");
        let since = format!("/compare/{HEAD}...{squash}");
        put(&t, &commit, 1, json!({"parents": [{"sha": BASE}]}));
        put(&t, &since, 1, json!({"status": "diverged"}));
        t.svc.sweep(now + 120).await;
        let i = s.get(it.id).await.unwrap();
        assert_eq!((i.state.as_str(), did(&t)), (store::MERGED, (1, 1)));
        assert_eq!(alarms(&t).await, Vec::<String>::new());
        // not GitHub's squash although it calls the change merged: a commit
        // on top of the approved one, one with two parents, one on another
        // base; and a push GitHub does not name as the merge at all
        let counts = || async {
            let url = format!("sqlite://{}", t.dir.path().join("state.db").display());
            let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
            let sql = "SELECT COALESCE(SUM(count), 0) FROM security_findings WHERE rule LIKE '%without an approval'";
            sqlx::query_scalar::<_, i64>(sql)
                .fetch_one(&pool)
                .await
                .unwrap()
        };
        let one = json!([{"sha": BASE}]);
        let two = json!([{"sha": BASE}, {"sha": HEAD}]);
        let odd = [
            ("3", "ahead", one.clone()),
            ("3", "diverged", two),
            ("3", "diverged", json!([{"sha": HEAD}])),
            ("4", "diverged", one),
        ];
        for (n, (head, status, parents)) in (1..).zip(odd) {
            put(&t, "/events", 1, push(head));
            put(&t, &commit, 1, json!({"parents": parents}));
            put(&t, &since, 1, json!({"status": status}));
            t.svc.sweep(now + 120 + n * 60).await;
            assert_eq!(counts().await, n, "{head} {status}");
        }
    }

    // rivet: verifies REQ-WFPUSH-008
    #[tokio::test]
    async fn a_refused_merge_explains_no_later_one_and_a_lost_answer_does() {
        use warte::wfchange::merge::Verdict;
        let t = start().await;
        let it = mergeable(&t).await;
        let (s, now) = (&t.svc.store, warte::hub::now());
        put(&t, "/pulls/7/merge", 1, json!({"answers": 409}));
        let r = t.svc.merge(&it, &Verdict::Merge, "n", now).await;
        assert_eq!(r, Err("GitHub refused the merge".into()));
        assert_eq!(did(&t), (1, 1));
        assert!(!s.asked_merge(it.id).await);
        put(&t, "/pulls/7/merge", 1, json!({"answers": 502}));
        let r = t.svc.merge(&it, &Verdict::Merge, "n", now + 120).await;
        assert_eq!(r, Err("GitHub's answer to the merge was lost".into()));
        assert!(s.asked_merge(it.id).await);
    }

    // rivet: verifies REQ-WFPUSH-008
    #[tokio::test]
    async fn a_merge_whose_base_cannot_be_read_afterwards_is_judged_by_the_next_pass() {
        for (base, end) in [("main", store::MERGED), ("other", store::RETURNED)] {
            let t = start().await;
            let it = mergeable(&t).await;
            let (s, now) = (&t.svc.store, warte::hub::now());
            put(&t, "/pulls/7/merge", 1, json!({"merged": true}));
            assert!(
                s.transition(it.id, store::SUBMITTED, store::PUSHED, None)
                    .await
            );
            let page = format!("{TOOL}/pulls/7 1");
            let mut pr = t.gh.lock().unwrap().pages[&page].clone();
            t.gh.lock().unwrap().after_merge = Some((page, json!({"answers": 502})));
            t.svc.sweep(now + 120).await;
            assert_eq!(did(&t), (1, 1));
            assert_eq!(s.get(it.id).await.unwrap().state, store::PUSHED);
            pr["state"] = json!("closed");
            pr["merged"] = json!(true);
            pr["merged_by"] = json!({"login": "example-push[bot]"});
            pr["base"]["ref"] = json!(base);
            put(&t, "/pulls/7", 1, pr);
            t.svc.sweep(now + 240).await;
            assert_eq!(s.get(it.id).await.unwrap().state, end, "{base}");
            assert_eq!(did(&t), (1, 1), "asked once");
        }
    }

    // rivet: verifies REQ-WFPUSH-008
    #[tokio::test]
    async fn a_change_queued_for_another_base_is_never_called_merged() {
        let t = start().await;
        let it = mergeable(&t).await;
        let mut rules = required(15368);
        rules
            .as_array_mut()
            .unwrap()
            .push(json!({"type": "merge_queue"}));
        put(&t, "/rules/branches/main", 1, rules);
        let s = &t.svc.store;
        assert!(
            s.transition(it.id, store::SUBMITTED, store::PUSHED, None)
                .await
        );
        let page = format!("{TOOL}/pulls/7 1");
        let mut pr = t.gh.lock().unwrap().pages[&page].clone();
        pr["base"]["ref"] = json!("other");
        {
            let mut g = t.gh.lock().unwrap();
            let took = json!({"data": {"enqueuePullRequest": {"clientMutationId": null}}});
            g.pages.insert("/graphql 1".into(), took);
            g.after_merge = Some((page, pr));
        }
        t.svc.sweep(warte::hub::now() + 120).await;
        assert_eq!(did(&t), (1, 1));
        assert_eq!(s.get(it.id).await.unwrap().state, store::RETURNED);
        let raised = alarms(&t).await;
        assert_eq!(raised, ["a queued change's base branch is not confirmed"]);
        let url = format!("sqlite://{}", t.dir.path().join("state.db").display());
        let pool = sqlx::SqlitePool::connect(&url).await.unwrap();
        let why: String = sqlx::query_scalar("SELECT reason FROM wf_items WHERE id = ?")
            .bind(it.id)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(why, "its base branch changed after it was queued");
    }

    // rivet: verifies REQ-WFPUSH-008
    #[tokio::test]
    async fn a_change_the_owner_merged_by_hand_counts_as_merged() {
        let t = start().await;
        let it = mergeable(&t).await;
        let s = &t.svc.store;
        let to = store::PUSHED;
        assert!(s.transition(it.id, store::SUBMITTED, to, None).await);
        let page = format!("{TOOL}/pulls/7 1");
        let mut pr = t.gh.lock().unwrap().pages[&page].clone();
        pr["state"] = json!("closed");
        pr["merged"] = json!(true);
        pr["merged_by"] = json!({"login": "example-user"});
        put(&t, "/pulls/7", 1, pr.clone());
        t.svc.sweep(warte::hub::now() + 120).await;
        let i = s.get(it.id).await.unwrap();
        assert_eq!((i.state.as_str(), did(&t)), (store::MERGED, (0, 0)));
        assert_eq!(alarms(&t).await, Vec::<String>::new());
    }

    // rivet: verifies REQ-WFPUSH-008
    #[tokio::test]
    async fn a_merge_by_the_app_that_warte_did_not_ask_for_raises_an_alarm() {
        // named by GitHub as the App's, or not named at all; and asked for,
        // but merged with another commit
        let bot = json!({"login": "example-push[bot]"});
        for (by, asked) in [(bot.clone(), false), (Value::Null, false), (bot, true)] {
            let t = start().await;
            let it = mergeable(&t).await;
            let s = &t.svc.store;
            let to = store::PUSHED;
            assert!(s.transition(it.id, store::SUBMITTED, to, None).await);
            let page = format!("{TOOL}/pulls/7 1");
            let mut pr = t.gh.lock().unwrap().pages[&page].clone();
            pr["state"] = json!("closed");
            pr["merged"] = json!(true);
            pr["merged_by"] = by;
            let now = warte::hub::now();
            if asked {
                pr["head"]["sha"] = json!("5".repeat(40));
                put(
                    &t,
                    &format!("/commits/{}/check-runs", "5".repeat(40)),
                    1,
                    json!({"check_runs": []}),
                );
                put(
                    &t,
                    &format!("/commits/{}/status", "5".repeat(40)),
                    1,
                    json!({"statuses": []}),
                );
                assert!(s.ask_merge(it.id, now).await);
                assert!(s.asked_merge(it.id).await);
            } else {
                // a token was taken, but the merge was stopped before it
                assert!(s.claim(it.id, "merge@1", now).await);
                s.revoked(it.id, "merge@1", "warte", now).await;
            }
            put(&t, "/pulls/7", 1, pr);
            t.svc.sweep(now + 120).await;
            let raised = alarms(&t).await;
            let rule = "a change was merged without warte asking";
            assert_eq!(
                raised.iter().filter(|r| *r == rule).count(),
                1,
                "{raised:?}"
            );
        }
    }

    // rivet: verifies REQ-WFPUSH-008
    #[tokio::test]
    async fn a_merge_queue_that_refuses_leaves_the_change_open() {
        let t = start().await;
        let it = mergeable(&t).await;
        let mut rules = required(15368);
        rules
            .as_array_mut()
            .unwrap()
            .push(json!({"type": "merge_queue"}));
        put(&t, "/rules/branches/main", 1, rules);
        let s = &t.svc.store;
        assert!(
            s.transition(it.id, store::SUBMITTED, store::PUSHED, None)
                .await
        );
        let answer = |v: Value| {
            t.gh.lock().unwrap().pages.insert("/graphql 1".into(), v);
        };
        // two minutes apart, as the sweeps are: one second allows one merge
        let mut at = warte::hub::now();
        // GraphQL says no with 200 and an error list
        let refusals = [
            json!({"data": {"enqueuePullRequest": null}, "errors": [{"message": "no"}]}),
            json!({"data": {"enqueuePullRequest": {"clientMutationId": null}}, "errors": [{"message": "no"}]}),
            json!({"data": {"enqueuePullRequest": null}}),
            json!({}),
        ];
        for (n, no) in (1..).zip(refusals) {
            answer(no.clone());
            at += 120;
            t.svc.sweep(at).await;
            let now = s.get(it.id).await.unwrap().state;
            assert_eq!(now, store::PUSHED, "{no}");
            assert_eq!(did(&t), (n, n), "the queue was asked: {no}");
            assert!(!s.asked_merge(it.id).await, "refused: {no}");
        }
        answer(json!({"data": {"enqueuePullRequest": {"clientMutationId": null}}}));
        t.svc.sweep(at + 120).await;
        assert_eq!(s.get(it.id).await.unwrap().state, store::MERGED);
        assert_eq!(did(&t), (5, 5));
    }

    // rivet: verifies REQ-WFPUSH-007
    #[test]
    fn a_required_check_never_loses_the_app_it_must_come_from() {
        use warte::wfchange::merge::required_of;
        let classic =
            |v: Value| required_of(&[], &json!({"protection": {"required_status_checks": v}}));
        let apps = |v: Value| -> Vec<Option<String>> {
            classic(v).unwrap().into_iter().map(|r| r.app).collect()
        };
        // which App is not said: unknown, not "any"
        assert!(classic(json!({"contexts": ["Test"]})).is_err());
        assert!(classic(json!({"contexts": ["Test"], "checks": []})).is_err());
        let pin = |app: Value| json!({"contexts": ["Test"], "checks": [{"context": "Test", "app_id": app}]});
        assert!(classic(pin(json!("15368"))).is_err());
        // an entry without the field, or one `contexts` does not name
        assert!(classic(json!({"contexts": ["Test"], "checks": [{"context": "Test"}]})).is_err());
        let extra = json!({"contexts": [], "checks": [{"context": "Test", "app_id": 1}]});
        assert!(classic(extra).is_err());
        assert_eq!(apps(pin(json!(15368))), [Some("15368".to_string())]);
        assert_eq!(apps(pin(Value::Null)), [None]);
        // one name required from two Apps counts twice
        let two = json!({"contexts": ["Test"], "checks": [
            {"context": "Test", "app_id": 1}, {"context": "Test", "app_id": 2}]});
        assert_eq!(apps(two), [Some("1".to_string()), Some("2".to_string())]);
        let rule = json!({"type": "required_status_checks", "parameters":
            {"required_status_checks": [{"context": "Test", "integration_id": "15368"}]}});
        let none = json!({"protection": {"required_status_checks": {"contexts": []}}});
        assert!(required_of(&[rule], &none).is_err());
        // a workflow a ruleset requires is not a check warte can compare
        let workflows = json!({"type": "workflows", "parameters": {"workflows": []}});
        let none =
            json!({"protection": {"required_status_checks": {"contexts": [], "checks": []}}});
        assert!(required_of(&[], &none).is_ok());
        assert!(required_of(&[workflows], &none).is_err());
    }

    fn the_helper(t: &T) -> warte::wfchange::client::Helper {
        warte::wfchange::client::Helper {
            conn: warte::cli::AgentConn {
                url: Some(t.base.clone()),
                ca_cert: None,
                token: Some(tok(t, "push-helper", &["push:claim"])),
                token_file: None,
            },
            allowed_signers: t.dir.path().join("allowed_signers"),
            scratch: t.dir.path().join("helper-scratch"),
            log: t.dir.path().join("helper.log"),
            // nothing listens here: the base cannot be fetched, so nothing is pushed
            git_base: "https://127.0.0.1:9".into(),
            api_base: t.svc.cfg.api_base.clone(),
            pause: std::time::Duration::from_millis(200),
        }
    }

    /// One connection of the test's own, to plant what fails.
    async fn db_of(t: &T) -> sqlx::SqlitePool {
        let url = format!("sqlite://{}", t.dir.path().join("state.db").display());
        sqlx::sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect(&url)
            .await
            .unwrap()
    }

    async fn run(pool: &sqlx::SqlitePool, sql: &'static str) {
        sqlx::query(sql).execute(pool).await.unwrap();
    }

    const REFUSE_ITEMS: &str =
        "CREATE TRIGGER refuse BEFORE UPDATE ON wf_items BEGIN SELECT RAISE(ABORT, 'x'); END";
    const ALLOW: &str = "DROP TRIGGER refuse";
    const HELPER: &str = "/api/agents/push-helper/workflow-push";

    async fn submitted(t: &T) -> i64 {
        let new = NewItem {
            agent: "agent-1",
            repo: "example-org/tool",
            base_branch: "main",
            base_sha: BASE,
            head_sha: HEAD,
            bundle: b"bundle",
            paths: "[]",
            delta: "[]",
            diff: "",
        };
        t.svc.store.insert(&new, warte::hub::now()).await.unwrap()
    }

    async fn approved(t: &T) -> i64 {
        let id = submitted(t).await;
        let s = &t.svc.store;
        assert!(s.approve(id, "phone passkey", warte::hub::now()).await);
        id
    }

    /// The helper's request: (status, body).
    async fn ask(t: &T, path: &str, body: Value) -> (u16, String) {
        let token = tok(t, "push-helper", &["push:claim"]);
        let path = format!("{HELPER}/{path}");
        let r = send(t, &path, &token, body.to_string().into()).await;
        (r.status().as_u16(), r.text().await.unwrap())
    }

    // rivet: verifies REQ-OWNERACT-032
    // rivet: verifies REQ-WFPUSH-001
    #[tokio::test]
    async fn a_report_that_was_not_stored_is_taken_again_with_the_same_log() {
        let t = start().await;
        let pool = db_of(&t).await;
        let id = approved(&t).await;
        let (code, b) = ask(&t, "claim", json!({})).await;
        assert_eq!(code, 200, "{b}");
        let c: Value = serde_json::from_str(&b).unwrap();
        let anchor = c["log_anchor"].as_str().unwrap();
        let h1 = chain(anchor, "claimed");
        let h2 = chain(&h1, "pushed");
        let report = json!({"item": id, "ok": true, "pushed_sha": HEAD, "revoked": true,
            "log": [{"record": "claimed", "hash": h1}, {"record": "pushed", "hash": h2}]});
        run(&pool, REFUSE_ITEMS).await;
        for _ in 0..2 {
            let (code, b) = ask(&t, "report", report.clone()).await;
            assert_eq!(code, 503, "{b}");
            assert!(b.contains("did not store this push"), "{b}");
            assert_eq!(
                t.svc.store.log_head().await.unwrap(),
                anchor,
                "both or neither"
            );
        }
        run(&pool, ALLOW).await;
        // the second time as after an answer the helper did not get
        for _ in 0..2 {
            let (code, b) = ask(&t, "report", report.clone()).await;
            assert_eq!(code, 204, "{b}");
            assert_eq!(t.svc.store.get(id).await.unwrap().state, store::PUSHED);
            assert_eq!(t.svc.store.log_head().await.unwrap(), h2);
        }
        assert_eq!(alarms(&t).await, Vec::<String>::new());
    }

    // rivet: verifies REQ-OWNERACT-032
    // rivet: verifies REQ-WFPUSH-001
    #[tokio::test]
    async fn the_helper_gets_503_and_no_token_while_warte_cannot_read() {
        let t = start().await;
        let pool = db_of(&t).await;
        let id = approved(&t).await;
        let away = [
            (
                "ALTER TABLE wf_claims RENAME TO away_wf_claims",
                "ALTER TABLE away_wf_claims RENAME TO wf_claims",
            ),
            (
                "ALTER TABLE wf_log RENAME TO away_wf_log",
                "ALTER TABLE away_wf_log RENAME TO wf_log",
            ),
            // a bundle that is no bytes: only its own read fails
            (
                "UPDATE wf_items SET bundle = 1",
                "UPDATE wf_items SET bundle = CAST('bundle' AS BLOB)",
            ),
        ];
        for (plant, back) in away {
            run(&pool, plant).await;
            let (code, b) = ask(&t, "claim", json!({})).await;
            run(&pool, back).await;
            assert_eq!(code, 503, "{plant}: {b}");
            assert_eq!(did(&t).0, 0, "{plant}: no token was made");
            assert_eq!(t.svc.store.get(id).await.unwrap().state, store::APPROVED);
        }
        // a claim that could not be stored says so, and its token is revoked
        run(
            &pool,
            "CREATE TRIGGER refuse BEFORE INSERT ON wf_claims BEGIN SELECT RAISE(ABORT, 'x'); END",
        )
        .await;
        let (code, b) = ask(&t, "claim", json!({})).await;
        run(&pool, ALLOW).await;
        assert!(
            code == 409 && b.contains("could not store the claim"),
            "{code} {b}"
        );
        assert_eq!(t.gh.lock().unwrap().revoked.len(), 1);
        // the bundle of a live claim
        assert_eq!(ask(&t, "claim", json!({})).await.0, 200);
        let item = json!({"item": id});
        for (plant, back) in [
            away[0],
            (
                "ALTER TABLE wf_items RENAME TO away_wf_items",
                "ALTER TABLE away_wf_items RENAME TO wf_items",
            ),
            away[2],
        ] {
            run(&pool, plant).await;
            let (code, b) = ask(&t, "bundle", item.clone()).await;
            run(&pool, back).await;
            assert_eq!(code, 503, "{plant}: {b}");
        }
        assert_eq!(ask(&t, "bundle", item).await, (200, "bundle".to_string()));
    }

    // rivet: verifies REQ-WFPUSH-001
    #[tokio::test]
    async fn a_claim_that_was_never_reported_does_not_hold_up_the_next_change() {
        let t = start().await;
        let now = warte::hub::now();
        let first = approved(&t).await;
        assert!(t.svc.store.claim(first, "push", now - 7200).await);
        let second = approved(&t).await;
        let (code, b) = ask(&t, "claim", json!({})).await;
        assert_eq!(code, 200, "{b}");
        let c: Value = serde_json::from_str(&b).unwrap();
        assert_eq!(c["item"], second);
        assert_eq!(ask(&t, "claim", json!({})).await.0, 204);
        assert_eq!(t.svc.store.get(first).await.unwrap().state, store::APPROVED);
    }

    // rivet: verifies REQ-OWNERACT-032
    // rivet: verifies REQ-WFPUSH-001
    #[tokio::test]
    async fn the_helper_refuses_nothing_because_warte_cannot_read_and_repeats_its_report() {
        let t = start().await;
        let pool = db_of(&t).await;
        let mut h = the_helper(&t);
        h.pause = std::time::Duration::from_millis(5);
        // the bundle is unread from the claim on
        let id = approved(&t).await;
        run(&pool, "CREATE TRIGGER refuse AFTER INSERT ON wf_claims BEGIN UPDATE wf_items SET bundle = 1; END").await;
        assert_eq!(warte::wfchange::client::once(&h).await, 2);
        run(&pool, ALLOW).await;
        let it = t.svc.store.get(id).await.unwrap();
        assert_eq!((it.state.as_str(), it.reason), (store::APPROVED, None));
        assert_eq!(t.svc.store.log_head().await.unwrap(), "0".repeat(64));

        // a report warte cannot store at first: the helper sends it again
        let id = approved(&t).await;
        h.pause = std::time::Duration::from_millis(200);
        h.log = t.dir.path().join("second.log");
        run(&pool, REFUSE_ITEMS).await;
        let later = async {
            // the helper writes its own log just before the report
            while !h.log.exists() {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            tokio::time::sleep(std::time::Duration::from_millis(300)).await;
            assert_eq!(t.svc.store.get(id).await.unwrap().state, store::APPROVED);
            run(&pool, ALLOW).await;
        };
        let (code, ()) = tokio::join!(warte::wfchange::client::once(&h), later);
        assert_eq!(code, 1);
        let it = t.svc.store.get(id).await.unwrap();
        assert_eq!(it.state, store::RETURNED);
        assert!(it.reason.unwrap().contains("could not be fetched"));
        let local = std::fs::read_to_string(&h.log).unwrap();
        let last: Value = serde_json::from_str(local.lines().last().unwrap()).unwrap();
        assert_eq!(
            t.svc.store.log_head().await.unwrap(),
            last["hash"].as_str().unwrap()
        );
        assert_eq!(alarms(&t).await, Vec::<String>::new());
    }

    // rivet: verifies REQ-OWNERACT-032
    // rivet: verifies REQ-WFPUSH-003
    #[tokio::test]
    async fn an_approval_that_could_not_be_stored_is_none() {
        let t = start().await;
        let pool = db_of(&t).await;
        let id = submitted(&t).await;
        let it = t.svc.store.get(id).await.unwrap();
        let now = warte::hub::now();
        let approve = |count: u32| {
            let (t, it) = (&t, &it);
            async move {
                let ch = t.svc.store.challenge(it, now).await.unwrap();
                let (cd, ad, sig) = assertion(t, &ch, count);
                let a = Approve {
                    item: it.id,
                    head: HEAD[..12].into(),
                    credential_id: t.cred.clone(),
                    client_data_json: cd,
                    authenticator_data: ad,
                    signature: sig,
                };
                approve_inner(&t.svc, &a, now).await
            }
        };
        let counter = "CREATE TRIGGER refuse BEFORE INSERT ON wf_credentials BEGIN SELECT RAISE(ABORT, 'x'); END";
        for (count, plant) in [(1, counter), (2, REFUSE_ITEMS)] {
            run(&pool, plant).await;
            let (code, why) = approve(count).await.unwrap_err();
            run(&pool, ALLOW).await;
            assert_eq!(code.as_u16(), 503, "{plant}: {why}");
            assert!(why.contains("Nothing was approved."), "{plant}: {why}");
            assert_eq!(t.svc.store.get(id).await.unwrap().state, store::SUBMITTED);
        }
        assert_eq!(approve(3).await.unwrap(), "phone passkey");
        assert_eq!(t.svc.store.get(id).await.unwrap().state, store::APPROVED);
    }

    // rivet: verifies REQ-WFPUSH-001
    #[tokio::test]
    async fn the_helper_refuses_what_it_cannot_check_revokes_and_reports_with_its_log() {
        let t = start().await;
        let now = warte::hub::now();
        let id = t
            .svc
            .store
            .insert(
                &NewItem {
                    agent: "agent-1",
                    repo: "example-org/tool",
                    base_branch: "main",
                    base_sha: BASE,
                    head_sha: HEAD,
                    bundle: b"bundle",
                    paths: "[]",
                    delta: "[]",
                    diff: "",
                },
                now,
            )
            .await
            .unwrap();
        assert!(t.svc.store.approve(id, "phone passkey", now).await);
        let h = the_helper(&t);
        assert_eq!(warte::wfchange::client::once(&h).await, 1);
        let it = t.svc.store.get(id).await.unwrap();
        assert_eq!(it.state, store::RETURNED);
        assert!(it.reason.unwrap().contains("could not be fetched"));
        // the helper revoked its token, and its log extends warte's anchor
        assert!(t
            .gh
            .lock()
            .unwrap()
            .revoked
            .iter()
            .any(|x| x.starts_with("ghs_wf")));
        let local = std::fs::read_to_string(t.dir.path().join("helper.log")).unwrap();
        assert_eq!(local.lines().count(), 3);
        let last: Value = serde_json::from_str(local.lines().last().unwrap()).unwrap();
        assert_eq!(
            t.svc.store.log_head().await.unwrap(),
            last["hash"].as_str().unwrap()
        );
        assert_eq!(
            warte::wfchange::client::once(&h).await,
            3,
            "nothing left to do"
        );
    }

    // rivet: verifies REQ-WFPUSH-001
    #[tokio::test]
    async fn a_revocation_that_cannot_be_confirmed_raises_a_critical_finding() {
        let t = start().await;
        let now = warte::hub::now();
        let id = t
            .svc
            .store
            .insert(
                &NewItem {
                    agent: "agent-1",
                    repo: "example-org/tool",
                    base_branch: "main",
                    base_sha: BASE,
                    head_sha: HEAD,
                    bundle: b"b",
                    paths: "[]",
                    delta: "[]",
                    diff: "",
                },
                now,
            )
            .await
            .unwrap();
        // A claim whose token this process does not hold.
        assert!(t.svc.store.claim(id, "push", now - 60).await);
        assert!(!t.svc.store.claim(id, "push", now).await, "single use");
        t.svc.sweep(now).await;
        let rows: Vec<(String, String)> =
            sqlx::query_as("SELECT rule, severity FROM security_findings WHERE host = 'warte'")
                .fetch_all(
                    &sqlx::SqlitePool::connect(&format!(
                        "sqlite://{}",
                        t.dir.path().join("state.db").display()
                    ))
                    .await
                    .unwrap(),
                )
                .await
                .unwrap();
        assert!(
            rows.iter()
                .any(|(r, s)| r.contains("revocation unconfirmed") && s == "critical"),
            "{rows:?}"
        );
        // A token warte holds is revoked by warte after 10 minutes.
        let tok = t
            .svc
            .mint("example-org/tool", id, "merge@1", now)
            .await
            .unwrap();
        t.svc.sweep(now + 601).await;
        assert!(t.gh.lock().unwrap().revoked.contains(&tok));
        assert_eq!(t.svc.live_count(), 0);
    }
}

mod settings {
    use ciborium::value::Value as Cbor;
    use ring::rand::SystemRandom;
    use ring::signature::{EcdsaKeyPair, KeyPair, ECDSA_P256_SHA256_ASN1_SIGNING};
    use warte::wfchange::config::{check_config, WorkflowPushConfig};
    use warte::wfchange::store::Item;
    use warte::wfchange::webauthn::b64;

    fn cose() -> String {
        let rng = SystemRandom::new();
        let pkcs8 = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &rng).unwrap();
        let kp = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8.as_ref(), &rng)
            .unwrap();
        let p = kp.public_key().as_ref().to_vec();
        let v = Cbor::Map(vec![
            (Cbor::Integer(1.into()), Cbor::Integer(2.into())),
            (Cbor::Integer(3.into()), Cbor::Integer((-7).into())),
            (Cbor::Integer((-1).into()), Cbor::Integer(1.into())),
            (Cbor::Integer((-2).into()), Cbor::Bytes(p[1..33].to_vec())),
            (Cbor::Integer((-3).into()), Cbor::Bytes(p[33..65].to_vec())),
        ]);
        let mut out = Vec::new();
        ciborium::into_writer(&v, &mut out).unwrap();
        b64(&out)
    }

    fn base() -> String {
        format!(
            "app_id = 99\napp_slug = \"example-push\"\nkey_path = \"/nonexistent/push.pem\"\nowner_login = \"example-user\"\nhelper_agent = \"push-helper\"\nrp_id = \"warte.example\"\norigin = \"https://warte.example\"\nallowed_signers = \"/nonexistent/signers\"\n[[installation]]\naccount = \"example-org\"\ninstallation_id = 5\n[[approver]]\nid = \"cGhvbmU\"\npublic_key = \"{}\"\nlabel = \"phone passkey\"\n",
            cose()
        )
    }

    fn parse(s: &str) -> Result<WorkflowPushConfig, String> {
        toml::from_str::<WorkflowPushConfig>(s).map_err(|e| e.to_string())
    }

    fn top(line: &str) -> String {
        base().replacen("[[installation]]", &format!("{line}\n[[installation]]"), 1)
    }

    // rivet: verifies REQ-WFPUSH-001
    // rivet: verifies REQ-WFPUSH-006
    #[test]
    fn the_section_is_refused_when_it_could_reach_an_agent_or_accept_a_stranger() {
        parse(&base()).unwrap().check().unwrap();
        let cases: [(&str, &str, &str); 6] = [
            (
                "app_slug = \"example-push\"",
                "app_slug = \"bad slug!\"",
                "app_slug",
            ),
            (
                "origin = \"https://warte.example\"",
                "origin = \"http://warte.example\"",
                "origin",
            ),
            (
                "rp_id = \"warte.example\"",
                "rp_id = \"other.example\"",
                "rp_id",
            ),
            (
                "owner_login = \"example-user\"",
                "owner_login = \"\"",
                "owner_login",
            ),
            (
                "helper_agent = \"push-helper\"",
                "helper_agent = \"\"",
                "helper_agent",
            ),
            ("id = \"cGhvbmU\"", "id = \"not base64!\"", "approver id"),
        ];
        for (from, to, part) in cases {
            let e = parse(&base().replace(from, to))
                .unwrap()
                .check()
                .unwrap_err();
            assert!(e.contains(part), "{to}: {e}");
        }
        let e = parse(&top("git_base = \"http://example.org\""))
            .unwrap()
            .check()
            .unwrap_err();
        assert!(e.contains("git_base"), "{e}");
        let e = parse(&top("max_open = 0")).unwrap().check().unwrap_err();
        assert!(e.contains("limits"), "{e}");
        let b = base();
        let rsa = b.replace(
            &b[b.find("public_key = \"").unwrap()..b.find("label").unwrap()],
            &format!("public_key = \"{}\"\n", {
                let v = Cbor::Map(vec![
                    (Cbor::Integer(1.into()), Cbor::Integer(3.into())),
                    (Cbor::Integer(3.into()), Cbor::Integer((-257).into())),
                ]);
                let mut o = Vec::new();
                ciborium::into_writer(&v, &mut o).unwrap();
                b64(&o)
            }),
        );
        let e = parse(&rsa).unwrap().check().unwrap_err();
        assert!(e.contains("ES256"), "{e}");
        // no approver yet starts, so the first one can be enrolled; every
        // approval is refused until one is listed (the challenge test below)
        let no_approver = &b[..b.find("[[approver]]").unwrap()];
        let c = parse(no_approver).unwrap();
        assert!(c.approvers.is_empty());
        c.check().unwrap();
        assert!(c.approval_ready().unwrap_err().contains("enrol"));
        assert!(parse(&b).unwrap().approval_ready().is_ok());
        assert!(
            parse(&top("surprise = 1")).is_err(),
            "unknown keys are refused"
        );
    }

    // rivet: verifies REQ-WFPUSH-001
    #[test]
    fn the_push_app_must_not_be_the_broker_app() {
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("k.pem");
        std::fs::write(&key, "x").unwrap();
        let mut w = parse(&base()).unwrap();
        w.key_path = dir.path().join("push.pem");
        let broker: warte::ghtoken::GithubAppConfig = toml::from_str(&format!(
            "app_id = 99\ninstallation_id = 1\naccount = \"example-org\"\nkey_path = {:?}\n",
            key.display().to_string()
        ))
        .unwrap();
        let mut c = warte::Config {
            github_app: Some(broker),
            workflow_push: Some(w),
            ..Default::default()
        };
        assert!(check_config(&c)
            .unwrap_err()
            .contains("not be the [github_app] broker App"));
        c.github_app.as_mut().unwrap().app_id = 98;
        check_config(&c).unwrap();
        c.workflow_push.as_mut().unwrap().key_path = key.clone();
        assert!(check_config(&c).unwrap_err().contains("broker App's key"));
    }

    fn item(state: &str, pr: Option<i64>) -> Item {
        Item {
            id: 7,
            agent: "agent-1".into(),
            repo: "example-org/tool".into(),
            base_branch: "main".into(),
            base_sha: "1".repeat(40),
            head_sha: "2".repeat(40),
            bundle_digest: "d".into(),
            paths: "[]".into(),
            delta:
                r#"[{"level":"red","file":"f","what":"w"},{"level":"amber","file":"f","what":"x"}]"#
                    .into(),
            diff: String::new(),
            state: state.into(),
            reason: None,
            created_at: 1000,
            approved_at: None,
            approved_with: None,
            pushed_at: Some(2000),
            pr,
            merged_at: None,
        }
    }

    // rivet: verifies REQ-WFPUSH-005
    #[test]
    fn my_actions_shows_an_approval_and_a_github_review_at_p2() {
        let c = warte::wfchange::view::chores(
            &[
                item("submitted", None),
                item("pushed", Some(12)),
                item("pushed", None),
                item("approved", None),
                item("merged", Some(12)),
            ],
            4000,
        );
        assert_eq!(c.len(), 2);
        assert!(c.iter().all(|x| x.prio.rank == 2 && !x.reversible));
        assert!(c[0].title.contains("approve or refuse workflow change 7"));
        assert!(c[0].why.contains("1 red flags"));
        assert_eq!(c[0].url.as_deref(), Some("workflow-changes?id=7"));
        assert!(c[1].title.contains("review pull request #12"));
        assert_eq!(
            c[1].url.as_deref(),
            Some("https://github.com/example-org/tool/pull/12")
        );
    }
}

// rivet: verifies REQ-WFPUSH-006
#[test]
fn the_push_helper_reads_the_pulseengine_warte_names() {
    let dir = tempfile::tempdir().unwrap();
    let config = warte::Config {
        db_path: dir.path().join("state.db"),
        ca_cert_path: dir.path().join("ca.pem"),
        ca_key_path: dir.path().join("ca-key.pem"),
        ..Default::default()
    };
    let token = warte::auth::mint_agent_token_only(
        &config,
        "push-helper",
        1,
        &["push:claim".to_string()],
        None,
    )
    .unwrap();
    let file = dir.path().join("helper-token");
    std::fs::write(&file, format!("{token}\n")).unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_warte"))
        .env_clear()
        .env("HOME", dir.path())
        .env("PULSEENGINE_WARTE_URL", "http://127.0.0.1:9")
        .env("PULSEENGINE_WARTE_TOKEN_FILE", &file)
        .args(["push-helper", "--once", "--allowed-signers"])
        .arg(dir.path().join("signers"))
        .arg("--scratch")
        .arg(dir.path().join("scratch"))
        .arg("--log")
        .arg(dir.path().join("push.log"))
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&out.stderr);
    // it found the URL and the token from the PULSEENGINE_* names and tried
    // to reach warte; without them it would ask for --token-file
    assert!(err.contains("could not be reached"), "{err}");
    assert!(!err.contains("--token-file"), "{err}");
    assert_eq!(out.status.code(), Some(2), "{err}");
}

// rivet: verifies REQ-WFPUSH-001
#[test]
fn a_workflow_whose_name_cannot_be_read_is_flagged_red() {
    use warte::wfchange::delta::{delta, Change, Level};
    let flags = delta(&[Change {
        path: ".github/workflows/\u{fffd}.yml",
        old: None,
        new: None,
    }]);
    assert!(flags
        .iter()
        .any(|f| f.level == Level::Red && f.what.contains("cannot be read")));
}
