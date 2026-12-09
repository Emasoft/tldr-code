# Memory write: git index.lock mtime-age discriminator

- Page: ~/.claude/plugins/data/ai-maestro-janitor-ai-maestro-plugins/memory/git-concurrent-readers-take-the-index-lock.md
- Atom updated: ATOM-PDWV-TPD2 (remediation atom)
- Lesson added: [^6], lesson-id ATOM-O4QW-4AXG
- Keywords added: index.lock_file_exists, another_git_process_seems_to_be_running, cannot_create_index.lock, git_blocked_by_lock, is_the_lock_stale, zero_byte_lock_file, ps_showed_no_process_so_I_deleted_it, shared_repo_two_sessions, empty_lsof_is_not_proof_of_stale, lock_mtime_age_discriminator
- Also extended page frontmatter description: with "is the lock stale or is another session writing / a ps snapshot showed no owning process so I deleted the lock / shared repo two Claude sessions / empty lsof is not proof a lock is stale" (was missing these symptom phrases per memgrep's own warning)
- Fact recorded: neither an empty ps snapshot nor a 0-byte lock discriminates live-vs-orphaned (git creates the lock empty and holds it open while writing; a snapshot only proves one instant). The mtime age was the discriminator that carried the removal: lock stamped 22:13, removed 22:24 (11 min) — no git commit legitimately holds the index that long. Direct check: lsof <repo>/.git/index.lock (any row = live writer).
- memgrep validate: exit=0, "NONE" (no findings)
- memgrep lint: exit=0, "0 finding(s), none at or above ERROR (1 scope(s): USER)"
