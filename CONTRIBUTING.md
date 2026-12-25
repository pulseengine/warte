# Contributing to warte

warte is licensed under Apache-2.0. By contributing you agree that your
contribution is too.

## Before you start

Open an issue for anything larger than a small fix, so the direction is clear
before you write code. Report a security problem privately: use "Report a
vulnerability" on the repository's Security page if it is offered. Otherwise
open an issue that only asks for a private contact, without details.

Using AI tools is fine; the same rules apply to every change, see our
[AI policy](https://pulseengine.eu/ai-policy/).

## Build and test

You need the Rust version that `.github/workflows/ci.yml` names, and
[rivet](https://github.com/pulseengine/rivet) for the traceability check. These
are the gates CI runs; run them before you open a pull request:

```
cargo fmt --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
rivet validate
```

## Traceability

Requirements, design decisions and tests are YAML files in `artifacts/`.

- A change in behaviour belongs to a requirement. Extend one or add one
  (`rivet add`).
- Put `// rivet: verifies REQ-…` above the test that proves it, and make sure
  that test fails without your change.
- A fix without new behaviour names the requirement whose test it repairs.

`rivet docs cli` lists every command.

## Commits and pull requests

- Sign every commit (`git commit -S`).
- The title states the change, for example "A failed scan keeps the last list".
- Say what was tested and what was not. Numbers and paths are better than
  adjectives.
- Keep one topic per pull request. It is merged only when every check passed.
- Use neutral examples: `example-org`, `.example` hosts and the documentation
  addresses of RFC 5737. No real host names, addresses or tokens, in tests
  either.
- A database migration that was released is never edited; add a new one.
- Update `docs/topics/` and `CHANGELOG.md` when users see a difference.
