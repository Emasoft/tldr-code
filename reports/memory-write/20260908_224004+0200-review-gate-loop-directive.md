## Command run
```bash
echo "DO NOT treat a looping review-gate as something to escape silently with the \`REVIEW-GATE: NO REVIEW POSSIBLE\` hatch turn after turn, BECAUSE the per-turn adversarial review fork is supposed to work and a loop is a defect the owner wants fixed at its source, not routed around. DO report the loop to the agentlenspro Claude session (ListAgents -> the \`agentlenspro-*\` peer, SendMessage with the observed facts: which hooks fire, what the turn actually changed, the ignored env override) and tell the user it was reported. USER directive 2026-09-08; the first time it was given it was lost in a compaction and went unsent for hours." | memgrep update-mem-atom --page "~/.claude/projects/-Users-USER-Code-tldr-code/memory/review-gate-hook-fires-forever.md" --atom ATOM-8EMA-D5IC --lesson --keywords "review gate loop,review fork loop every turn,stop hook keeps demanding a fork,hook loop who to report to,report to agentlenspro,sendmessage agentlenspro,adversarial review hook broken,hatch line every turn"
```

## Command output
```
Error: only 8 distinct keyphrase(s) for this lesson; 10 is the minimum (MEMGREP_MIN_KEYWORDS).
Keywords are the RECALL SURFACE — `recall` ranks on them and IGNORES the body, so a thin list makes this lesson unfindable no matter how good its content is.
Add the phrases a FUTURE session will arrive with, not the jargon of the fix: the SYMPTOM in the user's words, the error text, the identifier/env var/flag by name, the wrong-but-natural guess someone would search first, and the question this lesson answers.
```
---VALIDATE/LINT---
```
NONE  ~/.claude/projects/-Users-USER-Code-tldr-code/memory/review-gate-hook-fires-forever.md
validate exit=0
lint exit=0
```

## Retry command (10 keywords)
```bash
echo "DO NOT treat a looping review-gate as something to escape silently with the \`REVIEW-GATE: NO REVIEW POSSIBLE\` hatch turn after turn, BECAUSE the per-turn adversarial review fork is supposed to work and a loop is a defect the owner wants fixed at its source, not routed around. DO report the loop to the agentlenspro Claude session (ListAgents -> the \`agentlenspro-*\` peer, SendMessage with the observed facts: which hooks fire, what the turn actually changed, the ignored env override) and tell the user it was reported. USER directive 2026-09-08; the first time it was given it was lost in a compaction and went unsent for hours." | memgrep update-mem-atom --page "~/.claude/projects/-Users-USER-Code-tldr-code/memory/review-gate-hook-fires-forever.md" --atom ATOM-8EMA-D5IC --lesson --keywords "review gate loop,review fork loop every turn,stop hook keeps demanding a fork,hook loop who to report to,report to agentlenspro,sendmessage agentlenspro,adversarial review hook broken,hatch line every turn,no review possible hatch,directive lost in compaction"
```

## Retry output
```
⚠ add-lesson: keyword(s) `directive_lost_in_compaction` share no word with ~/.claude/projects/-Users-USER-Code-tldr-code/memory/review-gate-hook-fires-forever.md's `description:` (currently: ""the Stop hook keeps demanding a review fork every turn / review-gate says this turn edited or committed when I judged nothing was edited / memgrep and heredoc writes DO count as edits / accused a guard of lying and was wrong / what counts as an edit / Stop hook blocking error / review-supervisor says changes landed with no adversarial review / tool counts writes I did not / spawning the fork it asks for does not clear the gate / agentlenspro review-gate blocks turn end in a loop / the gate fires again right after a subagent finishes / why does the same hook fire on a pure text turn / a Stop hook I cannot satisfy / hook demands a subagent then fires when the subagent stops / infinite fork loop from a Stop hook / AGENTLENS_REVIEW_FORK=off is ignored / review-gate --status prints nothing / how do I tell whether my fork satisfied the gate / a hook registered on two events in settings.json / same command under both Stop and SubagentStop / adversarial review fork gate will not clear / burning turns on a hook I keep complying with / should I edit the owner global settings.json to stop a hook""). `recall` ranks on description+title+tags ONLY, so a lesson reachable solely through these keywords is UNFINDABLE by symptom search — extend `description:` to cover them (e.g. `memgrep update-mem-topic` the frontmatter), or expect this lesson to surface only via `memgrep find`/an exact atom-id lookup.
ATOM-BYRX-FGDB	^2	~/.claude/projects/-Users-USER-Code-tldr-code/memory/review-gate-hook-fires-forever.md
```

## Post-write validate/lint
```
NONE  ~/.claude/projects/-Users-USER-Code-tldr-code/memory/review-gate-hook-fires-forever.md
validate exit=0
lint exit=0
```
Lesson written as [^2] ATOM-BYRX-FGDB, attached to ATOM-8EMA-D5IC. Tool emitted a non-fatal keyword-recall warning (one keyphrase shares no word with the page description) but wrote the lesson; validate/lint both clean (0 findings).
