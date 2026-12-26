//! The `list` core library module
//!
//! Functions and overridden operators of the script can modify any list, including the one that a function
//! in this module is working with. So whenever they get called, no list can be borrowed.

use super::{
    iterator::collect_pair,
    value_sort::{sort_by_key, sort_values},
};
use crate::prelude::*;
use std::{cmp::Ordering, ops::DerefMut};

/// Initializes the `list` core library module
pub fn make_module() -> KMap {
    let result = KMap::with_type("core.list");

    result.add_fn("clear", |ctx| {
        let expected_error = "|List|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(l), []) => {
                l.data_mut().clear();
                Ok(KValue::List(l.clone()))
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("contains", |ctx| {
        let expected_error = "|List|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(l), [value]) => {
                let l = l.clone();
                let value = value.clone();
                for i in 0..l.len() {
                    let Some(candidate) = l.data().get(i).cloned() else {
                        break;
                    };
                    match ctx
                        .vm
                        .run_binary_op(BinaryOp::Equal, value.clone(), candidate)
                    {
                        Ok(KValue::Bool(false)) => {}
                        Ok(KValue::Bool(true)) => return Ok(true.into()),
                        Ok(unexpected) => {
                            return runtime_error!(
                                "list.contains: Expected Bool from comparison, found '{}'",
                                unexpected.type_as_string()
                            );
                        }
                        Err(e) => return Err(e),
                    }
                }
                Ok(false.into())
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("extend", |ctx| {
        let expected_error = "|List, Iterable|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(l), [KValue::List(other)]) => {
                ctx.vm
                    .request_growth::<KValue>(l.len(), l.data().capacity(), other.len())?;
                // The lists might be the same one
                let other = other.data().clone();
                l.data_mut().extend(other);
                Ok(KValue::List(l.clone()))
            }
            (KValue::List(l), [KValue::Tuple(other)]) => {
                ctx.vm
                    .request_growth::<KValue>(l.len(), l.data().capacity(), other.len())?;
                l.data_mut().extend(other.iter().cloned());
                Ok(KValue::List(l.clone()))
            }
            (KValue::List(l), [iterable]) if iterable.is_iterable() => {
                let l = l.clone();
                let iterable = iterable.clone();
                let iterator = ctx.vm.make_iterator(iterable)?;

                let (size_hint, _) = iterator.size_hint();
                ctx.vm
                    .request_growth::<KValue>(l.len(), l.data().capacity(), size_hint)?;
                l.data_mut().reserve(size_hint);

                for value in iterator.map(collect_pair) {
                    match value {
                        KIteratorOutput::Value(value) => {
                            ctx.vm
                                .request_growth::<KValue>(l.len(), l.data().capacity(), 1)?;
                            l.data_mut_for(&value).push(value)
                        }
                        KIteratorOutput::Error(error) => return Err(error),
                        _ => unreachable!(),
                    }
                }

                Ok(KValue::List(l))
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("fill", |ctx| {
        let expected_error = "|List, Any|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(l), [value]) => {
                for v in l.data_mut().iter_mut() {
                    *v = value.clone();
                }
                Ok(KValue::List(l.clone()))
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("first", |ctx| {
        let expected_error = "|List|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(l), []) => match l.data().first() {
                Some(value) => Ok(value.clone()),
                None => Ok(KValue::Null),
            },
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("get", |ctx| {
        let (list, index, default) = {
            use KValue::{List, Null, Number};
            let expected_error = "|List, Number|, or |List, Number, Any|";

            match ctx.instance_and_args(is_list, expected_error)? {
                (List(list), [Number(n)]) => (list, n, Null),
                (List(list), [Number(n), default]) => (list, n, default.clone()),
                (instance, args) => {
                    return unexpected_args_after_instance(expected_error, instance, args);
                }
            }
        };

        if *index >= 0 {
            match list.data().get(usize::from(index)) {
                Some(value) => Ok(value.clone()),
                None => Ok(default),
            }
        } else {
            Ok(default)
        }
    });

    result.add_fn("insert", |ctx| {
        let expected_error = "|List, Number, Any|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(l), [KValue::Number(n), value]) => {
                let index: usize = n.into();
                if *n < 0.0 || index > l.data().len() {
                    return runtime_error!("index out of bounds");
                }

                ctx.vm
                    .request_growth::<KValue>(l.len(), l.data().capacity(), 1)?;
                l.data_mut_for(value).insert(index, value.clone());
                Ok(KValue::List(l.clone()))
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("is_empty", |ctx| {
        let expected_error = "|List|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(l), []) => Ok(l.data().is_empty().into()),
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("last", |ctx| {
        let expected_error = "|List|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(l), []) => match l.data().last() {
                Some(value) => Ok(value.clone()),
                None => Ok(KValue::Null),
            },
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("pop", |ctx| {
        let expected_error = "|List|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(l), []) => match l.data_mut().pop() {
                Some(value) => Ok(value),
                None => Ok(KValue::Null),
            },
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("push", |ctx| {
        let expected_error = "|List|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(l), [value]) => {
                ctx.vm
                    .request_growth::<KValue>(l.len(), l.data().capacity(), 1)?;
                l.data_mut_for(value).push(value.clone());
                Ok(KValue::List(l.clone()))
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("remove", |ctx| {
        let expected_error = "|List|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(l), [KValue::Number(n)]) => {
                let index: usize = n.into();
                if *n < 0.0 || index >= l.data().len() {
                    return runtime_error!("index out of bounds");
                }

                Ok(l.data_mut().remove(index))
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("resize", |ctx| {
        let expected_error = "|List, Number|, or |List, Number, Any|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (_, [KValue::Number(n), ..]) if *n < 0.0 => {
                runtime_error!("expected a non-negative size")
            }
            (KValue::List(l), [KValue::Number(n)]) => {
                ctx.vm.request_growth::<KValue>(
                    l.len(),
                    l.data().capacity(),
                    usize::from(n).saturating_sub(l.len()),
                )?;
                l.data_mut().resize(n.into(), KValue::Null);
                Ok(KValue::List(l.clone()))
            }
            (KValue::List(l), [KValue::Number(n), value]) => {
                ctx.vm.request_growth::<KValue>(
                    l.len(),
                    l.data().capacity(),
                    usize::from(n).saturating_sub(l.len()),
                )?;
                l.data_mut().resize(n.into(), value.clone());
                Ok(KValue::List(l.clone()))
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("resize_with", |ctx| {
        let expected_error = "|List, Number, || -> Any|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(l), [KValue::Number(n), f]) if f.is_callable() => {
                if *n < 0.0 {
                    return runtime_error!("expected a non-negative size");
                }

                let new_size = usize::from(n);
                let len = l.len();
                let l = l.clone();
                let f = f.clone();

                match len.cmp(&new_size) {
                    Ordering::Greater => l.data_mut().truncate(new_size),
                    Ordering::Less => {
                        ctx.vm.request_elements::<KValue>(new_size)?;
                        l.data_mut().reserve(new_size - len);
                        for _ in 0..new_size - len {
                            let new_value = ctx.vm.call_function(f.clone(), &[])?;
                            l.data_mut().push(new_value);
                        }
                    }
                    Ordering::Equal => {}
                }

                Ok(KValue::List(l))
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("retain", |ctx| {
        let result = {
            let expected_error = "|List, Any|";

            match ctx.instance_and_args(is_list, expected_error)? {
                (KValue::List(l), [f]) if f.is_callable() => {
                    let l = l.clone();
                    let f = f.clone();

                    let mut write_index = 0;
                    for read_index in 0..l.len() {
                        let Some(value) = l.data().get(read_index).cloned() else {
                            break;
                        };
                        match ctx.vm.call_function(f.clone(), value.clone()) {
                            Ok(KValue::Bool(result)) => {
                                if result && let Some(kept) = l.data_mut().get_mut(write_index) {
                                    *kept = value;
                                    write_index += 1;
                                }
                            }
                            Ok(unexpected) => {
                                return unexpected_type(
                                    "a Bool to returned from the predicate",
                                    &unexpected,
                                );
                            }
                            Err(error) => return Err(error),
                        }
                    }
                    l.data_mut().truncate(write_index);
                    l
                }
                (KValue::List(l), [value]) => {
                    let l = l.clone();
                    let value = value.clone();

                    let mut write_index = 0;
                    for read_index in 0..l.len() {
                        let Some(x) = l.data().get(read_index).cloned() else {
                            break;
                        };
                        match ctx
                            .vm
                            .run_binary_op(BinaryOp::Equal, x.clone(), value.clone())?
                        {
                            KValue::Bool(true) => {
                                if let Some(kept) = l.data_mut().get_mut(write_index) {
                                    *kept = x;
                                    write_index += 1;
                                }
                            }
                            KValue::Bool(false) => {}
                            unexpected => {
                                return unexpected_type(
                                    "a Bool from the equality comparison",
                                    &unexpected,
                                );
                            }
                        }
                    }
                    l.data_mut().truncate(write_index);
                    l
                }
                (instance, args) => {
                    return unexpected_args_after_instance(expected_error, instance, args);
                }
            }
        };

        Ok(KValue::List(result))
    });

    result.add_fn("reverse", |ctx| {
        let expected_error = "|List|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(l), []) => {
                l.data_mut().reverse();
                Ok(KValue::List(l.clone()))
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("sort", |ctx| {
        let expected_error = "|List|, or |List, |Any| -> Any|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(l), []) => {
                let l = l.clone();
                ctx.vm.request_elements::<KValue>(l.len())?;
                let values = l.data().to_vec();
                let sorted = sort_values(ctx.vm, values)?;
                *l.data_mut() = sorted.into();
                Ok(KValue::List(l))
            }
            (KValue::List(l), [f]) if f.is_callable() => {
                let l = l.clone();

                ctx.vm.request_elements::<KValue>(l.len())?;
                let values = l.data().to_vec();
                let sorted = sort_by_key(ctx.vm, values, f.clone())?;
                *l.data_mut() = sorted.into();

                Ok(KValue::List(l))
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("swap", |ctx| {
        let expected_error = "|List, List|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(a), [KValue::List(b)]) => {
                if !a.is_same_instance(b) {
                    std::mem::swap(a.data_mut().deref_mut(), b.data_mut().deref_mut());
                }
                Ok(KValue::Null)
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("to_tuple", |ctx| {
        let expected_error = "|List|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(l), []) => {
                ctx.vm.request_elements::<KValue>(l.len())?;
                Ok(KValue::Tuple(l.data().as_slice().into()))
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("transform", |ctx| {
        let expected_error = "|List, |Any| -> Any|";

        match ctx.instance_and_args(is_list, expected_error)? {
            (KValue::List(l), [f]) if f.is_callable() => {
                let l = l.clone();
                let f = f.clone();

                for i in 0..l.len() {
                    let Some(value) = l.data().get(i).cloned() else {
                        break;
                    };
                    let result = ctx.vm.call_function(f.clone(), value)?;
                    if let Some(value) = l.data_mut().get_mut(i) {
                        *value = result;
                    }
                }

                Ok(KValue::List(l))
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result
}

fn is_list(value: &KValue) -> bool {
    matches!(value, KValue::List(_))
}
