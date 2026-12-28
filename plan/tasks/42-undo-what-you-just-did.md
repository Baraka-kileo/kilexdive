# 42. Undo what you just did

Size: medium. Needs: [06](06-send-what-is-done-and-what-is-left.md).

## Why
people dare to use it when mistakes are easy to reverse.

## Where
`crates/buadive-agent/src/task_record.rs`, `crates/buadive-agent/src/executor.rs`

## What to do
Keep how to reverse each step when possible: old text, old switch position, moved file. Say honestly when something cannot be undone.

## Done when
typing, switching a setting and moving a file can be undone, and a sent message gives a clear "cannot".

## Learned
