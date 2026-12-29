---
name: rust-best-practices
description: Write idiomatic, safe, maintainable Rust for production daemons (kamishd, Axum, SQLx, serde). Use when writing, reviewing, or refactoring Rust modules, error handling, state structs, database queries, or tests.
---

# Rust Best Practices

Practical guidelines for safe, low-footprint, modular Rust services targeting ARM64 Linux (`kamishd`).

## 1. Error Handling & Panics
- Never use `.unwrap()` or `.expect()` in production request paths or background loops; propagate errors with `?`, `anyhow::Context`, or domain error enums.
- Reserve `.expect()` strictly for provably impossible invariants (e.g., compile-time regex/static constants) or tests.
- Return typed, user-safe HTTP errors from Axum handlers while logging detailed internal causes via `tracing::warn!` / `tracing::error!`.
- Do not silently discard errors with `let _ = ...` unless explicitly intentional (e.g., best-effort channel send to disconnected listener), with a brief comment explaining why.

## 2. Backward-Compatible State & Serde
- Add `#[serde(default)]` or `Option<T>` for new fields in persistent structs (`kv_state`, config files, stored JSON, DTOs) so older database rows deserialize cleanly.
- Prefer `#[serde(rename_all = "snake_case")]` or match existing wire contracts consistently.
- Never leak secret fields in `Serialize` or `Debug` impls (mask or `#[serde(skip_serializing)]` / manual `Debug`).

## 3. Ownership, Memory & Modularity
- Pass borrowed slices (`&str`, `&[T]`) instead of cloning `String`/`Vec<T>` unnecessarily.
- Keep modules cohesive and reasonably sized (~400 lines max): split large files into `mod.rs` + single-responsibility submodules.
- Avoid `unsafe` unless required by FFI/platform constraints; document `// SAFETY:` invariants on every `unsafe` block.

## 4. Structured Logging
- Use `tracing::{trace, debug, info, warn, error}!` exclusively; never leave `println!` / `eprintln!` in production crates.
- Attach concise structured fields (`%err`, `?id`, `device_id`) rather than dumping large payloads or secrets.

## 5. SQLite / SQLx Conventions
- Use parameterized queries with SQLx pools in WAL mode.
- Bump `PRAGMA user_version` for schema migrations and keep migrations idempotent and non-destructive.
- Keep transactions short so concurrent readers/writers do not stall on busy timeouts.

## 6. Testing & Verification
- Keep unit tests in `#[cfg(test)]` and integration tests in `tests/` (using `sqlite::memory:` where possible).
- Never disable, delete, or `#[ignore]` failing tests.
- Run:
  ```bash
  cargo check --workspace --all-targets
  cargo test --workspace
  cargo fmt --all -- --check
  ```
