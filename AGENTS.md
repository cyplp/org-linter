# AGENTS.md

## Commands
- Build: `cargo build`, `cargo build --release`
- Test: `cargo test`, `cargo test <test_name>` (specific test)
- Format: `cargo fmt` (CI runs `cargo fmt --check`)
- Lint: `cargo clippy --locked --all-targets -- -D warnings` (as in CI: any warning fails)
- Typecheck: `cargo check`
- CLI: `cargo run -- <args>` (e.g., `--check <file.org>`, `--fix <file.org>`)

## Architecture
- Entry point: `src/main.rs`
- `Document::from_content()` for tests (no file path needed)
- Rules: `Rule` trait (check), `Fixable` trait (fix). Fixable rules return `Some(self)` from `Rule::as_fixable`. `Fixable::stage` places the fix in the pipeline (`fix_all` in `src/rules/mod.rs`): syntax, then content, then whitespace, then layout, then directives (`# noqa`).
- Rules in `src/rules/` include their own tests.

## Conventions
- SOLID principles required
- No single-letter variables; all names meaningful
- Comments explain why (non-obvious algorithm, workaround, invariant), never what the next line does
- Rule tests use `Document::from_content()`; I/O tests use `tempfile::TempDir`

## Gotchas
- Do not commit unless explicitly asked
- Run `cargo fmt`, `cargo clippy` (command above), `cargo check` and `cargo test` after code changes
- ORG013 (bare URL) ignores URLs in verbatim blocks (`LineKind::is_verbatim`), in `[[...]]` and `<https://...>` links, in raw inline markup such as `=verbatim=` or `~code~` (`raw_markup_end` in `src/inline_markup.rs`), in keyword values (except `#+CAPTION`) and in property values (`LineKind::Property`)
- New rules: add to `text_rules()` in `src/rules/mod.rs` (single registry, fixable or not); `all_rules()` adds ORG014, which checks the `# noqa` comments against them
