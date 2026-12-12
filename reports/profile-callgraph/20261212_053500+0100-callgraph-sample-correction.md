# Correction to the call-graph profile of 20261212_051452

The profile report describes its input as "401 .ts (5,947,635 B)". That is incomplete. A TypeScript call graph also scans .js/.mjs/.cjs, and the scanner does not skip dist/. Counted afterwards with /usr/bin/stat (GNU stat in PATH fails on -f):

- .ts: 401 files, 5,947,635 B, largest 304,580 B (scripts/llm-ext/src/index.ts)
- .js: 2 files, 25,886,651 B, largest 15,038,512 B (scripts/llm-ext/dist/llm-ext.js)
- .mjs: 6 files, 36,234 B

So about 81 percent of the scanned bytes were two bundled .js files. The profile cannot say how much of the Step 4 time (89 percent of wall) and of the ts_node_parent / extract_calls shares came from authored source and how much from the bundles. The window variance in the Step 4 table (ts_node_parent 22 percent in win1, 5 percent in win2) fits one huge file being processed in win1, but that is a guess too.

Consequence: do not spec a parent() or walker change from that profile alone. Re-profile on authored source only (a .tldrignore with dist/, or the src folder) and compare user+sys with the bundles present.

Also read afterwards: the "only one rayon worker" finding is probably the slot grant under load 42-58, not a defect; the cause was not read.
