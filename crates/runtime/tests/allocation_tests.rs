mod allocation_guard {
    use koto_bytecode::{CompilerSettings, ModuleLoader};
    use koto_runtime::{Error, ErrorKind, Result, prelude::*};
    use std::{
        alloc::{GlobalAlloc, Layout, System},
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
        time::{Duration, Instant},
    };

    const LIMIT: usize = 1 << 20;

    // Fails any allocation that's far above the limit, which aborts the tests
    //
    // The system usually provides memory that's never written to, however much is asked for, so an
    // allocation that the guard wasn't asked about would otherwise go unnoticed.
    struct SmallAllocations;

    unsafe impl GlobalAlloc for SmallAllocations {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            if layout.size() > 64 * LIMIT {
                return std::ptr::null_mut();
            }
            unsafe { System.alloc(layout) }
        }

        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) }
        }
    }

    #[global_allocator]
    static ALLOCATOR: SmallAllocations = SmallAllocations;

    // Refuses anything above the limit, and remembers the largest request that was allowed
    fn guarded_vm(limit: usize) -> (KotoVm, Arc<AtomicUsize>) {
        let largest = Arc::new(AtomicUsize::new(0));
        let guard = {
            let largest = largest.clone();
            move |bytes| {
                let allowed = bytes <= limit;
                if allowed {
                    largest.fetch_max(bytes, Ordering::Relaxed);
                }
                allowed
            }
        };
        let vm = KotoVm::with_settings(KotoVmSettings {
            allocation_guard: Some(Box::new(guard)),
            execution_limit: Some(Duration::from_secs(20)),
            ..Default::default()
        });
        (vm, largest)
    }

    fn run(vm: &mut KotoVm, script: &str) -> Result<KValue> {
        let chunk = ModuleLoader::default()
            .compile_script(script, None, CompilerSettings::default())
            .unwrap_or_else(|error| panic!("Error while compiling '{script}': {error}"));
        vm.run(chunk)
    }

    #[track_caller]
    fn check_refused(script: &str) {
        let (mut vm, _) = guarded_vm(LIMIT);
        match run(&mut vm, script) {
            Err(Error {
                error: ErrorKind::AllocationRefused(bytes),
                ..
            }) => assert!(bytes > LIMIT, "{script}: {bytes}"),
            Err(error) => panic!("'{script}' failed with another error: {error}"),
            Ok(_) => panic!("'{script}' was allowed"),
        }
    }

    // A single step that would need far more memory than there is
    const HUGE: &[&str] = &[
        "'x'.repeat 1e15",
        "'xy'.repeat 1e300",
        "[].resize 1e15",
        "[].resize 1e15, 1",
        "[].resize_with 1e15, || 1",
        "[].extend 0..1000000000000000",
        "{}.extend 0..1000000000000000",
        "(0..1000000000000000).to_list()",
        "(0..1000000000000000).to_tuple()",
        "(0..1000000000000000).to_map()",
        "(0..1000000000000000).to_string()",
        "string.from_bytes 0..1000000000000000",
        "'{1:4000000000}'",
        "'{1:_^4000000000}'",
        "'{\"x\":é>4000000000}'",
        "x = 'a'.repeat 1000000\ny = 'b'.repeat 1000000\nx.replace 'a', y",
        "x = 'b'.repeat 1000000\n'abc'.repeat(10).replace '', x",
        // Shared values, which are small in memory and huge once they're copied or displayed
        "x = 'xx'\nfor _ in 0..60\n  x = [x, x]\n'{x}'",
        "x = 'xx'\nfor _ in 0..60\n  x = (x, x)\nx = [x].to_string()",
        "x = 'xx'\nfor _ in 0..60\n  y = {a: x, b: x}\n  x = y\n'{x:?}'",
        "s = 'x'.repeat 1000000\nx = [s, s, s]\n'{x}'",
        "s = 'x'.repeat 1000000\n'{s}{s}{s}'",
        "s = 'x'.repeat 1000000\niterator.repeat(s).to_string()",
        "s = 'x'.repeat 1000000\niterator.repeat([s]).to_string()",
    ];

    // Steps that are small enough by themselves
    const GROWING: &[&str] = &[
        "x = []\nloop\n  x.push 0",
        "x = []\nloop\n  x.insert 0, 0",
        "x = {}\ni = 0\nloop\n  i += 1\n  x.insert i, i",
        "x = {}\ni = 0\nloop\n  i += 1\n  x.insert i",
        "x = 'x'\nloop\n  x = x + x",
        "x = 'x'\nloop\n  x = '{x}{x}'",
        "x = [1]\nloop\n  x = x + x",
        "x = (1,)\nloop\n  x = x + x",
        "x = [1]\nloop\n  x.extend x.to_tuple()",
        "x = [1]\nloop\n  x.extend(koto.copy x)",
        "iterator.repeat(1).to_list()",
        "iterator.repeat(1).to_tuple()",
        "iterator.repeat('x').to_string()",
        "iterator.repeat(65).chain('').keep(|x| x == 65).to_list()",
        "string.from_bytes iterator.repeat 65",
        "x = []\nx.extend iterator.repeat 1",
        "x = {}\nx.extend iterator.repeat(1).enumerate().keep |_| true",
        "iterator.repeat(1).enumerate().keep(|_| true).to_map()",
    ];

    #[test]
    fn huge_allocations_are_refused() {
        for script in HUGE {
            check_refused(script);
        }
    }

    #[test]
    fn growth_is_refused() {
        for script in GROWING {
            check_refused(script);
        }
    }

    #[test]
    fn a_refusal_cannot_be_caught() {
        for script in HUGE.iter().chain(GROWING) {
            let body = script.replace('\n', "\n  ");
            check_refused(&format!("try\n  {body}\ncatch _\n  'caught'"));
        }
    }

    // Each of these copies something that's within a limit, but not within a smaller one
    #[test]
    fn copies_are_requested() {
        for (setup, copy) in [
            ("x = (0..10000).to_list()", "koto.copy x"),
            ("x = (0..10000).to_list()", "koto.deep_copy x"),
            ("x = (0..10000).to_list()", "x.to_tuple()"),
            ("x = (0..10000).to_list()", "x[..9000]"),
            ("x = (0..10000).to_list()", "x.sort |n| -n"),
            ("x = (0..10000).to_tuple()", "koto.deep_copy x"),
            ("x = (0..10000).to_tuple()", "x.to_list()"),
            ("x = (0..10000).to_tuple()", "x.sort_copy()"),
            ("x = (0..10000).to_map()", "koto.copy x"),
            ("x = (0..10000).to_map()", "koto.deep_copy x"),
            ("x = (0..10000).to_map()", "x.sort |k, v| -k"),
            ("x = (0..10000).to_map()", "x + {a: 1}"),
            ("x = 0..10000", "x.windows(9000).next()"),
            ("x = (0..10000).to_list()", "[].extend x"),
            ("x = (0..10000).to_tuple()", "[].extend x"),
            ("x = (0..10000).to_map()", "{}.extend x"),
            ("x = 'a'.repeat 1000000", "x.escape()"),
            (
                "x = (0..10000).to_list()",
                "match x\n  (_, rest...) then rest",
            ),
            (
                "x = (0..10000).to_list()",
                "match x\n  (rest..., _) then rest",
            ),
            (
                "x = (0..10000).to_map()",
                "match x\n  (_, rest...) then rest",
            ),
            ("x = 'a'.repeat 1000000", "'{x}'"),
        ] {
            let largest = |script: &str| {
                let (mut vm, largest) = guarded_vm(usize::MAX);
                run(&mut vm, script).unwrap_or_else(|error| panic!("{script}: {error}"));
                largest.load(Ordering::Relaxed)
            };
            let calls = |script: &str| {
                let calls = Arc::new(AtomicUsize::new(0));
                let count = calls.clone();
                let mut vm = KotoVm::with_settings(KotoVmSettings {
                    allocation_guard: Some(Box::new(move |bytes| {
                        if bytes >= 9000 * size_of::<KValue>() {
                            count.fetch_add(1, Ordering::Relaxed);
                        }
                        true
                    })),
                    ..Default::default()
                });
                run(&mut vm, script).unwrap_or_else(|error| panic!("{script}: {error}"));
                calls.load(Ordering::Relaxed)
            };
            let both = format!("{setup}\n{copy}");
            assert!(largest(&both) >= 9000 * size_of::<KValue>(), "{copy}");
            assert!(calls(&both) > calls(setup), "{copy} wasn't requested");
        }
    }

    // The size of an adaptor isn't allocated before there's something to put in it
    #[test]
    fn large_adaptors_on_small_inputs_are_allowed() {
        for (script, expected) in [
            ("(1..=3).chunks(1000000000000).count()", 1),
            ("(1..=3).windows(1000000000000).count()", 0),
            ("(0..1000000000000).cycle().take(3).count()", 3),
        ] {
            let (mut vm, _) = guarded_vm(LIMIT);
            match run(&mut vm, script) {
                Ok(KValue::Number(n)) => assert_eq!(n, expected, "{script}"),
                Ok(_) => panic!("{script}: unexpected result"),
                Err(error) => panic!("{script}: {error}"),
            }
        }
    }

    #[test]
    fn ordinary_scripts_are_not_affected() {
        for script in [
            "x = (0..1000).to_list()\nx.resize 10\nx.resize 100\nassert_eq (size x), 100",
            "assert_eq 'abab'.replace('a', 'ccc'), 'cccbcccb'",
            "assert_eq 'abab'.replace('ab', ''), ''",
            "assert_eq '{1:5}|{\"x\":_<3}|{1.5:.3}', '    1|x__|1.500'",
            "x = [1]\nx.push x\nassert_eq '{x}', '[1, [...]]'",
            "x = [1, [2]]\ny = koto.deep_copy x\ny[1].push 3\nassert_eq x, [1, [2]]",
            "x = (0..100).to_list()\nx.resize_with 200, || 1\nassert_eq (size x), 200",
        ] {
            let (mut vm, _) = guarded_vm(LIMIT);
            let result = run(&mut vm, &format!("from test import assert_eq\n{script}"));
            assert!(result.is_ok(), "{script}: {}", result.err().unwrap());
        }
    }

    // A refusal leaves the VM and the value it was about in working order
    #[test]
    fn a_vm_is_usable_after_a_refusal() {
        let (mut vm, _) = guarded_vm(LIMIT);
        let script = "export x = [1, 2]\nx.resize 1e15";
        assert!(run(&mut vm, script).is_err());
        assert!(matches!(run(&mut vm, "size x"), Ok(KValue::Number(n)) if n == 2));
    }

    // Containers that hold the same value several times take time to visit as well as memory
    #[test]
    fn shared_values_are_covered_by_the_execution_limit() {
        for script in [
            "x = [1]\nfor _ in 0..60\n  x = [x, x]\nkoto.deep_copy x",
            "x = ''\nfor _ in 0..60\n  x = [x, x]\n'{x}'",
        ] {
            let mut vm = KotoVm::with_settings(KotoVmSettings {
                execution_limit: Some(Duration::from_millis(50)),
                ..Default::default()
            });
            let started = Instant::now();
            assert!(
                matches!(
                    run(&mut vm, script),
                    Err(Error {
                        error: ErrorKind::Timeout(_),
                        ..
                    })
                ),
                "{script}"
            );
            assert!(started.elapsed() < Duration::from_secs(5), "{script}");
        }
    }

    #[test]
    fn a_large_precision_is_an_error() {
        let (mut vm, _) = guarded_vm(LIMIT);
        for script in ["'{1.5:.4000000000}'", "'{1.5:.65536}'"] {
            let error = run(&mut vm, script).err().unwrap().to_string();
            assert!(error.contains("precision"), "{error}");
        }
        assert!(run(&mut vm, "'{1.5:.65535}'").is_ok());
    }
}
