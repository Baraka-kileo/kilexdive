# 04. Do not wipe the request on "actually"

Size: small. Needs: [01](01-prove-the-untouched-code-builds-and-passes.md).

## Why
`apply_cumulative_voice_update` replaces everything said before when a sentence starts with "actually" or "instead".

## Where
`crates/buadive-agent/src/harness.rs` (`fn apply_cumulative_voice_update`, `fn is_explicit_correction`)

## What to do
Keep the earlier words and add the correction after them, marked as a correction. Only "never mind", "scratch that" and similar may clear.

## Done when
a test shows "Book a table for four on Friday" then "actually make it Saturday" still contains "four", and the old tests pass.

## Learned
