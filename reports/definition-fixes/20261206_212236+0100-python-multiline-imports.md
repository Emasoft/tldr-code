# definition: multi-line Python imports followed to the local module (TRDD-8XWHD7JZ)

Files: crates/tldr-cli/src/commands/remaining/definition.rs, crates/tldr-cli/tests/definition_fixes_v1.rs. No shared extractor involved. Raw logs: reports_dev/definition-fixes/.

## Reproduced (reports_dev/definition-fixes/prefix-py-multiline.txt, filter `python_`: exit 101, 4 failed)
- `from .m import (\n far, ...)` then `--symbol far`: exit 20 `symbol 'far' not found`, with and without a `.git` marker (relative import, `..` parent package + 2-hop chain, absolute `from pkg.m import (` with marker). Position mode on the absolute case returned the import line (import_only) instead of m.py.
- Cause: `extract_imports` read one line at a time (`from m import (` gave names `["("]`); it also dropped aliases (`from .m import far as f` kept only `far`, so `f` never matched). Alias on a single line was not run separately on the old code; it is inferred from that code.

## Fix
- `extract_imports` now reads the Python parse tree (`import_from_statement` / `import_statement`, nested ones too, document order) and returns `(module, [(original, bound)])`. Parentheses, comments, trailing comma, backslash continuation and `as` need no scanning. Entry with no names (`import x`, `from m import *`) still means the whole module, as before.
- `python_followed_name`: picks the original name of the entry that binds the symbol (`f` -> `far`), else the entry spelled like the symbol; that name is looked up in the module and carried down the chain. Used by `resolve_cross_file_python` (project root) and `resolve_python_relative_imports` (no root).
- Unchanged: `python_import_line` (import-only fallback, line scanner), `resolve_module_path`, `from . import x` still resolves only to `__init__.py`.
- Tests: `python_multi_line_relative_imports_resolve_without_a_marker` / `_with_a_marker` (aliases, comment, trailing comma, backslash continuation, one-line + multi-line in one file; `--symbol` and position mode), `python_multi_line_import_chain_and_parent_package_resolve` (both root modes), `python_multi_line_absolute_import_resolves_with_a_marker`; unit tests `test_extract_imports*` adapted to the new tuple type + `test_extract_imports_multi_line_alias_and_continuation`.

## Commands (exit 0 after the fix)
- `--test definition_fixes_v1`: 54 passed; `--test definition_workspace_cross_file_v1`: 6; `--test remaining_test definition`: 11; `--test sibling_resolver_gaps_v1 definition`: 8; `--test med_cleanup_bundle_v1 definition`: 1; `--test med_low_schema_cleanup_v1 definition`: 2; `--lib commands::remaining`: 192.
- `cargo clippy -p tldr-cli --all-targets -- -D warnings`: exit 0. `rustfmt --check` on my 2 files: ok.

## Docs to apply (docs/commands/ast.md, section definition, step 3)
- Replace the sentence `Python: follows relative imports without a root` with: `Python: follows relative imports without a root, and absolute imports through the root; the import list is read from the parse tree, so parenthesised lists over several lines, comments, trailing commas, backslash continuations and `X as Y` aliases are followed (the alias name is looked up by its original name)`.
- CHANGELOG `## Unreleased`: definition follows multi-line and aliased Python imports to the local module (TRDD-8XWHD7JZ).

## Not verified
- `from . import m` (submodule import) still does not resolve to `m.py`; only `__init__.py`.
- A Python import-only answer (`python_import_line`) still ignores backslash continuations.


## Addendum: the statement that binds the name wins
- Defect: `python_followed_name` decided per statement, so `from .a import far as f` then `from .b import far` stopped at a.far (original-name fallback), and an earlier `from .a import *` beat a later explicit binding.
- Fix: `python_import_candidates` (replaces `python_followed_name`; used by `resolve_cross_file_python` and `resolve_python_relative_imports`) lists first every statement that binds the name explicitly (bound == symbol, looked up by its original name), then whole-module entries (`import x`, `from m import *`). The original-name fallback is dropped: no existing test needed it, so `from .a import far as f` no longer brings `far` in.
- Tests (each of the 3 failed on the previous code, in at least one mode: the helper loops marker false/true, symbol then position, and stops at the first failed assert, so the per-mode split was not recorded; log reports_dev/definition-fixes/prefix-py-binding.txt: 3 failed, 10 passed): `python_explicit_binding_beats_an_earlier_one_line_alias`, `..._multi_line_alias`, `..._star_import`. Guards, passing before and after: `python_star_import_still_resolves_when_nothing_binds_the_name`; `python_original_name_of_an_alias_is_not_brought_in` (new, pins the dropped fallback; not run on the old code, which would fail it). Unit test `test_extract_imports_multi_line_alias_and_continuation` checks the candidate order. Final: definition_fixes_v1 59 passed, lib 193, clippy --all-targets exit 0, rustfmt ok.
- After: definition_fixes_v1 58 passed; definition_workspace_cross_file_v1 6; remaining_test definition 11; sibling_resolver_gaps_v1 definition 8; med_cleanup_bundle_v1 definition 1; med_low_schema_cleanup_v1 definition 2; --lib commands::remaining 193; clippy -p tldr-cli --all-targets -D warnings exit 0 (CARGO_BUILD_JOBS=3); rustfmt --check ok.


## Addendum 2: original-name fallback kept as a last resort (review finding)
- Position mode on `far` in `from .a import far as f` (import line, col 15) gave `unresolved` (exit 1) after the previous change; before it resolved to a.py. That is a go-to-definition regression, so the fallback is back, narrowed: `python_import_candidates` order = explicit bindings, whole-module/star entries, then statements that only spell the symbol as an alias original. This departs from the coordinator order ("drop unless a test needs it"): reason is the regression, not an existing test.
- Consequence: `--symbol far` with `from .a import far as f` resolves to a.py again (exit 0) instead of 20. An explicit binding still beats an earlier alias or star import (the 3 binding tests pass).
- Test `python_alias_original_name_is_a_last_resort` (replaces `python_original_name_of_an_alias_is_not_brought_in`): symbol `f`, position on the import token, symbol `far`, with and without marker. Failed on the code before this addendum (reports_dev/definition-fixes/prefix-alias-original.txt, 1 failed).
- After: definition_fixes_v1 59 passed; definition_workspace_cross_file_v1 6; remaining_test definition 11; sibling_resolver_gaps_v1 8; med_cleanup_bundle_v1 1; med_low_schema_cleanup_v1 2; lib 193; clippy --all-targets exit 0; rustfmt ok.
