//! idx-core: retrieval and analysis of Indonesian (IDX) market, financial, and
//! investor data, shared by the `idx` CLI and other frontends.
//! See docs/DESIGN.md.

pub mod analysis;
pub mod api;
pub mod broker;
pub mod cache;
mod client;
pub mod config;
pub mod corporate;
pub mod curl_impersonate;
pub mod error;
pub mod financial;
pub mod flow;
mod http;
#[cfg(feature = "ownership")]
pub mod investor;
pub mod market;
pub mod movements;
#[cfg(test)]
mod mutation;
#[cfg(feature = "ownership")]
pub mod ownership;
pub mod telemetry;
pub mod text;

pub use client::{CachePolicy, Fetched, Idx};

pub mod runtime {
    use std::cell::RefCell;
    use std::fmt::Display;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    static QUIET: AtomicBool = AtomicBool::new(false);
    static JSON: AtomicBool = AtomicBool::new(false);
    static VERBOSE: AtomicBool = AtomicBool::new(false);

    type Sink = Box<dyn Fn(&str)>;

    thread_local! {
        static SINK: RefCell<Option<Sink>> = const { RefCell::new(None) };
        static HELD: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
    }

    /// Sends this thread's warnings to `sink` too, until the guard drops: a
    /// frontend whose stderr nobody reads (idx-mcp) hands them on this way.
    /// Warnings still go to stderr, and `set_quiet` does not silence `sink`.
    pub fn on_warning(sink: impl Fn(&str) + 'static) -> WarningSink {
        let previous = SINK.with(|slot| slot.replace(Some(Box::new(sink))));
        let held = HELD.with(RefCell::take);
        WarningSink { previous, held }
    }

    /// Restores the thread's previous sink when dropped.
    #[must_use = "warnings reach the sink only while this guard lives"]
    pub struct WarningSink {
        previous: Option<Sink>,
        held: Option<Vec<String>>,
    }

    impl Drop for WarningSink {
        fn drop(&mut self) {
            let previous = self.previous.take();
            SINK.with(|slot| *slot.borrow_mut() = previous);
            let held = self.held.take();
            HELD.with(|slot| *slot.borrow_mut() = held);
        }
    }

    struct HeldWarnings {
        previous: Option<Vec<String>>,
    }

    impl HeldWarnings {
        fn start() -> Self {
            let previous = HELD.with(|slot| slot.replace(Some(Vec::new())));
            HeldWarnings { previous }
        }

        fn take(&self) -> Vec<String> {
            HELD.with(|slot| slot.borrow_mut().as_mut().map(std::mem::take))
                .unwrap_or_default()
        }
    }

    impl Drop for HeldWarnings {
        fn drop(&mut self) {
            let previous = self.previous.take();
            HELD.with(|slot| *slot.borrow_mut() = previous);
        }
    }

    pub(crate) fn capture_warnings<R>(work: impl FnOnce() -> R) -> (R, Vec<String>) {
        let held = HeldWarnings::start();
        let answer = work();
        let warnings = held.take();
        (answer, warnings)
    }

    #[cfg(test)]
    static EMITTED: std::sync::Mutex<Vec<(std::thread::ThreadId, String)>> =
        std::sync::Mutex::new(Vec::new());

    pub fn set_quiet(quiet: bool) {
        QUIET.store(quiet, Ordering::Relaxed);
    }

    pub fn is_quiet() -> bool {
        QUIET.load(Ordering::Relaxed)
    }

    pub fn set_verbose(verbose: bool) {
        VERBOSE.store(verbose, Ordering::Relaxed);
    }

    /// In JSON mode diagnostics are JSON lines, so stderr stays
    /// machine-readable alongside a JSON error.
    pub fn set_json(json: bool) {
        JSON.store(json, Ordering::Relaxed);
    }

    fn emit(level: &str, message: impl Display) {
        if is_quiet() {
            return;
        }
        #[cfg(test)]
        EMITTED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((std::thread::current().id(), format!("{level}: {message}")));
        if JSON.load(Ordering::Relaxed) {
            let line = serde_json::json!({ "level": level, "message": message.to_string() });
            eprintln!("{line}");
        } else {
            eprintln!(
                "{level}: {}",
                crate::text::terminal_safe(&message.to_string())
            );
        }
    }

    pub fn info(message: impl Display) {
        emit("info", message);
    }

    /// Detail worth keeping in a job's log but not worth showing by default.
    pub fn verbose(message: impl Display) {
        if VERBOSE.load(Ordering::Relaxed) {
            emit("info", message);
        }
    }

    pub fn warn(message: impl Display) {
        let Some(message) = unless_held(message.to_string()) else {
            return;
        };
        to_sink(&message);
        emit("warning", message);
    }

    fn unless_held(message: String) -> Option<String> {
        HELD.with(|slot| match slot.borrow_mut().as_mut() {
            Some(held) => {
                held.push(message);
                None
            }
            None => Some(message),
        })
    }

    fn to_sink(message: &str) {
        SINK.with(|slot| {
            if let Some(sink) = slot.borrow().as_ref() {
                sink(message);
            }
        });
    }

    pub fn fan_out<T, R>(items: &[T], threads: usize, work: impl Fn(&T) -> R + Sync) -> Vec<R>
    where
        T: Sync,
        R: Send,
    {
        if items.len() < 2 || threads < 2 {
            return items.iter().map(work).collect();
        }
        let next = AtomicUsize::new(0);
        let mut done: Vec<(usize, R, Vec<String>)> = std::thread::scope(|scope| {
            let workers: Vec<_> = (0..threads.min(items.len()))
                .map(|_| {
                    scope.spawn(|| {
                        let held = HeldWarnings::start();
                        let mut done = Vec::new();
                        loop {
                            let at = next.fetch_add(1, Ordering::Relaxed);
                            let Some(item) = items.get(at) else {
                                return done;
                            };
                            let answer = work(item);
                            done.push((at, answer, held.take()));
                        }
                    })
                })
                .collect();
            workers
                .into_iter()
                .flat_map(|worker| {
                    worker
                        .join()
                        .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
                })
                .collect()
        });
        done.sort_by_key(|(at, _, _)| *at);
        done.into_iter()
            .map(|(_, answer, warned)| {
                warned.into_iter().for_each(warn);
                answer
            })
            .collect()
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::rc::Rc;

        fn emitted(marker: &str) -> Vec<(std::thread::ThreadId, String)> {
            EMITTED
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .iter()
                .filter(|(_, line)| line.contains(marker))
                .cloned()
                .collect()
        }

        /// A sink sees this thread's warnings while its guard lives, and an
        /// inner one hands back to the outer when it drops.
        #[test]
        fn warnings_reach_the_sink_while_its_guard_lives() {
            let seen = Rc::new(RefCell::new(Vec::new()));
            let outer = {
                let seen = seen.clone();
                on_warning(move |m| seen.borrow_mut().push(format!("outer {m}")))
            };
            warn("one sinked and emitted");
            assert_eq!(
                emitted("one sinked and emitted"),
                [(
                    std::thread::current().id(),
                    "warning: one sinked and emitted".to_string()
                )]
            );
            {
                let seen = seen.clone();
                let _inner = on_warning(move |m| seen.borrow_mut().push(format!("inner {m}")));
                warn("two");
            }
            warn("three");
            drop(outer);
            warn("four");
            info("not a warning");
            assert_eq!(
                *seen.borrow(),
                ["outer one sinked and emitted", "inner two", "outer three"]
            );
        }

        #[test]
        fn fanned_out_work_answers_and_warns_in_item_order_on_capped_threads() {
            let seen = Rc::new(RefCell::new(Vec::new()));
            let _sink = {
                let seen = seen.clone();
                on_warning(move |m| seen.borrow_mut().push(m.to_string()))
            };
            let caller = std::thread::current().id();
            let active = AtomicUsize::new(0);
            let most = AtomicUsize::new(0);
            let items: Vec<u64> = (0..8).collect();
            let answers = fan_out(&items, 3, |&n| {
                let now = active.fetch_add(1, Ordering::SeqCst) + 1;
                most.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(std::time::Duration::from_millis(40 - 4 * n));
                warn(format!("fanned item {n}"));
                if n % 3 == 0 {
                    warn(format!("fanned item {n} again"));
                }
                assert!(
                    emitted(&format!("fanned item {n}")).is_empty(),
                    "a worker holds its warnings for the caller"
                );
                active.fetch_sub(1, Ordering::SeqCst);
                (n * 10, std::thread::current().id() != caller)
            });

            assert_eq!(
                answers.iter().map(|(n, _)| *n).collect::<Vec<_>>(),
                [0, 10, 20, 30, 40, 50, 60, 70],
                "answers come in item order, though later items finish first"
            );
            assert!(answers.iter().all(|(_, on_a_worker)| *on_a_worker));
            let most = most.load(Ordering::SeqCst);
            assert!((2..=3).contains(&most), "{most} at once");
            assert_eq!(
                *seen.borrow(),
                [
                    "fanned item 0",
                    "fanned item 0 again",
                    "fanned item 1",
                    "fanned item 2",
                    "fanned item 3",
                    "fanned item 3 again",
                    "fanned item 4",
                    "fanned item 5",
                    "fanned item 6",
                    "fanned item 6 again",
                    "fanned item 7",
                ],
                "a worker thread's warnings reach the caller's sink, in item order"
            );
            let emitted = emitted("fanned item ");
            assert!(emitted.iter().all(|(thread, _)| *thread == caller));
            assert_eq!(
                emitted
                    .into_iter()
                    .map(|(_, line)| line)
                    .collect::<Vec<_>>(),
                seen.borrow()
                    .iter()
                    .map(|m| format!("warning: {m}"))
                    .collect::<Vec<_>>(),
                "the caller emits each warning once, in item order"
            );
        }

        #[test]
        fn nested_fan_out_and_a_sink_in_work_see_warnings_as_sequential_work_would() {
            let seen = Rc::new(RefCell::new(Vec::new()));
            let _sink = {
                let seen = seen.clone();
                on_warning(move |m| seen.borrow_mut().push(m.to_string()))
            };
            let inner_heard = fan_out(&[0u64, 1], 2, |&outer| {
                fan_out(&[0u64, 1], 2, |&inner| {
                    std::thread::sleep(std::time::Duration::from_millis(20 - 10 * inner));
                    warn(format!("fanned nested {outer}.{inner}"));
                });
                let heard = Rc::new(RefCell::new(Vec::new()));
                {
                    let heard = heard.clone();
                    let _inner = on_warning(move |m| heard.borrow_mut().push(m.to_string()));
                    warn(format!("fanned nested {outer} own sink"));
                }
                warn(format!("fanned nested {outer} after"));
                heard.take()
            });
            assert_eq!(
                inner_heard,
                [["fanned nested 0 own sink"], ["fanned nested 1 own sink"]],
                "a sink installed in work hears its warnings at once"
            );
            assert_eq!(
                *seen.borrow(),
                [
                    "fanned nested 0.0",
                    "fanned nested 0.1",
                    "fanned nested 0 after",
                    "fanned nested 1.0",
                    "fanned nested 1.1",
                    "fanned nested 1 after",
                ]
            );
            assert_eq!(
                emitted("fanned nested ").len(),
                8,
                "each warning is emitted once"
            );
        }

        #[test]
        fn a_single_item_runs_on_the_calling_thread() {
            let caller = std::thread::current().id();
            assert_eq!(fan_out(&[1], 4, |_| std::thread::current().id()), [caller]);
            assert_eq!(fan_out(&[] as &[u8], 4, |n| *n), Vec::<u8>::new());
        }

        #[test]
        fn a_panic_in_fanned_out_work_reaches_the_caller() {
            let caught = std::panic::catch_unwind(|| {
                fan_out(&[1, 2, 3], 3, |&n| {
                    assert_ne!(n, 2, "item two fails");
                    n
                })
            });
            assert!(caught.is_err());
        }
    }
}
