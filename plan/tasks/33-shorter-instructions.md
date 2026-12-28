# 33. Shorter instructions

Size: large, split it first. Needs: [03](03-measure-where-we-start.md).

## Why
every kind of job gets the same 22,810 characters, including rules for chess, Blender and Paint.

## Where
`crates/buadive-agent/src/prompt.rs`, `crates/buadive-core/src/app_notes.rs`

## What to do
Keep a core of at most 7,000 characters. Move each app's rules to its own part, added only when that app is in front. Keep the core the same in every request so the AI service can reuse it. Split this task by app before starting.

## Done when
the eight test requests finish as often as before, with at least half the instruction characters gone.

## Learned
