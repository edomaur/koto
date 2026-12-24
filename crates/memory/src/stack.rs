use std::{cell::Cell, marker::PhantomData, mem::MaybeUninit};

thread_local! {
    // The lowest address that the stack is allowed to reach, or 0 if there's no limit
    static LOWEST_ADDRESS: Cell<usize> = const { Cell::new(0) };
}

/// Limits how much of the thread's stack can be used by recursion, for as long as it exists
///
/// Overflowing the stack aborts the process. Scripts can cause recursion in the parser, the compiler,
/// and the runtime, and each of them returns an error once the limit has been reached.
///
/// The limit applies to what is used from here on. A thread's stack should be larger than the limit,
/// because some space is needed for native functions that get called shortly before it's reached.
/// Threads that are spawned by Rust have a stack of 2MB by default.
///
/// The size is measured instead of counting calls, because the space that's needed by a call depends a
/// lot on how the program was built.
#[must_use]
pub struct StackLimit {
    is_outermost: bool,
    // The limit belongs to the current thread, so it can't be sent to another one
    _not_send: PhantomData<*const ()>,
}

impl StackLimit {
    /// Sets the limit in bytes, unless there already is one
    ///
    /// `None` has no effect.
    pub fn new(limit: Option<usize>) -> Self {
        let is_outermost = match limit {
            Some(limit) if LOWEST_ADDRESS.get() == 0 => {
                // At least 1, so that a limit that's too large isn't mistaken for the absence of one
                LOWEST_ADDRESS.set(current_address().saturating_sub(limit).max(1));
                true
            }
            _ => false,
        };

        Self {
            is_outermost,
            _not_send: PhantomData,
        }
    }

    /// Returns true if the limit has been reached
    ///
    /// This should be checked by functions that can call themselves an arbitrary number of times.
    #[inline]
    pub fn is_reached() -> bool {
        current_address() < LOWEST_ADDRESS.get()
    }
}

impl Drop for StackLimit {
    fn drop(&mut self) {
        if self.is_outermost {
            LOWEST_ADDRESS.set(0);
        }
    }
}

// The stack grows downwards on all platforms that are supported by Rust's standard library
#[inline(always)]
fn current_address() -> usize {
    let local = MaybeUninit::<u8>::uninit();
    local.as_ptr() as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    #[inline(never)]
    fn depth_until_reached(max: usize) -> usize {
        let space = std::hint::black_box([0_u8; 100]);
        if max == 0 || StackLimit::is_reached() {
            return 0;
        }
        1 + depth_until_reached(max - 1) + space[0] as usize
    }

    #[test]
    fn recursion_is_stopped_while_there_is_a_limit() {
        assert_eq!(depth_until_reached(1000), 1000);
        {
            let _limit = StackLimit::new(Some(20_000));
            let depth = depth_until_reached(1000);
            assert!((10..200).contains(&depth), "{depth}");

            // Only the outermost limit counts
            {
                let _inner = StackLimit::new(Some(10_000_000));
                let _none = StackLimit::new(None);
                assert_eq!(depth_until_reached(1000), depth);
            }
            assert_eq!(depth_until_reached(1000), depth);
        }
        assert_eq!(depth_until_reached(1000), 1000);

        let _none = StackLimit::new(None);
        assert_eq!(depth_until_reached(1000), 1000);
        let _large = StackLimit::new(Some(usize::MAX));
        assert_eq!(depth_until_reached(1000), 1000);
    }
}
