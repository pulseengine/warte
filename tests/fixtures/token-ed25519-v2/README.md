# Test fixture: a token key made by ed25519-dalek 2

Used only by `tests/token_keys.rs`. It proves that warte's token key keeps working after the move to ed25519-dalek 3 (RUSTSEC-2026-0620).

`seed.hex` is a fixed seed **generated only for this test**. It was never used by a deployment, and no deployment trusts the key or tokens made from it. The other files are what warte 1.6.62 (ed25519-dalek 2.2.0) made from it:
- `verifying-key.hex`: the public key;
- `csrf-fixture-session.hex`: a CSRF token;
- `agent-token.txt`: an agent token valid for a hundred years.
