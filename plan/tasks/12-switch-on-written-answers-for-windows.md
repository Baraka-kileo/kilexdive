# 12. Switch on written answers for Windows

Size: medium. Needs: [01](01-prove-the-untouched-code-builds-and-passes.md).

## Why
`caption.rs` already writes answers in empty space, but only on Mac.

## Where
`crates/buadive-cursor/src/lib.rs`, `crates/buadive-cursor/src/screenshot/windows.rs`, `crates/buadive-core/src/config.rs` (`fn shows_answers_on_screen`)

## What to do
Write the Windows version of `capture_without`. Our own windows are already left out of captures by `WDA_EXCLUDEFROMCAPTURE`. Then remove the Mac-only limits, and show the setting on Windows.

## Done when
on a real Windows PC a question is answered in an empty part of the screen, on normal and 150% screen scaling.

## Learned
