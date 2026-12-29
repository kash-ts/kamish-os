---
name: security-audit
description: Audit Rust/Axum APIs, auth/sessions, secret handling, smart-home integrations, subprocess execution, and LLM tool boundaries for vulnerabilities. Use when reviewing security-sensitive changes, adding endpoints, handling credentials, or auditing code before release.
---

# Security Audit

Targeted security checklist for embedded/backend services (`kamishd`, Axum REST/WS, SQLite, Tuya Local/Cloud, `sing-box`, LLM Tool Registry, React SPA).

## Core Principles

1. **Zero Secret Leakage**: Never log, serialize to API responses/UI, or commit credentials: VLESS keys, Wi-Fi PSKs, LLM API keys, Tuya `local_key`/Cloud secrets, Lavalink tokens, auth tokens, session cookies, or private keys. Always mask secrets in DTOs and debug logs.
2. **Untrusted LLM Boundary**: External LLM outputs are untrusted input. Never allow direct shell, filesystem, or arbitrary HTTP execution from tool calls. Every AI action must pass through the typed, schema-validated Tool Registry.
3. **Fail Closed**: Missing auth, malformed cookies/tokens, or failed validation must deny access with `401`/`403`/`400` rather than falling back to privileged defaults.
4. **Least Privilege & Safe Subprocesses**: Prefer argument arrays (`Command::new(bin).arg(...)`) over shell string interpolation (`sh -c`). Validate and constrain user-supplied hostnames, SSIDs, paths, and URLs before passing them to OS commands (`nmcli`, `bluetoothctl`, `sing-box`).

## Audit Checklist

### 1. Auth & Session Management
- Passwords hashed with Argon2id; never compare plaintext secrets (use constant-time comparison where applicable).
- Session cookies set `HttpOnly`, `SameSite=Lax` (or `Strict`), and bounded expiry; revoke sessions server-side on logout/password change.
- Verify every new mutating or sensitive REST/WS route in `crates/kamishd/src/web/mod.rs` is behind auth middleware (explicitly justify any public onboarding route).
- Avoid exposing internal stack traces or raw SQL errors in HTTP responses.

### 2. Injection & Input Validation
- SQLx: use parameterized queries (`bind` / query macros) exclusively; never format user input into SQL strings.
- Path traversal: canonicalize and verify paths stay within allowed base directories before reading/serving/deleting files.
- Command injection: never interpolate user strings into shell commands; reject unexpected control characters, leading `-` flags where relevant, and oversized payloads.
- SSRF: validate URLs/schemes for user-provided audio/webhook/AI endpoints when not intentionally local.

### 3. Frontend & Web Security
- Avoid `dangerouslySetInnerHTML` and raw HTML injection; rely on React escaping.
- Never store secrets or raw session tokens in `localStorage` if an `HttpOnly` cookie is available.
- Validate uploaded/imported configs (e.g., VPN links, device imports) before persisting.

### 4. Secrets, Config & Logging
- Config files containing secrets (e.g., `/etc/kamish/lavalink.env`) must use restrictive permissions (`chmod 600`) and be excluded from Git (only `*.env.example` templates committed).
- Review `tracing` calls to ensure request headers, bodies with passwords/keys, or raw Tuya/VLESS configs are never emitted even at `debug`/`trace`.
- Verify `SAFE_VOLUME_CEILING` (85%) and thermal safety checks cannot be bypassed through API or tool inputs.

### 5. Supply Chain & Dependencies
- Keep `Cargo.lock` and `frontend/package-lock.json` updated deliberately.
- Flag deprecated or unmaintained crypto/HTTP/parsing crates and unnecessary `unsafe` blocks.

## Finding Format

Report each finding with:
1. **Severity**: Critical / High / Medium / Low
2. **Location**: file path and symbol/function name (never cite line numbers)
3. **Impact**: concrete exploit path or exposure
4. **Fix**: minimal recommended remediation
