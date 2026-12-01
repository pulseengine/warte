//! warte's token key across the move from ed25519-dalek 2 to 3
//! (RUSTSEC-2026-0620, curve25519-dalek 4.1.3 -> 5.1): a key from the new
//! generate path signs tokens that verify, and a persisted seed gives the same
//! key, the same signatures and still-valid tokens as before.
//!
//! The fixture in tests/fixtures/token-ed25519-v2 was made once by warte
//! 1.6.62 (ed25519-dalek 2.2.0) from a fixed seed made only for this test
//! (never deployed): the public key, a CSRF token, and an agent token valid for
//! a hundred years.

use warte::auth::TokenManager;

const DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/token-ed25519-v2"
);

fn read(name: &str) -> String {
    std::fs::read_to_string(format!("{DIR}/{name}"))
        .unwrap()
        .trim()
        .to_string()
}

fn fixture_seed() -> [u8; 32] {
    hex::decode(read("seed.hex")).unwrap().try_into().unwrap()
}

// rivet: verifies REQ-API-003
#[test]
fn a_fresh_key_signs_tokens_that_verify_and_only_with_that_key() {
    let tm = TokenManager::new(24);
    let t = tm
        .issue_token("agent-x", vec!["agents:read".into()])
        .unwrap();
    assert_eq!(tm.verify_token(&t).unwrap().agent_id, "agent-x");
    // two fresh managers have different keys: the seed really is random
    let other = TokenManager::new(24);
    assert_ne!(
        tm.verifying_key().to_bytes(),
        other.verifying_key().to_bytes()
    );
    assert!(
        other.verify_token(&t).is_err(),
        "another key must refuse the token"
    );
}

// rivet: verifies REQ-API-003
#[test]
fn a_persisted_seed_keeps_its_key_signatures_and_tokens() {
    let tm = TokenManager::from_seed(&fixture_seed(), 24);
    // the same public key, byte for byte
    assert_eq!(
        hex::encode(tm.verifying_key().to_bytes()),
        read("verifying-key.hex")
    );
    // Ed25519 is deterministic: the same CSRF token as the old code made
    assert_eq!(
        tm.csrf_token("fixture-session"),
        read("csrf-fixture-session.hex")
    );
    // a token the old code issued still verifies
    let p = tm.verify_token(&read("agent-token.txt")).unwrap();
    assert_eq!(p.agent_id, "agent-fixture");
    // and is refused under any other key
    assert!(TokenManager::new(24)
        .verify_token(&read("agent-token.txt"))
        .is_err());
}
