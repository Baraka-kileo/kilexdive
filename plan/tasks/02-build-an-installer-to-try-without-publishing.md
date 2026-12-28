# 02. Build an installer to try, without publishing

Size: small. Needs: [01](01-prove-the-untouched-code-builds-and-passes.md).

## Why
the user must be able to try each step on their own PC.

## Where
`.github/workflows/windows-release.yml`, `scripts/package.ps1`

## What to do
Copy only the build job to a new `try-build.yml` that runs by hand on any branch and keeps the setup file as a download for 7 days. No publish job.

## Done when
a setup file made from `experience` can be downloaded, and no public release was made.

## Learned
