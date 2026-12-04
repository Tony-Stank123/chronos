# Security policy

## Supported versions

Security fixes go into the latest release.

## Reporting a vulnerability

Please don't open a public issue. Use **[Report a vulnerability](https://github.com/Tony-Stank123/chronos/security/advisories/new)** on the Security tab of this repository. It is private between you and the maintainers.

Include what an attacker could do, the steps to reproduce it and the Chronos version (Settings › Quit Chronos shows it). You should hear back within a week.

## Scope

Things that matter most:

- reading, indexing or revealing files that Chronos should not touch
- running something the user didn't ask for, for example through a crafted file name, document or clipboard content
- anything that sends data off the computer

Chronos stores its index unencrypted under your Windows account; that is documented behaviour, not a vulnerability.
