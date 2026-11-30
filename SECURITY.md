# Security Policy

PsyDian is a research prototype that runs in QEMU. It is not meant to protect real data or to run on production machines. We still take security problems seriously, especially anything that weakens the AI safety design.

## Supported versions

Only the latest code on the `main` branch receives fixes.

## What counts as a security problem

For example:

- A way for an AI answer, or a frame sent over the serial line, to run a command without the user's confirmation, or to run a command the risk policy blocks
- A bypass of the command filter in `ai-bridge/src/safety.rs` or the checks in `kernel/src/shell/commands.rs`
- A malformed frame that crashes the kernel or corrupts its memory
- A way for an API key to leak into logs, frames, the repository or the kernel
- A prompt-injection path that makes the AI Bridge behave against its instructions in a harmful way

## How to report

**Please do not open a public issue for a security problem.**

Report it privately through GitHub: open the repository's **Security** tab and choose **Report a vulnerability**. Include:

- What the problem is and which part of PsyDian it affects
- Steps to reproduce it, or a proof of concept
- What you think the impact is

## What to expect

- We confirm we received your report within 7 days.
- We investigate, keep you updated, and agree a disclosure date with you.
- Once the fix is merged, we credit you in the release notes unless you prefer to stay anonymous.
