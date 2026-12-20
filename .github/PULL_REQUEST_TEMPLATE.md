## What changed

<!-- One or two sentences. What a user will notice, not which files moved. -->

## Why

<!-- The problem this solves. Link the issue if there is one. -->

## How it was checked

<!-- The commands you ran and what they printed. If something was not tested,
     say that plainly; it is more useful than a green claim. -->

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets --locked -- -D warnings`
- [ ] `cargo test --workspace --locked`
- [ ] `python -B tools/docs.py --check`

## Notes for the reviewer

<!-- Anything odd, a follow-up you left out on purpose, or a decision worth a
     second opinion. Delete this section if there is nothing. -->
