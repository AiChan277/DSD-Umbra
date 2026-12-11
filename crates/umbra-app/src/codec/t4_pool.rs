//! Work-pool / scoped T4 parallel slice helpers (`ARCHITECTURE.md` §4 T4 Media I/O threads, `M2-13`).
//!
//! Uses only standard-library synchronization (`std::thread::scope` + dynamic atomic work-stealing)
//! so no external parallel runtime dependency is needed and `unsafe` is never used.

use std::sync::atomic::{AtomicUsize, Ordering};

/// Return the default T4 worker count (`min(available_parallelism, 16).max(1)`).
#[must_use]
pub fn default_worker_count() -> usize {
    std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).clamp(1, 16)
}

/// Run `f(index, worker_state)` over `0..len` using up to `worker_count` T4 threads with dynamic
/// chunked work-stealing. Each worker initializes its own scratch state `S` via `init()`.
pub fn par_for_each_with_scratch<S, Init, F, E>(
    threads: bool,
    len: usize,
    chunk: usize,
    init: Init,
    f: F,
) -> Result<(), E>
where
    S: Send,
    Init: Fn() -> S + Sync,
    F: Fn(usize, &mut S) -> Result<(), E> + Sync,
    E: Send,
{
    if len == 0 {
        return Ok(());
    }
    let chunk = chunk.max(1);
    let workers = if threads { default_worker_count().min(len.div_ceil(chunk)).max(1) } else { 1 };
    if workers <= 1 {
        let mut s = init();
        for i in 0..len {
            f(i, &mut s)?;
        }
        return Ok(());
    }

    let cursor = AtomicUsize::new(0);
    let mut errors: Vec<Option<E>> = (0..workers).map(|_| None).collect();
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for err_slot in &mut errors {
            handles.push(scope.spawn(|| -> Result<(), E> {
                let mut s = init();
                loop {
                    let start = cursor.fetch_add(chunk, Ordering::Relaxed);
                    if start >= len {
                        break;
                    }
                    let end = (start + chunk).min(len);
                    for i in start..end {
                        f(i, &mut s)?;
                    }
                }
                Ok(())
            }));
            let _ = err_slot;
        }
        for (err_slot, handle) in errors.iter_mut().zip(handles) {
            if let Ok(Err(e)) = handle.join() {
                *err_slot = Some(e);
            }
        }
    });
    if let Some(e) = errors.into_iter().flatten().next() {
        return Err(e);
    }
    Ok(())
}

/// Parallel map collecting `Vec<R>` in order using T4 workers and dynamic chunk stealing.
pub fn par_map_with_scratch<S, R, Init, F>(
    threads: bool,
    len: usize,
    chunk: usize,
    init: Init,
    f: F,
) -> Vec<R>
where
    S: Send,
    R: Send,
    Init: Fn() -> S + Sync,
    F: Fn(usize, &mut S) -> R + Sync,
{
    if len == 0 {
        return Vec::new();
    }
    let chunk = chunk.max(1);
    let workers = if threads { default_worker_count().min(len.div_ceil(chunk)).max(1) } else { 1 };
    if workers <= 1 {
        let mut s = init();
        let mut out = Vec::with_capacity(len);
        for i in 0..len {
            out.push(f(i, &mut s));
        }
        return out;
    }

    let cursor = AtomicUsize::new(0);
    let mut slots: Vec<Option<R>> = (0..len).map(|_| None).collect();
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        for _ in 0..workers {
            handles.push(scope.spawn(|| -> Vec<(usize, R)> {
                let mut s = init();
                let mut local = Vec::new();
                loop {
                    let start = cursor.fetch_add(chunk, Ordering::Relaxed);
                    if start >= len {
                        break;
                    }
                    let end = (start + chunk).min(len);
                    local.reserve(end - start);
                    for i in start..end {
                        local.push((i, f(i, &mut s)));
                    }
                }
                local
            }));
        }
        for handle in handles {
            if let Ok(items) = handle.join() {
                for (i, r) in items {
                    slots[i] = Some(r);
                }
            }
        }
    });
    slots.into_iter().flatten().collect()
}

/// Parallel mutable slice band runner using T4 workers with per-worker scratch.
pub fn par_for_each_mut_with_scratch<T, S, Init, F, E>(
    threads: bool,
    items: &mut [T],
    init: Init,
    f: F,
) -> Result<(), E>
where
    T: Send,
    S: Send,
    Init: Fn() -> S + Sync,
    F: Fn(usize, &mut T, &mut S) -> Result<(), E> + Sync,
    E: Send,
{
    let len = items.len();
    if len == 0 {
        return Ok(());
    }
    let workers = if threads { default_worker_count().min(len).max(1) } else { 1 };
    if workers <= 1 {
        let mut s = init();
        for (i, item) in items.iter_mut().enumerate() {
            f(i, item, &mut s)?;
        }
        return Ok(());
    }

    let chunk = len.div_ceil(workers);
    let mut errors: Vec<Result<(), E>> = Vec::with_capacity(workers);
    let init_ref = &init;
    let f_ref = &f;
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(workers);
        let mut offset = 0usize;
        for slice in items.chunks_mut(chunk) {
            let base = offset;
            offset += slice.len();
            handles.push(scope.spawn(move || -> Result<(), E> {
                let mut s = init_ref();
                for (local_i, item) in slice.iter_mut().enumerate() {
                    f_ref(base + local_i, item, &mut s)?;
                }
                Ok(())
            }));
        }
        for handle in handles {
            if let Ok(res) = handle.join() {
                errors.push(res);
            }
        }
    });
    for res in errors {
        res?;
    }
    Ok(())
}

/// Simple binary join returning `Result<(A, B), E>` across two closures on T4 when `threads` is
/// enabled.
pub fn join_result<A, B, E>(
    threads: bool,
    a: impl FnOnce() -> Result<A, E> + Send,
    b: impl FnOnce() -> Result<B, E> + Send,
) -> Result<(A, B), E>
where
    A: Send,
    B: Send,
    E: Send,
{
    if !threads {
        return Ok((a()?, b()?));
    }
    std::thread::scope(|scope| {
        let hb = scope.spawn(b);
        let ra = a()?;
        match hb.join() {
            Ok(rb) => Ok((ra, rb?)),
            Err(_) => {
                // Propagated panic would have poisoned scope; unreachable without thread panic.
                Ok((ra, unreachable_placeholder()))
            }
        }
    })
}

fn unreachable_placeholder<T>() -> T {
    loop {
        std::hint::spin_loop();
    }
}
