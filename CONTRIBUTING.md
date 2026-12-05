# Contributing

Read [AGENTS.md](AGENTS.md) before writing code: it holds the quality rules,
and CI enforces most of them. Read [docs/architecture.md](docs/architecture.md)
before changing structure.

## Build and test

You need stable Rust (`rust-toolchain.toml` selects it), `cargo-deny`,
`cargo-machete` and Node.js (for `npx jscpd`). CI runs these checks on macOS
and Linux. Run them before opening a pull request:

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
npx --yes jscpd@5.4.3 --no-tips --exit-code 1
cargo deny check
cargo machete
cargo test -p <crate>       # fast inner loop
```

## Fuzzing

The fuzz bodies are `term` (in `flummux-term`), `keys` (in `flummux-server`)
and `codec` (in `flummux-protocol`), each in its crate's `fuzz` module. They
run on stable as part of `cargo test`, over the seeds in `fuzz/seeds/<body>/`.
Each takes a byte slice and panics when a property fails, so a `cargo fuzz`
target can wrap it in two lines; the package of such targets is proposed
separately. To keep an input that breaks a property as a regression test, add
it as a file in `fuzz/seeds/<body>/`.

## Pull requests

Each pull request solves one issue, to keep pull requests small. Open or find
the issue first. A bug fix comes with a regression test that fails without the
fix. [AGENTS.md](AGENTS.md) has the rest.

## Security issues

Do not open a public issue for a vulnerability. See [SECURITY.md](SECURITY.md).
