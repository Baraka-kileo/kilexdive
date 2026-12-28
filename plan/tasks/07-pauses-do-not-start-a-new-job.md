# 07. Pauses do not start a new job

Size: medium. Needs: [04](04-do-not-wipe-the-request-on-actually.md).

## Why
the last line of `route` treats any unknown sentence as a new job. In one real log, 21 of 27 "new jobs" were the same request.

## Where
`crates/buadive-agent/src/agenda.rs` (`pub(crate) fn route`)

## What to do
Port the rules of `plan/reference/turn_joiner.py`. New job only for clear openers ("new task", "in the meantime") or a full, unrelated command after a real pause. When unsure, keep it in the same job. Turn its sentence list into Rust tests.

## Careful
the rules were written after reading one log. Test with new sentences too.

## Done when
all sentences in that list pass and all old `agenda.rs` tests still pass. Where an old test disagrees, write down which and why before changing it.

## Learned
