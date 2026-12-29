---
name: rust-async-patterns
description: Design safe, leak-free asynchronous Rust with Tokio, CancellationToken, channels, locks, subprocesses, and graceful shutdown. Use when creating or modifying tokio::spawn tasks, shared state, Mutex/RwLock usage, streams, timers, or WebSocket/IPC loops.
---

# Rust Async Patterns (Tokio)

Rules for predictable concurrency, zero deadlocks, bounded memory, and clean shutdown in long-running Tokio daemons (`kamishd`).

## 1. Cooperative Cancellation & Shutdown
- Every `tokio::spawn` background task MUST accept and observe a `tokio_util::sync::CancellationToken` (using `tokio::select!` on `cancel.cancelled()`).
- Track spawned tasks and await or abort them cleanly on shutdown so resources (ALSA, MPV, sockets, Python workers) are released promptly.
- Handle `select!` branch cancellation safety: never drop a partially-updated non-cancel-safe future unexpectedly across loop iterations.

## 2. Prevent Reference Cycles & Memory Leaks
- Never store cyclic strong `Arc<T>` references between a manager and its background workers or callbacks.
- Pass `Weak<T>` into long-lived background tasks when the manager owns the task handle; exit the loop gracefully if `weak.upgrade()` returns `None`.
- Use bounded channels (`tokio::sync::mpsc::channel(N)`, `broadcast::channel(N)`) to prevent unbounded queue growth under slow consumers.

## 3. Avoid Blocking the Async Runtime
- Never run heavy CPU work, synchronous file I/O on slow storage, blocking network calls, or `std::thread::sleep` inside async tasks.
- Use `tokio::time::sleep` / `interval` for timers and `tokio::task::spawn_blocking` for unavoidable synchronous work (e.g., Argon2 hashing, heavy audio/WAV generation, SQLite/sysfs edge cases).
- Prefer `tokio::process::Command` with timeouts and `kill_on_drop(true)` for managed child processes.

## 4. Lock Discipline & Deadlock Prevention
- Never hold a `std::sync::MutexGuard` or `RwLockGuard` across an `.await` point. Extract/clone the needed data inside a short scoped block, drop the guard, then `.await`.
- Use `tokio::sync::Mutex` only when a lock genuinely must be held across `.await` (e.g., serializing protocol I/O on a single TCP/IPC stream).
- Acquire multiple locks in a single documented order to avoid lock-ordering deadlocks.

## 5. Resilience, Timeouts & Backoff
- Wrap external I/O (Lavalink HTTP, LLM APIs, Tuya TCP/UDP, cloud sync) with explicit timeouts (`tokio::time::timeout` or HTTP client timeouts).
- Use bounded exponential backoff with jitter on reconnect loops (never tight retry loops spinning CPU or flooding logs).
- Handle lagged `broadcast::Receiver` (`RecvError::Lagged`) explicitly instead of terminating event loops.

## 6. Verification Checklist
- Does every new `tokio::spawn` terminate cleanly when its `CancellationToken` fires?
- Are all locks dropped before `.await`?
- Are all channels bounded and reconnect loops backed off?
- Are there any cyclic strong `Arc<T>` references?
- Do tests cover cancellation/timeout paths where practical (using `tokio::time::pause` when helpful)?
