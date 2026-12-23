What changes, and why.

## Checks

- [ ] `cargo fmt --check`
- [ ] `cargo clippy --locked --workspace --all-targets -- -D warnings`
- [ ] `cargo test --locked --workspace`
- [ ] `rivet validate`

Not tested:

## Traceability

Requirements and tests (REQ-…, TEST-…):

The new test fails without the change: yes / no / no new test, because
