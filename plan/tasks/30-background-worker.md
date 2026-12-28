# 30. Background worker

Size: large, split it first. Needs: [10](10-keep-the-job-when-the-ai-starts-fresh.md).

## Why
one screen has one mouse, but reading, writing files and searching do not need it.

## Where
`crates/buadive-agent/src/harness.rs`, `crates/buadive-providers/src/engine.rs`

## What to do
A second job gets its own job record and AI session. It may use tools that do not touch the mouse, keyboard or front window. When it needs the screen it waits its turn. Two jobs at most at first. Split this task before starting.

## Done when
a report is being written while the user is helped on screen, and stopping one does not stop the other.

## Learned
