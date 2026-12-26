//! As operators can be overridden, we can't treat values specifically (i.e. use `PartialOrd` and
//! `Ord` for example). So we always need to call operators to compare them. This module contains
//! helpers for comparing and sorting [Value].

use std::cmp::Ordering;

use crate::{BinaryOp, Error, KNumber, KValue, KotoVm, runtime_error};

/// Returns the values in sorted order, using Koto operators for comparison
///
/// The values must not be borrowed from a container that can be modified, because the operators can run
/// functions of the script.
pub fn sort_values(vm: &mut KotoVm, mut values: Vec<KValue>) -> Result<Vec<KValue>, Error> {
    if let Some(compare) = simple_comparison(values.iter()) {
        values.sort_by(compare);
        return Ok(values);
    }
    try_sort_by(values, |a, b| compare_values(vm, a, b))
}

/// Returns the values in sorted order, compared using a key function
///
/// See [sort_values] for where the values can come from.
pub fn sort_by_key(
    vm: &mut KotoVm,
    values: Vec<KValue>,
    key_fn: KValue,
) -> Result<Vec<KValue>, Error> {
    vm.request_elements::<(KValue, KValue)>(values.len())?;

    // Build up a vec of key/value pairs by calling key_fn for each value
    let mut keys_and_values: Vec<(KValue, KValue)> = values
        .into_iter()
        .map(|value| {
            vm.call_function(key_fn.clone(), value.clone())
                .map(|key| (key, value))
        })
        .collect::<Result<_, _>>()?;

    let sorted = match simple_comparison(keys_and_values.iter().map(|(key, _)| key)) {
        Some(compare) => {
            keys_and_values.sort_by(|a, b| compare(&a.0, &b.0));
            keys_and_values
        }
        None => try_sort_by(keys_and_values, |a, b| compare_values(vm, &a.0, &b.0))?,
    };
    Ok(sorted.into_iter().map(|(_key, value)| value).collect())
}

/// Returns a comparison that gives the same results as Koto's operators, without needing a VM
///
/// This is only possible if the values are strings, or if they're numbers of the same type. These have a
/// total order, so they can be sorted by the standard library. That's not the case for a mix of integers and
/// floats, large integers can be equal to the same float without being equal to each other.
pub fn simple_comparison<'a>(
    mut values: impl Iterator<Item = &'a KValue>,
) -> Option<fn(&KValue, &KValue) -> Ordering> {
    use KNumber::{F64, I64};
    use KValue::{Number, Str};

    let all_match = match values.next()? {
        Number(I64(_)) => values.all(|v| matches!(v, Number(I64(_)))),
        Number(F64(n)) if !n.is_nan() => values.all(|v| matches!(v, Number(F64(n)) if !n.is_nan())),
        Str(_) => values.all(|v| matches!(v, Str(_))),
        _ => false,
    };

    all_match.then_some(|a, b| match (a, b) {
        (Number(I64(a)), Number(I64(b))) => a.cmp(b),
        (Number(F64(a)), Number(F64(b))) => a.partial_cmp(b).unwrap_or(Ordering::Equal),
        (Str(a), Str(b)) => a.cmp(b),
        _ => Ordering::Equal,
    })
}

/// A stable sort with a comparison that can fail, which ends the sort
///
/// The standard library's sort isn't used because it can panic when the comparison doesn't implement a
/// total order. Scripts can override the comparison operators, so nothing can be assumed here. If the
/// order is inconsistent then the result is in an unspecified order.
pub fn try_sort_by<T, E>(
    items: Vec<T>,
    mut compare: impl FnMut(&T, &T) -> Result<Ordering, E>,
) -> Result<Vec<T>, E> {
    // A merge sort of the indices, starting with sorted runs of a single item
    let mut order: Vec<usize> = (0..items.len()).collect();
    let mut merged = Vec::with_capacity(items.len());
    let mut run_length = 1;

    while run_length < order.len() {
        merged.clear();
        for runs in order.chunks(run_length * 2) {
            let (left, right) = runs.split_at(run_length.min(runs.len()));

            let (Some(left_max), Some(right_min)) = (left.last(), right.first()) else {
                merged.extend_from_slice(left);
                continue;
            };
            // Nothing needs to be merged if the runs are already in order
            if compare(&items[*left_max], &items[*right_min])? != Ordering::Greater {
                merged.extend_from_slice(runs);
                continue;
            }

            let (mut left, mut right) = (left, right);
            while let ([a, left_rest @ ..], [b, right_rest @ ..]) = (left, right) {
                if compare(&items[*a], &items[*b])? == Ordering::Greater {
                    merged.push(*b);
                    right = right_rest;
                } else {
                    merged.push(*a);
                    left = left_rest;
                }
            }
            merged.extend_from_slice(left);
            merged.extend_from_slice(right);
        }
        std::mem::swap(&mut order, &mut merged);
        run_length *= 2;
    }

    let mut items: Vec<Option<T>> = items.into_iter().map(Some).collect();
    Ok(order
        .into_iter()
        .filter_map(|index| items[index].take())
        .collect())
}

/// Compares values using Koto operators.
pub fn compare_values(vm: &mut KotoVm, a: &KValue, b: &KValue) -> Result<Ordering, Error> {
    use KValue::Bool;

    match vm.run_binary_op(BinaryOp::Less, a.clone(), b.clone())? {
        Bool(true) => Ok(Ordering::Less),
        Bool(false) => match vm.run_binary_op(BinaryOp::Greater, a.clone(), b.clone())? {
            Bool(true) => Ok(Ordering::Greater),
            Bool(false) => Ok(Ordering::Equal),
            unexpected => runtime_error!(
                "Expected Bool from > comparison, found '{}'",
                unexpected.type_as_string()
            ),
        },
        unexpected => {
            runtime_error!(
                "Expected Bool from < comparison, found '{}'",
                unexpected.type_as_string()
            )
        }
    }
}
