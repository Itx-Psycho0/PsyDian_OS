# Contributing to PsyDian OS

Thank you for your interest in PsyDian. It is a small Rust kernel for x86_64 with a host-side AI Bridge, and contributions of every size are welcome: bug reports, documentation fixes, tests, new shell commands or kernel features.

Please read the [Code of Conduct](CODE_OF_CONDUCT.md) first. To report a security problem, follow [SECURITY.md](SECURITY.md) instead of opening a public issue.

## Find something to work on

- Look for issues labelled **good first issue** or **help wanted**.
- The [roadmap](https://psydianos.github.io/docs/product/roadmap.html) and the "What's next" part of the [README](README.md) list the bigger goals (multitasking, user mode, a file system, an on-device model, ...).
- For anything larger than a small fix, open an issue first and describe what you plan to do, so we can agree on the approach before you spend time on it.
- Questions, ideas or stuck on a build? Ask in our [Discord server](https://discord.gg/HesMa5hnA3), in the `#help` forum.

## Set up

On Linux, macOS or Windows (WSL):

```bash
curl -fsSL https://raw.githubusercontent.com/PsyDianOS/PsyDian_OS/main/scripts/install.sh | bash
```

Or by hand: install [rustup](https://rustup.rs/), QEMU (`qemu-system-x86_64`), git, Python 3 and a C linker, then clone the repository. The right nightly toolchain and targets are installed automatically from `rust-toolchain.toml`. See [README.md](README.md) for details.

## Build, run and test

| Command | What it does |
|---|---|
| `cargo run` | Boot PsyDian in QEMU |
| `cargo ktest` | Run every kernel test inside QEMU |
| `python3 scripts/mock-bridge.py --check` | End-to-end smoke test with the mock AI Bridge |
| `cd ai-bridge && cargo test` | AI Bridge unit tests |
| `cd ai-bridge && cargo clippy --all-targets` | AI Bridge lints |

Before you open a pull request, run the tests for every part you changed. CI runs all of them again on every pull request.

## Make a change

1. Fork the repository and create a branch from `main`, named after what it does, for example `feature/scheduler`, `fix/serial-overflow` or `docs/paging-guide`.
2. Keep each pull request focused on one change. Small pull requests are reviewed faster.
3. Add or update tests for the behaviour you change. Kernel tests use `#[test_case]` and run in QEMU; a change that can crash the kernel belongs in its own file under `kernel/tests/`.
4. Update the documentation when behaviour changes: the README, `ai-bridge/README.md`, or the matching page in the [docs repository](https://github.com/PsyDianOS/docs) (a separate pull request there, linked from this one).
5. Write clear commit messages in the conventional style, with a body that explains what changed and why:

   ```text
   fix(shell): no second prompt after an AI answer

   Explain the problem, the cause and the fix in a few lines.
   ```

   Common types: `feat`, `fix`, `docs`, `test`, `refactor`, `chore`, `ci`. The scope is the part you touched, such as `memory`, `shell`, `protocol` or `ai-bridge`.

6. Open a pull request against `main` and fill in the template.

## Code guidelines

- **Kernel (`kernel/`)** is `no_std`. Keep `unsafe` blocks small and explain in a comment why each one is sound. Avoid heap allocation in interrupt handlers and on the panic path.
- **Errors, not panics.** A recoverable failure should become a diagnostic record with an error code (see [observability and error codes](https://psydianos.github.io/docs/reference/observability.html)), and the kernel should keep running.
- **The AI never gets authority.** Commands suggested by the AI must go through the risk policy in `kernel/src/shell/commands.rs` and the filter in `ai-bridge/src/safety.rs`. Changes that weaken either need a clear reason in the pull request.
- **No secrets in the repository.** API keys belong in `~/.config/psydian/ai.env` or environment variables, never in code, tests or documentation.
- Format Rust code with `rustfmt` before committing, and keep formatting-only changes out of feature pull requests.

## Review

A maintainer reviews every pull request. Expect questions and requests for changes; that is a normal part of the process. Once CI passes and the review is approved, a maintainer merges it.

### Comment commands

Members can steer issues and pull requests by writing a command on its own line in a comment (several commands can go in one comment). The bot answers with 👍 when a command worked, or with 😕 and a short reply explaining why not.

| Command | What it does | Who can use it |
|---|---|---|
| `/lgtm` | Adds the `lgtm` label ("looks good to me") | members, not the author |
| `/lgtm cancel` | Removes `lgtm` | members |
| `/approve` | Adds the `approved` label | maintainers, not the author |
| `/approve cancel` | Removes `approved` | maintainers |
| `/hold` | Adds `do-not-merge/hold`; the **No hold** check then fails and the pull request cannot be merged | members |
| `/unhold` | Removes the hold | members |
| `/retest` | Re-runs failed CI jobs for the latest commit | members |
| `/assign [@user ...]` | Assigns people, or yourself when no name is given | members |
| `/unassign [@user ...]` | Removes assignees, or yourself when no name is given | members |
| `/label name` | Adds an existing label, for example `/label bug` | members |
| `/remove-label name` | Removes a label | members |
| `/close`, `/reopen` | Closes or reopens the issue or pull request | members, or the author |
| `/help` | Lists these commands | anyone |

Notes:

- Pushing new commits removes `lgtm`, so it always refers to the latest code.
- `lgtm` and `approved` are signals for people. A real review with GitHub's **Approve** button is still what the merge rules require.
- First-time contributors' CI runs need a maintainer to click **Approve and run** on the pull request (GitHub's built-in version of Prow's `/ok-to-test`).
- The command logic lives in [.github/scripts/commands.js](.github/scripts/commands.js), with tests in `commands.test.js`.

## License

PsyDian is dual-licensed under the [MIT License](LICENSE-MIT) or the [Apache License, Version 2.0](LICENSE-APACHE), at your option.

Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in PsyDian, as defined in the Apache-2.0 license, shall be dual-licensed as above, without any additional terms or conditions.
