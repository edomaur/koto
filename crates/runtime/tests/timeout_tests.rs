mod timeout {
    use koto_bytecode::{CompilerSettings, ModuleLoader};
    use koto_runtime::{Error, ErrorKind, Result, prelude::*};
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        thread,
        time::{Duration, Instant},
    };

    const LIMIT: Duration = Duration::from_millis(20);

    fn limited_vm() -> KotoVm {
        KotoVm::with_settings(KotoVmSettings {
            execution_limit: Some(LIMIT),
            ..Default::default()
        })
    }

    fn interruptible_vm() -> (KotoVm, Arc<AtomicBool>) {
        let interrupt = Arc::new(AtomicBool::new(false));
        let vm = KotoVm::with_settings(KotoVmSettings {
            interrupt: Some(interrupt.clone()),
            ..Default::default()
        });
        (vm, interrupt)
    }

    fn run(vm: &mut KotoVm, script: &str) -> Result<KValue> {
        let chunk = ModuleLoader::default()
            .compile_script(script, None, CompilerSettings::default())
            .unwrap_or_else(|error| panic!("Error while compiling script: {error}"));
        vm.run(chunk)
    }

    #[track_caller]
    fn check_number(result: Result<KValue>, expected: i64) {
        match result {
            Ok(KValue::Number(n)) => assert_eq!(n, expected),
            Ok(other) => panic!("Unexpected result: {}", other.type_as_string()),
            Err(error) => panic!("Unexpected error: {error}"),
        }
    }

    #[track_caller]
    fn check_timeout<T>(result: Result<T>) {
        match result {
            Err(Error {
                error: ErrorKind::Timeout(limit),
                ..
            }) => assert_eq!(limit, LIMIT),
            Err(error) => panic!("Expected a timeout, found: {error}"),
            Ok(_) => panic!("Script didn't time out as expected"),
        }
    }

    // Scripts that never finish, or wouldn't in a lifetime
    const ENDLESS: &[(&str, &str)] = &[
        (
            "loop",
            "
loop
  ()
",
        ),
        ("range.count", "(0..100000000000).count()"),
        ("range.sum", "(0..100000000000).sum()"),
        ("range.reversed", "(0..100000000000).reversed().count()"),
        ("repeat.count", "iterator.repeat(1).count()"),
        ("repeat.advance", "iterator.repeat(1).advance 100000000000"),
        (
            "keep without a match",
            "(0..100000000000).keep(|_| false).to_list()",
        ),
        (
            "next on keep without a match",
            "(0..100000000000).keep(|_| false).next()",
        ),
        (
            "for on keep without a match",
            "
for x in (0..100000000000).keep(|_| false)
  x
",
        ),
        (
            "callbacks that are short",
            "iterator.repeat(1).each(|x| x + 1).count()",
        ),
        (
            "flattened short iterators",
            "iterator.repeat((1, 2)).flatten().count()",
        ),
        (
            "generator",
            "
f = ||
  loop
    yield 1
f().count()
",
        ),
        (
            "generator that never yields",
            "
f = ||
  loop
    ()
  yield 1
for x in f()
  x
",
        ),
        (
            "caught in the same frame",
            "
loop
  try
    loop
      ()
  catch _
    ()
",
        ),
        (
            "caught outside a callback",
            "
f = |_|
  loop
    ()
try
  (0..3).each(f).to_list()
catch _
  'caught'
",
        ),
        (
            "caught outside a native loop",
            "
try
  (0..100000000000).count()
catch _
  'caught'
",
        ),
        (
            "caught outside a generator",
            "
f = ||
  loop
    ()
  yield 1
try
  for x in f()
    x
catch _
  'caught'
",
        ),
        (
            "caught outside an overridden operator",
            "
foo =
  @+: |_|
    loop
      ()
try
  foo + 1
catch _
  'caught'
",
        ),
    ];

    #[test]
    fn no_timeout() {
        let script = "
n = 0
while n < 100
  n += 1
n + (0..100).keep(|n| n % 2 == 0).count()
";
        check_number(run(&mut limited_vm(), script), 150);
    }

    #[test]
    fn endless_scripts_time_out() {
        for (name, script) in ENDLESS {
            println!("{name}");
            let started = Instant::now();
            let mut vm = limited_vm();
            check_timeout(run(&mut vm, script));
            assert!(started.elapsed() < LIMIT * 20, "{name} took too long");
            // The next run has a limit of its own
            check_number(run(&mut vm, "(0..10).count()"), 10);
        }
    }

    #[test]
    fn endless_scripts_can_be_interrupted() {
        for (name, script) in ENDLESS {
            println!("{name}");
            let (mut vm, interrupt) = interruptible_vm();
            let from_outside = thread::spawn({
                let interrupt = interrupt.clone();
                move || {
                    thread::sleep(LIMIT);
                    interrupt.store(true, Ordering::Relaxed);
                }
            });
            let result = run(&mut vm, script);
            from_outside.join().unwrap();

            match result {
                Err(Error {
                    error: ErrorKind::Interrupted,
                    ..
                }) => {}
                Err(error) => panic!("{name}: unexpected error: {error}"),
                Ok(_) => panic!("{name}: the script wasn't interrupted"),
            }

            // Nothing runs until the flag is reset
            assert!(run(&mut vm, "1").is_err());
            interrupt.store(false, Ordering::Relaxed);
            check_number(run(&mut vm, "(0..10).count()"), 10);
        }
    }

    #[test]
    fn slow_native_functions() {
        let mut vm = limited_vm();
        vm.prelude().add_fn("slow", |_| {
            thread::sleep(Duration::from_millis(1));
            Ok(KValue::Null)
        });
        let started = Instant::now();
        let script = "
loop
  slow()
";
        check_timeout(run(&mut vm, script));
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn iterating_in_a_scope_after_a_run() {
        let mut vm = limited_vm();
        let _scope = vm.execution_scope();
        let result = run(&mut vm, "(0..100000000000).keep |_| false");
        let Ok(KValue::Iterator(mut iterator)) = result else {
            panic!("Expected an iterator");
        };
        match iterator.next() {
            Some(KIteratorOutput::Error(error)) => check_timeout::<()>(Err(error)),
            _ => panic!("Expected an error"),
        }
    }

    #[test]
    fn a_scope_keeps_its_deadline() {
        let mut vm = limited_vm();
        {
            let _scope = vm.execution_scope();
            thread::sleep(LIMIT);
            let script = "
for _ in 0..1000
  ()
";
            check_timeout(run(&mut vm, script));
        }
        check_number(run(&mut vm, "1"), 1);
    }

    #[test]
    fn limited_iterators_behave_like_the_original() {
        let script = "
x = (1, 2, 3, 4, 5).iter()
x.advance 1             # 2, 3, 4, 5 remaining
y = koto.copy x          # Independent of x
a = x.next().get()      # 2
b = x.next_back().get() # 5
c = x.sum()             # 3 + 4
d = y.reversed().skip(1).next().get() # 4
a * 1000 + b * 100 + c * 10 + d
";
        check_number(run(&mut limited_vm(), script), 2574);
        check_number(run(&mut KotoVm::default(), script), 2574);
    }
}
