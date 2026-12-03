## What this changes

A short description of the change.

## Why

The problem it solves, or the issue it closes (for example `Closes #12`).

## How it was tested

- [ ] `cargo ktest` (kernel changes)
- [ ] `python3 scripts/mock-bridge.py --check` (shell, protocol or AI changes)
- [ ] `cd ai-bridge && cargo test` and `cargo clippy --all-targets` (AI Bridge changes)
- [ ] Tried it by hand in QEMU

## Checklist

- [ ] Tests added or updated for the changed behaviour
- [ ] Documentation updated (README, `ai-bridge/README.md`, or a linked pull request in [PsyDianOS/docs](https://github.com/PsyDianOS/docs))
- [ ] No API keys or other secrets in the change
- [ ] AI-suggested commands still go through the kernel's risk policy
