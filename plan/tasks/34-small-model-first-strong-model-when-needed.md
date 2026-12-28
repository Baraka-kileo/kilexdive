# 34. Small model first, strong model when needed

Size: medium. Needs: [03](03-measure-where-we-start.md), [33](33-shorter-instructions.md).

## Why
speed and cost, same quality.

## Where
`crates/buadive-agent/src/model_profile.rs`, `crates/buadive-core/src/config.rs` (`stuck_escalation_model`)

## What to do
Use the small model for single, clear steps. Go to the strong one for plans with several parts, after one failed check, or for reports. Moving up for one stuck turn already exists; build on it. Show in the log which was used and why.

## Done when
the test requests finish as often as with the strong model alone, and are at least 25% quicker.

## Learned
