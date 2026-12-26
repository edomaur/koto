//! The `map` core library module
//!
//! Functions and overridden operators of the script can modify any map, including the one that a function in
//! this module is working with. So whenever they get called, no map can be borrowed.

use super::{
    iterator::adaptors,
    value_sort::{compare_values, simple_comparison, try_sort_by},
};
use crate::{Error, Result, prelude::*, vm::MapEntry};

/// Initializes the `map` core library module
pub fn make_module() -> KMap {
    let result = KMap::with_type("core.map");

    result.add_fn("clear", |ctx| {
        let expected_error = "|Map|";

        match map_instance_and_args(ctx, expected_error)? {
            (KValue::Map(m), []) => {
                m.data_mut().clear();
                Ok(KValue::Map(m.clone()))
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("contains_key", |ctx| {
        let expected_error = "|Map, Any|";

        match map_instance_and_args(ctx, expected_error)? {
            (KValue::Map(m), [key]) => {
                let result = m.data().contains_key(&ValueKey::try_from(key.clone())?);
                Ok(result.into())
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("extend", |ctx| {
        let expected_error = "|Map, Iterable|";

        match map_instance_and_args(ctx, expected_error)? {
            (KValue::Map(m), [KValue::Map(other)]) => {
                ctx.vm
                    .request_growth::<MapEntry>(m.len(), m.data().capacity(), other.len())?;
                // Extending a map with itself makes no difference
                if !m.is_same_instance(other) {
                    m.data_mut().extend(
                        other
                            .data()
                            .iter()
                            .map(|(key, value)| (key.clone(), value.clone())),
                    );
                }
                Ok(KValue::Map(m.clone()))
            }
            (KValue::Map(m), [iterable]) if iterable.is_iterable() => {
                let m = m.clone();
                let iterable = iterable.clone();
                let iterator = ctx.vm.make_iterator(iterable)?;

                let (size_hint, _) = iterator.size_hint();
                ctx.vm
                    .request_growth::<MapEntry>(m.len(), m.data().capacity(), size_hint)?;
                m.data_mut().reserve(size_hint);

                for output in iterator {
                    use KIteratorOutput as Output;
                    let (key, value) = match output {
                        Output::ValuePair(key, value) => (key, value),
                        Output::Value(KValue::Tuple(t)) if t.len() == 2 => {
                            let key = t[0].clone();
                            let value = t[1].clone();
                            (key, value)
                        }
                        Output::Value(value) => (value, KValue::Null),
                        Output::Error(error) => return Err(error),
                    };

                    ctx.vm
                        .request_growth::<MapEntry>(m.len(), m.data().capacity(), 1)?;
                    let key = ValueKey::try_from(key)?;
                    m.data_mut_for(&value).insert(key, value);
                }

                Ok(KValue::Map(m))
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("get", |ctx| {
        let (map, key, default) = {
            let expected_error = "|Map, Any|, or |Map, Any, Any|";

            match map_instance_and_args(ctx, expected_error)? {
                (KValue::Map(map), [key]) => (map, key, &KValue::Null),
                (KValue::Map(map), [key, default]) => (map, key, default),
                (instance, args) => {
                    return unexpected_args_after_instance(expected_error, instance, args);
                }
            }
        };

        let result = map
            .get(&ValueKey::try_from(key.clone())?)
            .unwrap_or_else(|| default.clone());

        Ok(result)
    });

    result.add_fn("get_index", |ctx| {
        use KValue::{Map, Null, Number};
        let expected_error = "|Map, Number|";

        let (map, index, default) = match map_instance_and_args(ctx, expected_error)? {
            (Map(map), [Number(n)]) => (map, n, Null),
            (Map(map), [Number(n), default]) => (map, n, default.clone()),
            (instance, args) => {
                return unexpected_args_after_instance(expected_error, instance, args);
            }
        };

        if *index >= 0 {
            match map.data().get_index(usize::from(index)) {
                Some((key, value)) => Ok(KValue::Tuple(
                    vec![key.value().clone(), value.clone()].into(),
                )),
                None => Ok(default),
            }
        } else {
            Ok(default)
        }
    });

    result.add_fn("get_meta", |ctx| {
        let expected_error = "|Map|";

        match map_instance_and_args(ctx, expected_error)? {
            (KValue::Map(map), []) => {
                if map.meta_map().is_some() {
                    Ok(KValue::Map(KMap::from_data_and_meta_maps(
                        &KMap::default(),
                        map,
                    )))
                } else {
                    Ok(KValue::Null)
                }
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("insert", |ctx| {
        let expected_error = "|Map, Any|, or |Map, Any, Any|";

        match map_instance_and_args(ctx, expected_error)? {
            (KValue::Map(m), [key]) => {
                ctx.vm
                    .request_growth::<MapEntry>(m.len(), m.data().capacity(), 1)?;
                match m
                    .data_mut()
                    .insert(ValueKey::try_from(key.clone())?, KValue::Null)
                {
                    Some(old_value) => Ok(old_value),
                    None => Ok(KValue::Null),
                }
            }
            (KValue::Map(m), [key, value]) => {
                ctx.vm
                    .request_growth::<MapEntry>(m.len(), m.data().capacity(), 1)?;
                match m
                    .data_mut()
                    .insert(ValueKey::try_from(key.clone())?, value.clone())
                {
                    Some(old_value) => Ok(old_value),
                    None => Ok(KValue::Null),
                }
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("is_empty", |ctx| {
        let expected_error = "|Map|";

        match map_instance_and_args(ctx, expected_error)? {
            (KValue::Map(m), []) => Ok(m.is_empty().into()),
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("keys", |ctx| {
        let expected_error = "|Map|";

        match map_instance_and_args(ctx, expected_error)? {
            (KValue::Map(m), []) => {
                let result = adaptors::PairFirst::new(KIterator::with_map(m.clone()));
                Ok(KIterator::new(result).into())
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("remove", |ctx| {
        let expected_error = "|Map, Any|";

        match map_instance_and_args(ctx, expected_error)? {
            (KValue::Map(m), [key]) => {
                match m.data_mut().shift_remove(&ValueKey::try_from(key.clone())?) {
                    Some(old_value) => Ok(old_value),
                    None => Ok(KValue::Null),
                }
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("sort", |ctx| {
        let expected_error = "|Map|, or |Map, |Any, Any| -> Any|";

        match map_instance_and_args(ctx, expected_error)? {
            (KValue::Map(m), []) => {
                ctx.vm.request_elements::<MapEntry>(m.len())?;
                let mut entries = entries(m);
                let simple_comparison =
                    simple_comparison(entries.iter().map(|(key, _)| key.value()));

                let sorted = if let Some(compare) = simple_comparison {
                    entries.sort_by(|(a, _), (b, _)| compare(a.value(), b.value()));
                    entries
                } else {
                    try_sort_by(entries, |(a, _), (b, _)| {
                        a.partial_cmp(b).ok_or_else(|| {
                            Error::from("the map contains a key that can't be compared")
                        })
                    })?
                };

                *m.data_mut() = sorted.into_iter().collect();
                Ok(KValue::Map(m.clone()))
            }
            (KValue::Map(m), [f]) if f.is_callable() => {
                let m = m.clone();
                let f = f.clone();

                ctx.vm.request_elements::<(KValue, MapEntry)>(m.len())?;
                let mut keyed_entries = entries(&m)
                    .into_iter()
                    .map(|(key, value)| {
                        ctx.vm
                            .call_function(f.clone(), &[key.value().clone(), value.clone()])
                            .map(|sort_key| (sort_key, (key, value)))
                    })
                    .collect::<Result<Vec<_>>>()?;
                let simple_comparison = simple_comparison(keyed_entries.iter().map(|(key, _)| key));

                let sorted = if let Some(compare) = simple_comparison {
                    keyed_entries.sort_by(|(a, _), (b, _)| compare(a, b));
                    keyed_entries
                } else {
                    try_sort_by(keyed_entries, |(a, _), (b, _)| compare_values(ctx.vm, a, b))?
                };

                *m.data_mut() = sorted.into_iter().map(|(_, entry)| entry).collect();
                Ok(KValue::Map(m))
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("update", |ctx| {
        let expected_error = "|Map, Any, |Any| -> Any||, or |Map, Any, Any, |Any| -> Any|";

        match map_instance_and_args(ctx, expected_error)? {
            (KValue::Map(m), [key, f]) if f.is_callable() => do_map_update(
                m.clone(),
                ValueKey::try_from(key.clone())?,
                KValue::Null,
                f.clone(),
                ctx.vm,
            ),
            (KValue::Map(m), [key, default, f]) if f.is_callable() => do_map_update(
                m.clone(),
                ValueKey::try_from(key.clone())?,
                default.clone(),
                f.clone(),
                ctx.vm,
            ),
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("values", |ctx| {
        let expected_error = "|Map|";

        match map_instance_and_args(ctx, expected_error)? {
            (KValue::Map(m), []) => {
                let result = adaptors::PairSecond::new(KIterator::with_map(m.clone()));
                Ok(KIterator::new(result).into())
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result.add_fn("with_meta", |ctx| {
        let expected_error = "|Map, Map|";

        match map_instance_and_args(ctx, expected_error)? {
            (KValue::Map(data), [KValue::Map(meta)]) => {
                let mut data = data.clone();
                data.set_meta_map(meta.meta_map().cloned());
                Ok(data.into())
            }
            (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
        }
    });

    result
}

fn entries(map: &KMap) -> Vec<(ValueKey, KValue)> {
    map.data()
        .iter()
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

fn do_map_update(
    map: KMap,
    key: ValueKey,
    default: KValue,
    f: KValue,
    vm: &mut KotoVm,
) -> Result<KValue> {
    let value = match map.get(&key) {
        Some(value) => value,
        None => {
            // The value can't be read back from the map, because NaN isn't equal to itself
            map.data_mut().insert(key.clone(), default.clone());
            default
        }
    };
    match vm.call_function(f, value) {
        Ok(new_value) => {
            map.data_mut().insert(key, new_value.clone());
            Ok(new_value)
        }
        Err(error) => Err(error),
    }
}

fn map_instance_and_args<'a>(
    ctx: &'a CallContext<'_>,
    expected_error: &str,
) -> Result<(&'a KValue, &'a [KValue])> {
    use KValue::Map;

    // For core.map ops, allow using maps with metamaps when the ops are used as standalone
    // functions.
    match (ctx.instance(), ctx.args()) {
        (instance @ Map(m), args) if m.meta_map().is_none() => Ok((instance, args)),
        (_, [first @ Map(_), rest @ ..]) => Ok((first, rest)),
        (instance, args) => unexpected_args_after_instance(expected_error, instance, args),
    }
}
