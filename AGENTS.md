# AGENTS.md

## Commands
- Build: `cargo build`, `cargo build --release`
- Test: `cargo test`, `cargo test <test_name>` (specific test)
- Lint: `cargo clippy` (Rust linter)
- Typecheck: `cargo check`
- CLI: `cargo run -- <args>` (e.g., `--check <file.org>`, `--fix <file.org>`)

## Architecture
- Entry point: `src/main.rs`
- `Document::from_content()` for tests (no file path needed)
- Rules: `Rule` trait (check), `Fixable` trait (fix). Fixable rules return `Some(self)` from `Rule::as_fixable`. `Fixable::stage` places the fix in the pipeline (`fix_all` in `src/rules/mod.rs`): content, then whitespace, then layout.
- Rules in `src/rules/` include their own tests.

## Conventions
- SOLID principles required
- No single-letter variables; all names meaningful
- No comments unless asked
- Rule tests use `Document::from_content()`; I/O tests use `tempfile::TempDir`

## Gotchas
- Do not commit unless explicitly asked
- Run `cargo clippy` and `cargo check` after code changes
- ORG013 (bare URL) ignores URLs in verbatim blocks, in raw inline markup (`raw_markup_end` in `src/inline_markup.rs`), in keyword values (except `#+CAPTION`) and in property values (`LineKind::Property`)
- New rules: add to `all_rules()` in `src/rules/mod.rs` (single registry, fixable or not)
