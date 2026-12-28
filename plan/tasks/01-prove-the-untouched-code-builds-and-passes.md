# 01. Prove the untouched code builds and passes

Size: small. Needs: nothing.

## Why
we need to know what already fails before we change anything.

## Where
`.github/workflows/ci.yml`

## What to do
Add a branch line so CI also runs on pushes to `experience`. If GitHub shows workflows as off for this fork, ask the user to open the Actions tab once and turn them on. Write the results below, including tests that already fail.

## Done when
one CI run on `experience` has finished and its Windows result is written here.

## Learned
28 December 2026: all Windows tests of the unchanged code pass on GitHub, in about 7 minutes. No test failed before we started. The Mac run was still waiting for a machine.
