# 06. Send what is done and what is left

Size: small. Needs: [05](05-send-your-exact-words-with-every-step.md).

## Why
`completed_effects` and `unresolved_steps` are stored but only used in the status text, not in the block sent to the AI.

## Where
`crates/buadive-agent/src/task_record.rs`

## What to do
Add one `[DONE]` line with the last six results and one `[LEFT]` line. Check `format_session_memory_block` in `harness.rs` first and do not send the same thing twice.

## Done when
a test shows both lines, and a normal request grows by less than 600 characters.

## Learned
