# 32. Two rows in the notch

Size: small. Needs: [22](22-one-notch-that-grows-and-shrinks.md), [30](30-background-worker.md).

## Why
you must see both jobs at a glance.

## Where
`crates/buadive-app/src/notch.rs`

## What to do
One row per job with name and progress, plus its own stop. A finished job says so once and waits.

## Done when
it matches "Two jobs at once" in the preview with two real jobs.

## Learned
