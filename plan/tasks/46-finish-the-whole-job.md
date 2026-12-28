# 46. Finish the whole job without "continue"

Size: medium. Needs: [06](06-send-what-is-done-and-what-is-left.md).

## Why
Today the AI may say "done" after one part and then waits for the user. Browser Use keeps a checklist and only finishes when everything on it is done.

## Where
`crates/buadive-agent/src/harness.rs`, `crates/buadive-agent/src/task_record.rs`, `crates/buadive-providers/src/stream_parser.rs`, `crates/buadive-agent/src/prompt.rs`

## What to do
- For a job with several parts the AI adds `"todo":["part","part"]` to its first answer, and later only `"finished":[1]`. Our code keeps the list in the job record.
- "Done" with open parts is refused, at most twice in a row without progress: "Still open: … Do it now, or say what blocks it."
- "Continue", "go on" or "keep going" picks up the first open part of the last job and works on to the end, not one step.
- Only stop to ask when it truly cannot go on, or before sending, paying, posting or deleting.
- Finish with one short report: what was done, and what was not and why.

## Done when
A job with five parts runs to the end after one sentence, a false "done" after part one is refused, and a job that is really blocked stops with the reason instead of looping.

## Learned
Browser Use 0.11 rules: success only "if the full USER REQUEST has been completed with no missing components"; it plans in a list, checks if the last action worked, and tries another way when stuck.
