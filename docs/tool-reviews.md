# Tool reviews

The tools this gate takes from the standard (paranoid-typescript, tools/rust), at the commit the
Dockerfile pins, each reviewed before adoption (AD-7). `rust-checks tool-reviews` refuses a pin with
no review here. What each replaced, and any verdict that differs, is explained.

## 6281f36de5e8b85dabcc1c329f80ade6b20b0e44

From: none
Ran: its source read whole; every one of our 86 plants on a copy of this tree, 2026-12-21 and 22: 83
caught. The other three were wrong expectations of ours, corrected and proved again: one plant moved a
line of the panic inventory before it reached the tests, one met the flaw below, and one was caught by
the right test with other words. `test-floor`, `constants`, `hidden-chars` and `workspace-lints` agreed
with our own scripts.
Found: nothing in what is adopted here. In review at cc05cd6, `hidden-chars` passed over a file holding a
NUL and did not know control characters: corrected in 2061a0a. In `panic-sites`, below.

What was replaced:
- `prove-checks`: tools/prove-checks. Ours searched the whole log for a plant's reason, so a line of
  a test that passed could meet it. The bugs are now tools/plants.sh, their steps and reasons
  tools/plants.txt.
- Not adopted: `panic-sites`, at this commit. It lists a function once for each kind of panic, whether
  it calls the entry point itself or through std, so a new `vec!` in a function that already reserves
  adds no line: the plant infallible_allocation was not caught in the build without threads. Ours
  names std's function for the latter, and catches it. Reported to the standard on 2026-12-22. It found
  that ours lacked `copy_from_slice`'s entry point, which is added.
- `rust-checks`: tools/check-test-floor, the hidden-character scan in `check`, and two rules of
  tools/check-structure (members' lints and profiles; explained constants). It passes over constants
  in tests, which ours read: those are now for review.
