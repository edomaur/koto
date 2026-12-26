use crate::{
    Borrow, BorrowMut, KCell, Ptr, Result,
    container_tracker::{Container, track},
    prelude::*,
    release::release_contents,
};
use std::{
    mem,
    sync::atomic::{AtomicBool, Ordering},
};

/// The underlying `Vec` type used by [KList]
pub type ValueVec = smallvec::SmallVec<[KValue; 4]>;

/// The List type used by the Koto runtime
#[derive(Clone, Default)]
pub struct KList(Ptr<ListData>);

#[derive(Default)]
pub(crate) struct ListData {
    data: KCell<ValueVec>,
    is_tracked: AtomicBool,
}

impl ListData {
    pub(crate) fn take_contents(&self) -> Option<ValueVec> {
        self.data
            .try_borrow_mut()
            .map(|mut data| mem::take(&mut *data))
    }
}

impl Drop for ListData {
    fn drop(&mut self) {
        // Nothing else has access to the data now, so this can't fail
        if let Some(mut data) = self.data.try_borrow_mut() {
            release_contents(&mut *data, ValueVec::clear);
        }
    }
}

impl KList {
    /// Creates an empty list with the given capacity
    pub fn with_capacity(capacity: usize) -> Self {
        Self::with_data(ValueVec::with_capacity(capacity))
    }

    /// Creates a list containing the provided data
    pub fn with_data(data: ValueVec) -> Self {
        Self(
            ListData {
                data: data.into(),
                is_tracked: AtomicBool::default(),
            }
            .into(),
        )
    }

    /// Creates a list containing the provided slice of [Values](crate::KValue)
    pub fn from_slice(data: &[KValue]) -> Self {
        Self::with_data(data.iter().cloned().collect())
    }

    /// Returns the number of entries of the list
    pub fn len(&self) -> usize {
        self.data().len()
    }

    /// Returns true if there are no entries in the list
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns a reference to the list's entries
    pub fn data(&self) -> Borrow<'_, ValueVec> {
        self.0.data.borrow()
    }

    /// Returns a mutable reference to the list's entries
    pub fn data_mut(&self) -> BorrowMut<'_, ValueVec> {
        self.track();
        self.0.data.borrow_mut()
    }

    // Like `data_mut`, for when it's known which value is going to be added
    pub(crate) fn data_mut_for(&self, value: &KValue) -> BorrowMut<'_, ValueVec> {
        if value.can_contain_values() {
            self.track();
        }
        self.0.data.borrow_mut()
    }

    // See [ContainerTracker]
    fn track(&self) {
        if !self.0.is_tracked.load(Ordering::Relaxed)
            && track(|| Container::List(Ptr::downgrade(&self.0)))
        {
            self.0.is_tracked.store(true, Ordering::Relaxed);
        }
    }

    // Returns true if nothing else has access to the list's data
    pub(crate) fn is_only_reference(&self) -> bool {
        Ptr::ref_count(&self.0) == 1
    }

    /// Returns true if the lists refer to the same underlying data
    pub fn is_same_instance(&self, other: &Self) -> bool {
        Ptr::ptr_eq(&self.0, &other.0)
    }

    /// Renders the list to the provided display context
    pub fn display(&self, ctx: &mut DisplayContext) -> Result<()> {
        ctx.append('[');

        let id = Ptr::address(&self.0);
        if ctx.is_in_parents(id) {
            ctx.append("...");
        } else {
            ctx.push_container(id);

            // An overridden `@display` can modify the list, so it can't be borrowed while it's called
            for i in 0..self.len() {
                let Some(value) = self.data().get(i).cloned() else {
                    break;
                };
                if i > 0 {
                    ctx.append(", ");
                }
                value.display(ctx)?;
            }

            ctx.pop_container();
        }

        ctx.append(']');
        Ok(())
    }
}
