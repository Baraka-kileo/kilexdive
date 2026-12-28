# 18. Explain a page on the page

Size: medium. Needs: [14](14-one-short-request-for-notes.md), [17](17-notes-stay-with-their-item.md).

## Why
"What does this say?" should show where each point comes from.

## Where
`crates/buadive-agent/src/executor.rs`, `crates/buadive-uia/src/engine.rs`

## What to do
Let a note's `at` also be a few exact words from the page. Our code finds the text item with those words and marks it. If the words are not found, show the point in the report card without an arrow. Never point at a guess.

## Done when
on five real articles every arrow lands on text that supports its point.

## Learned
