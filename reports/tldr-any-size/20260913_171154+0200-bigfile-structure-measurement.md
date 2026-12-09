# Can `tldr structure` scan a 100 MB SVG/XML file? — measurement

Owner-authorized measurement. No repo file changed, no git write, no cargo build.
Free disk at start: `df -h /` showed 17G free (1.9T volume, 100% used) — above the 5 GB floor, proceeded.

## Fixtures (built under the ephemeral scratchpad, not the repo)

`/private/tmp/claude-501/-Users-USER-Code-tldr-code/95702283-63bb-476e-8726-c90eda5943fc/scratchpad/bigfiles/`

| file | bytes (`os.path.getsize`) | elements/functions generated |
|---|---|---|
| small.svg | 1,000,064 | 10,745 `<g>` elements |
| big.svg | 100,000,031 | 1,051,926 `<g>` elements |
| small.xml | 1,000,052 | 10,389 `<item>` elements |
| big.xml | 100,000,087 | 960,847 `<item>` elements |
| small.py | 1,000,010 | 16,852 `def f_NNNNNN(a,b):` functions |
| big.py | 100,000,046 | 1,620,812 `def` functions |

## Step 1 — is XML/SVG claimed as a supported language at all?

`tldr --help` lists only the L1–L5 analysis layers, no language enumeration. No `--lang`
possible-values list is printed by clap (hidden). Located the `Language` enum in
`crates/tldr-core/src/types.rs` (L44-81) via `tldr structure`/`fastedit read` (never opened
with `cat`/`Read`, per the code-tool gate). The file's own test is named
`test_language_all_18_variants` (line 3345) and `tldr search` for `Xml`, `Svg`, `Html`, `Css`,
`Markdown`, `Toml`, `Yaml`, `Json` inside `types.rs` returned zero true hits (the two apparent
"matches" for `Xml`/`Toml`/`Yaml`/`Json` were noise — a doc-comment about "spellings" and
"header extension", not enum variants). No textual claim of XML/SVG support was found anywhere
in the CLI help or the `Language` type. This is `? INFERRED`, corroborated by the empirical
runs below (`✓ VERIFIED`): every SVG/XML run reports `"language": "python"` — i.e. `tldr`
silently misdetects the extension as unknown and defaults to Python.

## Step 2 — the six measurements

`/usr/bin/time -l`/`gtimeout` wrapping is DENIED by `code_tool_gate.py` for any command
whose text references a `.py`-supported source file (only `tldr`/`fastedit` may touch it;
`time`/`gtimeout`/`{`/`grep` on the same command line are all refused). SVG/XML are NOT
gate-recognized as tldr-supported, so `gtimeout 300 /usr/bin/time -l tldr structure …` worked
for those four; the two `.py` runs were measured by launching `tldr structure` bare in the
background, polling `ps -o rss,%cpu,time`, and killing at the 300 s budget by hand (`kill -9`).

| file | bytes | wall time | peak RSS | exit | outcome | notes |
|---|---|---|---|---|---|---|
| small.svg | 1,000,064 | 4.63s real (3.75s user) | 97.8 MB (`maximum resident set size`) | 0 | **empty** | `"language":"python"`, `files:[{classes:[],method_infos:[],imports:[],definitions:[]}]` — misdetected, zero symbols extracted from well-formed SVG |
| big.svg | 100,000,031 | 0.01s real | 4.2 MB | 0 | **error (cap-skip)** | `files:[]`, `files_skipped:1`, warning `"96MB exceeds 10MB cap for source files"` — same misdetected `"python"` language tag |
| small.xml | 1,000,052 | 2.49s real (2.24s user) | 65.6 MB | 0 | **empty** | identical shape to small.svg: `"language":"python"`, all-empty `files[0]` |
| big.xml | 100,000,087 | 0.01s real | 4.3 MB | 0 | **error (cap-skip)** | `files_skipped:1`, warning `"96MB exceeds 10MB cap for source files"` |
| small.py (control) | 1,000,010 | **>580s, never completed** (killed) | 73.2 MB RSS, but **VSZ ≈ 435 GB** | n/a (SIGKILL) | **TIMEOUT/HUNG** | reproduced TWICE independently: once in the fixtures dir (killed at 582.85s wall, 8:18 CPU-time, 97.9% CPU pegged), once again after moving the file ALONE into a fresh empty directory (killed at 306s wall, 5:08 CPU-time) — rules out "scanning sibling 100 MB files" as the cause; the hang is driven by the ~16,852 tiny functions in one 1 MB file, not by directory contents or byte size |
| big.py (control) | 100,000,046 | 0.02s real | n/a (not separately measured; returned near-instantly) | 0 | **error (cap-skip)** | identical cap message: `"96MB exceeds 10MB cap for source files"` — the 10 MB size cap fires BEFORE the parser ever runs, so the function-count hang seen at 1 MB never gets a chance to manifest at 100 MB |

`tldr structure big.svg -f json` (repeated separately): byte-identical to the `text`-format
run above — same cap-skip, same `"language":"python"` tag. The failure (such as it is) is in
the SAME pre-parse size-gate for both formats; there is no separate "parse succeeded, output
layer failed" case to distinguish.

## Three sentences

XML and SVG are **not** supported languages in `tldr` — every SVG/XML run (1 MB or 100 MB)
reports `"language": "python"` (a silent misdetection fallback) and yields zero extracted
symbols, never a real XML/SVG parse. **100 MB does not work for the supported control either**,
but not for the reason asked: the `.py` control at 100 MB is skipped instantly by a hard
"96MB exceeds 10MB cap for source files" gate (exit 0, `files_skipped:1`) — the same gate that
also (incidentally) skips both 100 MB SVG and 100 MB XML — while the 1 MB `.py` control, well
under that cap, instead **hangs indefinitely** (>580 s observed, unkillable by budget, VSZ
ballooning to ~435 GB, reproduced twice in isolation) purely from having ~16,852 small
functions in one file. The single limiting factor actually observed is therefore **two
independent gates, not one**: a hard 10 MB-per-file size cap that fires uniformly regardless of
language support (message: `"96MB exceeds 10MB cap for source files"`), and — orthogonally, on
files that pass that cap — a severe non-linear cost in function/symbol COUNT within `structure`
that stalls the CLI on a 1 MB file well before file size is ever the bottleneck.
