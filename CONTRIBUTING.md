# Contributing

Read [AGENTS.md](AGENTS.md) before writing code: it holds the quality rules,
and CI enforces most of them. Read [docs/architecture.md](docs/architecture.md)
before changing structure.

## Build and test

You need stable Rust (`rust-toolchain.toml` selects it), `cargo-deny`,
`cargo-machete` and Node.js (for `npx jscpd`). CI runs these checks on Linux
only. Run them before opening a pull request, on a Mac too:

```sh
cargo fmt --all --check
scripts/check-unsafe-confinement.sh
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo clippy -p flummux --all-targets --no-default-features -- -D warnings
cargo build -p flummux --no-default-features
cargo test -p flummux --no-default-features
scripts/check-mcp-feature.sh
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
npx --yes jscpd@5.4.3 --no-tips --exit-code 1
cargo deny check
cargo machete
cargo test -p <crate>       # fast inner loop
```

## Fuzzing

The fuzz targets are `term`, `keys` and `codec`. Their bodies also run on
stable as part of `cargo test`, over the seeds in `fuzz/seeds/`, and CI checks
that the wrappers compile. To fuzz, run `cargo install cargo-fuzz` and use
nightly: `mkdir -p fuzz/corpus/term`, then
`cargo +nightly fuzz run term fuzz/corpus/term fuzz/seeds/term`. Use the same
shape for `keys` and `codec` with their own corpus and seed directories. For
`codec`, add `-- -malloc_limit_mb=32` after those paths, as in
`cargo +nightly fuzz run codec fuzz/corpus/codec fuzz/seeds/codec -- -malloc_limit_mb=32`.
To keep a crash as a regression test, copy its file from
`fuzz/artifacts/<target>/` into `fuzz/seeds/<target>/`.

## Pull requests

Each pull request solves one issue, to keep pull requests small. Open or find
the issue first. A bug fix comes with a regression test that fails without the
fix. [AGENTS.md](AGENTS.md) has the rest.

## Reporting a crash

When clients print `[lost server]`, look at the end of the server's log. A
panic is recorded there as an `ERROR` with its location and a backtrace: put
that whole record in the issue. If the log just stops, say so, and say whether
`FLUMMUX_LOG` was set or the disk was full: with neither, the server was killed
or crashed without a panic. A server you started yourself with `flummux server`
writes what its log cannot take to stderr, so look there too. The log is
`NAME.log` in the socket directory (see
[SECURITY.md](SECURITY.md#the-socket)), and `NAME` is `default` unless you
gave `-L`. Read the record before you post it: a panic message can quote text
from a pane.

## Security issues

Do not open a public issue for a vulnerability. See [SECURITY.md](SECURITY.md).
