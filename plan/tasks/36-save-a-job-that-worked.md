# 36. Save a job that worked

Size: large, split it first. Needs: [10](10-keep-the-job-when-the-ai-starts-fresh.md).

## Why
the second time should need no AI.

## Where
`crates/buadive-core/src/memory.rs`, `crates/buadive-agent/src/local.rs`

## What to do
After success offer "Remember this?". Save item names and steps, never positions, passwords or private text. On replay check each item before acting; if one is missing, hand over to the AI from that step. Sending, paying and deleting are asked every time.

## Done when
a five-step job replays without AI, and a changed page hands over instead of clicking wrong.

## Learned
