# Unit 5 verdict: can the daemon `dead` handler report skipped files?

CAN — and it already does. The uncommitted change in
`crates/tldr-daemon/src/handlers/callgraph.rs` is correct. The count it emits is exact, not an
approximation.

## The question the unit asked

The ledger row framed it as an open design question: the handler derives `all_functions` from
call-graph EDGES and never walks files, so unlike every other path there may be no skip list to
surface at all. That framing is answered NO — there is a skip list, it just was not on the type
the handler used to consume.

## Evidence, file and line

1. `crates/tldr-core/src/callgraph/cross_file_types.rs:1303` declares `pub warnings: Vec<String>`
   on `CallGraphIR`. Its doc comment at lines 1297 to 1302 states its contract: "Scanned source
   files the builder could not read or parse and therefore dropped, one `Skipped <path>: <reason>`
   line each" and "The files are NOT in `files`; this is the only record that they existed."

2. `crates/tldr-core/src/callgraph/builder_v2.rs:154` is the ONLY site in the crate that pushes
   into that vector: `warnings.push(crate::fs::skipped_file_warning(&abs_path, reason))`, with the
   vector declared at `builder_v2.rs:142`. One entry per skipped file, nothing else.

3. The three other `warnings.push` sites in `callgraph/` push into DIFFERENT receivers and do not
   reach `CallGraphIR.warnings`:
   - `builder_v2.rs:330` and `builder_v2.rs:580` push `ResolutionWarning` values into the field
     declared at `builder_v2.rs:277`, which belongs to a different struct.
   - `types.rs:757` pushes into `diag.resolution_warnings`, declared at `types.rs:205`.

   This is the check that matters and it is the one that is easy to skip. A grep for
   `warnings.push` returns four hits; three of them are a different vector. Reading only the hit
   list, and not each hit's receiver, produces the false conclusion that `warnings` mixes skipped
   files with resolution diagnostics, which would make `ir.warnings.len()` a proxy for the
   skipped-file count rather than the count itself.

4. Therefore `handlers/callgraph.rs:217`, `result.files_skipped = ir.warnings.len()`, is an exact
   count and not a proxy, and `:218`, `result.warnings = ir.warnings`, carries the per-file
   reasons through unchanged.

## Why the cache had to be bypassed

`ProjectCallGraph` structurally cannot carry the skip list. Both converters build the graph from
edges alone and copy no warnings field:
- `crates/tldr-core/src/callgraph/builder.rs:68` `project_graph_from_ir`
- `crates/tldr-core/src/callgraph/builder.rs:86` `project_graph_from_ir_ref`

`state.get_or_build_call_graph` caches a `ProjectCallGraph`. So a `dead` handler that went through
that cache would have no skip list available at any price. The comment at
`handlers/callgraph.rs:169` to `:178` states this and it is accurate.

## The remaining design call, and the recommendation

Keeping the bypass costs `dead` the shared graph cache that `calls`, `impact` and `arch` use, so
`dead` rebuilds the graph on every request. The alternative is caching a graph-and-warnings pair.

Recommendation: KEEP THE BYPASS. Correct today, and the cost is a rebuild on a path nothing has
shown to be hot. The existing `ponytail:` comment at `handlers/callgraph.rs:176` already names the
ceiling and the upgrade path, which is the right shape for a deferred optimization. Adding the
cache pair now would be a speculative change to a shared cache used by three other handlers, in
service of a cost nobody has measured.

## What is NOT established

No test exercises this. No daemon test asserts on any handler's output content, so nothing would
catch a regression that dropped `files_skipped` back to zero. That gap is real and is tracked
separately; this verdict is about whether the handler CAN report, not about whether the behaviour
is guarded.
