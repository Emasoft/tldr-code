# Correction to the issues 21 and 33 recheck (same build, c410858a release)

The earlier report said #21 does not reproduce. That held only for a symbol defined in the named file. The reporter's widening case was run afterwards.

- `tldr definition --symbol zzNoSuchSymbolQ --file <one .ts file in the large llm-externalizer repo>`, no `--project`: still running after 150 s (killed by `timeout`). The tool prints "Cross-file project root ... (auto-detected; walked only if the name is not found in the file or its relative imports)", so it walks the whole repository.
- Sampled at 25 to 51 s on a host at load average about 130 to 190: the job child held the heavy slot, had 3.1 CPU-seconds in 51 s (about 6%), state stopped/niced, main thread and rayon workers parked. So on a saturated host the governor duty cycle slows this walk to a few percent of a core; how long the walk needs on a quiet host was not measured.
- Result: #21 stays OPEN for the absent-symbol case. Not caused by lookup alone; the root is auto-detected as the whole repo, and `--project` avoids it (as the issue says).
- #33: the 0.05 s result covers the no-return symptom only. The `curl` pattern returned "No results found" and the file was not checked for `curl`. `search_root_v1.rs::named_file_search_never_opens_its_siblings` already covers a named `.zshrc` in a temp folder (not a home folder with about 480 entries). The attribution "fixed by the named-file work" is a guess.
- The binary is the c410858a release build in `target-shared`, not the later commits.
