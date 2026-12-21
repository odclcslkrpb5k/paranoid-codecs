# paranoid-codecs-lint-canary

A crate that must not compile. It holds one deliberate violation of each lint configured in the
root `Cargo.toml` (`[workspace.lints]`), each marked
`canary: <table>:<configured name> -> <diagnostic code>`. `tools/lint-canary` builds it and
fails unless two things hold:
- the markers name exactly the configured lints;
- every expected diagnostic fires.

The normal gate steps exclude it.

## Decisions

- **Prove the lints, don't trust the configuration.** A lint can stop firing without any error:
  - it is misspelled;
  - it was renamed by a new clippy;
  - it was given the wrong priority, so a group overrides it;
  - it was dropped by the pinned toolchain.

  In each case the gate would pass with the protection gone. *Why:* the Paranoid standard's
  Engineer controls (no panics, no unchecked arithmetic, no `unsafe`) are only as good as the
  lints enforcing them. A control needs a check that fails when the control is lost.
- **One violation per lint, with a marker matched to the configuration.** *Why:* adding a lint
  without a canary, or removing one and leaving its canary, fails the check
  (`lint_without_canary`). A lint group without a negative priority fails it too
  (`lint_group_without_priority`). Planted bugs prove both.
- **Adapted from Mainsheet's.** *Why:* the family shares the lint set and the method. One
  approach, proved in both repositories.
