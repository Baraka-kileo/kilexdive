# 03. Measure where we start

Size: medium. Needs: [02](02-build-an-installer-to-try-without-publishing.md).

## Why
"faster" means nothing without a first number.

## Where
`crates/buadive-core/src/trace.rs`, `crates/buadive-app/src/main.rs` (the `Run` command has `--trace-out`)

## What to do
Write `plan/bench.md` with eight fixed requests: open an app, find a file, explain a page, point at a setting, search X and report, fill a harmless form, a long three-part job, a job with two pauses. For each record: time to first action, total time, AI steps, characters sent and received, finished or not. Three runs each with one small and one strong model.

## Done when
`plan/bench.md` has real numbers and the exact commands to repeat them.

## Learned
