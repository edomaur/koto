//! Freeing nested values without overflowing the stack
//!
//! Freeing a container frees what it contains, which can be a container again. Left alone, each level
//! takes some of the stack, and a script can nest containers as deeply as its memory allows.

use std::{
    cell::Cell,
    mem::{self, ManuallyDrop},
};

/// How many values can be in the process of being freed inside one another
///
/// At that point the thread's stack holds a few frames for each of them, which is some tens of
/// kilobytes in a debug build.
const MAX_DEPTH: u32 = 64;

/// A value of any type that only needs to be dropped
trait Droppable {}
impl<T> Droppable for T {}

type Waiting = ManuallyDrop<Vec<Box<dyn Droppable>>>;

/// Set in [STATE] while there are values in [WAITING]
const HAS_WAITING: u32 = 1 << 31;

thread_local! {
    // Neither of these has a destructor, so they can be used while the thread is being shut down, when
    // values held by other thread-locals get freed.

    /// The number of values that are currently being freed inside one another, and [HAS_WAITING]
    static STATE: Cell<u32> = const { Cell::new(0) };

    /// Values that were too deep to be freed where they were found
    ///
    /// The outermost [Level] empties this before it returns, so nothing gets leaked.
    static WAITING: Cell<Waiting> = const { Cell::new(ManuallyDrop::new(Vec::new())) };
}

/// Drops the contents of a container that is being dropped
///
/// If too many values are already being dropped, then the contents are left to an outer call.
///
/// To be called by the `Drop` implementation of everything that can contain values. That way it only
/// takes time when a container is really freed. A check whenever a reference gets dropped would be
/// noticeable, the runtime does little else.
pub(crate) fn release_contents<T: Default + 'static>(contents: &mut T, clear: fn(&mut T)) {
    if let Some(_level) = Level::enter() {
        clear(contents);
    } else {
        wait(Box::new(mem::take(contents)));
    }
}

/// A value that is being freed
///
/// This is a guard so that a panic in a destructor doesn't leave a wrong depth or waiting values behind.
struct Level;

impl Level {
    fn enter() -> Option<Self> {
        let state = STATE.get();
        if state & !HAS_WAITING == MAX_DEPTH {
            None
        } else {
            STATE.set(state + 1);
            Some(Self)
        }
    }
}

impl Drop for Level {
    #[inline]
    fn drop(&mut self) {
        let state = STATE.get();
        if state == HAS_WAITING | 1 {
            drop_waiting();
        } else {
            STATE.set(state - 1);
        }
    }
}

#[cold]
fn wait(value: Box<dyn Droppable>) {
    with_waiting(|waiting| waiting.push(value));
    STATE.set(STATE.get() | HAS_WAITING);
}

// Called at the end of the outermost level, which it closes when it's done. What gets dropped here is
// still counted as being inside of that level.
#[cold]
fn drop_waiting() {
    struct Rest;

    impl Drop for Rest {
        fn drop(&mut self) {
            // There's only something left after a panic
            drop_all();
            with_waiting(mem::take);
            STATE.set(0);
        }
    }

    fn drop_all() {
        while let Some(value) = with_waiting(Vec::pop) {
            drop(value);
        }
    }

    let _rest = Rest;
    drop_all();
}

fn with_waiting<R>(f: impl FnOnce(&mut Vec<Box<dyn Droppable>>) -> R) -> R {
    // No value gets dropped while the list is taken out
    let mut waiting = WAITING.take();
    let result = f(&mut waiting);
    WAITING.set(waiting);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        cell::RefCell,
        panic::{AssertUnwindSafe, catch_unwind},
        rc::Rc,
        thread,
    };

    const LEVELS: usize = 1_000_000;

    // Far too small for a million nested calls
    fn on_a_small_stack(f: impl FnOnce() + Send + 'static) {
        thread::Builder::new()
            .stack_size(128 * 1024)
            .spawn(f)
            .unwrap()
            .join()
            .unwrap();
    }

    thread_local! {
        static DROPPED: Cell<usize> = const { Cell::new(0) };
    }

    #[derive(Default)]
    struct Node {
        children: Vec<Rc<Node>>,
        panics: bool,
    }

    impl Drop for Node {
        fn drop(&mut self) {
            DROPPED.set(DROPPED.get() + 1);
            release_contents(&mut self.children, Vec::clear);
            if self.panics {
                panic!("as expected");
            }
        }
    }

    fn parent(children: Vec<Rc<Node>>) -> Rc<Node> {
        Rc::new(Node {
            children,
            panics: false,
        })
    }

    fn nested(levels: usize) -> Rc<Node> {
        (1..levels).fold(Rc::default(), |node, _| parent(vec![node]))
    }

    fn full_tree(levels: usize) -> Rc<Node> {
        match levels {
            1 => Rc::default(),
            _ => parent((0..2).map(|_| full_tree(levels - 1)).collect()),
        }
    }

    #[test]
    fn everything_is_dropped_before_the_outermost_drop_returns() {
        on_a_small_stack(|| {
            let node = nested(LEVELS);
            assert_eq!(DROPPED.get(), 0);
            drop(node);
            assert_eq!(DROPPED.get(), LEVELS);
            assert_eq!(STATE.get(), 0);
        });
    }

    #[test]
    fn values_that_are_still_in_use_are_kept() {
        on_a_small_stack(|| {
            let inner = nested(LEVELS);
            let mut outer = inner.clone();
            for _ in 0..1000 {
                outer = parent(vec![outer, inner.clone()]);
            }
            drop(outer);
            assert_eq!(DROPPED.get(), 1000);
            assert_eq!(Rc::strong_count(&inner), 1);
            drop(inner);
            assert_eq!(DROPPED.get(), 1000 + LEVELS);
        });
    }

    #[test]
    fn wide_and_deep() {
        on_a_small_stack(|| {
            drop(parent((0..1000).map(|_| nested(1000)).collect()));
            assert_eq!(DROPPED.replace(0), 1000 * 1000 + 1);
            drop(full_tree(17));
            assert_eq!(DROPPED.get(), (1 << 17) - 1);
        });
    }

    #[test]
    fn while_the_thread_is_shut_down() {
        thread_local! {
            static KEPT: RefCell<Option<Rc<Node>>> = const { RefCell::new(None) };
        }
        on_a_small_stack(|| {
            KEPT.set(Some(nested(LEVELS)));
        });
    }

    #[test]
    fn after_a_panic_in_a_destructor() {
        on_a_small_stack(|| {
            let mut dropped = 0;
            // More often than there are levels, in case that one of them isn't given back
            for _ in 0..100 {
                // The panic happens right away, or in a value that had to wait
                for levels in [0, 1000] {
                    let mut node = Rc::new(Node {
                        children: vec![nested(1000)],
                        panics: true,
                    });
                    for _ in 0..levels {
                        node = parent(vec![nested(2), node, nested(2)]);
                    }
                    assert!(catch_unwind(AssertUnwindSafe(|| drop(node))).is_err());
                    dropped += 1001 + 5 * levels;
                    assert_eq!(DROPPED.get(), dropped);
                    assert_eq!(STATE.get(), 0);
                }
            }
        });
    }
}
