# 14. One short request for notes

Size: small. Needs: [13](13-find-the-best-spot-beside-an-item.md).

## Why
`annotate_screen` lets the AI guess positions and costs many tokens.

## Where
`crates/buadive-agent/src/executor.rs`, `crates/buadive-agent/src/prompt.rs`

## What to do
Add a tool `note` with `{"items":[{"at":"e18","say":"Start here"}]}`. `at` is an item id or name. Up to 5 items, 8 words each; longer text is refused with a clear message. Replace the long text of tool 23 so the instructions do not grow.

## Done when
a small model gets 9 of 10 "where is…" requests right in our test page.

## Learned
