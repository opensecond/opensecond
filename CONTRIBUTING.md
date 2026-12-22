# Contributing to OpenSecond

Thanks for helping. This page is the whole process.

## Layout

See [docs/architecture.md](docs/architecture.md): every folder and why it exists.

## Toolchain

`rust-toolchain.toml` pins the compiler; `rustup` picks it up. The workspace's
`rust-version` is the MSRV and moves only together with that file.

For the TypeScript side (`apps/desktop`, `apps/mobile`, `apps/web`, `apps/extension`, and
`packages/`), use the Node in `.nvmrc` (CI runs exactly that one; `nvm use`, `fnm use` or `volta`
read it; `engines` takes 22.18 or a later 22, which runs `app.config.ts`'s TypeScript imports, and
`@types/node` matches that floor) and the pnpm version pinned in `package.json` (`npm install -g
pnpm@<that version>`, or `corepack enable` on Node versions that still ship corepack), then
`pnpm install --frozen-lockfile`. Run `pnpm --filter @opensecond/desktop run dev:electron`
to launch the Electron desktop app, and `pnpm --filter @opensecond/desktop run electron:install`
if Electron's binary wasn't downloaded during install.

On Windows you need the Visual Studio Build Tools with the "Desktop development with C++"
workload (MSVC and the Windows SDK) to compile the Rust crates (`opensecond-server`, `opensecond-runner`,
`opensecond-cli`).

On macOS the Xcode command line tools are enough for the Rust crates and the Mac helper (`apps/hands`).

## Before you open a pull request

CI (`.github/workflows/ci.yml`) runs these, with these flags, and sets
`CARGO_BUILD_WARNINGS=deny` so any warning (rustc, clippy, rustdoc or Cargo's own) fails.
Run the same locally:

```sh
export CARGO_BUILD_WARNINGS=deny
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features --locked
cargo doc --workspace --all-features --no-deps --locked
cargo nextest run --workspace --all-features --locked
cargo test --workspace --all-features --doc --locked
cargo build --workspace --release --locked
cargo deny --locked check advisories bans licenses sources
cargo machete
gitleaks git --config .gitleaks.toml --redact .
gitleaks dir --config .gitleaks-public.toml --redact .
```

CI also measures library coverage (`cargo llvm-cov nextest`) and runs the tests and the
release build on Windows and macOS once a change is gated for main (macOS when it touches what
the Mac app, its built-in server or a release builds: the `changes` job lists the paths that skip it), and on
every push to main. A pull request runs them on Linux. Only main and those gating runs save the Rust build cache; on Windows it also runs the app's `--self-check` and
builds, installs and uninstalls its installer. A maintainer merges a pull request only when the `ci-ok` check,
which needs every other job, is green. A pull request that changes the release
machinery (`.github/workflows/release.yml`, `xtask/`) also gets a dry run of the release
workflow; how a release is cut is in [docs/releasing.md](docs/releasing.md).

## Code standards

- Follow the [Rust API Guidelines](https://rust-lang.github.io/api-guidelines/).
- Clippy's `pedantic` group is on for the whole workspace. Silence a lint only with
  `#[expect(clippy::lint_name, reason = "why")]`, never a bare `#[allow]`.
- No `unwrap`, `expect`, `panic!` or `unreachable!` outside tests, unless the case is truly
  unreachable and an `#[expect]` says why. No `let _ =` on a value that must be used.
- Libraries return typed errors (`thiserror`); `anyhow` is for binaries' edges only.
- Every public item has a doc comment: `missing_docs` is a workspace lint, and every crate root
  starts with a `//!` line saying what the crate is.
- Visibility is as narrow as it can be (`unreachable_pub` is on): `pub(crate)` inside binaries.
- Both lints reach every crate root, tests included: each file in `tests/`, `examples/` and
  `benches/` starts with a `//!` line, and helpers shared between tests are `pub(crate)`.
- Keep modules small and focused: one module hides one decision.
- New behaviour comes with tests. Changes to the HTTP contract come with a contract test
  in `crates/opensecond-api/tests` and in the server.
- A decision that is hard to reverse gets an ADR in `docs/adr`.

## Commits

Small commits with a clear subject line in the imperative ("Add the pairing route").

## License

By contributing you agree that your work is licensed under the PolyForm Noncommercial License
1.0.0, as in [LICENSE](LICENSE) and the README, without any additional terms or conditions.

## Secrets and personal data

Never commit secrets, tokens, keys or `.env` files, and keep real personal data out of code,
tests and docs: no real names, IP addresses, hostnames or email addresses (use `example.com`).
The CI scan enforces this with gitleaks and `.gitleaks.toml`.

## Writing for a public repository

Code, comments, test names, docs, ADRs, commit messages and pull request texts describe the
feature and its technical reasons, and nothing else:

- no people, by name or otherwise, and no account of who asked for or decided something;
- no private task or ticket ids, no private paths (home directories, a tool's local data
  directory) and no private sources (internal reports, private repositories, chats);
- a reason is technical: a constraint, a measurement, an alternative compared on its merits. A
  public project may be named as prior art.

The contract's wire words (a header name, a JSON value, a link scheme, a file name) are values,
not prose: each crate or app keeps them in one place (`opensecond-api`'s `wire` module,
`opensecond-core`'s `memory::wire` and `task::wire`, `apps/desktop/src/api/`, the mobile
app's `src/api/wire.ts`), each with a doc comment saying what it names.

CI enforces part of this on the files of each commit: `.gitleaks-public.toml` has rules for
home-directory paths and for phrases that say who asked for or decided something. Test data is
allowed by the rules' allow lists. The rest is for the author and the reviewer.

### Pull request texts and commit messages

A pull request's title and body are short and public-facing: what changes for a user or a
developer, why, and how to test it, in five to ten lines. The template
(`.github/pull_request_template.md`) has that shape. Commit messages follow the same rule.

- No details of private builds or forks of OpenSecond: how one talks to its own server, its own
  settings or names, or a move to or from another server.
- No security internals beyond what a reviewer of the change needs. How tokens, codes or keys
  are made, kept or checked, and how release credentials are laid out, belong in `SECURITY.md`
  or the docs, where they are reviewed with the code.
- No machine, account, task or session ids, and no figures from someone's own setup (their
  device names, counts or timings).

A required check reads every pull request's title, body and commit messages for ids and for
words that belong only to private builds, and fails the pull request when it finds one.
