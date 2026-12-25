# Tool reviews

The tools this gate takes from the standard (paranoid-typescript, tools/rust), at the commit the
Dockerfile pins, each reviewed before adoption (AD-7). `rust-checks tool-reviews` refuses a pin with
no review here. What each replaced, and any verdict that differs, is explained.

## f31d654d15c6448bcf231029877a9b433fef4e81

From: 465162c272e82bea3792550a0972091193eecafc
Ran: the whole difference read, its tests too; `prove-checks --applies-only` on this tree with 248 plants, 2026-12-25; a line taken out
of the panic inventory and recorded again came back marked, and `--check` failed.
Found: nothing.

What changed here: `panic-sites --record` marks each line it adds, and the gate fails until who reviewed it takes the mark away. (On
2026-12-24 sixteen lines were recorded here unread; ten of them could go.) The formatter is given only the files a plant changed: the
step "plants still apply" takes 29 seconds and not 345.

## 465162c272e82bea3792550a0972091193eecafc

From: ffae2faebb04f066c1b4bc926e34b473a8d748bf
Ran: the whole difference read, its tests too; `prove-checks --applies-only` on this tree with 167 plants,
2026-12-23. Its count of places named twelve that change more than one: eleven are meant to, and
webp_level_nought_smoothed had come to change a second function, now narrowed. None fails the formatter.
Found: nothing. A quick step's command runs without a shell and without a ceiling, as its README says.

What changed here: `format` is a quick step, the tests that reasons name are looked for in crates/, and the panic
inventory runs after the tests, so that a plant that moves a line of it still reaches the test it is for. (On
2026-12-23 one stopped at the inventory and three at the formatter or clippy.)

## ffae2faebb04f066c1b4bc926e34b473a8d748bf

From: 6281f36de5e8b85dabcc1c329f80ade6b20b0e44
Ran: the whole difference read; `panic-sites` on this tree with 20 changes, 2026-12-22. It listed a
new `vec!` in both builds of paranoid-jpeg, byte and wide pushes, `format!`, `with_capacity`,
`Box::new`, `to_vec` and `collect`, in a private function and in a closure too; a function inlined by
force, and one that only reserves, changed nothing.
Found: nothing. Its author asked whether one of the three functions it knows by name can be reached by
code that handles the failure. None can: in std 1.99.1 each returns no `Result` and ends the program
itself. Not seen, as its README says: a generic function no listed crate calls, and `HashMap`, which
clippy.toml bans here.

What was replaced: tools/panic-sites. It listed std's growth functions once for a crate, so that a new
unreserved push of a known type showed nowhere, and it never saw one of bytes. The builds are now
tools/panic-crates.txt. `test-floor` also refuses a floor lower than the tests there are.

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
  names std's function for the latter, and catches it. Reported to the standard on 2026-12-22, and
  corrected in the commit above. It found
  that ours lacked `copy_from_slice`'s entry point, which is added.
- `rust-checks`: tools/check-test-floor, the hidden-character scan in `check`, and two rules of
  tools/check-structure (members' lints and profiles; explained constants). It passes over constants
  in tests, which ours read: those are now for review.
