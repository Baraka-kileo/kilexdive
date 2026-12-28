# 20. Guide me, I will click

Size: medium. Needs: [15](15-draw-notes-one-by-one-with-moving-arrows.md), [17](17-notes-stay-with-their-item.md).

## Why
people learn by doing it themselves.

## Where
`crates/buadive-agent/src/harness.rs`, `crates/buadive-uia/src/watcher/windows.rs`

## What to do
Show one note, then wait for the item to be clicked or the screen to change. No AI while waiting. If the user goes elsewhere, say so once and offer to show it again. Our app never clicks in this mode.

## Done when
a five-step settings change works from start to end with only the user clicking.

## Learned
