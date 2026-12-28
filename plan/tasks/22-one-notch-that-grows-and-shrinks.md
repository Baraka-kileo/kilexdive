# 22. One notch that grows and shrinks

Size: medium. Needs: [02](02-build-an-installer-to-try-without-publishing.md).

## Why
it should show only what matters now.

## Where
`crates/buadive-app/src/notch.rs`

## What to do
Rebuild the compact view after the preview: sleeping, heard words, working with progress, question, done. Width and height follow the content. Long answers no longer go here. Keep the detailed view as it is.

## Done when
every state matches the preview, at normal and 150% scaling, and the notch covers no window title buttons.

## Learned
