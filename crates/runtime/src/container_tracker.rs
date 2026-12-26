use crate::{
    KCell, Ptr, WeakPtr,
    types::{ListData, MapData},
};
use std::{cell::RefCell, mem};

/// Finds the lists and maps that are left after a script has ended, so that they can be freed
///
/// Values are reference counted, so a container that contains itself never gets freed, e.g. after
/// `x = []; x.push x`. The same goes for a function that refers to itself, because the captured values are
/// kept in a list.
///
/// A tracker that's provided via
/// [`KotoVmSettings::container_tracker`](crate::KotoVmSettings::container_tracker) remembers the containers
/// that could be a part of such a cycle. Once the host has no more use for any value from the runtime, it
/// can call [`Self::empty_containers`].
///
/// Clones of a tracker share the same containers.
#[derive(Clone, Default)]
pub struct ContainerTracker(Ptr<KCell<Containers>>);

impl ContainerTracker {
    /// Empties all containers that are still in use, which frees those that are only used by each other
    ///
    /// This should be called after everything else that belongs to the runtime has been dropped. Containers
    /// that are still used by the host will be empty afterwards.
    pub fn empty_containers(&self) {
        // Dropping the contents can't lead to more containers being tracked, but it can free others, so
        // nothing is borrowed at that point.
        let containers = mem::take(&mut *self.0.borrow_mut()).containers;
        for container in containers {
            container.empty();
        }
    }

    /// Returns the number of containers that are being tracked and are still in use
    pub fn container_count(&self) -> usize {
        let tracked = self.0.borrow();
        tracked.containers.iter().filter(|c| c.is_in_use()).count()
    }
}

#[derive(Default)]
struct Containers {
    containers: Vec<Container>,
    // The number of containers that has to be reached before looking for those that have been freed
    next_cleanup: usize,
}

pub(crate) enum Container {
    List(WeakPtr<ListData>),
    Map(WeakPtr<MapData>),
}

impl Container {
    fn is_in_use(&self) -> bool {
        match self {
            Self::List(list) => list.is_in_use(),
            Self::Map(map) => map.is_in_use(),
        }
    }

    fn empty(self) {
        match self {
            Self::List(list) => {
                let contents = list.upgrade().and_then(|list| list.take_contents());
                drop(contents);
            }
            Self::Map(map) => {
                let contents = map.upgrade().and_then(|map| map.take_contents());
                drop(contents);
            }
        }
    }
}

thread_local! {
    static CURRENT: RefCell<Option<ContainerTracker>> = const { RefCell::new(None) };
}

/// Makes a tracker the thread's current one while a script is being executed
pub(crate) struct CurrentTracker {
    previous: Option<ContainerTracker>,
}

impl CurrentTracker {
    pub(crate) fn new(tracker: Option<ContainerTracker>) -> Self {
        Self {
            previous: CURRENT.replace(tracker),
        }
    }
}

impl Drop for CurrentTracker {
    fn drop(&mut self) {
        // The thread-local isn't available anymore if the thread is being shut down
        let _ = CURRENT.try_with(|current| current.replace(self.previous.take()));
    }
}

/// Tracks a container if a script is being executed that needs it, and returns true if it's now tracked
///
/// This has to be called before a container gets added to another one that already exists. A cycle can't be
/// made in any other way.
#[cold]
pub(crate) fn track(make_container: impl FnOnce() -> Container) -> bool {
    CURRENT
        .try_with(|current| {
            let current = current.borrow();
            let Some(tracker) = current.as_ref() else {
                return false;
            };

            let mut tracked = tracker.0.borrow_mut();
            if tracked.containers.len() >= tracked.next_cleanup {
                // A freed container still takes up some memory until its last weak pointer is dropped.
                // By waiting for the number to double the cost per container stays constant.
                tracked.containers.retain(Container::is_in_use);
                tracked.next_cleanup = (tracked.containers.len() * 2).max(256);
            }
            tracked.containers.push(make_container());
            true
        })
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prelude::*;

    #[test]
    fn freed_containers_are_forgotten() {
        let tracker = ContainerTracker::default();
        let _current = CurrentTracker::new(Some(tracker.clone()));

        let kept: Vec<_> = (0..1000)
            .map(|_| {
                let list = KList::default();
                list.data_mut().push(KValue::Null);
                list
            })
            .collect();
        for _ in 0..100_000 {
            KList::default().data_mut().push(KValue::Null);
        }

        assert_eq!(tracker.container_count(), kept.len());
        // Containers are only tracked once
        for list in &kept {
            list.data_mut().push(KValue::Null);
        }
        assert_eq!(tracker.container_count(), kept.len());
        assert!(tracker.0.borrow().containers.len() <= 2 * kept.len());
    }

    #[test]
    fn nothing_is_tracked_outside_of_a_run() {
        let tracker = ContainerTracker::default();
        drop(CurrentTracker::new(Some(tracker.clone())));
        let list = KList::default();
        list.data_mut().push(list.clone().into());
        assert_eq!(tracker.container_count(), 0);
        list.data_mut().clear();
    }
}
