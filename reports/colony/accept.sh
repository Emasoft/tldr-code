#!/usr/bin/env bash
# Colony acceptance checks for reports/colony/DELEGATION.md. One case per ledger row.
# Invoked by the ledger checker as `bash accept.sh <row>`; exit 0 = accepted.
# Under pipefail a `producer | grep -q` pipe exits 141 when grep closes the pipe early; cases 9
# and 11 capture first and use herestrings. Cases 1, 12 and 13 keep the pipe and rely on the
# producer's output being a few lines (well under the pipe buffer), not on the construct.
# Case 9 is bound to the 7f50527 base: a rebase or squash that drops that base invalidates the row; re-anchor deliberately.
set -o pipefail
R=~/Code/tldr-code
W=/private/tmp/claude-501/-Users-USER-Code-tldr-code/cda8f04d-7255-4e92-aed2-d38fe937cd28/scratchpad
S=/private/tmp/claude-501/-Users-USER-Code-tldr-code/fce9c7ba-22f2-48dc-ba76-422e8fec50d1/scratchpad
G=/usr/bin/grep
CF="$R/reports/colony/classified-failures.txt"
CARD="$R/design/tasks/TRDD-20260905_150816+0200-PX8JOJY4-ship-a-calibrated-code-scan-workflow-skill.md"
CT="cargo test --manifest-path $R/Cargo.toml --no-fail-fast"

failed_names() { $G -hE '^test .* \.\.\. FAILED$' "$@" | sed 's/^test //;s/ \.\.\. FAILED$//' | sort -u; }

# shellcheck disable=SC2016  # row 12: the `$` anchors are sed regex, not shell expansion
case "$1" in
1) for f in targeted-core targeted-cli targeted-daemon; do $G -q '^exit=' "$W/$f.txt" || exit 1; done
   failed_names "$W"/targeted-core.txt "$W"/targeted-cli.txt "$W"/targeted-daemon.txt > "$W/acc1-failed.txt"
   sort -u "$CF" > "$W/acc1-classified.txt"
   ! comm -23 "$W/acc1-failed.txt" "$W/acc1-classified.txt" | $G -q . ;;
2) $CT -p tldr-core --test bench_patterns_security_multilang test_inheritance_cpp && $CT -p tldr-core --test bench_remaining_multilang churn_tests::test_get_author_stats_basic ;;
3) $CT -p tldr-cli --test determinism_and_stderr_hygiene_v1 ;;
4) [ "$($G -c '^test result: ok' "$W/targeted-uncovered-core.txt")" = 3 ] && $G -q '^running 67 tests' "$W/targeted-uncovered-cli.txt" && $G -q '^test result: ok. 59 passed' "$W/targeted-uncovered-cli.txt" ;;
5) $CT -p tldr-core --test definition_info_test ;;
6) $CT -p tldr-core --test encoding_base_tests ;;
7) $CT -p tldr-core --test git_tests ;;
8) $CT -p tldr-core --test language_parity_test ;;
9) # why: `git log | grep -q` under pipefail exits 141 (grep -q closes the pipe early, git
   # gets SIGPIPE); capture first, then grep the captured text.
   # why: anchor on the parent commit, not a fixed `-8` window that shrinks as docs commits land on top.
   L=$(git -C "$R" log --oneline 7f50527..HEAD); $G -q 'fix: full-codebase scan' <<<"$L" && $G -qE '^[0-9a-f]+ test' <<<"$L" && [ -z "$(git -C "$R" status --short)" ] && [ "$(git -C "$R" log --format=%an 7f50527..HEAD | sort -u)" = Emasoft ] && ! git -C "$R" grep -q -i -E 'USER|emanuele sabetta' HEAD -- . ;;
10) D="$R/skills/tldr-scan-workflow"; test -f "$D/SKILL.md" && node --check "$D/references/workflow.js" && test -f "$D/references/prompts.md" && test -f "$D/references/calibration.md" && uv run --quiet python3 "$D/scripts/make_batches.py" --help > /dev/null && ! $G -rqiE '/Users/|/home/|emanuele' "$D" "$R/Makefile" && $G -q 'tldr-scan-workflow' "$R/Makefile" ;;
11) # why: memgrep may print more than the pipe buffer; `| grep -q` would SIGPIPE it (141 under pipefail)
    M=$(memgrep recall "grep aliased to ugrep" ~/.claude/plugins/data/ai-maestro-janitor-ai-maestro-plugins/memory); $G -qi 'ugrep' <<<"$M" ;;
12) bash -c "$(sed -n '/^```bash count-cross-file-keep$/,/^```$/p' "$CARD" | sed '1d;$d')" | $G -qx 28 ;;
13) $G -q '^exit=' "$S/test-all2.txt" && failed_names "$S/test-all2.txt" > "$W/acc13-failed.txt" && sort -u "$CF" > "$W/acc13-classified.txt" && ! comm -23 "$W/acc13-failed.txt" "$W/acc13-classified.txt" | $G -q . ;;
16) $CT -p tldr-core --test language_profile_tests ;;
17) $CT -p tldr-core --test types_base_tests ;;
18) $CT -p tldr-core --test security_tests ;;
19) $CT -p tldr-cli --test val013_daemon_status_cross_cwd_test ;;
*) echo "unknown row $1" >&2; exit 2 ;;
esac
