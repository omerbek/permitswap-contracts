# Contributing to Permitswap Contracts

Thank you for your interest in contributing! This guide will help you get started.

## Toolchain

You need:
- Rust with the `wasm32v1-none` target
- stellar-cli 30.0.1 or newer

See the README's Build and test section for installation instructions.

## Getting Started

1. Fork and clone the repository:
```bash
git clone https://github.com/<your-username>/permitswap-contracts.git
cd permitswap-contracts
git remote add upstream https://github.com/permitswap/permitswap-contracts.git
```

2. Build the contracts:
```bash
make build
```

## Development Commands

Run these in order (the order matters because factory tests embed the built wasm):

- `make build` - Build all contracts
- `make lint` - Run clippy and rustfmt checks
- `make test` - Run all tests

## Project Structure

- `crates/pool/` - Pool contract
- `crates/factory/` - Factory contract
- `crates/lp-token/` - LP token contract
- Unit tests live next to the code (e.g., `crates/pool/src/test.rs`)
- Integration tests live in each crate's `tests/` folder

## Writing Tests

- Add unit tests in `src/test.rs` files
- Add integration tests in `tests/` folders
- Ensure tests pass with `make test`
- All new behavior must have test coverage

## Commit Style

Use short, conventional commit messages:
- `feat: add new pool function`
- `fix: correct fee calculation`
- `test: add factory integration test`
- `docs: update README`

## Before Submitting a Pull Request

1. Run all checks:
```bash
make lint && make test
```

2. Ensure no existing error codes or storage keys are renumbered or renamed

3. Add tests for new behavior

4. Link the issue with `Closes #<issue number>`

## Pull Request Guidelines

- Describe what changed and why
- Include test coverage
- Ensure all checks pass
- Keep commits focused
- Do not renumber error codes or storage keys
