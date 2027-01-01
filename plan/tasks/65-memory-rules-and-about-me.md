# 65. Memory, step 1: rules, About me, the Memory page

Size: L. After 64 passes every check. Steps 2 to 4 are tasks 66, 67 and 68.

**Why:** Doable should remember how the user wants things done, in every chat and with every AI. It is a memory for doing jobs. Keep a thing only if it will help do a job.

## The same for all four steps
- Order of power: what the user says now, then the rule for this job or app, then general rules.
- Nothing in memory skips the question before sending, posting, paying, deleting or signing in.
- Save only what the user says, types or imports. Never from a web page or anything on the screen.
- Never save passwords or card numbers. ID numbers stay off About me and need a yes before use.
- New replaces old, doubles are joined, and long unused ones go only after a question.
- No new line in the AI's instructions without removing one. Never log or commit what the user said.

## What to build
1. **My rules**: "when, do this", tied to a job (email), an app or site (YouTube), or everything. Found before the job starts and again when an app comes into use. Full text only for rules that fit, at most short titles for the rest. Our code carries out common ones, such as using the tab that is already open. The user sees which rule was used.
2. **About me**: one short page, at most 300 words, sent with every job in a fixed place so the AI's cache helps. Name, contact details, likes. Needed because `recall_for` wants two matching words.
3. **Saving**: when told to remember, and when the user mentions something useful. Shows the saved words with Undo and Change. If it may be only for now, do it now and ask once "Always do this for ...?". After a no, never ask that again.
4. **Memory page**: see, change, delete, pause. **The user approves a draft of the look first.**
5. A long text such as a CV stays in a file that is searched only when needed.

## Done when
- About 30 real requests (songs, emails, forms, files, and some where no rule fits) pass, also with a small cheap model: the right rule is used, and none when none fits.
- The tab rule really uses the open tab.
- Memory is there after a restart and in a new chat. Pause works.
- Words on a page cannot save a memory. Questions before sending still come.
- What was not tried on a real screen is written here.

Code: `buadive-core/src/memory.rs`, `shortcuts.rs`, `kept.rs`; the tools `memory_save`, `memory_search`, `memory_read`; `recall_for` is called in `harness.rs`.

## Learned
- Whole jobs run against a pretend AI in `buadive-agent/tests/memory.rs`: the right rule, none when none fits, page text cannot save, pause, kept on disk.
- Not tried yet: a real AI or a small cheap model on a real screen. Asking before old, unused rules are removed is not built.
