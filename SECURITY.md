# Security policy

## Reporting a vulnerability

Please do not open a public issue for a vulnerability, credential exposure, or a
malicious release. Report it privately to the repository maintainer by email at
ali.sharjeel2014@gmail.com. Include the affected version or commit, operating
system, reproduction steps, and any logs that do not contain secrets.

If the report involves an API key, access token, or signing key, revoke or
rotate it before sending the report. Do not attach private keys or unredacted
configuration files.

## Supported versions

Only the latest `main` commit and the latest stable release are actively
maintained. Users should update from the official GitHub repository or build
from source, and should verify release checksums. Windows installers are not
code-signed yet.

## Security notes

BUA Dive can read screen content, access files, launch applications, and send
selected context to the configured model provider. Keep the confirmation
dialog enabled for sensitive workflows and do not use the agent on password
managers, banking sessions, or other credential-entry screens.
