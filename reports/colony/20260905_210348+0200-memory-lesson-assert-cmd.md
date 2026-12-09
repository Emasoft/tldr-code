# Memory lesson: assert_cmd panic-banner false-equality

Page: ~/.claude/plugins/data/ai-maestro-janitor-ai-maestro-plugins/memory/debugging-methodology-verify-before-concluding-causal-claims.md
Target atom: ATOM-WD4U-R3PN (audit the join between a measurement and the claim it does not license)
Lesson written via: memgrep update-mem-atom --lesson (stdin body, --keywords)

Lesson text:
DO NOT classify a test failure as "identical to baseline" by comparing only the panic's
first message line, BECAUSE assert_cmd (and similar harnesses) panics put a fixed banner
there (`Unexpected failure.`, `Unexpected stdout, failed var.contains(...)`) that every
failure of that kind shares, so two different bugs compare equal. DO compare the whole
failure block (from `---- <name> stdout ----` to `failures:`) with absolute paths, thread
ids and temp names masked, and for exit-code assertions ALSO diff the `code=`/`stderr=`
lines unmasked, since digit masking erases the value under test.

Keywords: same failure at HEAD, pre-existing vs regression, identical panic message,
assert_cmd Unexpected failure, baseline classification, masked comparison hides
difference, test failure diff head vs branch, is this failure new or already there,
two different bugs share the same banner text, exit code assertion diff swallowed by
masking.

memgrep update-mem-atom output: succeeded with a WARNING (not an error) that 4 of the
10 keywords share no word with the page's description: field, so recall by those exact
phrases falls back to `memgrep find`/exact atom-id lookup rather than `memgrep recall`.
Not fixed in this run (out of scope: RULE 1 forbids project work; extending the page
description is a separate memory-maintenance edit).

Verification:
- `memgrep validate <page>` -> NONE (clean).
- `memgrep lint <page>` -> 4 findings, all pre-existing INFO-level `atom-oversized`
  notices (atom bodies > 1500 chars), none at ERROR severity, none introduced by this edit.
